use std::{
    f32::consts::TAU,
    fs,
    io::Write,
    path::Path,
    process::Stdio,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use eframe::egui::{
    self, Align, Button, Color32, ComboBox, Context as GuiContext, CornerRadius, FontId, Frame,
    Key, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Stroke, TextEdit, TextStyle,
    TextureHandle, ThemePreference, Ui, UiBuilder, Vec2, pos2, vec2,
};
use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

use crate::{
    autostart, learned,
    profile::Profile,
    settings::{
        CleanupContext, CustomWord, DetectedKeys, DictationLanguage, INSERT_TIP_LIMIT,
        MAX_CUSTOM_WORD_LENGTH, OverlayColor, OverlayStyle, Settings, Theme, parse_hex_color,
    },
    shortcuts::{self, Agreement, KeyEnvironment},
    sounds::{ChimeSet, Sounds},
    tips,
};

#[cfg(debug_assertions)]
mod capture;
mod components;
mod history_page;
mod model_page;
mod shortcut;
mod snippet_section;
mod title_bar;
use components::{
    CONTENT_WIDTH, caption, card, divider, empty_state, error_notice, field, field_borders, group,
    group_header, heavy, help, page_header, primary, quiet_label, row_warning, section, segmented,
    select_button, selection_label, semibold, setting_toggle, stacks, toggle_row,
};
use history_page::HistoryPage;
use model_page::ModelPage;
use shortcut::{Capture, Target as ShortcutTarget};
use snippet_section::{SnippetEditor, app_style_rows};
use title_bar::TitleBar;

const APP_ID: &str = "org.delphiscribe.DelphiScribe";
const APP_ICON: &[u8] = include_bytes!("../assets/brand/delphiscribe.png");
const SETTINGS_MANUAL: &[u8] = include_bytes!("../docs/settings.html");
const ROW_HEIGHT: f32 = 34.0;
const RAIL_WIDTH: f32 = 180.0;
const ICON_RAIL_WIDTH: f32 = 52.0;
const COMPACT_WIDTH: f32 = 690.0;
const CONTROL_WIDTH: f32 = 224.0;
const LIST_ROW_HEIGHT: f32 = 34.0;
const REMOVE_WIDTH: f32 = 72.0;
/// How far a list row's hover and focus shape reaches past its text.
const LIST_BLEED: f32 = 8.0;
/// How long a success message stays in the save bar.
const NOTICE_TIME: Duration = Duration::from_secs(4);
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

pub fn run(page: Page) -> Result<()> {
    let icon = Arc::new(eframe::icon_data::from_png_bytes(APP_ICON).context("Read app icon")?);
    let options = eframe::NativeOptions {
        viewport: title_bar::viewport(
            egui::ViewportBuilder::default()
                .with_app_id(APP_ID)
                .with_icon(Arc::clone(&icon))
                .with_inner_size([818.0, 694.0 + title_bar::HEIGHT])
                .with_min_inner_size([450.0, 425.0 + title_bar::HEIGHT]),
        ),
        ..Default::default()
    };
    eframe::run_native(
        "DelphiScribe Settings",
        options,
        Box::new(move |creation| Ok(Box::new(Preferences::new(&creation.egui_ctx, page, &icon)))),
    )
    .map_err(|error| anyhow::anyhow!("Open DelphiScribe Settings: {error}"))
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Page {
    #[default]
    General,
    Styles,
    Words,
    Snippets,
    Appearance,
    Models,
    History,
}

impl Page {
    const ALL: [Self; 7] = [
        Self::General,
        Self::Styles,
        Self::Words,
        Self::Snippets,
        Self::Appearance,
        Self::Models,
        Self::History,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Styles => "Writing styles",
            Self::Words => "Words",
            Self::Snippets => "Snippets",
            Self::Appearance => "Appearance",
            Self::Models => "Models",
            Self::History => "History",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::General => "Keys, language, microphone and sound.",
            Self::Styles => "How DelphiScribe tidies what you say before it types it.",
            Self::Words => "Names and terms that dictation should spell your way.",
            Self::Snippets => {
                "Say a cue on its own and DelphiScribe inserts the saved text exactly, without cleanup."
            }
            Self::Appearance => "The window theme and the indicator shown while you record.",
            Self::Models => "Downloads use the internet. Dictation runs on this device.",
            Self::History => "Your recent dictations, kept on this device.",
        }
    }

    /// The rail separates what shapes the text from how the app looks and runs.
    fn starts_group(self) -> bool {
        self == Self::Appearance
    }
}

#[derive(Default)]
struct WordForm {
    word: String,
    editing: Option<String>,
    error: Option<String>,
    /// Whether the inline editor is showing.
    open: bool,
    /// Whether a list row had keyboard focus on the last frame.
    row_focused: bool,
}

impl WordForm {
    fn has_text(&self) -> bool {
        !self.word.trim().is_empty()
    }
}

struct Notice {
    text: String,
    error: bool,
    shown: Instant,
}

impl Notice {
    fn new(text: impl Into<String>, error: bool) -> Self {
        Self {
            text: text.into(),
            error,
            shown: Instant::now(),
        }
    }

    /// Errors stay until the next save. A success message clears itself.
    fn visible(&self) -> bool {
        self.error || self.shown.elapsed() < NOTICE_TIME
    }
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

#[derive(Default)]
struct ShortcutCheck {
    result: Option<Result<Option<shortcuts::Running>>>,
    pending: Option<mpsc::Receiver<Result<Option<shortcuts::Running>>>>,
    checked_at: Option<Instant>,
}

impl ShortcutCheck {
    fn update(&mut self, ctx: &GuiContext) {
        const INTERVAL: Duration = Duration::from_secs(3);
        if let Some(receive) = &self.pending {
            match receive.try_recv() {
                Ok(result) => self.result = Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.result = Some(Err(anyhow::anyhow!("Shortcut check stopped")));
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
            self.pending = None;
            self.checked_at = Some(Instant::now());
        }
        if let Some(checked) = self.checked_at {
            let until_next = INTERVAL.saturating_sub(checked.elapsed());
            if !until_next.is_zero() {
                ctx.request_repaint_after(until_next);
                return;
            }
        }
        let (send, receive) = mpsc::channel();
        self.pending = Some(receive);
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let result = async {
                let connection = zbus::Connection::session().await?;
                shortcuts::read(&connection).await
            };
            let result = tokio::time::timeout(Duration::from_secs(3), result)
                .await
                .unwrap_or_else(|error| Err(error.into()));
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn show(&self, ui: &mut Ui, saved: &Settings) {
        let message = match &self.result {
            None => "Checking the running daemon…",
            Some(Ok(None)) => "Start dictation to check the saved shortcuts.",
            Some(Err(_)) => "Couldn’t check the running shortcuts.",
            Some(Ok(Some(running))) => match running.compare(saved) {
                Agreement::Matches => "The daemon loaded the saved shortcuts.",
                Agreement::Unverified => "The daemon couldn’t verify all recording shortcuts.",
                Agreement::Differs => {
                    ui.add_space(4.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("Restart dictation to apply the saved shortcuts.")
                                .small(),
                        );
                    });
                    caption(ui, &format!("Daemon uses {}", running.summary()));
                    return;
                }
            },
        };
        caption(ui, message);
    }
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
    title_bar: TitleBar,
    saved: Settings,
    draft: Settings,
    microphones: Microphones,
    models: ModelPage,
    history: HistoryPage,
    shortcut_capture: Option<Capture>,
    shortcut_check: ShortcutCheck,
    /// GNOME shortcuts and keyboard keys, read once when the window opens.
    keys: KeyEnvironment,
    /// Keys chosen by detection because the settings file had none.
    detected: DetectedKeys,
    /// How many times the tip after inserting has been shown.
    tips_shown: u32,
    start_at_login: bool,
    startup_error: Option<String>,
    sounds: Sounds,
    indicator_swatches: [TextureHandle; INDICATOR_STYLES.len()],
    word_form: WordForm,
    snippet_form: SnippetEditor,
    focus_word: bool,
    suggestions: Vec<String>,
    accepted: Vec<String>,
    notice: Option<Notice>,
    manual_open: Option<mpsc::Receiver<Result<()>>>,
    manual_error: Option<String>,
}

impl Preferences {
    fn new(ctx: &GuiContext, page: Page, icon: &egui::IconData) -> Self {
        install_styles(ctx);
        let keys = KeyEnvironment::read();
        let (saved, detected, notice) = match Settings::load_resolved(&keys) {
            Ok((saved, detected)) => (saved, detected, None),
            Err(error) => (
                Settings::default(),
                DetectedKeys::default(),
                Some(Notice::new(
                    format!("Couldn’t load settings. {error:#}"),
                    true,
                )),
            ),
        };
        ctx.set_theme(theme_preference(saved.theme));
        watch_system_theme(ctx.clone());
        #[cfg(debug_assertions)]
        if let Some(theme) = capture::theme() {
            ctx.set_theme(theme);
        }
        let mut microphones = Microphones::default();
        microphones.refresh(ctx);
        let (start_at_login, startup_error) = match autostart::enabled() {
            Ok(enabled) => (enabled, None),
            Err(error) => (false, Some(error.to_string())),
        };
        // Opening on Words is the quick-add shortcut, so the editor starts open.
        let quick_add = page == Page::Words;
        #[cfg(debug_assertions)]
        let page = capture::page().unwrap_or(page);
        let mut preferences = Self {
            page,
            mark: ctx.load_texture(
                "DelphiScribe mark",
                egui::ColorImage::from_rgba_unmultiplied(
                    [icon.width as usize, icon.height as usize],
                    &icon.rgba,
                ),
                egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
            ),
            title_bar: TitleBar::new(),
            draft: saved.clone(),
            saved,
            microphones,
            models: ModelPage::default(),
            history: HistoryPage::default(),
            shortcut_capture: None,
            shortcut_check: ShortcutCheck::default(),
            keys,
            detected,
            tips_shown: tips::shown(),
            start_at_login,
            startup_error,
            sounds: Sounds::default(),
            indicator_swatches: INDICATOR_STYLES.map(|style| style.swatch(ctx)),
            word_form: WordForm {
                open: quick_add,
                ..WordForm::default()
            },
            snippet_form: SnippetEditor::default(),
            focus_word: quick_add,
            suggestions: learned::suggestions(),
            accepted: Vec::new(),
            notice,
            manual_open: None,
            manual_error: None,
        };
        #[cfg(debug_assertions)]
        preferences.stage_capture();
        preferences
    }

    /// Puts the window in a state named by `DELPHISCRIBE_CAPTURE_STATE`.
    #[cfg(debug_assertions)]
    fn stage_capture(&mut self) {
        if capture::state("add") {
            self.word_form.open = true;
            self.focus_word = true;
            self.snippet_form.start_adding();
        }
        if capture::state("edit") {
            if let Some(entry) = self.draft.custom_words.first() {
                self.word_form = WordForm {
                    editing: Some(entry.word.clone()),
                    word: entry.word.clone(),
                    open: true,
                    ..WordForm::default()
                };
                self.focus_word = true;
            }
            if let Some(snippet) = self.draft.snippets.first() {
                self.snippet_form.start_editing(snippet);
            }
        }
        if capture::state("dirty") {
            self.draft.sounds = !self.draft.sounds;
        }
        if capture::state("saved") {
            self.notice = Some(Notice::new("Settings saved.", false));
        }
        // A key GNOME already uses, to show the clash warning.
        if capture::state("clash") {
            self.draft.edit_hotkey = Some("<Alt>F4".into());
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

    fn pending(&self) -> bool {
        self.draft != self.saved || self.word_form.has_text() || self.snippet_form.has_text()
    }

    /// Drops every unsaved change, including a half-typed word or snippet.
    fn discard(&mut self, ctx: &GuiContext) {
        self.draft = self.saved.clone();
        self.word_form = WordForm::default();
        self.snippet_form = SnippetEditor::default();
        self.accepted.clear();
        self.notice = None;
        ctx.set_theme(theme_preference(self.saved.theme));
    }

    fn save(&mut self) {
        // A word or snippet still in its editor is part of what the user means to save.
        if self.word_form.has_text() && !self.add_word() {
            self.page = Page::Words;
            return;
        }
        if self.snippet_form.has_text() && !self.snippet_form.commit(&mut self.draft) {
            self.page = Page::Snippets;
            return;
        }
        if self.draft == self.saved {
            return;
        }

        let result = Settings::load_resolved(&self.keys).and_then(|(settings, _)| {
            ensure!(
                settings == self.saved,
                "Settings changed in another window. Reopen this window to load those changes."
            );
            self.draft.save()
        });
        let notice = match result {
            Ok(()) => {
                let needs_restart = !self.draft.same_shortcuts(&self.saved)
                    || self.draft.language != self.saved.language
                    || self.draft.live_english != self.saved.live_english
                    || self.draft.cleanup_model != self.saved.cleanup_model;
                if needs_restart {
                    self.shortcut_check.checked_at = None;
                }
                // Detected keys are saved now, so they are no longer guesses.
                self.detected = DetectedKeys::default();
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
                Notice::new(message, failure)
            }
            Err(error) => Notice::new(format!("Couldn’t save settings. {error:#}"), true),
        };
        self.notice = Some(notice);
    }

    fn add_word(&mut self) -> bool {
        let word = self.word_form.word.trim().to_owned();
        self.change_words(word, self.word_form.editing.clone().as_deref())
    }

    fn change_words(&mut self, word: String, editing: Option<&str>) -> bool {
        let mut proposed = self.draft.clone();
        let spelling = word.to_lowercase();
        if proposed.custom_words.iter().any(|entry| {
            entry
                .heard_as
                .as_ref()
                .is_some_and(|alias| alias.to_lowercase() == spelling)
        }) {
            self.word_form.error = Some(format!("“{word}” conflicts with a saved spelling."));
            self.word_form.open = true;
            self.focus_word = true;
            return false;
        }
        if let Some(existing) = proposed
            .custom_words
            .iter_mut()
            .find(|current| Some(current.word.as_str()) == editing)
        {
            existing.word = word;
        } else {
            proposed.custom_words.push(CustomWord {
                word,
                heard_as: None,
            });
        }
        if let Err(error) = proposed.validate() {
            self.word_form.error = Some(error.to_string());
            self.word_form.open = true;
            self.focus_word = true;
            return false;
        }
        self.draft = proposed;
        self.word_form = WordForm::default();
        true
    }

    fn navigation(&mut self, ctx: &GuiContext, compact: bool) {
        let palette = Palette::for_theme(ctx.theme());
        let corner = TitleBar::corner(ctx);
        let pad = if compact { 8 } else { 12 };
        egui::SidePanel::left("settings navigation")
            .exact_width(if compact { ICON_RAIL_WIDTH } else { RAIL_WIDTH })
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin {
                        left: pad,
                        right: pad,
                        top: 12,
                        bottom: 12,
                    })
                    .corner_radius(CornerRadius {
                        sw: corner,
                        ..CornerRadius::ZERO
                    }),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for page in Page::ALL {
                    if page.starts_group() {
                        ui.add_space(7.0);
                        ui.painter().hline(
                            ui.max_rect().x_range().shrink(4.0),
                            ui.cursor().top(),
                            Stroke::new(1.0, palette.separator),
                        );
                        ui.add_space(8.0);
                    }
                    self.navigation_item(ui, page, !compact);
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    self.manual_button(ui, !compact);
                });
            });
    }

    fn navigation_item(&mut self, ui: &mut Ui, page: Page, wide: bool) {
        let palette = Palette::for_theme(ui.ctx().theme());
        let selected = self.page == page;
        let label = page.label();
        let color = if selected {
            palette.accent
        } else {
            palette.text
        };
        let glyph = || egui::Atom::custom(egui::Id::new("nav glyph"), Vec2::splat(16.0));
        let item = ui
            .scope(|ui| {
                ui.spacing_mut().button_padding = vec2(if wide { 12.0 } else { 10.0 }, 4.0);
                ui.visuals_mut().selection.stroke = Stroke::NONE;
                let button = if wide {
                    Button::selectable(
                        selected,
                        (
                            glyph(),
                            selection_label(label, selected).color(color),
                            egui::Atom::grow(),
                        ),
                    )
                } else {
                    Button::selectable(selected, glyph())
                }
                .min_size(vec2(ui.available_width(), ROW_HEIGHT));
                let item = select_button(ui, button, label, selected);
                if wide {
                    item
                } else {
                    item.on_hover_text(label)
                }
            })
            .inner;
        let origin = if wide {
            pos2(item.rect.left() + 12.0, item.rect.center().y - 7.0)
        } else {
            item.rect.center() - vec2(7.5, 7.0)
        };
        navigation_glyph(
            ui.painter(),
            page,
            origin,
            if selected {
                palette.accent
            } else {
                palette.quiet
            },
        );
        if selected {
            let rect = item.rect;
            ui.painter().line_segment(
                [
                    rect.left_top() + vec2(1.0, 8.0),
                    rect.left_bottom() + vec2(1.0, -8.0),
                ],
                Stroke::new(2.0, palette.accent),
            );
        }
        if item.has_focus() {
            ui.painter().rect_stroke(
                item.rect.shrink(1.0),
                CornerRadius::same(7),
                Stroke::new(1.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        if item.clicked() {
            self.page = page;
            if page == Page::Words {
                self.suggestions = learned::suggestions();
            }
        }
    }

    fn manual_button(&mut self, ui: &mut Ui, wide: bool) {
        let opening = self.manual_open.is_some();
        let label = match (wide, opening) {
            (true, true) => "Opening…",
            (true, false) => "Manual ↗",
            (false, true) => "…",
            (false, false) => "?",
        };
        let mut button = Button::new(label).frame_when_inactive(false);
        if !wide {
            button = button.min_size(vec2(ui.available_width(), ROW_HEIGHT));
        }
        let response = ui
            .add_enabled(!opening, button)
            .on_hover_text("Open the settings manual in your browser");
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, !opening, "Manual")
        });
        if response.clicked() {
            self.launch_manual(ui.ctx());
        }
    }

    /// The save bar. It appears with the first unsaved change and leaves when
    /// there is nothing left to save or report. Returns whether it is showing.
    fn footer(&mut self, ctx: &GuiContext) -> bool {
        let palette = Palette::for_theme(ctx.theme());
        let pending = self.pending();
        let notice = self.notice.as_ref().filter(|notice| notice.visible());
        if let Some(notice) = notice
            && !notice.error
        {
            ctx.request_repaint_after(NOTICE_TIME.saturating_sub(notice.shown.elapsed()));
        }
        let (message, error) = if let Some(notice) = notice.filter(|notice| notice.error) {
            (Some(notice.text.clone()), true)
        } else if let Some(error) = &self.manual_error {
            (Some(error.clone()), true)
        } else if pending {
            (Some("Unsaved changes".to_owned()), false)
        } else {
            (notice.map(|notice| notice.text.clone()), false)
        };
        if !pending && message.is_none() {
            return false;
        }
        egui::TopBottomPanel::bottom("save settings")
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin::symmetric(20, 10))
                    .corner_radius(CornerRadius {
                        se: TitleBar::corner(ctx),
                        ..CornerRadius::ZERO
                    }),
            )
            .show(ctx, |ui| {
                ui.painter().hline(
                    ui.max_rect().x_range().expand(20.0),
                    ui.max_rect().top() - 10.0,
                    Stroke::new(1.0, palette.separator),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if pending {
                        let save = primary(ui, "Save changes").min_size(vec2(118.0, ROW_HEIGHT));
                        if ui.add(save).on_hover_text("Ctrl+Enter").clicked() {
                            self.save();
                        }
                        let discard = Button::new("Discard").min_size(vec2(0.0, ROW_HEIGHT));
                        if ui
                            .add(discard)
                            .on_hover_text("Go back to the saved settings")
                            .clicked()
                        {
                            self.discard(ctx);
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_height(ROW_HEIGHT);
                        let Some(message) = &message else { return };
                        if error {
                            error_notice(ui, message);
                            return;
                        }
                        if pending {
                            let (dot, _) =
                                ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                            ui.painter()
                                .circle_filled(dot.center(), 3.5, palette.accent);
                        }
                        ui.add(
                            egui::Label::new(RichText::new(message).small().color(palette.quiet))
                                .truncate(),
                        )
                        .on_hover_text(message);
                    });
                });
            });
        true
    }

    fn general(&mut self, ui: &mut Ui) {
        group(ui, "Keys", |ui| {
            // The peripheral key predates tap-or-hold keys. It stays visible
            // only for people who saved one, so they can change or remove it.
            let peripheral =
                self.saved.peripheral_hotkey.is_some() || self.draft.peripheral_hotkey.is_some();
            let rows = ShortcutTarget::ALL
                .into_iter()
                .filter(|target| peripheral || *target != ShortcutTarget::Peripheral);
            for (index, target) in rows.enumerate() {
                if index > 0 {
                    divider(ui);
                }
                self.shortcut_row(ui, target);
            }
        });
        if !self.draft.same_shortcuts(&self.saved) {
            caption(ui, "Restart the dictation daemon after saving a new key.");
        } else {
            self.shortcut_check.show(ui, &self.saved);
        }
        group(ui, "Dictation", |ui| self.dictation_rows(ui));
        if self.draft.language != self.saved.language
            || self.draft.live_english != self.saved.live_english
        {
            caption(
                ui,
                "Save your changes and restart dictation to switch language or mode.",
            );
        }
        group(ui, "Microphone and sound", |ui| {
            self.microphone_row(ui);
            divider(ui);
            self.sound_controls(ui);
        });
        group(ui, "Startup", |ui| self.startup_row(ui));
    }

    fn dictation_rows(&mut self, ui: &mut Ui) {
        let live = self.draft.live_english;
        let language_note = match self.draft.language {
            _ if live => None,
            DictationLanguage::AustralianEnglish => {
                Some("Uses Wattle when installed, or Cohere Transcribe.")
            }
            DictationLanguage::NewZealandEnglish => {
                Some("Uses QuisperX Medium when installed, or Cohere Transcribe.")
            }
            DictationLanguage::TaiwanMandarin => Some(
                "Writes in Traditional Chinese. Uses Qwen3-ASR when installed, or Cohere Transcribe.",
            ),
            language if !language.is_english() => {
                Some("The Standard model writes in the selected language.")
            }
            _ => None,
        };
        field(ui, "Language", language_note, |ui, width, label| {
            ComboBox::from_id_salt("dictation language")
                .width(width)
                .truncate()
                .selected_text(self.draft.language.label())
                .show_ui(ui, |ui| {
                    for language in DictationLanguage::ALL {
                        select_option(ui, &mut self.draft.language, language, language.label());
                    }
                })
                .response
                .labelled_by(label);
        });
        if !self.draft.language.supports_live() {
            self.draft.live_english = false;
        }
        divider(ui);
        let mode_note = self
            .draft
            .live_english
            .then_some("Download the model under Models, then restart dictation.");
        field(ui, "Dictation mode", mode_note, |ui, width, label| {
            let live = &mut self.draft.live_english;
            ComboBox::from_id_salt("dictation mode")
                .width(width)
                .selected_text(if *live { "Live English" } else { "Standard" })
                .show_ui(ui, |ui| {
                    select_option(ui, live, false, "Standard");
                    if self.draft.language.supports_live() {
                        select_option(ui, live, true, "Live English");
                    }
                })
                .response
                .labelled_by(label);
        });
        divider(ui);
        if self.draft.live_english {
            let note = if self.draft.live_corrections {
                "Correct simple spoken changes to numbers or times before insertion."
            } else {
                "Insert words as you speak in English. Preferred spellings still apply."
            };
            toggle_row(
                ui,
                "Light cleanup for live dictation",
                Some(note),
                &mut self.draft.live_corrections,
            );
            if !self.draft.live_corrections {
                return;
            }
            divider(ui);
        }
        setting_toggle(
            ui,
            "Insert text at natural pauses",
            &mut self.draft.auto_insert,
        );
        divider(ui);
        let mut tip = self.draft.shows_insert_tip(self.tips_shown);
        let note = if self.draft.insert_tip.is_none() {
            format!(
                "Shows the edit key after you dictate. Stops by itself after {INSERT_TIP_LIMIT} dictations."
            )
        } else {
            "Shows the edit key after you dictate.".to_owned()
        };
        if toggle_row(ui, "Show a tip after inserting", Some(&note), &mut tip).changed() {
            self.draft.insert_tip = Some(tip);
        }
    }

    /// Shown when the saved language and mode skip the cleanup pass.
    fn styles(&mut self, ui: &mut Ui) {
        if !self.draft.live_english && self.draft.language.is_english() {
            self.standard_transcription(ui);
            return;
        }
        ui.add_space(18.0);
        let reason = if self.draft.live_english {
            "Live English inserts words as you speak, so there is no cleanup pass to style. Set Dictation mode to Standard under General to choose a style."
        } else {
            "The selected language is written as it is transcribed. Choose an English language under General to choose a style."
        };
        let open = card(ui, |ui| {
            empty_state(
                ui,
                "Writing styles work with Standard English dictation",
                reason,
                Some("Open General"),
            )
        });
        if open {
            self.page = Page::General;
        }
    }

    fn shortcut_row(&mut self, ui: &mut Ui, target: ShortcutTarget) {
        let key = target.key(&self.draft);
        let value = key.map_or_else(|| "Disabled".into(), shortcuts::label);
        let detected = match target {
            ShortcutTarget::Dictation => self.detected.dictation.as_deref(),
            ShortcutTarget::Edit => self.detected.edit.as_deref(),
            ShortcutTarget::Peripheral => None,
        }
        .filter(|detected| key == Some(*detected));
        let note = match target {
            ShortcutTarget::Dictation => "Tap to start and stop, or hold to talk.",
            ShortcutTarget::Edit => {
                "Rewrites the selection or your last dictation. Tap or hold, then say what to change."
            }
            ShortcutTarget::Peripheral => {
                "For a button that sends a keyboard key. Starts and stops."
            }
        };
        let note = if detected.is_some() {
            format!("Chosen automatically. {note}")
        } else {
            note.to_owned()
        };
        let clicked = field(ui, target.label(), Some(&note), |ui, width, label| {
            ui.add_sized(vec2(width, ROW_HEIGHT), Button::new(value).truncate())
                .labelled_by(label)
                .on_hover_text("Press to choose a key")
                .clicked()
        });
        if let Some(key) = key {
            let warning = if let Some(other) = target.taken_by(&self.draft, key) {
                Some(format!(
                    "The {} uses this key too. Choose a different key.",
                    other.label().to_lowercase()
                ))
            } else {
                self.keys.clash(key).map(|owner| {
                    format!(
                        "{owner}. Choose another key, or change it in GNOME Settings → Keyboard."
                    )
                })
            };
            if let Some(warning) = warning {
                row_warning(ui, &warning);
            }
        }
        if clicked {
            self.shortcut_capture = Some(Capture {
                target,
                presets: false,
                error: None,
            });
        }
    }

    fn apply_shortcut(&mut self, value: Option<String>) {
        let Some(capture) = &mut self.shortcut_capture else {
            return;
        };
        if let Some(value) = &value
            && let Some(other) = capture.target.taken_by(&self.draft, value)
        {
            capture.error = Some(match other {
                ShortcutTarget::Dictation => "The dictation key already uses that key.",
                ShortcutTarget::Edit => "The edit key already uses that key.",
                ShortcutTarget::Peripheral => "The peripheral key already uses that key.",
            });
            return;
        }
        match capture.target {
            ShortcutTarget::Dictation => {
                if let Some(value) = value {
                    self.draft.hotkey = value;
                }
            }
            ShortcutTarget::Edit => {
                if let Some(value) = value {
                    self.draft.edit_hotkey = Some(value);
                }
            }
            ShortcutTarget::Peripheral => self.draft.peripheral_hotkey = value,
        }
        self.shortcut_capture = None;
    }

    fn shortcut_modal(&mut self, ctx: &GuiContext) {
        let Some(capture) = &mut self.shortcut_capture else {
            return;
        };
        let mut chosen = None;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("recording shortcut chooser")).show(ctx, |ui| {
            ui.set_width(310.0);
            section(ui, capture.target.label());
            ui.add_space(4.0);
            if capture.presets {
                ComboBox::from_id_salt("preset shortcut")
                    .selected_text("Common keys")
                    .width(CONTROL_WIDTH)
                    .show_ui(ui, |ui| {
                        for key in SHORTCUTS {
                            if ui.selectable_label(false, shortcuts::label(key)).clicked() {
                                chosen = Some(Some((*key).into()));
                                ui.close();
                            }
                        }
                    });
                if ui.button("Press a key instead").clicked() {
                    capture.presets = false;
                    capture.error = None;
                }
            } else {
                ui.label("Press the key you want to use.");
                help(
                    ui,
                    "Use a function key, or add Ctrl or Alt. For Pause or Scroll Lock, choose from common keys.",
                );
                if ui.button("Choose from common keys").clicked() {
                    capture.presets = true;
                    capture.error = None;
                }
            }
            if let Some(error) = capture.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                if capture.target == ShortcutTarget::Peripheral
                    && ui.button("Remove key").clicked()
                {
                    chosen = Some(None);
                }
            });
        });
        if let Some(value) = chosen {
            self.apply_shortcut(value);
        } else if cancel
            || (modal.is_top_modal
                && !modal.any_popup_open
                && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)))
        {
            self.shortcut_capture = None;
        }
    }

    fn standard_transcription(&mut self, ui: &mut Ui) {
        group(ui, "Default style", |ui| {
            field(
                ui,
                "Output style",
                Some("Clean and Email use the cleanup model from Models when one is downloaded."),
                |ui, width, label| {
                    let profile = &mut self.draft.profile;
                    ComboBox::from_id_salt("output style")
                        .width(width)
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
                        .labelled_by(label);
                },
            );
            divider(ui);
            let note = match self.draft.cleanup_context {
                CleanupContext::Off => "Choose how much existing text to use for local cleanup.",
                CleanupContext::LastWord => "Use the word immediately before the cursor.",
                CleanupContext::Nearby => "Use text near the cursor in supported apps.",
                CleanupContext::WholeField => {
                    "Read up to 3,200 characters around the cursor when the field shares text and cursor position with Linux accessibility."
                }
            };
            field(ui, "Cleanup context", Some(note), |ui, width, label| {
                let context = &mut self.draft.cleanup_context;
                ComboBox::from_id_salt("cleanup context")
                    .width(width)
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
                    .labelled_by(label);
            });
        });
        if self.draft.cleanup_context != CleanupContext::Off {
            caption(
                ui,
                "On GNOME, the top-bar menu shows whether the last field shared text context.",
            );
        }
        app_style_rows(ui, &mut self.draft.app_styles, self.draft.profile);
    }

    fn sound_controls(&mut self, ui: &mut Ui) {
        setting_toggle(ui, "Recording chimes", &mut self.draft.sounds);
        divider(ui);
        field(ui, "Chime", None, |ui, width, label| {
            let chimes = &mut self.draft.chime_set;
            ComboBox::from_id_salt("chime set")
                .width(width)
                .selected_text(chimes.label())
                .show_ui(ui, |ui| {
                    for choice in ChimeSet::ALL {
                        select_option(ui, chimes, choice, choice.label());
                    }
                })
                .response
                .labelled_by(label);
        });
        divider(ui);
        field(ui, "Chime volume", None, |ui, width, label| {
            const PREVIEW_WIDTH: f32 = 72.0;
            const VALUE_WIDTH: f32 = 52.0;
            let palette = Palette::for_theme(ui.ctx().theme());
            let gap = ui.spacing().item_spacing.x;
            ui.scope(|ui| {
                ui.spacing_mut().slider_width = width - PREVIEW_WIDTH - VALUE_WIDTH - 2.0 * gap;
                ui.spacing_mut().interact_size.x = VALUE_WIDTH;
                ui.visuals_mut().widgets.inactive.bg_fill = palette.border;
                ui.add(egui::Slider::new(&mut self.draft.sound_volume, 0..=100).suffix("%"))
                    .labelled_by(label);
            });
            let preview = Button::new("Preview").min_size(vec2(PREVIEW_WIDTH, ROW_HEIGHT));
            if ui
                .add_enabled(self.draft.sound_volume > 0, preview)
                .on_disabled_hover_text("Raise the volume to preview the chimes.")
                .clicked()
            {
                self.sounds
                    .preview(self.draft.chime_set, self.draft.sound_volume);
            }
        });
    }

    fn startup_row(&mut self, ui: &mut Ui) {
        let mut enabled = self.start_at_login;
        setting_toggle(ui, "Start dictation at login", &mut enabled);
        if enabled != self.start_at_login {
            match autostart::set_enabled(enabled) {
                Ok(()) => {
                    self.start_at_login = enabled;
                    self.startup_error = None;
                }
                Err(error) => self.startup_error = Some(error.to_string()),
            }
        }
        if let Some(error) = &self.startup_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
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
        let note = if self.microphones.error {
            Some("Microphones couldn’t be listed. Check your audio connection and refresh.")
        } else if self.microphones.refreshing.is_some() {
            None
        } else if self.draft.device.is_some() && description.is_none() {
            Some("The saved microphone is unavailable. Reconnect it or choose another input.")
        } else if self.microphones.devices.is_empty() {
            Some("No microphones found. Connect an input and refresh.")
        } else {
            None
        };
        field(ui, "Microphone", note, |ui, width, label| {
            const REFRESH_WIDTH: f32 = 76.0;
            let display_name = short_label(selected_name);
            let width = width - REFRESH_WIDTH - ui.spacing().item_spacing.x;
            ComboBox::from_id_salt("microphone")
                .width(width)
                .truncate()
                .selected_text(display_name)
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
                .labelled_by(label)
                .on_hover_text(selected_name);
            let refreshing = self.microphones.refreshing.is_some();
            let refresh = if refreshing { "Wait…" } else { "Refresh" };
            let refresh = Button::new(refresh).min_size(vec2(REFRESH_WIDTH, ROW_HEIGHT));
            if ui.add_enabled(!refreshing, refresh).clicked() {
                self.microphones.refresh(ui.ctx());
            }
        });
    }

    fn appearance(&mut self, ui: &mut Ui) {
        group(ui, "Theme", |ui| {
            field(
                ui,
                "Color theme",
                Some("System follows your desktop’s color preference."),
                |ui, width, _| {
                    let themes = [
                        (Theme::System, "System"),
                        (Theme::Light, "Light"),
                        (Theme::Dark, "Dark"),
                    ];
                    if segmented(ui, width, &mut self.draft.theme, &themes) {
                        ui.ctx().set_theme(theme_preference(self.draft.theme));
                    }
                },
            );
        });

        let custom = custom_color(&self.draft.overlay_custom_color);
        let style = match self.draft.overlay_color {
            OverlayColor::Custom => IndicatorStyle::custom(custom),
            color => *INDICATOR_STYLES
                .iter()
                .find(|style| style.color == color)
                .unwrap_or(&INDICATOR_STYLES[0]),
        };
        group(ui, "Recording indicator", |ui| {
            ui.add_space(6.0);
            indicator_preview(ui, style, self.draft.overlay_style);
            ui.add_space(8.0);
            ui.label("Animation");
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (animation, label, _) in ANIMATIONS {
                    let selected = self.draft.overlay_style == animation;
                    let button = Button::new(selection_label(label, selected))
                        .min_size(vec2(66.0, ROW_HEIGHT));
                    if select_button(ui, button, label, selected).clicked() {
                        self.draft.overlay_style = animation;
                    }
                }
            });
            if let Some((_, _, description)) = ANIMATIONS
                .iter()
                .find(|(animation, _, _)| *animation == self.draft.overlay_style)
            {
                ui.add_space(2.0);
                help(ui, description);
            }
            divider(ui);
            ui.label("Indicator color");
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding.x = 8.0;
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for (style, texture) in INDICATOR_STYLES.iter().zip(&self.indicator_swatches) {
                    let selected = self.draft.overlay_color == style.color;
                    let button = Button::image_and_text(
                        (texture.id(), vec2(14.0, 14.0)),
                        selection_label(style.label, selected),
                    )
                    .min_size(vec2(66.0, ROW_HEIGHT));
                    if select_button(ui, button, style.label, selected).clicked() {
                        self.draft.overlay_color = style.color;
                    }
                }
                let selected = self.draft.overlay_color == OverlayColor::Custom;
                let button = Button::new(selection_label("Custom", selected))
                    .min_size(vec2(66.0, ROW_HEIGHT));
                if select_button(ui, button, "Custom", selected).clicked() {
                    self.draft.overlay_color = OverlayColor::Custom;
                }
                let mut picked = custom;
                let picker = ui
                    .scope(|ui| {
                        ui.spacing_mut().interact_size = vec2(ROW_HEIGHT, ROW_HEIGHT);
                        egui::color_picker::color_edit_button_srgba(
                            ui,
                            &mut picked,
                            egui::color_picker::Alpha::Opaque,
                        )
                    })
                    .inner
                    .on_hover_text("Pick a custom color");
                if picker.changed() {
                    self.draft.overlay_color = OverlayColor::Custom;
                    self.draft.overlay_custom_color =
                        format!("#{:02x}{:02x}{:02x}", picked.r(), picked.g(), picked.b());
                }
            });
            ui.add_space(2.0);
            divider(ui);
            setting_toggle(
                ui,
                "Show words as they’re inserted",
                &mut self.draft.live_feedback,
            );
        });
        caption(
            ui,
            "On GNOME the animation follows your voice. It pauses when desktop animations are off.",
        );
    }

    fn words(&mut self, ui: &mut Ui) {
        let count = self.draft.custom_words.len();
        let adding = self.word_form.open && self.word_form.editing.is_none();
        let mut add = group_header(ui, "Your words", (count > 0).then_some(count), |ui| {
            count > 0
                && !adding
                && ui
                    .button("Add word")
                    .on_hover_text("Super+Shift+D opens this from anywhere")
                    .clicked()
        });
        card(ui, |ui| {
            if adding {
                self.word_editor(ui);
                if count > 0 {
                    divider(ui);
                }
            } else if count == 0 {
                add |= empty_state(
                    ui,
                    "No words yet",
                    "Add names, products and jargon that dictation gets wrong.",
                    Some("Add a word"),
                );
            }
            self.word_rows(ui);
        });
        if add {
            self.word_form = WordForm {
                open: true,
                ..WordForm::default()
            };
            self.focus_word = true;
        }
        caption(
            ui,
            if self.word_form.row_focused {
                "Enter edits the focused word. Delete removes it."
            } else {
                "Press Super+Shift+D anywhere to add a word."
            },
        );

        group(ui, "Suggestions", |ui| {
            toggle_row(
                ui,
                "Suggest spellings from cleaned dictation",
                Some(
                    "Suggestions stay on this device. Review them before adding them to your words.",
                ),
                &mut self.draft.suggest_words,
            );
            if self.draft.suggest_words {
                self.suggestion_rows(ui);
            }
        });
    }

    /// The field that adds a word or renames the one being edited.
    fn word_editor(&mut self, ui: &mut Ui) {
        const ADD_WIDTH: f32 = 104.0;
        const CANCEL_WIDTH: f32 = 70.0;
        let editing = self.word_form.editing.is_some();
        let enter = ui.input(|input| input.key_pressed(Key::Enter) && input.modifiers.is_none());
        let escape = ui.input(|input| input.key_pressed(Key::Escape));
        let gap = ui.spacing().item_spacing.x;
        let available = ui.available_width();
        let stacked = stacks(available);
        let (mut submit, mut cancel) = (false, false);
        let actions = |ui: &mut Ui, form: &WordForm, submit: &mut bool, cancel: &mut bool| {
            let label = if editing { "Update word" } else { "Add word" };
            let button = primary(ui, label).min_size(vec2(ADD_WIDTH, ROW_HEIGHT));
            *submit |= ui
                .add_enabled(form.has_text(), button)
                .on_disabled_hover_text("Enter the spelling you want to use.")
                .clicked();
            let label = if editing { "Cancel edit" } else { "Cancel" };
            let button = Button::new("Cancel").min_size(vec2(CANCEL_WIDTH, ROW_HEIGHT));
            let response = ui.add(button);
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
            *cancel |= response.clicked();
        };
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let width = if stacked {
                available
            } else {
                available - ADD_WIDTH - CANCEL_WIDTH - 2.0 * gap
            };
            let word = ui
                .scope(|ui| {
                    field_borders(ui);
                    ui.add_sized(
                        vec2(width, ROW_HEIGHT),
                        TextEdit::singleline(&mut self.word_form.word)
                            .char_limit(MAX_CUSTOM_WORD_LENGTH)
                            .margin(Margin::symmetric(10, 4))
                            .vertical_align(Align::Center)
                            .hint_text("Name, word, or phrase"),
                    )
                })
                .inner
                .on_hover_text("Enter the spelling you want DelphiScribe to use.");
            word.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::TextEdit,
                    true,
                    if editing {
                        "Edit preferred spelling"
                    } else {
                        "Add a preferred spelling"
                    },
                )
            });
            if std::mem::take(&mut self.focus_word) {
                word.request_focus();
            }
            if word.changed() {
                self.word_form.error = None;
            }
            submit |= enter && word.lost_focus() && self.word_form.has_text();
            cancel |= escape && (word.lost_focus() || word.has_focus());
            if !stacked {
                actions(ui, &self.word_form, &mut submit, &mut cancel);
            }
        });
        if stacked {
            ui.horizontal(|ui| actions(ui, &self.word_form, &mut submit, &mut cancel));
        }
        if let Some(error) = &self.word_form.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(2.0);
        if submit {
            // Stay open after adding so several words can be typed in a row.
            if self.add_word() && !editing {
                self.word_form.open = true;
            }
            self.focus_word = true;
        } else if cancel {
            self.word_form = WordForm::default();
        }
    }

    fn word_rows(&mut self, ui: &mut Ui) {
        let (mut edit, mut remove) = (None, None);
        let mut focused = false;
        let count = self.draft.custom_words.len();
        for index in 0..count {
            let word = self.draft.custom_words[index].word.clone();
            if self.word_form.open && self.word_form.editing.as_deref() == Some(&word) {
                self.word_editor(ui);
                if index + 1 < count {
                    divider(ui);
                }
                continue;
            }
            let row = list_row(ui, &word, index + 1 < count, |ui, width| {
                let button =
                    Button::selectable(false, (word.as_str(), egui::Atom::grow())).truncate();
                ui.add_sized(vec2(width, LIST_ROW_HEIGHT), button)
                    .on_hover_text(&word)
            });
            focused |= row.focused;
            if row.remove {
                remove = Some(index);
            } else if row.edit {
                edit = Some(index);
            }
        }
        self.word_form.row_focused = focused;
        if let Some(index) = remove {
            let removed = self.draft.custom_words.remove(index);
            self.accepted
                .retain(|suggestion| suggestion != &removed.word);
            if self.word_form.editing.as_deref() == Some(&removed.word) {
                self.word_form = WordForm::default();
            }
        }
        if let Some(index) = edit {
            let entry = self.draft.custom_words[index].clone();
            self.word_form = WordForm {
                editing: Some(entry.word.clone()),
                word: entry.word,
                open: true,
                ..WordForm::default()
            };
            self.focus_word = true;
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
                divider(ui);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ROW_HEIGHT),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        let name = format!("Dismiss {suggestion}");
                        let button = ui.add(Button::new("Dismiss").frame_when_inactive(false));
                        button.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name)
                        });
                        if button.clicked() {
                            dismiss = Some(suggestion.clone());
                        }
                        let name = format!("Add {suggestion}");
                        let button = ui.button("Add");
                        button.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name)
                        });
                        if button.clicked() {
                            add = Some(suggestion.clone());
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(suggestion).truncate());
                        });
                    },
                );
            });
        }
        if let Some(suggestion) = add
            && self.change_words(suggestion.clone(), None)
        {
            self.accepted.push(suggestion);
        }
        if let Some(suggestion) = dismiss {
            match learned::dismiss(&suggestion) {
                Ok(()) => self.suggestions.retain(|entry| entry != &suggestion),
                Err(error) => {
                    self.notice = Some(Notice::new(
                        format!("Couldn’t dismiss the suggestion. {error:#}"),
                        true,
                    ));
                }
            }
        }
        if !found {
            divider(ui);
            help(ui, "New suggestions will appear here.");
            ui.add_space(2.0);
        }
    }
}

