use std::{
    f32::consts::TAU,
    fs,
    io::Write,
    path::Path,
    process::Stdio,
    sync::{Arc, mpsc},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use eframe::egui::{
    self, Align, Button, Color32, ComboBox, Context as GuiContext, CornerRadius, FontId, Frame,
    Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Stroke, TextEdit, TextStyle,
    TextureHandle, ThemePreference, Ui, Vec2, pos2, vec2,
};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

use crate::{
    learned,
    profile::Profile,
    settings::{CleanupContext, CustomWord, MAX_CUSTOM_WORD_LENGTH, OverlayColor, Settings, Theme},
    sounds::Sounds,
};

const APP_ID: &str = "org.delphiscribe.DelphiScribe";
const APP_ICON: &[u8] = include_bytes!("../assets/brand/delphiscribe.png");
const SETTINGS_MANUAL: &[u8] = include_bytes!("../docs/settings.html");
const INSET: i8 = 24;
const ROW_HEIGHT: f32 = 30.0;
const LABEL_WIDTH: f32 = 144.0;
const SELECT_WIDTH: f32 = 165.0;
const SYSTEM_SCHEME: [&str; 2] = ["org.gnome.desktop.interface", "color-scheme"];
const SHORTCUTS: &[&str] = &[
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "Pause",
    "Scroll_Lock",
];

pub fn run(words: bool) -> Result<()> {
    let icon = Arc::new(eframe::icon_data::from_png_bytes(APP_ICON).context("Read app icon")?);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_icon(Arc::clone(&icon))
            .with_inner_size([700.0, 660.0])
            .with_min_inner_size([450.0, 425.0]),
        ..Default::default()
    };
    eframe::run_native(
        "DelphiScribe Settings",
        options,
        Box::new(move |creation| Ok(Box::new(Preferences::new(&creation.egui_ctx, words, &icon)))),
    )
    .map_err(|error| anyhow::anyhow!("Open DelphiScribe Settings: {error}"))
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    General,
    Appearance,
    Words,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Self::General => "General settings",
            Self::Appearance => "Appearance",
            Self::Words => "Learned words",
        }
    }
}

#[derive(Default)]
struct WordForm {
    word: String,
    heard_as: String,
    editing: Option<String>,
    error: Option<String>,
}

impl WordForm {
    fn has_text(&self) -> bool {
        !self.word.trim().is_empty() || !self.heard_as.trim().is_empty()
    }
}

struct Notice {
    text: String,
    error: bool,
}

#[derive(Deserialize)]
struct Device {
    name: String,
    description: String,
    monitor_source: Option<String>,
}

#[derive(Default)]
struct Microphones {
    devices: Vec<Device>,
    refreshing: Option<mpsc::Receiver<Result<Vec<Device>>>>,
    error: bool,
}

impl Microphones {
    fn refresh(&mut self, ctx: &GuiContext) {
        if self.refreshing.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        self.refreshing = Some(receive);
        self.error = false;
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let result = find_microphones().await;
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn update(&mut self) {
        let Some(receive) = &self.refreshing else {
            return;
        };
        match receive.try_recv() {
            Ok(Ok(devices)) => self.devices = devices,
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => self.error = true,
            Err(mpsc::TryRecvError::Empty) => return,
        }
        self.refreshing = None;
    }
}

async fn find_microphones() -> Result<Vec<Device>> {
    let mut command = Command::new("pactl");
    command.args(["--format=json", "list", "sources"]);
    command.kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(3), command.output())
        .await
        .context("Microphone list timed out")??;
    ensure!(output.status.success(), "Audio server unavailable");
    parse_microphones(&output.stdout)
}

fn parse_microphones(json: &[u8]) -> Result<Vec<Device>> {
    let mut devices: Vec<Device> = serde_json::from_slice(json)?;
    devices.retain(|device| {
        device.monitor_source.as_deref().is_none_or(str::is_empty)
            && !device.name.ends_with(".monitor")
    });
    devices.sort_by(|first, second| first.description.cmp(&second.description));
    Ok(devices)
}

fn write_manual(path: &Path) -> Result<()> {
    let parent = path.parent().context("Find the settings folder")?;
    fs::create_dir_all(parent).context("Create the settings folder")?;
    if fs::read(path).is_ok_and(|contents| contents == SETTINGS_MANUAL) {
        return Ok(());
    }
    let mut file =
        tempfile::NamedTempFile::new_in(parent).context("Prepare the settings manual")?;
    file.write_all(SETTINGS_MANUAL)
        .context("Write the settings manual")?;
    file.persist(path).context("Save the settings manual")?;
    Ok(())
}

async fn open_manual() -> Result<()> {
    let path = Settings::path()?.with_file_name("settings-manual.html");
    let output_path = path.clone();
    tokio::task::spawn_blocking(move || write_manual(&output_path)).await??;
    let mut opener = Command::new("gio");
    opener
        .arg("open")
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let status = tokio::time::timeout(Duration::from_secs(5), opener.status())
        .await
        .context("The browser took too long to respond")?
        .context("The browser launcher is unavailable")?;
    ensure!(status.success(), "Check your default browser");
    Ok(())
}

