use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use eframe::egui::{self, Align, Button, ComboBox, Layout, Ui};

use crate::{
    model_store::{self, CATALOG, CLEANUP_LARGE, CLEANUP_SMALL, Progress, Status},
    settings::{CleanupModel, Settings},
};

use super::{
    Palette, caption, card, divider, error_notice, field, group, group_header, heavy, help,
    select_option,
};

type Checks = [Result<Status, String>; CATALOG.len()];

enum JobEvent {
    Progress(Progress),
    Done(Result<Status, String>),
}

struct DownloadState {
    progress: Progress,
    cancel: Arc<AtomicBool>,
}

impl Drop for DownloadState {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

struct Job {
    model: usize,
    download: Option<DownloadState>,
    events: mpsc::Receiver<JobEvent>,
}

enum Action {
    Download { update: bool },
    Remove,
}

#[derive(Default)]
pub(super) struct ModelPage {
    checks: Option<Checks>,
    checking: Option<mpsc::Receiver<Checks>>,
    job: Option<Job>,
    notices: [Option<Result<Status, String>>; CATALOG.len()],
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
            download: Some(DownloadState {
                progress: Progress::Bytes(0),
                cancel: cancel.clone(),
            }),
            events,
        });
        self.notices[index] = None;
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let result = model_store::install(&dir, CATALOG[index], update, &cancel, |progress| {
                let _ = send.send(JobEvent::Progress(progress));
                ctx.request_repaint();
            })
            .await
            .map(|()| Status::Current)
            .map_err(|error| format!("{error:#}"));
            let _ = send.send(JobEvent::Done(result));
            ctx.request_repaint();
        });
    }

    fn remove(&mut self, dir: PathBuf, index: usize, ctx: &egui::Context) {
        let (send, events) = mpsc::channel();
        self.job = Some(Job {
            model: index,
            download: None,
            events,
        });
        self.notices[index] = None;
        let ctx = ctx.clone();
        tokio::task::spawn_blocking(move || {
            let result = model_store::remove(&dir, CATALOG[index])
                .map(|()| Status::Missing)
                .map_err(|error| format!("{error:#}"));
            let _ = send.send(JobEvent::Done(result));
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
                Ok(JobEvent::Progress(progress)) => {
                    if let Some(download) = &mut job.download {
                        download.progress = progress;
                    }
                }
                Ok(JobEvent::Done(result)) => break result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err(
                        "Model operation stopped. Check installed models and try again.".into(),
                    );
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
        };
        let index = job.model;
        if let Ok(status) = &result
            && let Some(checks) = &mut self.checks
        {
            checks[index] = Ok(*status);
        }
        self.notices[index] = Some(result);
        self.job = None;
    }

    pub(super) fn show(&mut self, ui: &mut Ui, saved: &Settings, draft: &mut Settings) {
        let dir = match model_store::directory() {
            Ok(dir) => dir,
            Err(error) => {
                error_notice(ui, &format!("Couldn’t open the model folder. {error}"));
                return;
            }
        };
        if self.checks.is_none() && self.checking.is_none() {
            self.check(dir.clone(), ui.ctx());
        }
        let selected = model_store::dictation_model(&dir, saved.live_english, saved.language);
        let cleanup = model_store::cleanup_model(&dir, saved.cleanup_model);
        let idle = self.checking.is_none() && self.job.is_none();
        let check = group_header(ui, "Speech models", None, |ui| {
            ui.add_enabled(idle, Button::new("Check installed models"))
                .clicked()
        });
        if check {
            self.check(dir.clone(), ui.ctx());
        }
        let mut action = None;
        let mut rows = |ui: &mut Ui, cleanup_rows: bool| {
            let mut first = true;
            for (index, model) in CATALOG.into_iter().enumerate() {
                if model_store::is_cleanup(model) != cleanup_rows {
                    continue;
                }
                if !first {
                    divider(ui);
                }
                first = false;
                let in_use = selected.filename == model.filename
                    || cleanup.is_some_and(|file| file.filename == model.filename);
                let row_action = ui
                    .push_id(model.filename, |ui| self.model_row(ui, index, in_use))
                    .inner;
                if let Some(row_action) = row_action {
                    action = Some((index, row_action));
                }
            }
        };
        card(ui, |ui| rows(ui, false));
        group(ui, "Cleanup", |ui| {
            cleanup_choice(ui, draft);
            divider(ui);
            rows(ui, true);
        });
        caption(
            ui,
            "Cleanup removes filler words, applies spoken corrections such as “two, actually three”, and formats spoken lists. It runs on this device for English phrase dictation in the Clean and Email styles.",
        );
        match action {
            Some((index, Action::Download { update })) => {
                self.download(dir.clone(), index, update, ui.ctx())
            }
            Some((index, Action::Remove)) => self.remove(dir.clone(), index, ui.ctx()),
            None => (),
        }

        group(ui, "Model folder", |ui| {
            ui.add_space(2.0);
            ui.add(egui::Label::new(dir.display().to_string()).wrap());
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Copy folder path").clicked() {
                    ui.ctx().copy_text(dir.to_string_lossy().into_owned());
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
            ui.add_space(2.0);
        });
    }

    fn model_row(&self, ui: &mut Ui, index: usize, selected: bool) -> Option<Action> {
        let model = CATALOG[index];
        let status = self.checks.as_ref().map(|checks| &checks[index]);
        let job = self.job.as_ref().filter(|job| job.model == index);
        let download = job.and_then(|job| job.download.as_ref());
        let idle = self.checking.is_none() && self.job.is_none();
        let size = model.download.map(|file| readable_size(file.bytes));
        let mut action = None;
        ui.horizontal(|ui| {
            let title = ui.label(heavy(model.title));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(download) = download {
                    let cancelling = download.cancel.load(Ordering::Relaxed);
                    let label = if cancelling {
                        "Cancelling…"
                    } else {
                        "Cancel"
                    };
                    if ui.add_enabled(!cancelling, Button::new(label)).clicked() {
                        download.cancel.store(true, Ordering::Relaxed);
                    }
                    return;
                }

                let removable = matches!(
                    status,
                    Some(Ok(Status::Current | Status::Local | Status::BrokenLink))
                );
                let remove_label = if job.is_some() {
                    "Removing…"
                } else {
                    "Remove"
                };
                // Show only the actions this file can take, so no row carries a dead button.
                if (removable || job.is_some())
                    && ui
                        .add_enabled(idle && removable, Button::new(remove_label))
                        .labelled_by(title.id)
                        .on_hover_text("Move this file to Trash.")
                        .clicked()
                {
                    action = Some(Action::Remove);
                }

                if size.is_none() {
                    return;
                }

                let update = matches!(status, Some(Ok(Status::Local)));
                let downloadable = update || matches!(status, Some(Ok(Status::Missing)));
                let download_label = if update { "Update" } else { "Download" };
                if downloadable
                    && ui
                        .add_enabled(idle, Button::new(download_label))
                        .labelled_by(title.id)
                        .on_hover_text(if update {
                            "Install the verified version and keep a backup of the existing file."
                        } else {
                            "Download the verified model file."
                        })
                        .clicked()
                {
                    action = Some(Action::Download { update });
                }
            });
        });
        help(ui, model.description);
        if selected && model_store::is_cleanup(model) {
            help(ui, "Selected for cleanup");
        } else if selected {
            help(ui, "Selected for your saved language and mode");
        }

        match (status, size.as_deref()) {
            _ if job.is_some() => (),
            _ if self.checking.is_some() => help(ui, "Checking installed file…"),
            (Some(Ok(Status::Missing)), Some(size)) => {
                help(ui, &format!("Available to download · {size}"))
            }
            (Some(Ok(Status::Missing)), None) => {
                help(ui, &format!("Add {} to the model folder.", model.filename))
            }
            (Some(Ok(Status::Local)), Some(size)) => help(
                ui,
                &format!("Installed · Local version · Update size {size}"),
            ),
            (Some(Ok(Status::Local)), None) => help(ui, "Installed · Local file"),
            (Some(Ok(Status::Current)), _) => {
                let palette = Palette::for_theme(ui.ctx().theme());
                ui.label(
                    egui::RichText::new("✓ Downloaded")
                        .small()
                        .color(palette.success),
                )
                .on_hover_text("Verified against the model’s published checksum.");
            }
            (Some(Ok(Status::BrokenLink)), _) => {
                help(
                    ui,
                    "Model link is missing its file. Remove the link to replace it.",
                );
            }
            (Some(Err(error)), _) => {
                error_notice(ui, error);
            }
            (None, _) => (),
        }
        if let (Some(download), Some(file), Some(size)) = (download, model.download, size) {
            let (fraction, label) = match download.progress {
                Progress::Bytes(0) => (0.0, "Connecting…".to_owned()),
                Progress::Bytes(bytes) => {
                    let percent = bytes.saturating_mul(100) / file.bytes;
                    (
                        bytes as f32 / file.bytes as f32,
                        format!(
                            "Downloading {percent}% · {} of {size}",
                            readable_size(bytes)
                        ),
                    )
                }
                Progress::Verifying => (1.0, "Verifying download…".to_owned()),
            };
            help(ui, &label);
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_height(8.0)
                    .fill(Palette::for_theme(ui.ctx().theme()).accent),
            );
        }
        if let Some(result) = &self.notices[index] {
            match result {
                Ok(Status::Missing) => help(
                    ui,
                    "Moved to Trash. Running dictation uses its current model until restart.",
                ),
                Ok(_) => help(ui, "Restart dictation to use the new file."),
                Err(error) if error == "Download cancelled" => help(ui, error),
                Err(error) => {
                    error_notice(ui, error);
                }
            }
        }
        action
    }
}

fn readable_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else {
        format!("{:.0} MB", bytes as f64 / 1_000_000.0)
    }
}

fn cleanup_choice(ui: &mut Ui, draft: &mut Settings) {
    let note = match draft.cleanup_model {
        CleanupModel::Off => "Only hesitation sounds and number corrections are removed, by rule.",
        _ => {
            "If the chosen model isn’t downloaded, the other one is used. Restart dictation after a change."
        }
    };
    field(ui, "Cleanup model", Some(note), |ui, width, label| {
        let choice = &mut draft.cleanup_model;
        ComboBox::from_id_salt("cleanup model")
            .width(width)
            .selected_text(cleanup_label(*choice))
            .show_ui(ui, |ui| {
                for option in [CleanupModel::Small, CleanupModel::Large, CleanupModel::Off] {
                    select_option(ui, choice, option, cleanup_label(option));
                }
            })
            .response
            .labelled_by(label);
    });
}

fn cleanup_label(choice: CleanupModel) -> &'static str {
    match choice {
        CleanupModel::Small => CLEANUP_SMALL.title,
        CleanupModel::Large => CLEANUP_LARGE.title,
        CleanupModel::Off => "Off",
    }
}