impl eframe::App for Preferences {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        title_bar::clear_color()
    }

    fn raw_input_hook(&mut self, _ctx: &GuiContext, input: &mut egui::RawInput) {
        self.title_bar.raw_input(input);
        let Some(capture) = &mut self.shortcut_capture else {
            return;
        };
        if !capture.presets
            && let Some((key, modifiers)) = shortcut::take_key(input)
        {
            if key == Key::Escape {
                self.shortcut_capture = None;
            } else if let Some(value) = shortcut::accelerator(key, modifiers) {
                self.apply_shortcut(Some(value));
            } else {
                capture.error = Some("Use a function key or add Ctrl or Alt.");
            }
        }
    }

    fn update(&mut self, ctx: &GuiContext, _frame: &mut eframe::Frame) {
        if self.shortcut_capture.is_none()
            && ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, Key::Enter))
        {
            self.save();
        }
        self.microphones.update();
        if self.page == Page::General {
            self.shortcut_check.update(ctx);
        }
        self.update_manual();
        self.models.update();
        let compact = ctx.screen_rect().width() < COMPACT_WIDTH;
        self.title_bar.show(ctx, &self.mark, self.page.label());
        self.navigation(ctx, compact);
        let footer = self.footer(ctx);
        let palette = Palette::for_theme(ctx.theme());
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.background)
                    .corner_radius(CornerRadius {
                        se: if footer { 0 } else { TitleBar::corner(ctx) },
                        ..CornerRadius::ZERO
                    }),
            )
            .show(ctx, |ui| {
                let scroll = ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(self.page.label());
                #[cfg(debug_assertions)]
                let scroll = match capture::scroll() {
                    Some(offset) => scroll.vertical_scroll_offset(offset),
                    None => scroll,
                };
                scroll.show(ui, |ui| {
                    let inset = if compact { 16.0 } else { 24.0 };
                    let available = ui.available_width();
                    let width = (available - 2.0 * inset).min(CONTENT_WIDTH);
                    let left = ui.max_rect().left() + ((available - width) / 2.0).floor();
                    let top = ui.cursor().top() + if compact { 14.0 } else { 20.0 };
                    let column = Rect::from_min_max(
                        pos2(left, top),
                        pos2(left + width, ui.max_rect().bottom().max(top)),
                    );
                    ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
                        ui.set_width(width);
                        page_header(ui, self.page.label(), self.page.summary());
                        match self.page {
                            Page::General => self.general(ui),
                            Page::Styles => self.styles(ui),
                            Page::Words => self.words(ui),
                            Page::Snippets => self.snippet_form.show(ui, &mut self.draft),
                            Page::Appearance => self.appearance(ui),
                            Page::Models => self.models.show(ui, &self.saved, &mut self.draft),
                            Page::History => self.history.show(ui, &mut self.draft.save_history),
                        }
                        ui.add_space(24.0);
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
            });
        self.shortcut_modal(ctx);
        self.title_bar.finish(ctx);
    }
}

