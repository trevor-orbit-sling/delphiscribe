//! Shared pieces of the settings window: the type scale, grouped cards, rows
//! that stack when the window is narrow, switches and segmented choices.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Button, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Layout, Margin,
    Rangef, Rect, Response, RichText, Sense, Stroke, TextStyle, TextWrapMode, Ui, UiBuilder,
    WidgetText, pos2, vec2,
};

use super::{CONTROL_WIDTH, Palette, ROW_HEIGHT};

/// Widest the settings column grows on a large window.
pub(super) const CONTENT_WIDTH: f32 = 720.0;
/// Below this card width a row puts its control under its label.
const STACK_WIDTH: f32 = 400.0;
const CARD_PAD: i8 = 16;
const SEMIBOLD: &str = "semibold";
const INTER: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-SemiBold.ttf");

/// Inter for text, with a semibold cut for titles, headings and primary actions.
pub(super) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [("Inter", INTER), ("Inter SemiBold", INTER_SEMIBOLD)] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(egui::FontData::from_static(bytes)));
    }
    let fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let family = |first: &str| {
        let mut names = vec![first.to_owned()];
        names.extend(fallbacks.iter().cloned());
        names
    };
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), family("Inter SemiBold"));
    fonts
        .families
        .insert(FontFamily::Proportional, family("Inter"));
    ctx.set_fonts(fonts);
}

pub(super) fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

/// Semibold text at the body size, for names inside a row.
pub(super) fn heavy(text: impl Into<String>) -> RichText {
    RichText::new(text).font(semibold(15.0))
}

/// Whether a card this wide stacks each control under its label.
pub(super) fn stacks(width: f32) -> bool {
    width < STACK_WIDTH
}

/// The page title and one line saying what the page is for.
pub(super) fn page_header(ui: &mut Ui, title: &str, summary: &str) {
    let palette = Palette::for_theme(ui.ctx().theme());
    ui.label(RichText::new(title).font(semibold(24.0)));
    ui.add(
        egui::Label::new(RichText::new(summary).size(14.0).color(palette.quiet))
            .wrap_mode(TextWrapMode::Wrap),
    );
    ui.add_space(2.0);
}

/// A group heading on the canvas.
pub(super) fn section(ui: &mut Ui, name: &str) -> Response {
    ui.label(RichText::new(name).font(semibold(15.0)))
}

/// A group heading with an optional count and a trailing action.
pub(super) fn group_header<R>(
    ui: &mut Ui,
    title: &str,
    count: Option<usize>,
    action: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.add_space(18.0);
    let result = ui
        .allocate_ui_with_layout(
            vec2(ui.available_width(), 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(2.0);
                section(ui, title);
                if let Some(count) = count {
                    help(ui, &count.to_string());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().interact_size.y = 28.0;
                    action(ui)
                })
                .inner
            },
        )
        .inner;
    ui.add_space(2.0);
    result
}

/// A heading and the card of rows it names.
pub(super) fn group<R>(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui) -> R) -> R {
    group_header(ui, title, None, |_| ());
    card(ui, body)
}

fn card_range() -> egui::Id {
    egui::Id::new("settings card range")
}

/// One surface that holds related rows. Use [`divider`] between rows.
pub(super) fn card<R>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> R) -> R {
    let palette = Palette::for_theme(ui.ctx().theme());
    let result = Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.separator))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(CARD_PAD, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let range = ui.max_rect().x_range().expand(f32::from(CARD_PAD));
            ui.data_mut(|data| data.insert_temp(card_range(), [range.min, range.max]));
            body(ui)
        })
        .inner;
    ui.data_mut(|data| data.remove_temp::<[f32; 2]>(card_range()));
    result
}