struct Preferences {
    page: Page,
    mark: TextureHandle,
    saved: Settings,
    draft: Settings,
    microphones: Microphones,
    sounds: Sounds,
    indicator_swatches: [TextureHandle; INDICATOR_STYLES.len()],
    word_form: WordForm,
    focus_word: bool,
    suggestions: Vec<String>,
    accepted: Vec<String>,
    notice: Option<Notice>,
    manual_open: Option<mpsc::Receiver<Result<()>>>,
    manual_error: Option<String>,
}

impl Preferences {
    fn new(ctx: &GuiContext, words: bool, icon: &egui::IconData) -> Self {
        install_styles(ctx);
        let (saved, notice) = match Settings::load() {
            Ok(saved) => (saved, None),
            Err(error) => (
                Settings::default(),
                Some(Notice {
                    text: format!("Couldn’t load settings. {error:#}"),
                    error: true,
                }),
            ),
        };
        ctx.set_theme(theme_preference(saved.theme));
        watch_system_theme(ctx.clone());
        let mut microphones = Microphones::default();
        microphones.refresh(ctx);
        Self {
            page: if words { Page::Words } else { Page::General },
            mark: ctx.load_texture(
                "DelphiScribe mark",
                egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                ),
                egui::TextureOptions::LINEAR,
            ),
            draft: saved.clone(),
            saved,
            microphones,
            sounds: Sounds::default(),
            indicator_swatches: INDICATOR_STYLES.map(|style| style.swatch(ctx)),
            word_form: WordForm::default(),
            focus_word: words,
            suggestions: learned::suggestions(),
            accepted: Vec::new(),
            notice,
            manual_open: None,
            manual_error: None,
        }
    }

    fn launch_manual(&mut self, ctx: &GuiContext) {
        let (send, receive) = mpsc::channel();
        self.manual_open = Some(receive);
        self.manual_error = None;
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let _ = send.send(open_manual().await);
            ctx.request_repaint();
        });
    }

    fn update_manual(&mut self) {
        let Some(receive) = &self.manual_open else {
            return;
        };
        let error = match receive.try_recv() {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.to_string()),
            Err(mpsc::TryRecvError::Disconnected) => Some("The browser launcher stopped".into()),
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.manual_open = None;
        self.manual_error =
            error.map(|error| format!("Couldn’t open the manual. {error}. Try again."));
    }

    fn save(&mut self) {
        if self.page == Page::Words && self.word_form.has_text() && !self.add_word() {
            return;
        }
        if self.draft == self.saved {
            return;
        }

        let result = Settings::load().and_then(|settings| {
            ensure!(
                settings == self.saved,
                "Settings changed in another window. Reopen this window to load those changes."
            );
            self.draft.save()
        });
        let notice = match result {
            Ok(()) => {
                let needs_restart = self.draft.hotkey != self.saved.hotkey
                    || self.draft.live_english != self.saved.live_english;
                self.saved = self.draft.clone();
                let accepted = std::mem::take(&mut self.accepted);
                let mut failure = false;
                for suggestion in accepted {
                    failure |= learned::dismiss(&suggestion).is_err();
                }
                self.suggestions = learned::suggestions();
                let message = if needs_restart {
                    "Saved. Restart dictation to apply the change."
                } else if failure {
                    "Saved. The accepted suggestion couldn’t be cleared."
                } else {
                    "Settings saved."
                };
                Notice {
                    text: message.into(),
                    error: failure,
                }
            }
            Err(error) => Notice {
                text: format!("Couldn’t save settings. {error:#}"),
                error: true,
            },
        };
        self.notice = Some(notice);
    }

    fn add_word(&mut self) -> bool {
        let heard_as = self.word_form.heard_as.trim();
        let entry = CustomWord {
            word: self.word_form.word.trim().into(),
            heard_as: (!heard_as.is_empty()).then(|| heard_as.into()),
        };
        self.change_words(entry, self.word_form.editing.clone().as_deref())
    }

    fn change_words(&mut self, entry: CustomWord, editing: Option<&str>) -> bool {
        let mut proposed = self.draft.clone();
        if let Some(existing) = proposed
            .custom_words
            .iter_mut()
            .find(|current| Some(current.word.as_str()) == editing)
        {
            *existing = entry;
        } else {
            proposed.custom_words.push(entry);
        }
        if let Err(error) = proposed.validate() {
            self.word_form.error = Some(error.to_string());
            return false;
        }
        self.draft = proposed;
        self.word_form = WordForm::default();
        self.focus_word = true;
        true
    }

    fn header(&mut self, ctx: &GuiContext) {
        let palette = Palette::for_theme(ctx.theme());
        egui::TopBottomPanel::top("settings header")
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin::symmetric(INSET, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.image((self.mark.id(), Vec2::splat(34.0)));
                    ui.label(RichText::new("DelphiScribe").size(23.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let opening = self.manual_open.is_some();
                        let label = if opening {
                            "Opening manual…"
                        } else {
                            "Settings manual"
                        };
                        if ui
                            .add_enabled(!opening, Button::new(label))
                            .on_hover_text("Open the offline settings manual in your browser")
                            .clicked()
                        {
                            self.launch_manual(ctx);
                        }
                    });
                });
                if let Some(error) = &self.manual_error {
                    ui.label(RichText::new(error).small().color(palette.error));
                }
                ui.add_space(7.0);
                ui.horizontal(|ui| {
                    for page in [Page::General, Page::Appearance, Page::Words] {
                        let selected = self.page == page;
                        let button = Button::new(selection_label(page.label(), selected));
                        if select_button(ui, button, page.label(), selected).clicked() {
                            self.page = page;
                            if page == Page::Words {
                                self.suggestions = learned::suggestions();
                            }
                        }
                    }
                });
            });
    }

    fn footer(&mut self, ctx: &GuiContext) {
        let palette = Palette::for_theme(ctx.theme());
        egui::TopBottomPanel::bottom("save settings")
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin::symmetric(INSET, 12)),
            )
            .show(ctx, |ui| {
                let pending = self.draft != self.saved
                    || (self.page == Page::Words && self.word_form.has_text());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let button = Button::new(
                        RichText::new("Save changes")
                            .strong()
                            .color(palette.accent_text),
                    )
                    .fill(palette.accent)
                    .min_size(vec2(124.0, ROW_HEIGHT));
                    if ui.add_enabled(pending, button).clicked() {
                        self.save();
                    }
                    match (&self.notice, pending) {
                        (Some(notice), _) if notice.error => {
                            ui.label(
                                RichText::new(&notice.text)
                                    .color(ui.visuals().error_fg_color)
                                    .small(),
                            );
                        }
                        (_, true) => {
                            help(ui, "Unsaved changes · Ctrl+Enter to save");
                        }
                        (Some(notice), false) => help(ui, &notice.text),
                        (None, false) => {}
                    }
                });
            });
    }

    fn general(&mut self, ui: &mut Ui) {
        section(ui, "Recording");
        ui.horizontal(|ui| {
            let label = field_label(ui, "Hold-to-talk shortcut");
            let key = &mut self.draft.hotkey;
            let response = ComboBox::from_id_salt("shortcut")
                .width(SELECT_WIDTH)
                .selected_text(shortcut_label(key))
                .show_ui(ui, |ui| {
                    for shortcut in SHORTCUTS {
                        select_option(ui, key, (*shortcut).to_owned(), shortcut_label(shortcut));
                    }
                })
                .response;
            response.labelled_by(label.id);
        });
        if self.draft.hotkey != self.saved.hotkey {
            help(
                ui,
                "Restart the dictation daemon after saving a new shortcut.",
            );
        }
        self.microphone_row(ui);
        divider(ui);
        section(ui, "Transcription");
        ui.horizontal(|ui| {
            let label = field_label(ui, "Dictation mode");
            let live = &mut self.draft.live_english;
            ComboBox::from_id_salt("dictation mode")
                .width(SELECT_WIDTH)
                .selected_text(if *live { "Live English" } else { "Standard" })
                .show_ui(ui, |ui| {
                    select_option(ui, live, false, "Standard");
                    select_option(ui, live, true, "Live English");
                })
                .response
                .labelled_by(label.id);
        });
        if self.draft.live_english {
            help(
                ui,
                "Insert words as you speak in English. Preferred spellings still apply.",
            );
            help(
                ui,
                "Install the Live English model from the manual, then restart dictation.",
            );
        } else {
            if self.draft.live_english != self.saved.live_english {
                help(ui, "Restart dictation after saving a change to the mode.");
            }
            ui.checkbox(&mut self.draft.auto_insert, "Insert text at natural pauses");
            self.standard_transcription(ui);
        }

        divider(ui);
        self.sound_controls(ui);
    }

    fn standard_transcription(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let label = field_label(ui, "Output style");
            let profile = &mut self.draft.profile;
            ComboBox::from_id_salt("output style")
                .width(SELECT_WIDTH)
                .selected_text(profile_label(*profile))
                .show_ui(ui, |ui| {
                    for option in [
                        None,
                        Some(Profile::Clean),
                        Some(Profile::Email),
                        Some(Profile::Literal),
                    ] {
                        select_option(ui, profile, option, profile_label(option));
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = field_label(ui, "Cleanup context");
            let context = &mut self.draft.cleanup_context;
            ComboBox::from_id_salt("cleanup context")
                .width(SELECT_WIDTH)
                .selected_text(context_label(*context))
                .show_ui(ui, |ui| {
                    for option in [
                        CleanupContext::Off,
                        CleanupContext::LastWord,
                        CleanupContext::Nearby,
                        CleanupContext::WholeField,
                    ] {
                        select_option(ui, context, option, context_label(option));
                    }
                })
                .response
                .labelled_by(label.id);
        });
        help(
            ui,
            "Use the last word, nearby text, or up to 3,200 characters of the focused field for local cleanup in supported apps.",
        );
    }

    fn sound_controls(&mut self, ui: &mut Ui) {
        section(ui, "Sound");
        ui.checkbox(
            &mut self.draft.sounds,
            "Play a chime when recording starts and stops",
        );
        ui.horizontal(|ui| {
            let label = field_label(ui, "Chime volume");
            ui.scope(|ui| {
                let palette = Palette::for_theme(ui.ctx().theme());
                ui.visuals_mut().widgets.inactive.bg_fill = palette.border;
                ui.add(egui::Slider::new(&mut self.draft.sound_volume, 0..=100).suffix("%"))
                    .labelled_by(label.id);
            });
            if ui
                .add_enabled(self.draft.sound_volume > 0, Button::new("Preview"))
                .on_disabled_hover_text("Raise the volume to preview the chimes.")
                .clicked()
            {
                self.sounds.preview(self.draft.sound_volume);
            }
        });
    }

    fn microphone_row(&mut self, ui: &mut Ui) {
        let description = self
            .microphones
            .devices
            .iter()
            .find(|device| Some(&device.name) == self.draft.device.as_ref())
            .map(|device| device.description.clone());
        let selected_name = match (&self.draft.device, description.as_deref()) {
            (None, _) => "System default",
            (_, Some(description)) => description,
            _ => "Saved microphone",
        };
        ui.horizontal(|ui| {
            let label = field_label(ui, "Microphone");
            let selected_name = short_label(selected_name);
            ComboBox::from_id_salt("microphone")
                .width(SELECT_WIDTH)
                .selected_text(selected_name)
                .show_ui(ui, |ui| {
                    select_option(ui, &mut self.draft.device, None, "System default");
                    for device in &self.microphones.devices {
                        select_option(
                            ui,
                            &mut self.draft.device,
                            Some(device.name.clone()),
                            &device.description,
                        )
                        .on_hover_text(&device.description);
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text(description.as_deref().unwrap_or(""));
            let refreshing = self.microphones.refreshing.is_some();
            let refresh = if refreshing {
                "Refreshing…"
            } else {
                "Refresh"
            };
            if ui.add_enabled(!refreshing, Button::new(refresh)).clicked() {
                self.microphones.refresh(ui.ctx());
            }
        });
        if self.microphones.error {
            help(
                ui,
                "Microphones couldn’t be listed. Check your audio connection and refresh.",
            );
        } else if self.microphones.refreshing.is_none()
            && self.draft.device.is_some()
            && description.is_none()
        {
            help(
                ui,
                "The saved microphone is unavailable. Reconnect it or choose another input.",
            );
        } else if self.microphones.refreshing.is_none() && self.microphones.devices.is_empty() {
            help(ui, "No microphones found. Connect an input and refresh.");
        }
    }

    fn appearance(&mut self, ui: &mut Ui) {
        section(ui, "Theme");
        ui.horizontal(|ui| {
            for (theme, label) in [
                (Theme::System, "System"),
                (Theme::Light, "Light"),
                (Theme::Dark, "Dark"),
            ] {
                let selected = self.draft.theme == theme;
                let button =
                    Button::new(selection_label(label, selected)).min_size(vec2(82.0, 38.0));
                if select_button(ui, button, label, selected).clicked() {
                    self.draft.theme = theme;
                    ui.ctx().set_theme(theme_preference(theme));
                }
            }
        });
        help(ui, "System follows your desktop’s color preference.");

        divider(ui);
        section(ui, "Recording indicator");
        let style = INDICATOR_STYLES
            .iter()
            .find(|style| style.color == self.draft.overlay_color)
            .unwrap_or(&INDICATOR_STYLES[0]);
        indicator_preview(ui, *style, self.draft.overlay_particles);
        ui.add_space(4.0);
        ui.label("Color");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 7.0;
            ui.spacing_mut().item_spacing.x = 6.0;
            for (style, texture) in INDICATOR_STYLES.iter().zip(&self.indicator_swatches) {
                let selected = self.draft.overlay_color == style.color;
                let button = Button::image_and_text(
                    (texture.id(), vec2(14.0, 14.0)),
                    selection_label(style.label, selected),
                )
                .min_size(vec2(52.0, ROW_HEIGHT));
                if select_button(ui, button, style.label, selected).clicked() {
                    self.draft.overlay_color = style.color;
                }
            }
        });
        ui.checkbox(
            &mut self.draft.overlay_particles,
            "Show particles while speaking",
        );
        help(ui, "Particles follow the desktop’s animation setting.");
    }

    fn words(&mut self, ui: &mut Ui) {
        section(ui, "Preferred spellings");
        help(
            ui,
            "Teach DelphiScribe how to write names, places, and phrases.",
        );
        ui.add_space(5.0);
        let mut add_from_enter = false;
        let editing = self.word_form.editing.is_some();
        let enter = ui.input(|input| input.key_pressed(Key::Enter) && input.modifiers.is_none());
        ui.columns(2, |columns| {
            let label = columns[0].label("Preferred spelling");
            let word_width = columns[0].available_width();
            let word = columns[0]
                .add_sized(
                    vec2(word_width, ROW_HEIGHT),
                    TextEdit::singleline(&mut self.word_form.word)
                        .char_limit(MAX_CUSTOM_WORD_LENGTH)
                        .hint_text("e.g. DelphiScribe"),
                )
                .labelled_by(label.id);
            if std::mem::take(&mut self.focus_word) {
                word.request_focus();
            }

            let label = columns[1].label("Heard as (optional)");
            let alias_width = columns[1].available_width();
            let alias = columns[1]
                .add_sized(
                    vec2(alias_width, ROW_HEIGHT),
                    TextEdit::singleline(&mut self.word_form.heard_as)
                        .char_limit(MAX_CUSTOM_WORD_LENGTH)
                        .hint_text("e.g. Delphi scribe"),
                )
                .labelled_by(label.id);
            if word.changed() || alias.changed() {
                self.word_form.error = None;
            }
            if enter {
                if word.lost_focus() {
                    alias.request_focus();
                } else if alias.lost_focus() {
                    add_from_enter = true;
                }
            }
        });
        ui.horizontal(|ui| {
            let label = if editing { "Update word" } else { "Add word" };
            if ui
                .add_enabled(self.word_form.has_text(), Button::new(label))
                .on_disabled_hover_text("Enter the spelling you want to use.")
                .clicked()
                || add_from_enter
            {
                self.add_word();
            }
            if editing && ui.button("Cancel edit").clicked() {
                self.word_form = WordForm::default();
                self.focus_word = true;
            }
        });
        if let Some(error) = &self.word_form.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }

        if self.draft.custom_words.is_empty() {
            ui.add_space(7.0);
            help(ui, "Added words will appear here.");
        } else {
            let (mut edit, mut remove) = (None, None);
            for (index, entry) in self.draft.custom_words.iter().enumerate() {
                ui.push_id(index, |ui| {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button("Remove")
                                .on_hover_text(format!("Remove {}", entry.word))
                                .clicked()
                            {
                                remove = Some(index);
                            }
                            if ui
                                .button("Edit")
                                .on_hover_text(format!("Edit {}", entry.word))
                                .clicked()
                            {
                                edit = Some(entry.clone());
                            }
                            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                ui.label(RichText::new(&entry.word).strong());
                                if let Some(alias) = &entry.heard_as {
                                    help(ui, &format!("Heard as {alias}"));
                                }
                            });
                        });
                    });
                });
            }
            if let Some(index) = remove {
                let removed = self.draft.custom_words.remove(index);
                self.accepted
                    .retain(|suggestion| suggestion != &removed.word);
                if self.word_form.editing.as_deref() == Some(&removed.word) {
                    self.word_form = WordForm::default();
                    self.focus_word = true;
                }
            }
            if let Some(entry) = edit {
                self.word_form = WordForm {
                    editing: Some(entry.word.clone()),
                    word: entry.word,
                    heard_as: entry.heard_as.unwrap_or_default(),
                    error: None,
                };
                self.focus_word = true;
            }
        }

        divider(ui);
        section(ui, "Suggestions");
        ui.checkbox(
            &mut self.draft.suggest_words,
            "Suggest spellings from cleaned dictation",
        );
        help(
            ui,
            "Suggestions stay on this device. Review them before adding them to your words.",
        );
        if self.draft.suggest_words {
            self.suggestion_rows(ui);
        }
    }

    fn suggestion_rows(&mut self, ui: &mut Ui) {
        let mut found = false;
        let mut add = None;
        let mut dismiss = None;
        for suggestion in &self.suggestions {
            if self.accepted.contains(suggestion)
                || self
                    .draft
                    .custom_words
                    .iter()
                    .any(|entry| entry.word.eq_ignore_ascii_case(suggestion))
            {
                continue;
            }
            found = true;
            ui.push_id(("suggestion", suggestion), |ui| {
                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Dismiss").clicked() {
                        dismiss = Some(suggestion.clone());
                    }
                    if ui.button("Add").clicked() {
                        add = Some(suggestion.clone());
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.label(RichText::new(suggestion).strong());
                    });
                });
            });
        }
        if let Some(suggestion) = add
            && self.change_words(
                CustomWord {
                    word: suggestion.clone(),
                    heard_as: None,
                },
                None,
            )
        {
            self.accepted.push(suggestion);
        }
        if let Some(suggestion) = dismiss {
            match learned::dismiss(&suggestion) {
                Ok(()) => self.suggestions.retain(|entry| entry != &suggestion),
                Err(error) => {
                    self.notice = Some(Notice {
                        text: format!("Couldn’t dismiss the suggestion. {error:#}"),
                        error: true,
                    });
                }
            }
        }
        if !found {
            help(ui, "New suggestions will appear here.");
        }
    }
}