struct ListRow {
    edit: bool,
    remove: bool,
    focused: bool,
}

/// One row of an editable list: the entry itself, which opens its editor, and
/// a quiet Remove. Delete removes the focused row. `entry` adds the entry at
/// the width it is given and may add trailing controls after it.
fn list_row(
    ui: &mut Ui,
    name: &str,
    rule: bool,
    entry: impl FnOnce(&mut Ui, f32) -> egui::Response,
) -> ListRow {
    let palette = Palette::for_theme(ui.ctx().theme());
    let origin = ui.cursor().min;
    let bounds = Rect::from_min_size(
        pos2(origin.x - LIST_BLEED, origin.y),
        vec2(ui.available_width() + 2.0 * LIST_BLEED, LIST_ROW_HEIGHT),
    );
    // A child that the card does not measure, so the row can reach past the
    // card's text edge without widening the card.
    let mut row_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("list row", name))
            .max_rect(bounds)
            .layout(Layout::left_to_right(Align::Center)),
    );
    let result = {
        let ui = &mut row_ui;
        ui.spacing_mut().interact_size.y = LIST_ROW_HEIGHT;
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().button_padding.x = LIST_BLEED;
        let width = ui.available_width() - REMOVE_WIDTH - 4.0;
        let row = entry(ui, width);
        row.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Edit {name}"))
        });
        if row.has_focus() {
            ui.painter().rect_stroke(
                row.rect.shrink(1.0),
                CornerRadius::same(6),
                Stroke::new(1.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        let remove_label = format!("Remove {name}");
        let delete = ui
            .add_sized(
                vec2(ui.available_width(), LIST_ROW_HEIGHT),
                Button::new(RichText::new("Remove").small().weak()).frame_when_inactive(false),
            )
            .on_hover_text(&remove_label);
        delete.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &remove_label)
        });
        let focused = row.has_focus() || delete.has_focus();
        let keyboard_delete =
            focused && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Delete));
        let remove = delete.clicked() || keyboard_delete;
        ListRow {
            edit: !remove && row.clicked(),
            remove,
            focused,
        }
    };
    ui.allocate_rect(
        Rect::from_min_size(origin, vec2(ui.available_width(), LIST_ROW_HEIGHT)),
        egui::Sense::hover(),
    );
    if rule {
        ui.painter().hline(
            bounds.x_range().shrink(LIST_BLEED),
            bounds.bottom() + ui.spacing().item_spacing.y / 2.0,
            Stroke::new(1.0, palette.separator),
        );
    }
    result
}