/// A hairline between rows. Inside a card it runs from edge to edge.
pub(super) fn divider(ui: &mut Ui) {
    let palette = Palette::for_theme(ui.ctx().theme());
    ui.add_space(4.0);
    let range = ui
        .data(|data| data.get_temp::<[f32; 2]>(card_range()))
        .map_or_else(
            || ui.max_rect().x_range(),
            |[min, max]| Rangef::new(min, max),
        );
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .hline(range, line.center().y, Stroke::new(1.0, palette.separator));
    ui.add_space(4.0);
}

/// Supporting text under a label or at the foot of a card.
pub(super) fn help(ui: &mut Ui, text: &str) {
    quiet_label(ui, text);
}

/// Keep the outcome and recovery instructions readable at compact widths.
pub(super) fn error_notice(ui: &mut Ui, message: &str) {
    let palette = Palette::for_theme(ui.ctx().theme());
    let (title, detail) = message.split_once(". ").unwrap_or((message, ""));
    Frame::new()
        .fill(palette.surface)
        .stroke(Stroke::new(1.0, palette.error.gamma_multiply(0.75)))
        .shadow(egui::Shadow {
            offset: [0, 0],
            blur: 6,
            spread: 1,
            color: palette.error.gamma_multiply(0.18),
        })
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.add(egui::Label::new(heavy(title).color(palette.error)).wrap());
                if !detail.is_empty() {
                    help(ui, detail);
                }
            });
        });
}

/// Supporting text that names the control after it.
pub(super) fn quiet_label(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).small().weak()).wrap_mode(TextWrapMode::Wrap))
}

/// A quiet line under a card.
pub(super) fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.horizontal_top(|ui| {
        ui.add_space(2.0);
        help(ui, text);
    });
}

/// A warning about the row above it, such as a key another app already uses.
/// A small amber mark keeps it from reading as ordinary help text.
pub(super) fn row_warning(ui: &mut Ui, text: &str) {
    let palette = Palette::for_theme(ui.ctx().theme());
    ui.add_space(2.0);
    ui.horizontal_top(|ui| {
        let (mark, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
        ui.painter()
            .circle_filled(mark.center() + vec2(0.0, 0.5), 3.5, palette.warning);
        ui.add(
            egui::Label::new(RichText::new(text).small().color(palette.warning_text))
                .wrap_mode(TextWrapMode::Wrap),
        );
    });
    ui.add_space(4.0);
}

/// What a list shows before it has anything in it, with one way forward.
pub(super) fn empty_state(ui: &mut Ui, title: &str, body: &str, action: Option<&str>) -> bool {
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(18.0);
        ui.label(heavy(title));
        help(ui, body);
        if let Some(action) = action {
            ui.add_space(8.0);
            let button = primary(ui, action);
            clicked = ui.add(button).clicked();
        }
        ui.add_space(18.0);
    });
    clicked
}

/// The filled button for the main action of a form or bar.
pub(super) fn primary(ui: &Ui, text: &str) -> Button<'static> {
    let palette = Palette::for_theme(ui.ctx().theme());
    let label = RichText::new(text.to_owned())
        .font(semibold(14.0))
        .color(palette.accent_text);
    Button::new(label).fill(palette.accent)
}

fn galley(ui: &Ui, text: RichText, style: TextStyle, width: f32) -> Arc<Galley> {
    WidgetText::from(text).into_galley(ui, Some(TextWrapMode::Wrap), width, style)
}

struct RowText {
    title: Arc<Galley>,
    note: Option<Arc<Galley>>,
}

impl RowText {
    const GAP: f32 = 1.0;

    fn new(ui: &Ui, label: &str, description: Option<&str>, width: f32) -> Self {
        let palette = Palette::for_theme(ui.ctx().theme());
        Self {
            title: galley(
                ui,
                RichText::new(label).color(palette.text),
                TextStyle::Body,
                width,
            ),
            note: description.filter(|text| !text.is_empty()).map(|text| {
                galley(
                    ui,
                    RichText::new(text).small().color(palette.quiet),
                    TextStyle::Small,
                    width,
                )
            }),
        }
    }

