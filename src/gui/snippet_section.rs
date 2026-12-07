//! The Snippets page and the styles-by-app group on the Writing styles page.

use eframe::egui::{self, Align, Button, ComboBox, Key, Margin, TextEdit, Ui, vec2};

use crate::{
    app_styles::{AppStyles, Destination},
    profile::Profile,
    settings::Settings,
    snippets::{MAX_CUE_LENGTH, MAX_EXPANSION_LENGTH, Snippet},
};

use super::{
    LIST_ROW_HEIGHT, Palette, ROW_HEIGHT, caption, card, components, divider, empty_state, field,
    field_borders, group, group_header, list_row, primary, quiet_label, select_option, semibold,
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
    group(ui, "Styles by app", |ui| {
        for (index, destination) in Destination::ALL.into_iter().enumerate() {
            if index > 0 {
                divider(ui);
            }
            let automatic = output_style.unwrap_or_else(|| destination.built_in());
            let choice = styles.get_mut(destination);
            let shown = match *choice {
                None => format!("Automatic · {}", style_name(automatic)),
                Some(profile) => style_name(profile).to_owned(),
            };
            field(
                ui,
                destination.label(),
                Some(destination.examples()),
                |ui, width, label| {
                    ComboBox::from_id_salt(("app style", destination.label()))
                        .width(width)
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
                        .labelled_by(label);
                },
            );
        }
    });
    caption(
        ui,
        "Automatic uses Output style when it is set. Otherwise email is formal, terminals, code editors and AI assistants stay literal, and the rest is clean.",
    );
}

/// The first line of a snippet, marked when more lines follow.
fn preview(expansion: &str) -> String {
    let first_line = expansion.lines().next().unwrap_or_default();
    if expansion.trim_end().contains('\n') {
        format!("{first_line} …")
    } else {
        first_line.to_owned()
    }
}

#[derive(Default)]
pub(super) struct SnippetEditor {
    cue: String,
    expansion: String,
    editing: Option<String>,
    error: Option<String>,
    focus_cue: bool,
    /// Whether the inline editor is showing.
    open: bool,
    /// Whether a list row had keyboard focus on the last frame.
    row_focused: bool,
}

impl SnippetEditor {
    pub(super) fn has_text(&self) -> bool {
        !self.cue.trim().is_empty() || !self.expansion.trim().is_empty()
    }

    pub(super) fn start_adding(&mut self) {
        *self = Self {
            open: true,
            focus_cue: true,
            ..Self::default()
        };
    }