impl eframe::App for Preferences {
    fn update(&mut self, ctx: &GuiContext, _frame: &mut eframe::Frame) {
        if ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::Enter)) {
            self.save();
        }
        self.microphones.update();
        self.update_manual();
        self.header(ctx);
        self.footer(ctx);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Palette::for_theme(ctx.theme()).background)
                    .inner_margin(Margin::symmetric(INSET, 16)),
            )
            .show(ctx, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(self.page.label())
                    .show(ui, |ui| {
                        match self.page {
                            Page::General => self.general(ui),
                            Page::Appearance => self.appearance(ui),
                            Page::Words => self.words(ui),
                        }
                        if let Some(focused) = ui.memory(|memory| memory.focused())
                            && let Some(response) = ui.ctx().read_response(focused)
                            && response.layer_id == ui.layer_id()
                            && response.gained_focus()
                            && ui.min_rect().contains_rect(response.rect)
                            && !ui.clip_rect().contains_rect(response.rect)
                        {
                            response
                                .scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                        }
                    });
            });
    }
}

fn section(ui: &mut Ui, name: &str) {
    ui.heading(name);
    ui.add_space(3.0);
}

fn selection_label(label: &str, selected: bool) -> RichText {
    let label = RichText::new(label);
    if selected { label.strong() } else { label }
}

