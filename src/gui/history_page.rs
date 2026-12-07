use std::{
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use eframe::egui::{self, Align, Button, Context, Key, Layout, Modifiers, RichText, Ui};

use crate::history::{CAPACITY, Entry, History};

use super::{
    card, divider, empty_state, field, group, group_header, help, quiet_label, segmented,
    toggle_row,
};

#[derive(Default)]
pub(super) struct HistoryPage {
    entries: Vec<Entry>,
    pending: Option<mpsc::Receiver<Result<Vec<Entry>>>>,
    checked: Option<Instant>,
    error: Option<String>,
    raw: bool,
    confirm_clear: bool,
}

impl HistoryPage {
    fn refresh(&mut self, ctx: &Context, clear: bool) {
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        self.pending = Some(receive);
        tokio::task::spawn_blocking(move || {
            let result = (|| {
                let history = History::new()?;
                if clear {
                    history.clear()?;
                }
                history.read()
            })();
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn update(&mut self, ctx: &Context) {
        const INTERVAL: Duration = Duration::from_secs(2);
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(Ok(entries)) => {
                    self.entries = entries;
                    self.error = None;
                }
                Ok(Err(error)) => self.error = Some(format!("Couldn’t load history. {error:#}")),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error = Some("Couldn’t load history. Try again.".into());
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
            self.pending = None;
            self.checked = Some(Instant::now());
        }
        let wait = self.checked.map_or(Duration::ZERO, |last| {
            INTERVAL.saturating_sub(last.elapsed())
        });
        if wait.is_zero() {
            self.refresh(ctx, false);
        } else {
            ctx.request_repaint_after(wait);
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, enabled: &mut bool) {
        self.update(ui.ctx());
        group(ui, "Saving", |ui| {
            toggle_row(
                ui,
                "Save dictation history",
                Some(&format!(
                    "Keep the last {CAPACITY} completed dictations on this device as text."
                )),
                enabled,
            );
        });

        let count = self.entries.len();
        let idle = self.pending.is_none();
        let clear = group_header(ui, "Saved dictations", (count > 0).then_some(count), |ui| {
            (count > 0).then(|| ui.add_enabled(idle, Button::new("Clear history…")))
        });
        if let Some(clear) = &clear {
            self.confirm_clear |= clear.clicked();
        }
        card(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if self.entries.is_empty() {
                if self.error.is_some() {
                    return;
                }
                if self.checked.is_none() {
                    ui.add_space(4.0);
                    help(ui, "Loading history…");
                    ui.add_space(4.0);
                } else if *enabled {
                    empty_state(
                        ui,
                        "No dictations yet",
                        "Completed dictations appear here after you enable history and save changes.",
                        None,
                    );
                } else {
                    empty_state(
                        ui,
                        "No saved dictations",
                        "Turn on Save dictation history to keep your recent dictations here.",
                        None,
                    );
                }
                return;
            }
            if let Some(clear) = clear.as_ref().filter(|_| self.confirm_clear) {
                self.confirm(ui, clear);
                divider(ui);
            }
            field(ui, "Show", None, |ui, width, _| {
                segmented(
                    ui,
                    width,
                    &mut self.raw,
                    &[(false, "Formatted"), (true, "Raw")],
                );
            });
            for entry in &self.entries {
                let text = if self.raw {
                    &entry.raw
                } else {
                    &entry.formatted
                };
                divider(ui);
                ui.horizontal(|ui| {
                    let label = quiet_label(ui, &age_label(entry.timestamp_ms));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().interact_size.y = 26.0;
                        let copy = if self.raw {
                            "Copy raw text"
                        } else {
                            "Copy formatted text"
                        };
                        let button = ui
                            .add(Button::new(RichText::new("Copy").small()))
                            .labelled_by(label.id)
                            .on_hover_text(copy);
                        button.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, copy)
                        });
                        if button.clicked() {
                            ui.ctx().copy_text(text.to_owned());
                        }
                    });
                });
                ui.add(egui::Label::new(text).wrap());
                ui.add_space(2.0);
            }
        });
    }

    /// Asks before clearing. Escape and Cancel hand focus back to the button.
    fn confirm(&mut self, ui: &mut Ui, clear: &egui::Response) {
        ui.add_space(2.0);
        ui.label("Remove all saved dictations from this device?");
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel");
            if clear.clicked() {
                cancel.request_focus();
            }
            if cancel.clicked()
                || ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
            {
                self.confirm_clear = false;
                clear.request_focus();
                return;
            }
            let warning = ui.visuals().error_fg_color;
            if ui
                .add_enabled(
                    self.pending.is_none(),
                    Button::new(RichText::new("Clear saved dictations").color(warning)),
                )
                .clicked()
            {
                self.confirm_clear = false;
                self.refresh(ui.ctx(), true);
            }
        });
        ui.add_space(2.0);
    }
}

fn age_label(timestamp_ms: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let elapsed = now
        .saturating_sub(Duration::from_millis(timestamp_ms))
        .as_secs();
    match elapsed {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{} min ago", elapsed / 60),
        3600..=86399 => format!("{} h ago", elapsed / 3600),
        _ => format!("{} d ago", elapsed / 86400),
    }
}