    fn height(&self) -> f32 {
        self.title.size().y
            + self
                .note
                .as_ref()
                .map_or(0.0, |note| Self::GAP + note.size().y)
    }

    /// Places the label and its description, centred on `middle`.
    fn put(self, ui: &mut Ui, left: f32, middle: f32) -> Response {
        let mut top = middle - self.height() / 2.0;
        let size = self.title.size();
        let label = ui.put(
            Rect::from_min_size(pos2(left, top), size),
            egui::Label::new(self.title),
        );
        top += size.y + Self::GAP;
        if let Some(note) = self.note {
            ui.put(
                Rect::from_min_size(pos2(left, top), note.size()),
                egui::Label::new(note),
            );
        }
        label
    }
}

/// A setting: its label and optional description on the left and its control
/// on the right. In a narrow card the control sits under the label at full
/// width. The control gets the width to fill and the label to be named by.
pub(super) fn field<R>(
    ui: &mut Ui,
    label: &str,
    description: Option<&str>,
    control: impl FnOnce(&mut Ui, f32, egui::Id) -> R,
) -> R {
    let available = ui.available_width();
    if stacks(available) {
        let text = RowText::new(ui, label, description, available);
        let origin = ui.cursor().min;
        let height = text.height();
        let label = text.put(ui, origin.x, origin.y + height / 2.0);
        ui.allocate_rect(
            Rect::from_min_size(origin, vec2(available, height + 2.0)),
            Sense::hover(),
        );
        return ui
            .allocate_ui_with_layout(
                vec2(available, ROW_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| control(ui, available, label.id),
            )
            .inner;
    }
    let text = RowText::new(ui, label, description, available - CONTROL_WIDTH - 12.0);
    let origin = ui.cursor().min;
    let row = Rect::from_min_size(origin, vec2(available, text.height().max(ROW_HEIGHT)));
    let label = text.put(ui, row.left(), row.center().y);
    let slot = Rect::from_center_size(
        pos2(row.right() - CONTROL_WIDTH / 2.0, row.center().y),
        vec2(CONTROL_WIDTH, ROW_HEIGHT),
    );
    let result = ui
        .scope_builder(
            UiBuilder::new()
                .max_rect(slot)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| control(ui, CONTROL_WIDTH, label.id),
        )
        .inner;
    ui.allocate_rect(row, Sense::hover());
    result
}

const SWITCH: egui::Vec2 = vec2(36.0, 20.0);

fn paint_switch(ui: &Ui, track: Rect, on: bool, highlight: bool) {
    let palette = Palette::for_theme(ui.ctx().theme());
    let painter = ui.painter();
    let (fill, edge, knob) = if on {
        (palette.accent, palette.accent, palette.accent_text)
    } else {
        (palette.background, palette.border, palette.quiet)
    };
    painter.rect(
        track,
        10,
        fill,
        Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
    let travel = ui.ctx().animate_bool_with_time(
        ui.id()
            .with(("switch", track.min.x as i32, track.min.y as i32)),
        on,
        0.1,
    );
    painter.circle_filled(
        pos2(
            egui::lerp((track.left() + 10.0)..=(track.right() - 10.0), travel),
            track.center().y,
        ),
        6.0,
        knob,
    );
    if highlight {
        painter.rect_stroke(
            track.expand(2.0),
            12,
            Stroke::new(1.0, palette.accent),
            egui::StrokeKind::Outside,
        );
    }
}

/// A switch on its own, for a list row. `name` is what a screen reader hears.
pub(super) fn switch(ui: &mut Ui, value: &mut bool, name: &str) -> Response {
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(SWITCH.x + 4.0, ROW_HEIGHT.min(28.0)), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, name)
    });
    paint_switch(
        ui,
        Rect::from_center_size(rect.center(), SWITCH),
        *value,
        response.has_focus() || response.hovered(),
    );
    response
}