fn select_button(ui: &mut Ui, button: Button<'_>, label: &str, selected: bool) -> egui::Response {
    let response = ui.add(button.selected(selected));
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            ui.is_enabled(),
            selected,
            label,
        )
    });
    response
}

fn field_label(ui: &mut Ui, text: &str) -> egui::Response {
    ui.allocate_ui_with_layout(
        vec2(LABEL_WIDTH, ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(LABEL_WIDTH);
            ui.label(text)
        },
    )
    .inner
}

fn select_option<T: PartialEq>(
    ui: &mut Ui,
    value: &mut T,
    option: T,
    text: impl Into<egui::WidgetText>,
) -> egui::Response {
    let response = ui.selectable_value(value, option, text);
    if response.clicked() {
        ui.close();
    }
    response
}

fn divider(ui: &mut Ui) {
    ui.add_space(5.0);
    ui.separator();
    ui.add_space(5.0);
}

fn help(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().weak());
}

fn short_label(value: &str) -> String {
    const LIMIT: usize = 28;
    if value.chars().nth(LIMIT).is_some() {
        let prefix: String = value.chars().take(LIMIT - 1).collect();
        format!("{prefix}…")
    } else {
        value.to_owned()
    }
}

fn shortcut_label(key: &str) -> &str {
    match key {
        "Scroll_Lock" => "Scroll Lock",
        _ => key,
    }
}

