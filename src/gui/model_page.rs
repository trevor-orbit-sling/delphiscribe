use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use eframe::egui::{self, Align, Button, Layout, RichText, Ui};

use crate::model_store::{self, CATALOG, Progress, Status};

use super::{divider, help, section};

type Checks = [Result<Status, String>; CATALOG.len()];

enum DownloadEvent {
    Progress(Progress),
    Done(Result<(), String>),
}

struct Job {
    model: usize,
    progress: Progress,
    cancel: Arc<AtomicBool>,
    events: mpsc::Receiver<DownloadEvent>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct ModelPage {
    checks: Option<Checks>,
    checking: Option<mpsc::Receiver<Checks>>,
    job: Option<Job>,
    notice: Option<(usize, Result<(), String>)>,
}

impl ModelPage {
    fn check(&mut self, dir: PathBuf, ctx: &egui::Context) {
        let (send, receive) = mpsc::channel();
        self.checking = Some(receive);
        let ctx = ctx.clone();
        tokio::task::spawn_blocking(move || {
            let _ = send.send(CATALOG.map(|model| {
                model_store::inspect(&dir, model).map_err(|error| format!("{error:#}"))
            }));
            ctx.request_repaint();
        });
    }

    fn download(&mut self, dir: PathBuf, index: usize, update: bool, ctx: &egui::Context) {
        let (send, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            model: index,
            progress: Progress::Bytes(0),
            cancel: cancel.clone(),
            events,
        });
        self.notice = None;
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let result = model_store::install(&dir, CATALOG[index], update, &cancel, |progress| {
                let _ = send.send(DownloadEvent::Progress(progress));
                ctx.request_repaint();
            })
            .await
            .map_err(|error| format!("{error:#}"));
            let _ = send.send(DownloadEvent::Done(result));
            ctx.request_repaint();
        });
    }

    pub(super) fn update(&mut self) {
        if let Some(checking) = &self.checking {
            match checking.try_recv() {
                Ok(checks) => {
                    self.checks = Some(checks);
                    self.checking = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.checks =
                        Some(CATALOG.map(|_| Err("Model check stopped. Check again.".into())));
                    self.checking = None;
                }
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
        let Some(job) = &mut self.job else { return };
        let result = loop {
            match job.events.try_recv() {
                Ok(DownloadEvent::Progress(progress)) => {
                    job.progress = progress;
                }
                Ok(DownloadEvent::Done(result)) => break result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err("Download stopped. Try again.".into());
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
        };
        let index = job.model;
        if result.is_ok()
            && let Some(checks) = &mut self.checks
        {
            checks[index] = Ok(Status::Current);
        }
        self.notice = Some((index, result));
        self.job = None;
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        let dir = match model_store::directory() {
            Ok(dir) => dir,
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error.to_string());
                return;
            }
        };
        if self.checks.is_none() && self.checking.is_none() {
            self.check(dir.clone(), ui.ctx());
        }
        help(
            ui,
            "Downloads use the internet. Dictation runs on this device.",
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.checking.is_none() && self.job.is_none(),
                    Button::new("Check installed models"),
                )
                .clicked()
            {
                self.check(dir.clone(), ui.ctx());
            }
            ui.hyperlink_to(
                "App releases ↗",
                "https://github.com/trevor-orbit-sling/delphiscribe/releases",
            )
            .on_hover_text(format!(
                "Installed app version {}",
                env!("CARGO_PKG_VERSION")
            ));
        });
        let mut action = None;
        for (index, model) in CATALOG.into_iter().enumerate() {
            divider(ui);
            ui.push_id(model.filename, |ui| {
                let status = self.checks.as_ref().map(|checks| &checks[index]);
                let active = self.job.as_ref().filter(|job| job.model == index);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(model.title).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(job) = active {
                            let cancelling = job.cancel.load(Ordering::Relaxed);
                            if ui
                                .add_enabled(
                                    !cancelling,
                                    Button::new(if cancelling {
                                        "Cancelling…"
                                    } else {
                                        "Cancel"
                                    }),
                                )
                                .clicked()
                            {
                                job.cancel.store(true, Ordering::Relaxed);
                            }
                        } else if model.download.is_some()
                            && let Some(Ok(state @ (Status::Missing | Status::Local))) = status
                        {
                            let update = *state == Status::Local;
                            let label = if update {
                                "Install supported version"
                            } else {
                                "Download"
                            };
                            if ui
                                .add_enabled(
                                    self.job.is_none() && self.checking.is_none(),
                                    Button::new(label),
                                )
                                .on_hover_text(if update {
                                    "Keeps the existing file as a backup."
                                } else {
                                    "Download the verified model file."
                                })
                                .clicked()
                            {
                                action = Some((index, update));
                            }
                        }
                    });
                });
                help(ui, model.description);
                match status {
                    _ if active.is_some() => (),
                    _ if self.checking.is_some() => help(ui, "Checking installed file…"),
                    Some(Ok(Status::Missing)) if model.download.is_none() => {
                        help(ui, "Optional · Add a cleanup GGUF to the model folder.")
                    }
                    Some(Ok(Status::Missing)) => help(ui, "Not installed"),
                    Some(Ok(Status::Local)) if model.download.is_none() => {
                        help(ui, "Local file available")
                    }
                    Some(Ok(Status::Local)) => {
                        help(ui, "Different local file · Kept as a backup if replaced")
                    }
                    Some(Ok(Status::Current)) => {
                        help(ui, "Installed · Matches this app’s supported version")
                    }
                    Some(Err(error)) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    None => (),
                }
                if let Some(download) = model.download {
                    let size = readable_size(download.bytes);
                    if let Some(job) = active {
                        match job.progress {
                            Progress::Bytes(bytes) if bytes > 0 => {
                                let percent = bytes as f32 / download.bytes as f32;
                                ui.add(egui::ProgressBar::new(percent).text(format!(
                                    "Downloading · {} of {size}",
                                    readable_size(bytes)
                                )));
                            }
                            Progress::Bytes(_) => help(ui, "Connecting to the model host…"),
                            Progress::Verifying => help(ui, "Verifying the download…"),
                        }
                    } else if !matches!(status, Some(Ok(Status::Current))) {
                        help(ui, &format!("Download size · {size}"));
                    }
                }
                if let Some((_, result)) = self.notice.as_ref().filter(|(model, _)| *model == index)
                {
                    match result {
                        Ok(()) => help(ui, "Restart dictation to use the new file."),
                        Err(error) if error == "Download cancelled" => help(ui, error),
                        Err(error) => {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                    }
                }
            });
        }
        if let Some((index, update)) = action {
            self.download(dir.clone(), index, update, ui.ctx());
        }

        divider(ui);
        section(ui, "Model folder");
        ui.label(dir.display().to_string());
        if ui.button("Copy folder path").clicked() {
            ui.ctx().copy_text(dir.to_string_lossy().into_owned());
        }
        help(
            ui,
            &format!(
                "For manual cleanup, use the filename {}.",
                model_store::CLEANUP.filename
            ),
        );
    }
}

fn readable_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else {
        format!("{:.0} MB", bytes as f64 / 1_000_000.0)
    }
}
