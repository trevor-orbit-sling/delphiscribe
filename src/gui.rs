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
    TextureHandle, ThemePreference, Ui, Vec2, pos2, vec2,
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
        CleanupContext, CustomWord, DictationLanguage, MAX_CUSTOM_WORD_LENGTH, OverlayColor,
        OverlayStyle, Settings, Theme, parse_hex_color,
    },
    shortcuts::{self, Agreement},
    sounds::{ChimeSet, Sounds},
};

#[cfg(debug_assertions)]
mod capture;
mod history_page;
mod model_page;
mod shortcut;
mod snippet_section;
mod title_bar;
use history_page::HistoryPage;
use model_page::ModelPage;
use shortcut::{Capture, Target as ShortcutTarget};
use snippet_section::{SnippetEditor, app_style_rows};
use title_bar::TitleBar;

const APP_ID: &str = "org.delphiscribe.DelphiScribe";
const APP_ICON: &[u8] = include_bytes!("../assets/brand/delphiscribe.png");
const SETTINGS_MANUAL: &[u8] = include_bytes!("../docs/settings.html");
const INSET: i8 = 24;
const ROW_HEIGHT: f32 = 34.0;
const RAIL_WIDTH: f32 = 180.0;
const COMPACT_WIDTH: f32 = 690.0;
const CONTROL_WIDTH: f32 = 224.0;
const WORD_ROW_HEIGHT: f32 = 28.0;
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
    Appearance,
    Words,
    Models,
    History,
}

impl Page {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Appearance,
        Self::Words,
        Self::Models,
        Self::History,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General settings",
            Self::Appearance => "Appearance",
            Self::Words => "Words & snippets",
            Self::Models => "Models",
            Self::History => "History",
        }
    }

    fn tab(self) -> &'static str {
        match self {
            Self::General => "General",
            _ => self.label(),
        }
    }
}

#[derive(Default)]
struct WordForm {
    word: String,
    editing: Option<String>,
    error: Option<String>,
}