fn profile_label(profile: Option<Profile>) -> &'static str {
    match profile {
        None => "Automatic",
        Some(Profile::Clean) => "Clean",
        Some(Profile::Email) => "Email",
        Some(Profile::Literal) => "Literal",
    }
}

fn context_label(context: CleanupContext) -> &'static str {
    match context {
        CleanupContext::Off => "Off",
        CleanupContext::LastWord => "Last word",
        CleanupContext::Nearby => "Nearby text",
        CleanupContext::WholeField => "Whole field",
    }
}

fn theme_preference(theme: Theme) -> ThemePreference {
    match theme {
        Theme::System => ThemePreference::System,
        Theme::Light => ThemePreference::Light,
        Theme::Dark => ThemePreference::Dark,
    }
}

fn watch_system_theme(ctx: GuiContext) {
    tokio::spawn(async move {
        // Winit exposes no system theme on Linux. Follow GNOME's appearance setting.
        let apply = |value: &str| {
            let theme = if value.contains("prefer-dark") {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            ctx.options_mut(|options| options.fallback_theme = theme);
            ctx.request_repaint();
        };
        let mut query = Command::new("gsettings");
        query.arg("get").args(SYSTEM_SCHEME).kill_on_drop(true);
        if let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(1), query.output()).await
            && output.status.success()
        {
            apply(&String::from_utf8_lossy(&output.stdout));
        }
        let Ok(mut child) = Command::new("gsettings")
            .arg("monitor")
            .args(SYSTEM_SCHEME)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(scheme)) = lines.next_line().await {
            apply(&scheme);
        }
        let _ = child.wait().await;
    });
}