/// The rail icon for a page, drawn in a 16 by 14 point box at `origin`.
fn navigation_glyph(paint: &egui::Painter, page: Page, origin: egui::Pos2, color: Color32) {
    let pen = Stroke::new(1.4, color);
    match page {
        Page::General => {
            for (y, x) in [(3.0, 5.0), (11.0, 10.0)] {
                paint.line_segment([origin + vec2(0.0, y), origin + vec2(15.0, y)], pen);
                paint.circle_filled(origin + vec2(x, y), 2.5, color);
            }
        }
        Page::Styles => {
            paint.text(
                origin + vec2(7.5, 7.0),
                egui::Align2::CENTER_CENTER,
                "Aa",
                semibold(12.0),
                color,
            );
        }
        Page::Words => {
            paint.rect_stroke(
                Rect::from_min_size(origin + vec2(1.0, 0.0), vec2(13.0, 14.0)),
                2,
                pen,
                egui::StrokeKind::Inside,
            );
            paint.line_segment([origin + vec2(4.0, 0.5), origin + vec2(4.0, 13.5)], pen);
            paint.line_segment([origin + vec2(7.0, 4.5), origin + vec2(11.0, 4.5)], pen);
        }
        Page::Snippets => {
            let bolt = [
                (9.5, 0.5),
                (3.0, 8.0),
                (7.0, 8.0),
                (5.5, 13.5),
                (12.0, 6.0),
                (8.0, 6.0),
            ]
            .map(|(x, y)| origin + vec2(x, y));
            paint.add(egui::Shape::closed_line(bolt.to_vec(), pen));
        }
        Page::Appearance => {
            paint.circle_stroke(origin + vec2(7.5, 7.0), 6.5, pen);
            paint.line_segment([origin + vec2(7.5, 0.5), origin + vec2(7.5, 13.5)], pen);
            for x in [9.0_f32, 11.0, 13.0] {
                let dy = (42.25 - (x - 7.5).powi(2)).sqrt();
                paint.line_segment(
                    [origin + vec2(x, 7.0 - dy), origin + vec2(x, 7.0 + dy)],
                    pen,
                );
            }
        }
        Page::Models => {
            for y in [2.0, 8.0] {
                paint.rect_stroke(
                    Rect::from_min_size(origin + vec2(1.0, y), vec2(13.0, 5.0)),
                    1.5,
                    pen,
                    egui::StrokeKind::Inside,
                );
                paint.circle_filled(origin + vec2(4.0, y + 2.5), 0.8, color);
            }
        }
        Page::History => {
            paint.circle_stroke(origin + vec2(7.5, 7.0), 6.5, pen);
            paint.line_segment([origin + vec2(7.5, 3.0), origin + vec2(7.5, 7.0)], pen);
            paint.line_segment([origin + vec2(7.5, 7.0), origin + vec2(10.5, 9.0)], pen);
        }
    }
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

fn short_label(value: &str) -> String {
    const LIMIT: usize = 28;
    if value.chars().nth(LIMIT).is_some() {
        let prefix: String = value.chars().take(LIMIT - 1).collect();
        format!("{prefix}…")
    } else {
        value.to_owned()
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
    /// Used when `stops` is empty, for the user's own color.
    single: Color32,
}

const ANIMATIONS: [(OverlayStyle, &str, &str); 5] = [
    (
        OverlayStyle::Wave,
        "Wave",
        "A single wave in a gap along the bottom edge.",
    ),
    (
        OverlayStyle::Silk,
        "Silk",
        "Three thin waves cross each other along the bottom edge.",
    ),
    (
        OverlayStyle::Embers,
        "Embers",
        "Sparks lift off the bottom edge where your voice is loudest.",
    ),
    (
        OverlayStyle::Pills,
        "Pills",
        "A small equaliser just inside the bottom edge.",
    ),
    (
        OverlayStyle::Pulse,
        "Pulse",
        "Each syllable sends light around the window’s frame.",
    ),
];

fn custom_color(value: &str) -> Color32 {
    let [red, green, blue] = parse_hex_color(value).unwrap_or([0x80, 0xe2, 0xff]);
    Color32::from_rgb(red, green, blue)
}

// Keep these swatches in step with the GNOME indicator.
const INDICATOR_STYLES: [IndicatorStyle; 5] = [
    IndicatorStyle {
        color: OverlayColor::Ice,
        label: "Ice",
        stops: &[Color32::from_rgb(176, 214, 255)],
        single: Color32::TRANSPARENT,
    },
    IndicatorStyle {
        color: OverlayColor::Mint,
        label: "Mint",
        stops: &[Color32::from_rgb(155, 245, 191)],
        single: Color32::TRANSPARENT,
    },
    IndicatorStyle {
        color: OverlayColor::Amber,
        label: "Amber",
        stops: &[Color32::from_rgb(255, 211, 133)],
        single: Color32::TRANSPARENT,
    },
    IndicatorStyle {
        color: OverlayColor::Orchid,
        label: "Orchid",
        stops: &[Color32::from_rgb(226, 190, 255)],
        single: Color32::TRANSPARENT,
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
        single: Color32::TRANSPARENT,
    },
];

impl IndicatorStyle {
    fn custom(color: Color32) -> Self {
        Self {
            color: OverlayColor::Custom,
            label: "Custom",
            stops: &[],
            single: color,
        }
    }

    fn tint(self, position: f32, trace: bool) -> Color32 {
        if trace && self.color == OverlayColor::Ice {
            return Color32::from_rgb(128, 255, 217);
        }
        if self.stops.is_empty() {
            return self.single;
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

fn indicator_preview(ui: &mut Ui, style: IndicatorStyle, animation: OverlayStyle) {
    let palette = Palette::for_theme(ui.ctx().theme());
    let height = (ui.clip_rect().height() - 154.0).clamp(90.0, 128.0);
    let (area, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let painter = ui.painter_at(area);
    painter.rect(
        area,
        CornerRadius::same(8),
        palette.background,
        Stroke::new(1.0, palette.separator),
        egui::StrokeKind::Inside,
    );

    let sample = Rect::from_center_size(
        area.center(),
        vec2(area.width().min(460.0) * 0.68, height * 0.56),
    );
    let outline = rounded_outline(sample, 7.0);
    painter.rect_filled(sample, CornerRadius::same(7), Color32::from_rgb(16, 29, 39));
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
    let wave_points = |cycles: f32, phase: f32, scale: f32| {
        (0..=64)
            .map(|step| {
                let progress = step as f32 / 64.0;
                let x = sample.center().x + span * (progress - 0.5);
                let envelope = (0.5 - 0.5 * (TAU * progress).cos()).powf(0.9);
                let carrier = (TAU * (progress * cycles + phase)).sin();
                pos2(x, sample.bottom() - height * scale * envelope * carrier)
            })
            .collect::<Vec<_>>()
    };
    match animation {
        OverlayStyle::Wave => {
            let points = wave_points(3.9, 0.1, 0.1875);
            let reflection = points
                .iter()
                .map(|point| {
                    pos2(
                        point.x,
                        sample.bottom() + (sample.bottom() - point.y) * 0.57,
                    )
                })
                .collect();
            painter.add(egui::Shape::line(
                points.clone(),
                style.stroke(8.0, 0.11, true),
            ));
            painter.add(egui::Shape::line(reflection, style.stroke(1.2, 0.47, true)));
            painter.add(egui::Shape::line(points, style.stroke(2.0, 1.0, true)));
        }
        OverlayStyle::Silk => {
            for (cycles, phase, scale, alpha) in [
                (1.6, 0.05, 0.17, 1.0),
                (2.35, 0.4, 0.12, 0.7),
                (3.2, 0.7, 0.09, 0.5),
            ] {
                let points = wave_points(cycles, phase, scale);
                painter.add(egui::Shape::line(
                    points.clone(),
                    style.stroke(6.0, 0.10 * alpha, true),
                ));
                painter.add(egui::Shape::line(
                    points,
                    style.stroke(1.3, 0.9 * alpha, true),
                ));
            }
        }
        OverlayStyle::Embers => {
            // A fixed scatter that reads as sparks rising from the bottom edge.
            for index in 0..26 {
                let seed = (index as f32 * 12.9898).sin() * 43_758.547;
                let across = seed.fract().abs();
                let rise = ((seed * 1.7).fract().abs()).powf(1.6);
                let loudness = (TAU * (across * 1.3 + 0.2)).sin().abs();
                let x = sample.left() + sample.width() * (0.06 + 0.88 * across);
                let y = sample.bottom() - 3.0 - rise * sample.height() * 0.55 * (0.4 + loudness);
                let fade = (1.0 - rise).powf(1.2);
                let size = 0.8 + 1.4 * (seed * 3.1).fract().abs();
                let tint = style.tint(across, true);
                painter.circle_filled(pos2(x, y), size * 3.0, tint.gamma_multiply(0.14 * fade));
                painter.circle_filled(pos2(x, y), size, tint.gamma_multiply(0.95 * fade));
            }
        }
        OverlayStyle::Pills => {
            let count = 13;
            let gap = (sample.width() * 0.06).min(11.0);
            let center = pos2(sample.center().x, sample.bottom() - sample.height() * 0.24);
            let plate = Rect::from_center_size(
                center,
                vec2(count as f32 * gap + 12.0, sample.height() * 0.36),
            );
            painter.rect_filled(
                plate,
                CornerRadius::same((plate.height() / 2.0) as u8),
                Color32::from_rgba_unmultiplied(8, 11, 15, 160),
            );
            for index in 0..count {
                let offset = index as f32 - (count - 1) as f32 / 2.0;
                let distance = offset.abs() / ((count - 1) as f32 / 2.0);
                let level = 0.25 + 0.75 * (1.0 - distance) * (0.6 + 0.4 * (offset * 1.3).cos());
                let bar = Rect::from_center_size(
                    center + vec2(offset * gap, 0.0),
                    vec2(4.0, 3.0 + (plate.height() - 8.0) * level),
                );
                painter.rect_filled(
                    bar,
                    CornerRadius::same(2),
                    style.tint(index as f32 / (count - 1) as f32, true),
                );
            }
        }
        OverlayStyle::Pulse => {
            // Two bursts of light heading up both sides from the bottom centre.
            let radius = 7.0;
            for direction in [1.0_f32, -1.0] {
                let edge = if direction > 0.0 {
                    sample.right()
                } else {
                    sample.left()
                };
                let corner = pos2(edge - direction * radius, sample.bottom() - radius);
                let mut points = Vec::new();
                let start = sample.center().x + direction * sample.width() * 0.22;
                for step in 0..=12 {
                    let x = start + (corner.x - start) * step as f32 / 12.0;
                    points.push(pos2(x, sample.bottom()));
                }
                for step in 1..=8 {
                    let angle = TAU * 0.25 * (1.0 - step as f32 / 8.0);
                    points.push(corner + radius * vec2(direction * angle.cos(), angle.sin()));
                }
                points.push(pos2(edge, sample.bottom() - sample.height() * 0.45));
                painter.add(egui::Shape::line(
                    points.clone(),
                    style.stroke(7.0, 0.22, true),
                ));
                painter.add(egui::Shape::line(points, style.stroke(2.2, 1.0, true)));
            }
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
    success: Color32,
    error: Color32,
    /// The mark beside a warning, and its text, which meets contrast on the surface.
    warning: Color32,
    warning_text: Color32,
}

impl Palette {
    fn for_theme(theme: egui::Theme) -> Self {
        match theme {
            egui::Theme::Dark => Self {
                background: Color32::from_rgb(16, 35, 45),
                chrome: Color32::from_rgb(20, 43, 53),
                surface: Color32::from_rgb(24, 51, 62),
                border: Color32::from_rgb(120, 146, 153),
                separator: Color32::from_rgb(50, 76, 87),
                text: Color32::from_rgb(242, 244, 238),
                quiet: Color32::from_rgb(178, 199, 203),
                accent: Color32::from_rgb(128, 222, 207),
                accent_text: Color32::from_rgb(20, 45, 56),
                accent_surface: Color32::from_rgb(36, 80, 90),
                success: Color32::from_rgb(132, 219, 162),
                error: Color32::from_rgb(255, 171, 152),
                warning: Color32::from_rgb(244, 185, 66),
                warning_text: Color32::from_rgb(250, 214, 140),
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
                success: Color32::from_rgb(30, 111, 63),
                error: Color32::from_rgb(153, 55, 41),
                warning: Color32::from_rgb(214, 144, 0),
                warning_text: Color32::from_rgb(122, 75, 0),
            },
        }
    }
}

fn install_styles(ctx: &GuiContext) {
    components::install_fonts(ctx);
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
            style.spacing.item_spacing = vec2(8.0, 4.0);
            style.spacing.button_padding = vec2(10.0, 4.0);
            style.spacing.slider_width = 90.0;
            style.spacing.combo_height = 320.0;
            style.spacing.menu_margin = Margin::same(6);
            // A slim bar in the page margin, so every page has the same width
            // whether or not it scrolls.
            style.spacing.scroll = egui::style::ScrollStyle {
                bar_width: 8.0,
                floating_width: 4.0,
                dormant_handle_opacity: 0.45,
                active_handle_opacity: 0.7,
                ..egui::style::ScrollStyle::floating()
            };
            let visuals = &mut style.visuals;
            visuals.window_fill = palette.chrome;
            visuals.window_stroke = Stroke::new(1.0, palette.border);
            visuals.extreme_bg_color = palette.background;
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
                widget.bg_stroke = Stroke::new(1.0, palette.separator);
                widget.corner_radius = CornerRadius::same(6);
                widget.expansion = 0.0;
            }
            widgets.hovered.bg_stroke = Stroke::new(1.5, palette.accent);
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