/// A whole row that flips one setting, with the switch on the trailing edge.
pub(super) fn setting_toggle(ui: &mut Ui, text: &str, value: &mut bool) -> Response {
    toggle_row(ui, text, None, value)
}

pub(super) fn toggle_row(
    ui: &mut Ui,
    text: &str,
    description: Option<&str>,
    value: &mut bool,
) -> Response {
    let available = ui.available_width();
    let copy = RowText::new(ui, text, description, available - SWITCH.x - 20.0);
    let (rect, mut response) = ui.allocate_exact_size(
        vec2(available, copy.height().max(ROW_HEIGHT)),
        Sense::click(),
    );
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, text)
    });
    let painter = ui.painter();
    let mut top = rect.center().y - copy.height() / 2.0;
    let title_height = copy.title.size().y;
    painter.galley(pos2(rect.left(), top), copy.title, Color32::PLACEHOLDER);
    top += title_height + RowText::GAP;
    if let Some(note) = copy.note {
        painter.galley(pos2(rect.left(), top), note, Color32::PLACEHOLDER);
    }
    paint_switch(
        ui,
        Rect::from_center_size(
            pos2(rect.right() - SWITCH.x / 2.0 - 2.0, rect.center().y),
            SWITCH,
        ),
        *value,
        response.has_focus() || response.hovered(),
    );
    response
}

pub(super) fn selection_label(label: &str, selected: bool) -> RichText {
    let label = RichText::new(label);
    if selected {
        label.font(semibold(14.0))
    } else {
        label
    }
}

/// Adds a button that reports itself as one choice of a set.
pub(super) fn select_button(
    ui: &mut Ui,
    button: Button<'_>,
    label: &str,
    selected: bool,
) -> Response {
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

/// A row of joined choices where exactly one is selected.
pub(super) fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    width: f32,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    let palette = Palette::for_theme(ui.ctx().theme());
    let before = *value;
    const PAD: f32 = 3.0;
    let cell = vec2(
        ((width - 2.0 * PAD) / options.len() as f32).floor(),
        ROW_HEIGHT - 2.0 * PAD,
    );
    let (track, _) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
    ui.painter().rect(
        track,
        8,
        palette.background,
        Stroke::new(1.0, palette.separator),
        egui::StrokeKind::Inside,
    );
    for (index, (option, label)) in options.iter().enumerate() {
        let selected = *value == *option;
        let rect = Rect::from_min_size(track.min + vec2(PAD + cell.x * index as f32, PAD), cell);
        let response = ui
            .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                ui.spacing_mut().interact_size.y = cell.y;
                ui.spacing_mut().button_padding = vec2(2.0, 0.0);
                let visuals = ui.visuals_mut();
                visuals.selection.stroke = Stroke::NONE;
                for state in [&mut visuals.widgets.hovered, &mut visuals.widgets.active] {
                    state.bg_stroke = Stroke::NONE;
                    state.corner_radius = CornerRadius::same(5);
                }
                visuals.widgets.inactive.corner_radius = CornerRadius::same(5);
                let text = selection_label(label, selected).color(if selected {
                    palette.text
                } else {
                    palette.quiet
                });
                let button = Button::selectable(selected, text).truncate().min_size(cell);
                select_button(ui, button, label, selected)
            })
            .inner;
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                5,
                Stroke::new(1.0, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            *value = *option;
        }
    }
    *value != before
}

/// Gives the text fields inside `ui` a border that stands out from the card.
pub(super) fn field_borders(ui: &mut Ui) {
    let palette = Palette::for_theme(ui.ctx().theme());
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_stack_only_in_narrow_cards() {
        // The smallest window leaves a card about 330 points wide.
        assert!(stacks(330.0));
        assert!(!stacks(STACK_WIDTH));
        assert!(!stacks(CONTENT_WIDTH));
    }
}