#[derive(Clone, Copy)]
struct IndicatorStyle {
    color: OverlayColor,
    label: &'static str,
    stops: &'static [Color32],
}

// Keep these swatches in step with the GNOME indicator.
const INDICATOR_STYLES: [IndicatorStyle; 5] = [
    IndicatorStyle {
        color: OverlayColor::Ice,
        label: "Ice",
        stops: &[Color32::from_rgb(176, 214, 255)],
    },
    IndicatorStyle {
        color: OverlayColor::Mint,
        label: "Mint",
        stops: &[Color32::from_rgb(155, 245, 191)],
    },
    IndicatorStyle {
        color: OverlayColor::Amber,
        label: "Amber",
        stops: &[Color32::from_rgb(255, 211, 133)],
    },
    IndicatorStyle {
        color: OverlayColor::Orchid,
        label: "Orchid",
        stops: &[Color32::from_rgb(226, 190, 255)],
    },
    IndicatorStyle {
        color: OverlayColor::Rainbow,
        label: "Rainbow",
        stops: &[
            Color32::from_rgb(255, 154, 174),
            Color32::from_rgb(255, 212, 133),
            Color32::from_rgb(163, 245, 175),
            Color32::from_rgb(128, 226, 255),
            Color32::from_rgb(171, 186, 255),
            Color32::from_rgb(238, 175, 252),
            Color32::from_rgb(255, 154, 174),
        ],
    },
];