impl WordForm {
    fn has_text(&self) -> bool {
        !self.word.trim().is_empty()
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
                    ui.label("Restart dictation to apply the saved shortcuts.");
                    help(ui, &format!("Daemon uses {}", running.summary()));
                    return;
                }
            },
        };
        help(ui, message);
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
        let (start_at_login, startup_error) = match autostart::enabled() {
            Ok(enabled) => (enabled, None),
            Err(error) => (false, Some(error.to_string())),
        };
        Self {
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
            start_at_login,
            startup_error,
            sounds: Sounds::default(),
            indicator_swatches: INDICATOR_STYLES.map(|style| style.swatch(ctx)),
            word_form: WordForm::default(),
            snippet_form: SnippetEditor::default(),
            focus_word: page == Page::Words,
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
        if self.page == Page::Words
            && self.snippet_form.has_text()
            && !self.snippet_form.commit(&mut self.draft)
        {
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
                let needs_restart = !self.draft.same_shortcuts(&self.saved)
                    || self.draft.language != self.saved.language
                    || self.draft.live_english != self.saved.live_english
                    || self.draft.cleanup_model != self.saved.cleanup_model;
                if needs_restart {
                    self.shortcut_check.checked_at = None;
                }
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
            self.focus_word = true;
            return false;
        }
        self.draft = proposed;
        self.word_form = WordForm::default();
        self.focus_word = true;
        true
    }

    fn navigation(&mut self, ctx: &GuiContext, compact: bool) {
        let palette = Palette::for_theme(ctx.theme());
        let frame = Frame::new().fill(palette.chrome);
        let corner = TitleBar::corner(ctx);
        if compact {
            egui::TopBottomPanel::top("settings header")
                .frame(frame.inner_margin(Margin::symmetric(INSET, 7)))
                .show(ctx, |ui| {
                    let manual_on_own_row = ui.available_width() < 470.0;
                    ui.horizontal(|ui| {
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for page in Page::ALL {
                                self.navigation_item(ui, page, false);
                            }
                        });
                        if !manual_on_own_row {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                self.manual_button(ui)
                            });
                        }
                    });
                    if manual_on_own_row {
                        self.manual_button(ui);
                    }
                });
        } else {
            egui::SidePanel::left("settings navigation")
                .exact_width(RAIL_WIDTH)
                .resizable(false)
                .frame(
                    frame
                        .inner_margin(Margin {
                            left: 12,
                            right: 12,
                            top: 14,
                            bottom: 18,
                        })
                        .corner_radius(CornerRadius {
                            sw: corner,
                            ..CornerRadius::ZERO
                        }),
                )
                .show(ctx, |ui| {
                    for page in Page::ALL {
                        self.navigation_item(ui, page, true);
                    }
                    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                        self.manual_button(ui);
                    });
                });
        }
    }

    fn navigation_item(&mut self, ui: &mut Ui, page: Page, wide: bool) {
        let palette = Palette::for_theme(ui.ctx().theme());
        let selected = self.page == page;
        let label = page.tab();
        let display = if !wide && page == Page::Words {
            "Words"
        } else {
            label
        };
        let title = selection_label(display, selected).color(if selected {
            palette.accent
        } else {
            palette.text
        });
        let item = ui
            .scope(|ui| {
                ui.spacing_mut().button_padding = vec2(if wide { 12.0 } else { 7.0 }, 4.0);
                ui.visuals_mut().selection.stroke = Stroke::NONE;
                let button = if wide {
                    Button::selectable(
                        selected,
                        (
                            egui::Atom::custom(egui::Id::new("nav glyph"), Vec2::splat(16.0)),
                            title,
                            egui::Atom::grow(),
                        ),
                    )
                    .min_size(vec2(ui.available_width(), ROW_HEIGHT))
                } else {
                    Button::selectable(selected, title)
                };
                select_button(ui, button, label, selected)
            })
            .inner;
        if wide {
            let origin = egui::pos2(item.rect.left() + 12.0, item.rect.center().y - 7.0);
            let color = if selected {
                palette.accent
            } else {
                palette.quiet
            };
            let pen = Stroke::new(1.4, color);
            let paint = ui.painter();
            match page {
                Page::General => {
                    for (y, x) in [(3.0, 5.0), (11.0, 10.0)] {
                        paint.line_segment([origin + vec2(0.0, y), origin + vec2(15.0, y)], pen);
                        paint.circle_filled(origin + vec2(x, y), 2.5, color);
                    }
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
        if selected {
            let rect = item.rect;
            let points = if wide {
                [
                    rect.left_top() + vec2(1.0, 8.0),
                    rect.left_bottom() + vec2(1.0, -8.0),
                ]
            } else {
                [
                    rect.left_bottom() + vec2(9.0, -2.0),
                    rect.right_bottom() + vec2(-9.0, -2.0),
                ]
            };
            ui.painter()
                .line_segment(points, Stroke::new(2.0, palette.accent));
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

    fn manual_button(&mut self, ui: &mut Ui) {
        let opening = self.manual_open.is_some();
        let label = if opening { "Opening…" } else { "Manual ↗" };
        if ui
            .add_enabled(!opening, Button::new(label).frame_when_inactive(false))
            .on_hover_text("Open the settings manual in your browser")
            .clicked()
        {
            self.launch_manual(ui.ctx());
        }
    }

    fn footer(&mut self, ctx: &GuiContext, compact: bool) {
        let palette = Palette::for_theme(ctx.theme());
        let corner = TitleBar::corner(ctx);
        egui::TopBottomPanel::bottom("save settings")
            .frame(
                Frame::new()
                    .fill(palette.chrome)
                    .inner_margin(Margin::symmetric(INSET, 12))
                    .corner_radius(CornerRadius {
                        sw: if compact { corner } else { 0 },
                        se: corner,
                        ..CornerRadius::ZERO
                    }),
            )
            .show(ctx, |ui| {
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    ui.max_rect().top() - 12.0,
                    Stroke::new(1.0, palette.separator),
                );
                let pending = self.draft != self.saved
                    || (self.page == Page::Words
                        && (self.word_form.has_text() || self.snippet_form.has_text()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = RichText::new("Save changes").strong();
                    let button = if pending {
                        Button::new(text.color(palette.accent_text)).fill(palette.accent)
                    } else {
                        Button::new(text)
                    }
                    .min_size(vec2(120.0, ROW_HEIGHT));
                    if ui
                        .add_enabled(pending, button)
                        .on_hover_text("Ctrl+Enter")
                        .clicked()
                    {
                        self.save();
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if let Some(notice) = &self.notice
                            && notice.error
                        {
                            ui.label(RichText::new(&notice.text).small().color(palette.error));
                        } else if let Some(error) = &self.manual_error {
                            ui.label(RichText::new(error).small().color(palette.error));
                        } else if pending {
                            help(ui, "Unsaved changes");
                        } else if let Some(notice) = &self.notice {
                            help(ui, &notice.text);
                        }
                    });
                });
            });
    }

    fn general(&mut self, ui: &mut Ui) {
        section(ui, "Recording");
        for target in ShortcutTarget::ALL {
            self.shortcut_row(ui, target);
        }
        help(
            ui,
            "Use the peripheral shortcut for a button that sends a keyboard key.",
        );
        if !self.draft.same_shortcuts(&self.saved) {
            help(
                ui,
                "Restart the dictation daemon after saving a new shortcut.",
            );
        } else {
            self.shortcut_check.show(ui, &self.saved);
        }
        self.microphone_row(ui);
        self.startup_row(ui);
        divider(ui);
        section(ui, "Transcription");
        ui.horizontal(|ui| {
            let label = field_label(ui, "Language");
            let before = self.draft.language;
            ComboBox::from_id_salt("dictation language")
                .width(CONTROL_WIDTH)
                .truncate()
                .selected_text(before.label())
                .show_ui(ui, |ui| {
                    for language in DictationLanguage::ALL {
                        select_option(ui, &mut self.draft.language, language, language.label());
                    }
                })
                .response
                .labelled_by(label.id);
            if !self.draft.language.supports_live() {
                self.draft.live_english = false;
            }
        });
        let english = self.draft.language.is_english();
        ui.horizontal(|ui| {
            let label = field_label(ui, "Dictation mode");
            let live = &mut self.draft.live_english;
            ComboBox::from_id_salt("dictation mode")
                .width(CONTROL_WIDTH)
                .selected_text(if *live { "Live English" } else { "Standard" })
                .show_ui(ui, |ui| {
                    select_option(ui, live, false, "Standard");
                    if self.draft.language.supports_live() {
                        select_option(ui, live, true, "Live English");
                    }
                })
                .response
                .labelled_by(label.id);
        });
        if self.draft.live_english {
            setting_toggle(
                ui,
                "Light cleanup for live dictation",
                &mut self.draft.live_corrections,
            );
            if self.draft.live_corrections {
                help(
                    ui,
                    "Correct simple spoken changes to numbers or times before insertion.",
                );
                setting_toggle(
                    ui,
                    "Insert text at natural pauses",
                    &mut self.draft.auto_insert,
                );
            } else {
                help(
                    ui,
                    "Insert words as you speak in English. Preferred spellings still apply.",
                );
            }
            help(
                ui,
                "Download the model under Models, then restart dictation.",
            );
        } else {
            setting_toggle(
                ui,
                "Insert text at natural pauses",
                &mut self.draft.auto_insert,
            );
            if english {
                match self.draft.language {
                    DictationLanguage::AustralianEnglish => {
                        help(ui, "Uses Wattle when installed, or Cohere Transcribe.");
                    }
                    DictationLanguage::NewZealandEnglish => {
                        help(
                            ui,
                            "Uses QuisperX Medium when installed, or Cohere Transcribe.",
                        );
                    }
                    _ => (),
                }
                self.standard_transcription(ui);
            } else if self.draft.language == DictationLanguage::TaiwanMandarin {
                help(
                    ui,
                    "Writes in Traditional Chinese. Uses Qwen3-ASR when installed, or Cohere Transcribe.",
                );
            } else {
                help(ui, "The Standard model writes in the selected language.");
            }
        }
        if self.draft.language != self.saved.language
            || self.draft.live_english != self.saved.live_english
        {
            help(
                ui,
                "Save your changes and restart dictation to switch language or mode.",
            );
        }

        divider(ui);
        self.sound_controls(ui);
    }

    fn shortcut_row(&mut self, ui: &mut Ui, target: ShortcutTarget) {
        let value = target
            .key(&self.draft)
            .map_or_else(|| "Disabled".into(), shortcuts::label);
        ui.horizontal(|ui| {
            let label = field_label(ui, target.label());
            if ui
                .add_sized(
                    vec2(CONTROL_WIDTH, ROW_HEIGHT),
                    Button::new(value).truncate(),
                )
                .labelled_by(label.id)
                .on_hover_text("Choose a shortcut")
                .clicked()
            {
                self.shortcut_capture = Some(Capture {
                    target,
                    presets: false,
                    error: None,
                });
            }
        });
    }

    fn apply_shortcut(&mut self, value: Option<String>) {
        let Some(capture) = &mut self.shortcut_capture else {
            return;
        };
        if let Some(value) = &value
            && ShortcutTarget::ALL.into_iter().any(|target| {
                target != capture.target
                    && target
                        .key(&self.draft)
                        .is_some_and(|key| value.eq_ignore_ascii_case(key))
            })
        {
            capture.error = Some("Another recording shortcut already uses that key.");
            return;
        }
        match capture.target {
            ShortcutTarget::Hold => {
                if let Some(value) = value {
                    self.draft.hotkey = value;
                }
            }
            ShortcutTarget::Toggle => self.draft.toggle_hotkey = value,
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
                if ui.button("Record a shortcut").clicked() {
                    capture.presets = false;
                    capture.error = None;
                }
            } else {
                ui.label("Press a function key or a combination with Ctrl or Alt.");
                match capture.target {
                    ShortcutTarget::Hold => help(ui, "Use a single key for insertion while held."),
                    ShortcutTarget::Toggle | ShortcutTarget::Peripheral => {
                        help(ui, "Press once to start recording and again to stop.");
                    }
                }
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
                if capture.target != ShortcutTarget::Hold && ui.button("Disable shortcut").clicked()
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
        ui.horizontal(|ui| {
            let label = field_label(ui, "Output style");
            let profile = &mut self.draft.profile;
            ComboBox::from_id_salt("output style")
                .width(CONTROL_WIDTH)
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
        help(
            ui,
            "Clean and Email use the cleanup model from Models when one is downloaded.",
        );
        ui.horizontal(|ui| {
            let label = field_label(ui, "Cleanup context");
            let context = &mut self.draft.cleanup_context;
            ComboBox::from_id_salt("cleanup context")
                .width(CONTROL_WIDTH)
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
            match self.draft.cleanup_context {
                CleanupContext::Off => "Choose how much existing text to use for local cleanup.",
                CleanupContext::LastWord => "Use the word immediately before the cursor.",
                CleanupContext::Nearby => "Use text near the cursor in supported apps.",
                CleanupContext::WholeField => {
                    "Read up to 3,200 characters around the cursor when the field shares text and cursor position with Linux accessibility."
                }
            },
        );
        if self.draft.cleanup_context != CleanupContext::Off {
            help(
                ui,
                "On GNOME, the top-bar menu shows whether the last field shared text context.",
            );
        }
        divider(ui);
        app_style_rows(ui, &mut self.draft.app_styles, self.draft.profile);
    }

    fn sound_controls(&mut self, ui: &mut Ui) {
        section(ui, "Sound");
        setting_toggle(ui, "Recording chimes", &mut self.draft.sounds);
        ui.horizontal(|ui| {
            let label = field_label(ui, "Chime");
            let chimes = &mut self.draft.chime_set;
            ComboBox::from_id_salt("chime set")
                .width(CONTROL_WIDTH)
                .selected_text(chimes.label())
                .show_ui(ui, |ui| {
                    for choice in ChimeSet::ALL {
                        select_option(ui, chimes, choice, choice.label());
                    }
                })
                .response
                .labelled_by(label.id);
        });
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
        ui.horizontal(|ui| {
            const REFRESH_WIDTH: f32 = 76.0;
            let label = field_label(ui, "Microphone");
            let display_name = short_label(selected_name);
            let width = CONTROL_WIDTH - REFRESH_WIDTH - ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(
                vec2(width, ROW_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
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
                        .labelled_by(label.id)
                        .on_hover_text(selected_name);
                },
            );
            let refreshing = self.microphones.refreshing.is_some();
            let refresh = if refreshing { "Wait…" } else { "Refresh" };
            let refresh = Button::new(refresh).min_size(vec2(REFRESH_WIDTH, ROW_HEIGHT));
            if ui.add_enabled(!refreshing, refresh).clicked() {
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
                let button = Button::new(selection_label(label, selected)).min_size(vec2(
                    (ui.max_rect().width() - 2.0 * ui.spacing().item_spacing.x) / 3.0,
                    ROW_HEIGHT,
                ));
                if select_button(ui, button, label, selected).clicked() {
                    self.draft.theme = theme;
                    ui.ctx().set_theme(theme_preference(theme));
                }
            }
        });
        help(ui, "System follows your desktop’s color preference.");

        divider(ui);
        section(ui, "Recording indicator");
        let custom = custom_color(&self.draft.overlay_custom_color);
        let style = match self.draft.overlay_color {
            OverlayColor::Custom => IndicatorStyle::custom(custom),
            color => *INDICATOR_STYLES
                .iter()
                .find(|style| style.color == color)
                .unwrap_or(&INDICATOR_STYLES[0]),
        };
        indicator_preview(ui, style, self.draft.overlay_style);
        ui.add_space(4.0);
        ui.label("Animation");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (animation, label, _) in ANIMATIONS {
                let selected = self.draft.overlay_style == animation;
                let button =
                    Button::new(selection_label(label, selected)).min_size(vec2(66.0, ROW_HEIGHT));
                if select_button(ui, button, label, selected).clicked() {
                    self.draft.overlay_style = animation;
                }
            }
        });
        if let Some((_, _, description)) = ANIMATIONS
            .iter()
            .find(|(animation, _, _)| *animation == self.draft.overlay_style)
        {
            help(ui, description);
        }
        ui.add_space(4.0);
        ui.label("Indicator color");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 7.0;
            ui.spacing_mut().item_spacing.x = 6.0;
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
            let button =
                Button::new(selection_label("Custom", selected)).min_size(vec2(66.0, ROW_HEIGHT));
            if select_button(ui, button, "Custom", selected).clicked() {
                self.draft.overlay_color = OverlayColor::Custom;
            }
            let mut picked = custom;
            let picker = egui::color_picker::color_edit_button_srgba(
                ui,
                &mut picked,
                egui::color_picker::Alpha::Opaque,
            )
            .on_hover_text("Pick a custom color");
            if picker.changed() {
                self.draft.overlay_color = OverlayColor::Custom;
                self.draft.overlay_custom_color =
                    format!("#{:02x}{:02x}{:02x}", picked.r(), picked.g(), picked.b());
            }
        });
        help(
            ui,
            "On GNOME the animation follows your voice. It pauses when desktop animations are off.",
        );
        setting_toggle(
            ui,
            "Show words as they’re inserted",
            &mut self.draft.live_feedback,
        );
    }

    fn words(&mut self, ui: &mut Ui) {
        let editing = self.word_form.editing.is_some();
        let field_label = section(
            ui,
            if editing {
                "Edit preferred spelling"
            } else {
                "Add a preferred spelling"
            },
        );
        let enter = ui.input(|input| input.key_pressed(Key::Enter) && input.modifiers.is_none());
        ui.horizontal(|ui| {
            const ACTION_WIDTH: f32 = 110.0;
            let width = ui.available_width() - ACTION_WIDTH - ui.spacing().item_spacing.x;
            let word = ui
                .add_sized(
                    vec2(width, ROW_HEIGHT),
                    TextEdit::singleline(&mut self.word_form.word)
                        .char_limit(MAX_CUSTOM_WORD_LENGTH)
                        .hint_text("Name, word, or phrase"),
                )
                .labelled_by(field_label.id)
                .on_hover_text("Enter the spelling you want DelphiScribe to use.");
            if std::mem::take(&mut self.focus_word) {
                word.request_focus();
            }
            if word.changed() {
                self.word_form.error = None;
            }
            let label = if editing { "Update word" } else { "Add word" };
            let button = Button::new(label).min_size(vec2(ACTION_WIDTH, ROW_HEIGHT));
            if ui
                .add_enabled(self.word_form.has_text(), button)
                .on_disabled_hover_text("Enter the spelling you want to use.")
                .clicked()
                || (enter && word.lost_focus() && self.word_form.has_text())
            {
                self.add_word();
            }
        });
        help(ui, "Quick add · Super+Shift+D");
        if editing && ui.button("Cancel edit").clicked() {
            self.word_form = WordForm::default();
            self.focus_word = true;
        }
        if let Some(error) = &self.word_form.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }

        divider(ui);
        self.word_rows(ui);
        divider(ui);
        self.snippet_form.show(ui, &mut self.draft);
        divider(ui);
        section(ui, "Suggestions");
        setting_toggle(
            ui,
            "Suggest spellings from cleaned dictation",
            &mut self.draft.suggest_words,
        );
        help(
            ui,
            "Suggestions stay on this device. Review them before adding them to your words.",
        );
        if self.draft.suggest_words {
            self.suggestion_rows(ui);
        }
    }

    fn word_rows(&mut self, ui: &mut Ui) {
        const REMOVE_WIDTH: f32 = 72.0;
        let count = self.draft.custom_words.len();
        section(ui, &format!("Your words ({count})"));
        if count == 0 {
            help(ui, "Add a spelling above to start your list.");
            return;
        }
        help(ui, "Focus a word · Enter to edit · Delete to remove");
        ui.add_space(2.0);
        let palette = Palette::for_theme(ui.ctx().theme());
        let (mut edit, mut remove) = (None, None);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = WORD_ROW_HEIGHT;
            ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
            for (index, entry) in self.draft.custom_words.iter().enumerate() {
                ui.push_id(("word row", &entry.word), |ui| {
                    ui.horizontal(|ui| {
                        let width =
                            ui.available_width() - REMOVE_WIDTH - ui.spacing().item_spacing.x;
                        let selected = self.word_form.editing.as_deref() == Some(&entry.word);
                        let button = Button::selectable(
                            selected,
                            (RichText::new(&entry.word).strong(), egui::Atom::grow()),
                        )
                        .truncate();
                        let row = ui
                            .add_sized(vec2(width, WORD_ROW_HEIGHT), button)
                            .on_hover_text(&entry.word);
                        row.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                true,
                                format!("Edit {}", entry.word),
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
                        let remove_label = format!("Remove {}", entry.word);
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
            let removed = self.draft.custom_words.remove(index);
            self.accepted
                .retain(|suggestion| suggestion != &removed.word);
            if self.word_form.editing.as_deref() == Some(&removed.word) {
                self.word_form = WordForm::default();
            }
            self.focus_word = true;
        }
        if let Some(index) = edit {
            let entry = self.draft.custom_words[index].clone();
            self.word_form = WordForm {
                editing: Some(entry.word.clone()),
                word: entry.word,
                error: None,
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
                ui.separator();
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ROW_HEIGHT),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if ui.button("Dismiss").clicked() {
                            dismiss = Some(suggestion.clone());
                        }
                        if ui.button("Add").clicked() {
                            add = Some(suggestion.clone());
                        }
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.add(egui::Label::new(RichText::new(suggestion).strong()).truncate());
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
        self.footer(ctx, compact);
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Palette::for_theme(ctx.theme()).background)
                    .inner_margin(Margin::symmetric(INSET, 16)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new(self.page.label()).size(28.0).strong());
                ui.add_space(12.0);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .id_salt(self.page.label())
                    .show(ui, |ui| {
                        let palette = Palette::for_theme(ctx.theme());
                        Frame::new()
                            .fill(palette.surface)
                            .stroke(Stroke::new(1.0, palette.separator))
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(16, 14))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                match self.page {
                                    Page::General => self.general(ui),
                                    Page::Appearance => self.appearance(ui),
                                    Page::Words => self.words(ui),
                                    Page::Models => {
                                        self.models.show(ui, &self.saved, &mut self.draft)
                                    }
                                    Page::History => {
                                        self.history.show(ui, &mut self.draft.save_history)
                                    }
                                }
                            });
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
        self.shortcut_modal(ctx);
        self.title_bar.finish(ctx);
    }
}

fn section(ui: &mut Ui, name: &str) -> egui::Response {
    let label = ui.label(RichText::new(name).size(17.0).strong());
    ui.add_space(2.0);
    label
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

fn setting_toggle(ui: &mut Ui, text: &str, value: &mut bool) {
    let palette = Palette::for_theme(ui.ctx().theme());
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), egui::Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, text)
    });
    let track = Rect::from_center_size(
        egui::pos2(rect.right() - 17.0, rect.center().y),
        vec2(34.0, 20.0),
    );
    let painter = ui.painter();
    painter.text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        TextStyle::Body.resolve(ui.style()),
        palette.text,
    );
    painter.rect(
        track,
        10,
        if *value {
            palette.accent
        } else {
            palette.chrome
        },
        Stroke::new(
            1.0,
            if *value {
                palette.accent
            } else {
                palette.border
            },
        ),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(
        egui::pos2(
            if *value {
                track.right() - 10.0
            } else {
                track.left() + 10.0
            },
            track.center().y,
        ),
        6.0,
        if *value {
            palette.accent_text
        } else {
            palette.quiet
        },
    );
    if response.has_focus() || response.hovered() {
        painter.rect_stroke(
            track.expand(2.0),
            12,
            Stroke::new(1.0, palette.accent),
            egui::StrokeKind::Outside,
        );
    }
}

fn field_label(ui: &mut Ui, text: &str) -> egui::Response {
    let label_width = ui.available_width() - CONTROL_WIDTH - ui.spacing().item_spacing.x;
    ui.allocate_ui_with_layout(
        vec2(label_width, ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_width(label_width);
            ui.add(egui::Label::new(text).wrap())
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
    ui.add_space(7.0);
    ui.separator();
    ui.add_space(6.0);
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
    error: Color32,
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
            style.spacing.item_spacing = vec2(8.0, 4.0);
            style.spacing.button_padding = vec2(10.0, 4.0);
            style.spacing.slider_width = 90.0;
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