    pub(super) fn start_editing(&mut self, snippet: &Snippet) {
        *self = Self {
            cue: snippet.cue.clone(),
            expansion: snippet.expansion.clone(),
            editing: Some(snippet.cue.clone()),
            focus_cue: true,
            open: true,
            ..Self::default()
        };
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
            self.open = true;
            return false;
        }
        *draft = proposed;
        *self = Self::default();
        true
    }

    pub(super) fn show(&mut self, ui: &mut Ui, draft: &mut Settings) {
        let count = draft.snippets.len();
        let adding = self.open && self.editing.is_none();
        let mut add = group_header(ui, "Your snippets", (count > 0).then_some(count), |ui| {
            count > 0 && !adding && ui.button("Add snippet").clicked()
        });
        card(ui, |ui| {
            if adding {
                self.editor(ui, draft);
                if count > 0 {
                    divider(ui);
                }
            } else if count == 0 {
                add |= empty_state(
                    ui,
                    "No snippets yet",
                    "Save a sign-off, an address or a link, then say its cue to insert it.",
                    Some("Add a snippet"),
                );
            }
            self.rows(ui, draft);
        });
        if add {
            self.start_adding();
        }
        caption(
            ui,
            if self.row_focused {
                "Enter edits the focused snippet. Delete removes it."
            } else {
                "Switch a snippet off to keep it without using it."
            },
        );
    }

    /// The form that adds a snippet or changes the one being edited.
    fn editor(&mut self, ui: &mut Ui, draft: &mut Settings) {
        let editing = self.editing.is_some();
        let enter = ui.input(|input| input.key_pressed(Key::Enter) && input.modifiers.is_none());
        let escape = ui.input(|input| input.key_pressed(Key::Escape));
        let (mut add, mut cancel) = (false, false);
        ui.add_space(2.0);
        ui.scope(|ui| {
            field_borders(ui);
            let label = quiet_label(ui, "When I say");
            let cue = ui
                .add_sized(
                    vec2(ui.available_width(), ROW_HEIGHT),
                    TextEdit::singleline(&mut self.cue)
                        .char_limit(MAX_CUE_LENGTH)
                        .margin(Margin::symmetric(10, 4))
                        .vertical_align(Align::Center)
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
            ui.add_space(4.0);
            let label = quiet_label(ui, "Insert this text");
            let expansion = ui
                .add(
                    TextEdit::multiline(&mut self.expansion)
                        .id(egui::Id::new("snippet text"))
                        .char_limit(MAX_EXPANSION_LENGTH)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 8))
                        .hint_text("Kind regards,\nTrevor"),
                )
                .labelled_by(label.id);
            if expansion.changed() {
                self.error = None;
            }
            // Escape closes an untouched form. It never throws typed text away.
            cancel |= escape
                && !self.has_text()
                && (cue.lost_focus() || cue.has_focus() || expansion.lost_focus());
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = if editing {
                "Update snippet"
            } else {
                "Add snippet"
            };
            let ready = !self.cue.trim().is_empty() && !self.expansion.trim().is_empty();
            let button = primary(ui, label).min_size(vec2(120.0, ROW_HEIGHT));
            add = ui
                .add_enabled(ready, button)
                .on_hover_text("Ctrl+Enter adds it and saves")
                .on_disabled_hover_text("Enter a cue and the text to insert.")
                .clicked();
            cancel |= ui
                .add(Button::new("Cancel").min_size(vec2(70.0, ROW_HEIGHT)))
                .clicked();
        });
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(2.0);
        if add {
            self.commit(draft);
        } else if cancel {
            *self = Self::default();
        }
    }

    fn rows(&mut self, ui: &mut Ui, draft: &mut Settings) {
        const SWITCH_WIDTH: f32 = 40.0;
        let (mut edit, mut remove) = (None, None);
        let mut focused = false;
        let count = draft.snippets.len();
        for index in 0..count {
            let cue = draft.snippets[index].cue.clone();
            if self.open && self.editing.as_deref() == Some(&cue) {
                self.editor(ui, draft);
                if index + 1 < count {
                    divider(ui);
                }
                continue;
            }
            let snippet = &mut draft.snippets[index];
            let row = list_row(ui, &cue, index + 1 < count, |ui, width| {
                // One run of text, so a long cue and a long preview both give way.
                let palette = Palette::for_theme(ui.ctx().theme());
                let mut text = egui::text::LayoutJob::default();
                text.append(
                    &cue,
                    0.0,
                    egui::TextFormat::simple(
                        semibold(15.0),
                        if snippet.enabled {
                            palette.text
                        } else {
                            palette.quiet
                        },
                    ),
                );
                text.append(
                    &preview(&snippet.expansion),
                    12.0,
                    egui::TextFormat::simple(egui::FontId::proportional(15.0), palette.quiet),
                );
                let button = Button::selectable(false, (text, egui::Atom::grow())).truncate();
                let row = ui
                    .add_sized(
                        vec2(
                            width - SWITCH_WIDTH - ui.spacing().item_spacing.x,
                            LIST_ROW_HEIGHT,
                        ),
                        button,
                    )
                    .on_hover_text(&snippet.expansion);
                components::switch(ui, &mut snippet.enabled, &format!("Use {cue}"))
                    .on_hover_text("Use this snippet");
                row
            });
            focused |= row.focused;
            if row.remove {
                remove = Some(index);
            } else if row.edit {
                edit = Some(index);
            }
        }
        self.row_focused = focused;
        if let Some(index) = remove {
            let removed = draft.snippets.remove(index);
            if self.editing.as_deref() == Some(&removed.cue) {
                *self = Self::default();
            }
        }
        if let Some(index) = edit {
            self.start_editing(&draft.snippets[index]);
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

    #[test]
    fn the_editor_closes_after_a_change_and_stays_open_on_an_error() {
        let mut draft = Settings::default();
        let mut form = SnippetEditor::default();
        form.start_adding();
        form.cue = "sign off".into();
        form.expansion = "Kind regards".into();
        assert!(form.commit(&mut draft));
        assert!(!form.open);

        form.start_editing(&draft.snippets[0]);
        assert_eq!(form.editing.as_deref(), Some("sign off"));
        form.expansion.clear();
        assert!(!form.commit(&mut draft));
        assert!(form.open);
        assert_eq!(draft.snippets[0].expansion, "Kind regards");
    }

    #[test]
    fn a_row_previews_the_first_line_and_marks_longer_text() {
        assert_eq!(preview("trevor@example.com"), "trevor@example.com");
        assert_eq!(preview("Kind regards,\nTrevor"), "Kind regards, …");
        assert_eq!(preview("One line\n"), "One line");
        assert_eq!(preview(""), "");
    }
}