impl IndicatorStyle {
    fn tint(self, position: f32, trace: bool) -> Color32 {
        if trace && self.color == OverlayColor::Ice {
            return Color32::from_rgb(128, 255, 217);
        }
        let last = self.stops.len() - 1;
        let offset = position.clamp(0.0, 1.0) * last as f32;
        let from = offset.floor() as usize;
        let to = (from + 1).min(last);
        self.stops[from].lerp_to_gamma(self.stops[to], offset.fract())
    }

    fn swatch(self, ctx: &GuiContext) -> TextureHandle {
        const SIZE: usize = 16;
        let mut pixels = Vec::with_capacity(SIZE * SIZE);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let center = (SIZE - 1) as f32 / 2.0;
                let distance = vec2(x as f32 - center, y as f32 - center).length();
                let tint = self.tint(x as f32 / (SIZE - 1) as f32, false);
                let edge = Color32::from_rgb(71, 105, 121);
                let pixel = match distance {
                    d if d < center - 1.3 => tint,
                    d if d < center => edge,
                    _ => Color32::TRANSPARENT,
                };
                pixels.push(pixel);
            }
        }
        ctx.load_texture(
            self.label,
            egui::ColorImage::new([SIZE, SIZE], pixels),
            egui::TextureOptions::LINEAR,
        )
    }

    fn stroke(self, width: f32, alpha: f32, trace: bool) -> egui::epaint::PathStroke {
        egui::epaint::PathStroke::new_uv(width, move |area, point| {
            self.tint((point.x - area.left()) / area.width().max(1.0), trace)
                .gamma_multiply(alpha)
        })
    }
}

fn indicator_preview(ui: &mut Ui, style: IndicatorStyle, particles: bool) {
    let palette = Palette::for_theme(ui.ctx().theme());
    let height = (ui.clip_rect().height() - 154.0).clamp(90.0, 128.0);
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let painter = ui.painter_at(area);
    painter.rect_filled(area, CornerRadius::same(8), palette.chrome);

    let sample = Rect::from_center_size(
        area.center(),
        vec2(area.width().min(460.0) * 0.68, height * 0.56),
    );
    painter.rect_filled(sample, CornerRadius::same(7), Color32::from_rgb(16, 29, 39));
    let outline = rounded_outline(sample, 7.0);
    painter.add(egui::Shape::closed_line(
        outline.clone(),
        style.stroke(8.0, 0.11, false),
    ));
    painter.add(egui::Shape::closed_line(
        outline,
        style.stroke(1.3, 0.96, false),
    ));
    for (offset, length) in [(17.0, 62.0), (29.0, 103.0)] {
        let start = sample.left_top() + vec2(14.0, offset);
        painter.line_segment(
            [start, start + vec2(length, 0.0)],
            Stroke::new(2.0, Color32::from_rgb(82, 111, 127)),
        );
    }

    let span = sample.width() * 0.83;
    let mut points = Vec::with_capacity(65);
    let mut reflection = Vec::with_capacity(65);
    for step in 0..=64 {
        let progress = step as f32 / 64.0;
        let x = sample.center().x + span * (progress - 0.5);
        let envelope = (0.5 - 0.5 * (TAU * progress).cos()).powf(0.9);
        let carrier = (TAU * (progress * 3.9 + 0.1)).sin();
        let y = height * 0.1875 * envelope * carrier;
        points.push(pos2(x, sample.bottom() - y));
        reflection.push(pos2(x, sample.bottom() + y * 0.57));
    }
    painter.add(egui::Shape::line(
        points.clone(),
        style.stroke(8.0, 0.11, true),
    ));
    painter.add(egui::Shape::line(reflection, style.stroke(1.2, 0.47, true)));
    painter.add(egui::Shape::line(points, style.stroke(2.0, 1.0, true)));
    if particles {
        for (position, height, size) in [
            (0.17, 8.0, 1.5),
            (0.26, 23.0, 1.4),
            (0.39, 16.0, 1.8),
            (0.48, 36.0, 1.5),
            (0.59, 29.0, 1.9),
            (0.67, 14.0, 1.7),
            (0.79, 20.0, 1.5),
            (0.86, 10.0, 1.1),
        ] {
            let x = sample.center().x + span * (position - 0.5);
            let color = style.tint(position, true);
            painter.circle_filled(pos2(x, sample.bottom() - height), size, color);
        }
    }
}

fn rounded_outline(rect: Rect, radius: f32) -> Vec<egui::Pos2> {
    let corners = [
        rect.right_top() + vec2(-radius, radius),
        rect.right_bottom() - vec2(radius, radius),
        rect.left_bottom() + vec2(radius, -radius),
        rect.left_top() + vec2(radius, radius),
    ];
    let mut points = Vec::with_capacity(32);
    for (index, center) in corners.into_iter().enumerate() {
        for step in 0..8 {
            let angle = TAU * 0.25 * (index as f32 - 1.0 + step as f32 / 7.0);
            points.push(center + radius * vec2(angle.cos(), angle.sin()));
        }
    }
    let mut outline = Vec::new();
    for (start, end) in points.iter().zip(points.iter().cycle().skip(1)) {
        // Give rainbow strokes intermediate vertices along the long, straight edges.
        let delta = *end - *start;
        let steps = (delta.length() / 12.0).ceil().max(1.0) as usize;
        for step in 0..steps {
            outline.push(*start + delta * (step as f32 / steps as f32));
        }
    }
    outline
}

