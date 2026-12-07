//! Snippets on the Words page and styles by app on the General page.

use eframe::egui::{
    self, Button, ComboBox, CornerRadius, Key, Modifiers, RichText, Stroke, TextEdit, Ui, vec2,
};

use crate::{
    app_styles::{AppStyles, Destination},
    profile::Profile,
    settings::Settings,
    snippets::{MAX_CUE_LENGTH, MAX_EXPANSION_LENGTH, Snippet},
};

use super::{
    CONTROL_WIDTH, Palette, ROW_HEIGHT, WORD_ROW_HEIGHT, divider, field_label, help, section,
    select_option,
};

fn style_name(profile: Profile) -> &'static str {
    match profile {
        Profile::Clean => "Clean",
        Profile::Email => "Email",
        Profile::Literal => "Literal",
    }
}

/// One row per destination group. The closed list shows the style in effect.
pub(super) fn app_style_rows(ui: &mut Ui, styles: &mut AppStyles, output_style: Option<Profile>) {
    section(ui, "Styles by app");
    for destination in Destination::ALL {
        let automatic = output_style.unwrap_or_else(|| destination.built_in());
        let choice = styles.get_mut(destination);
        let shown = match *choice {
            None => format!("Automatic · {}", style_name(automatic)),
            Some(profile) => style_name(profile).to_owned(),
        };
        ui.horizontal(|ui| {
            let label = field_label(ui, destination.label());
            let label = label.on_hover_text(destination.examples());
            ComboBox::from_id_salt(("app style", destination.label()))
                .width(CONTROL_WIDTH)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    select_option(
                        ui,
                        choice,
                        None,
                        format!("Automatic ({})", style_name(automatic)),
                    );
                    for profile in [Profile::Clean, Profile::Email, Profile::Literal] {
                        select_option(ui, choice, Some(profile), style_name(profile));
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text(destination.examples());
        });
    }
    help(
        ui,
        "Automatic uses Output style when it is set. Otherwise email is formal, terminals, code editors and AI assistants stay literal, and the rest is clean.",
    );
}

#[derive(Default)]
pub(super) struct SnippetEditor {
    cue: String,
    expansion: String,
    editing: Option<String>,
    error: Option<String>,
    focus_cue: bool,
}

impl SnippetEditor {
    pub(super) fn has_text(&self) -> bool {
        !self.cue.trim().is_empty() || !self.expansion.trim().is_empty()
    }

    /// Adds or updates the snippet in the form. Returns false and shows the
    /// reason when the change is invalid.
    pub(super) fn commit(&mut self, draft: &mut Settings) -> bool {
        let snippet = Snippet {
            cue: self.cue.trim().to_owned(),
            expansion: self.expansion.clone(),
            enabled: true,
        };
        let mut proposed = draft.clone();
        if let Some(existing) = proposed
            .snippets
            .iter_mut()
            .find(|current| Some(&current.cue) == self.editing.as_ref())
        {
            existing.cue = snippet.cue;
            existing.expansion = snippet.expansion;
        } else {
            proposed.snippets.push(snippet);
        }
        if let Err(error) = crate::snippets::validate(&proposed.snippets) {
            self.error = Some(error.to_string());
            self.focus_cue = true;
            return false;
        }
        *draft = proposed;
        *self = Self {
            focus_cue: true,
            ..Self::default()
        };
        true
    }

    pub(super) fn show(&mut self, ui: &mut Ui, draft: &mut Settings) {
        let editing = self.editing.is_some();
        section(
            ui,
            if editing {
                "Edit snippet"
            } else {
                "Add a snippet"
            },
        );
        help(
            ui,
            "Say the cue on its own. DelphiScribe inserts the saved text exactly, without cleanup.",
        );
        let enter = ui.input(|input| input.key_pressed(Key::Enter) && input.modifiers.is_none());
        let mut add = false;
        let label = ui.label("When I say");
        let cue = ui
            .add_sized(
                vec2(ui.available_width(), ROW_HEIGHT),
                TextEdit::singleline(&mut self.cue)
                    .char_limit(MAX_CUE_LENGTH)
                    .hint_text("sign off"),
            )
            .labelled_by(label.id);
        if std::mem::take(&mut self.focus_cue) {
            cue.request_focus();
        }
        if cue.changed() {
            self.error = None;
        }
        if enter && cue.lost_focus() {
            ui.memory_mut(|memory| memory.request_focus(egui::Id::new("snippet text")));
        }
        let label = ui.label("Insert this text");
        let expansion = ui
            .add(
                TextEdit::multiline(&mut self.expansion)
                    .id(egui::Id::new("snippet text"))
                    .char_limit(MAX_EXPANSION_LENGTH)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Kind regards,\nTrevor"),
            )
            .labelled_by(label.id);
        if expansion.changed() {
            self.error = None;
        }
        ui.horizontal(|ui| {
            let label = if editing {
                "Update snippet"
            } else {
                "Add snippet"
            };
            let ready = !self.cue.trim().is_empty() && !self.expansion.trim().is_empty();
            add = ui
                .add_enabled(ready, Button::new(label).min_size(vec2(120.0, ROW_HEIGHT)))
                .on_hover_text("Ctrl+Enter adds it and saves")
                .on_disabled_hover_text("Enter a cue and the text to insert.")
                .clicked();
            if (editing || self.has_text())
                && ui
                    .add(Button::new("Cancel").min_size(vec2(0.0, ROW_HEIGHT)))
                    .clicked()
            {
                *self = Self::default();
            }
        });
        if add {
            self.commit(draft);
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        divider(ui);
        self.rows(ui, draft);
    }

    fn rows(&mut self, ui: &mut Ui, draft: &mut Settings) {
        const REMOVE_WIDTH: f32 = 72.0;
        let count = draft.snippets.len();
        section(ui, &format!("Your snippets ({count})"));
        if count == 0 {
            help(ui, "Add a cue above to start your list.");
            return;
        }
        help(
            ui,
            "Switch a snippet off to keep it without using it · Enter to edit · Delete to remove",
        );
        ui.add_space(2.0);
        let palette = Palette::for_theme(ui.ctx().theme());
        let (mut edit, mut remove) = (None, None);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = WORD_ROW_HEIGHT;
            ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
            for (index, snippet) in draft.snippets.iter_mut().enumerate() {
                ui.push_id(("snippet row", &snippet.cue), |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut snippet.enabled, "")
                            .on_hover_text("Use this snippet")
                            .widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::Checkbox,
                                    true,
                                    snippet.enabled,
                                    format!("Use {}", snippet.cue),
                                )
                            });
                        let width =
                            ui.available_width() - REMOVE_WIDTH - ui.spacing().item_spacing.x;
                        let first_line = snippet.expansion.lines().next().unwrap_or_default();
                        let more = if snippet.expansion.trim_end().contains('\n') {
                            " …"
                        } else {
                            ""
                        };
                        let cue = RichText::new(&snippet.cue).strong();
                        let cue = if snippet.enabled { cue } else { cue.weak() };
                        let selected = self.editing.as_deref() == Some(&snippet.cue);
                        let button = Button::selectable(
                            selected,
                            (
                                cue,
                                RichText::new(format!("  {first_line}{more}")).weak(),
                                egui::Atom::grow(),
                            ),
                        )
                        .truncate();
                        let row = ui
                            .add_sized(vec2(width, WORD_ROW_HEIGHT), button)
                            .on_hover_text(&snippet.expansion);
                        row.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                format!("Edit {}", snippet.cue),
                            )
                        });
                        if row.has_focus() {
                            ui.painter().rect_stroke(
                                row.rect.shrink(1.0),
                                CornerRadius::same(6),
                                Stroke::new(1.0, palette.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let remove_label = format!("Remove {}", snippet.cue);
                        let delete = ui
                            .add_sized(
                                vec2(REMOVE_WIDTH, WORD_ROW_HEIGHT),
                                Button::new(RichText::new("Remove").weak())
                                    .frame_when_inactive(false),
                            )
                            .on_hover_text(&remove_label);
                        delete.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &remove_label)
                        });
                        let keyboard_delete = (row.has_focus() || delete.has_focus())
                            && ui
                                .input_mut(|input| input.consume_key(Modifiers::NONE, Key::Delete));
                        if delete.clicked() || keyboard_delete {
                            remove = Some(index);
                        } else if row.clicked() {
                            edit = Some(index);
                        }
                        ui.painter().hline(
                            egui::Rangef::new(row.rect.left(), delete.rect.right()),
                            row.rect.bottom() + 1.0,
                            Stroke::new(1.0, palette.separator),
                        );
                    });
                });
            }
        });
        if let Some(index) = remove {
            let removed = draft.snippets.remove(index);
            if self.editing.as_deref() == Some(&removed.cue) {
                *self = Self::default();
            }
        }
        if let Some(index) = edit {
            let snippet = &draft.snippets[index];
            *self = Self {
                cue: snippet.cue.clone(),
                expansion: snippet.expansion.clone(),
                editing: Some(snippet.cue.clone()),
                error: None,
                focus_cue: true,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_adds_edits_and_rejects_snippets() {
        let mut draft = Settings::default();
        let mut form = SnippetEditor {
            cue: " sign off ".into(),
            expansion: "Kind regards,\nTrevor\n".into(),
            ..SnippetEditor::default()
        };
        assert!(form.commit(&mut draft));
        assert_eq!(draft.snippets[0].cue, "sign off");
        assert_eq!(draft.snippets[0].expansion, "Kind regards,\nTrevor\n");
        assert!(!form.has_text());

        form.cue = "Sign off.".into();
        form.expansion = "Other".into();
        assert!(!form.commit(&mut draft));
        assert!(form.error.is_some());
        assert_eq!(draft.snippets.len(), 1);

        form = SnippetEditor {
            cue: "goodbye".into(),
            expansion: "Cheers,\nTrevor".into(),
            editing: Some("sign off".into()),
            ..SnippetEditor::default()
        };
        assert!(form.commit(&mut draft));
        assert_eq!(draft.snippets.len(), 1);
        assert_eq!(draft.snippets[0].cue, "goodbye");
        assert_eq!(draft.snippets[0].expansion, "Cheers,\nTrevor");
    }
}
