use std::{
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use eframe::egui::{Align, Button, Context, Key, Layout, Modifiers, RichText, Ui};

use crate::history::{CAPACITY, Entry, History};

use super::{divider, help, setting_toggle};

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
        setting_toggle(ui, "Save dictation history", enabled);
        help(
            ui,
            &format!("Keep the last {CAPACITY} completed dictations on this device as text."),
        );
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if self.entries.is_empty() && self.error.is_none() {
            divider(ui);
            help(
                ui,
                if self.checked.is_none() {
                    "Loading history…"
                } else if *enabled {
                    "Completed dictations appear here after you enable history and save changes."
                } else {
                    "No saved dictations."
                },
            );
            return;
        }

        divider(ui);
        let clear = ui
            .horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.raw, false, "Formatted");
                ui.selectable_value(&mut self.raw, true, "Raw");
                ui.add_enabled(self.pending.is_none(), Button::new("Clear history…"))
            })
            .inner;
        self.confirm_clear |= clear.clicked();
        if self.confirm_clear {
            ui.add_space(6.0);
            ui.label("Remove all saved dictations from this device?");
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
        }

        for entry in &self.entries {
            let text = if self.raw {
                &entry.raw
            } else {
                &entry.formatted
            };
            divider(ui);
            ui.horizontal(|ui| {
                let label = ui.label(age_label(entry.timestamp_ms));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let copy = if self.raw {
                        "Copy raw text"
                    } else {
                        "Copy formatted text"
                    };
                    if ui.button(copy).labelled_by(label.id).clicked() {
                        ui.ctx().copy_text(text.to_owned());
                    }
                });
            });
            ui.label(text);
        }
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