struct Palette {
    background: Color32,
    chrome: Color32,
    surface: Color32,
    border: Color32,
    separator: Color32,
    text: Color32,
    quiet: Color32,
    accent: Color32,
    accent_text: Color32,
    accent_surface: Color32,
    error: Color32,
}

impl Palette {
    fn for_theme(theme: egui::Theme) -> Self {
        match theme {
            egui::Theme::Dark => Self {
                background: Color32::from_rgb(16, 35, 45),
                chrome: Color32::from_rgb(24, 51, 62),
                surface: Color32::from_rgb(24, 51, 62),
                border: Color32::from_rgb(120, 146, 153),
                separator: Color32::from_rgb(73, 100, 108),
                text: Color32::from_rgb(242, 244, 238),
                quiet: Color32::from_rgb(178, 199, 203),
                accent: Color32::from_rgb(128, 222, 207),
                accent_text: Color32::from_rgb(20, 45, 56),
                accent_surface: Color32::from_rgb(36, 80, 90),
                error: Color32::from_rgb(255, 171, 152),
            },
            egui::Theme::Light => Self {
                background: Color32::from_rgb(247, 246, 240),
                chrome: Color32::WHITE,
                surface: Color32::WHITE,
                border: Color32::from_rgb(98, 125, 129),
                separator: Color32::from_rgb(199, 209, 202),
                text: Color32::from_rgb(20, 45, 56),
                quiet: Color32::from_rgb(70, 94, 102),
                accent: Color32::from_rgb(0, 107, 104),
                accent_text: Color32::WHITE,
                accent_surface: Color32::from_rgb(220, 239, 233),
                error: Color32::from_rgb(153, 55, 41),
            },
        }
    }
}

fn install_styles(ctx: &GuiContext) {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let palette = Palette::for_theme(theme);
        ctx.style_mut_of(theme, |style| {
            style
                .text_styles
                .insert(TextStyle::Heading, FontId::proportional(19.0));
            style
                .text_styles
                .insert(TextStyle::Body, FontId::proportional(15.0));
            style
                .text_styles
                .insert(TextStyle::Button, FontId::proportional(14.0));
            style
                .text_styles
                .insert(TextStyle::Small, FontId::proportional(13.0));
            style.spacing.interact_size = vec2(48.0, ROW_HEIGHT);
            style.spacing.item_spacing = vec2(8.0, 5.0);
            style.spacing.button_padding = vec2(10.0, 4.0);
            style.spacing.slider_width = 112.0;
            style.spacing.scroll.floating = false;
            let visuals = &mut style.visuals;
            visuals.window_fill = palette.chrome;
            visuals.window_stroke = Stroke::new(1.0, palette.border);
            visuals.extreme_bg_color = palette.surface;
            visuals.faint_bg_color = palette.chrome;
            visuals.hyperlink_color = palette.accent;
            visuals.error_fg_color = palette.error;
            visuals.weak_text_color = Some(palette.quiet);
            visuals.selection.bg_fill = palette.accent_surface;
            visuals.selection.stroke = Stroke::new(1.0, palette.text);
            visuals.widgets.noninteractive.fg_stroke.color = palette.text;
            visuals.widgets.noninteractive.bg_stroke.color = palette.separator;
            let widgets = &mut visuals.widgets;
            for widget in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
                &mut widgets.open,
            ] {
                widget.fg_stroke.color = palette.text;
                widget.bg_fill = palette.surface;
                widget.weak_bg_fill = palette.surface;
                widget.bg_stroke = Stroke::new(1.0, palette.border);
                widget.corner_radius = CornerRadius::same(5);
                widget.expansion = 0.0;
            }
            widgets.hovered.weak_bg_fill =
                palette.surface.lerp_to_gamma(palette.accent_surface, 0.4);
            widgets.active.bg_stroke = Stroke::new(2.0, palette.accent);
            widgets.open.bg_stroke = Stroke::new(1.0, palette.accent);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_pipewire_microphones_without_output_monitors() -> Result<()> {
        let devices = parse_microphones(br#"[
          {"name":"alsa_input.usb_mic","description":"USB microphone","monitor_source":""},
          {"name":"alsa_input.mic","description":"Analog input","monitor_source":null},
          {"name":"alsa_output.headset.monitor","description":"Headset monitor","monitor_source":"alsa_output.headset"}
        ]"#)?;
        let names: Vec<_> = devices.iter().map(|device| device.name.as_str()).collect();
        assert_eq!(names, ["alsa_input.mic", "alsa_input.usb_mic"]);
        Ok(())
    }

    #[test]
    fn installs_and_refreshes_the_embedded_manual() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder
            .path()
            .join("delphiscribe")
            .join("settings-manual.html");
        write_manual(&path)?;
        assert_eq!(fs::read(&path)?, SETTINGS_MANUAL);
        fs::write(&path, b"an older version")?;
        write_manual(&path)?;
        assert_eq!(fs::read(path)?, SETTINGS_MANUAL);
        Ok(())
    }
}
