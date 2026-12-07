//! The branded title bar of the settings window.
//!
//! One design on every system. macOS keeps its native traffic lights on the
//! left of a transparent title bar that our bar draws behind. Linux and
//! Windows get an undecorated window, so this module also draws minimise,
//! maximise and close on the right, moves the window by its bar, and resizes
//! it from its edges and corners.

use eframe::egui::{
    self, Align2, Color32, Context as GuiContext, CornerRadius, CursorIcon, FontId, Id, LayerId,
    Order, PointerButton, Pos2, Rect, ResizeDirection, Sense, Stroke, StrokeKind, TextureHandle,
    Ui, ViewportBuilder, ViewportCommand, WidgetInfo, WidgetType, emath::GuiRounding as _, pos2,
    vec2,
};

use super::Palette;

/// macOS draws its own traffic lights; elsewhere the app draws the window frame.
const NATIVE_CONTROLS: bool = cfg!(target_os = "macos");
/// Linux windows get rounded corners through a transparent surface, like GTK
/// and libadwaita windows. Windows keeps square corners.
const ROUNDED: bool = cfg!(all(unix, not(target_os = "macos")));
const CORNER: u8 = 12;
/// macOS keeps its standard 28 point title bar so the traffic lights stay centred.
pub(super) const HEIGHT: f32 = if NATIVE_CONTROLS { 28.0 } else { 40.0 };
/// Space for the macOS traffic lights.
const CONTROLS_INSET: f32 = 78.0;
const BUTTON: egui::Vec2 = vec2(36.0, 28.0);
const BUTTON_GAP: f32 = 4.0;
const EDGE_PADDING: f32 = 6.0;
/// Width of the resize band along each edge.
const RESIZE_BAND: f32 = 5.0;
/// How far a corner grip reaches along each edge.
const RESIZE_CORNER: f32 = 16.0;
const CLOSE_HOVER: Color32 = Color32::from_rgb(196, 43, 28);
const CLOSE_PRESSED: Color32 = Color32::from_rgb(200, 64, 51);

/// Applies the platform window frame to the settings viewport.
pub(super) fn viewport(builder: ViewportBuilder) -> ViewportBuilder {
    if NATIVE_CONTROLS {
        builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
    } else {
        builder.with_decorations(false).with_transparent(ROUNDED)
    }
}

/// The surface behind the panels. Transparent, so rounded corners show the desktop.
pub(super) fn clear_color() -> [f32; 4] {
    [0.0; 4]
}

#[derive(Clone, Copy)]
enum Control {
    Minimize,
    Maximize,
    Close,
}

pub(super) struct TitleBar {
    resize: Option<ResizeDirection>,
    rect: Rect,
    #[cfg(debug_assertions)]
    capture: Option<super::capture::Capture>,
}

impl TitleBar {
    pub(super) fn new() -> Self {
        Self {
            resize: None,
            rect: Rect::NOTHING,
            #[cfg(debug_assertions)]
            capture: super::capture::Capture::from_env(),
        }
    }

    /// Turns a primary press on the window edge into a compositor resize, before
    /// any widget under the pointer sees it.
    pub(super) fn raw_input(&mut self, input: &mut egui::RawInput) {
        #[cfg(debug_assertions)]
        if let Some(capture) = &mut self.capture {
            capture.raw_input(input);
        }
        let Some(screen) = input.screen_rect else {
            return;
        };
        if !frame_is_ours(input.viewports.get(&input.viewport_id)) {
            return;
        }
        input.events.retain(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                ..
            } => match resize_direction(screen, *pos) {
                Some(direction) => {
                    self.resize = Some(direction);
                    false
                }
                None => true,
            },
            _ => true,
        });
    }

    /// Corner radius for panels that touch the window's outer corners.
    pub(super) fn corner(ctx: &GuiContext) -> u8 {
        if ROUNDED && !ctx.input(|input| filled_screen(input.viewport())) {
            CORNER
        } else {
            0
        }
    }

    pub(super) fn show(&mut self, ctx: &GuiContext, mark: &TextureHandle, page: &str) {
        if let Some(direction) = self.resize.take() {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
        #[cfg(debug_assertions)]
        if let Some(capture) = &mut self.capture {
            capture.update(ctx);
        }
        let palette = Palette::for_theme(ctx.theme());
        let radius = Self::corner(ctx);
        let panel = egui::TopBottomPanel::top("title bar")
            .exact_height(HEIGHT)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(palette.chrome)
                    .corner_radius(CornerRadius {
                        nw: radius,
                        ne: radius,
                        sw: 0,
                        se: 0,
                    }),
            )
            .show(ctx, |ui| bar(ui, &palette, mark, page));
        self.rect = panel.response.rect;
    }

    /// Draws the window buttons, outline and resize cursor. Call after every other
    /// panel so the buttons come last in keyboard order, as in native windows.
    pub(super) fn finish(&self, ctx: &GuiContext) {
        if !NATIVE_CONTROLS {
            controls(ctx, self.rect);
        }
        let (screen, hover, state) = ctx.input(|input| {
            (
                input.screen_rect(),
                input.pointer.hover_pos(),
                input.viewport().clone(),
            )
        });
        if !frame_is_ours(Some(&state)) {
            return;
        }
        let palette = Palette::for_theme(ctx.theme());
        ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("window outline")))
            .rect_stroke(
                screen,
                Self::corner(ctx),
                Stroke::new(1.0, outline(&palette, ctx.theme())),
                StrokeKind::Inside,
            );
        if ctx.dragged_id().is_none()
            && let Some(direction) = hover.and_then(|pos| resize_direction(screen, pos))
        {
            ctx.set_cursor_icon(resize_cursor(direction));
        }
    }
}

fn bar(ui: &mut Ui, palette: &Palette, mark: &TextureHandle, page: &str) {
    let rect = ui.max_rect();
    let (maximized, focused, fullscreen) = ui.input(|input| {
        let state = input.viewport();
        (
            state.maximized.unwrap_or(false),
            state.focused.unwrap_or(true),
            state.fullscreen.unwrap_or(false),
        )
    });
    // Not focusable: the bar is a pointer target, like a native title bar.
    let background = ui.interact(rect, Id::new("title bar drag"), Sense::CLICK | Sense::DRAG);
    if background.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if background.double_clicked_by(PointerButton::Primary) {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }

    let right = if NATIVE_CONTROLS {
        rect.right() - EDGE_PADDING
    } else {
        controls_left(rect) - 8.0
    };

    let left = rect.left()
        + if NATIVE_CONTROLS && !fullscreen {
            CONTROLS_INSET
        } else {
            14.0
        };
    let text = if focused { palette.text } else { palette.quiet };
    let painter = ui.painter_at(rect.with_max_x(right));
    let size = if NATIVE_CONTROLS { 16.0 } else { 20.0 };
    let font = FontId::proportional(if NATIVE_CONTROLS { 13.0 } else { 14.0 });
    let logo = Rect::from_center_size(pos2(left + size / 2.0, rect.center().y), vec2(size, size));
    let tint = if focused {
        Color32::WHITE
    } else {
        Color32::from_white_alpha(170)
    };
    painter.image(
        mark.id(),
        logo,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        tint,
    );
    let name = painter.text(
        pos2(logo.right() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        "DelphiScribe",
        font.clone(),
        text,
    );
    let divider = name.right() + 10.0;
    painter.line_segment(
        [
            pos2(divider, rect.center().y - 7.0),
            pos2(divider, rect.center().y + 7.0),
        ],
        Stroke::new(1.0, palette.separator),
    );
    let title_left = divider + 10.0;
    let width = (right - title_left).max(0.0);
    let galley = ui.fonts(|fonts| {
        let mut job =
            egui::text::LayoutJob::simple_singleline(page.to_owned(), font, palette.quiet);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        fonts.layout_job(job)
    });
    painter.galley(
        pos2(title_left, rect.center().y - galley.size().y / 2.0),
        galley,
        palette.quiet,
    );
}

/// Left edge of the minimise, maximise and close buttons.
fn controls_left(bar: Rect) -> f32 {
    bar.right() - EDGE_PADDING - 3.0 * BUTTON.x - 2.0 * BUTTON_GAP
}

fn controls(ctx: &GuiContext, bar: Rect) {
    let (maximized, focused) = ctx.input(|input| {
        let state = input.viewport();
        (
            state.maximized.unwrap_or(false),
            state.focused.unwrap_or(true),
        )
    });
    let palette = Palette::for_theme(ctx.theme());
    egui::Area::new(Id::new("window controls"))
        .order(Order::Middle)
        .fixed_pos(pos2(controls_left(bar), bar.top()))
        .movable(false)
        .show(ctx, |ui| {
            let mut right = bar.right() - EDGE_PADDING;
            for control in [Control::Close, Control::Maximize, Control::Minimize] {
                let tile = Rect::from_x_y_ranges(right - BUTTON.x..=right, bar.y_range());
                // The outermost button reaches the screen edge for a maximised window.
                let hit = if matches!(control, Control::Close) {
                    tile.with_max_x(bar.right())
                } else {
                    tile.with_min_x(tile.left() - BUTTON_GAP)
                };
                control_button(ui, &palette, control, tile, hit, maximized, focused);
                right -= BUTTON.x + BUTTON_GAP;
            }
        });
}

fn control_button(
    ui: &mut Ui,
    palette: &Palette,
    control: Control,
    tile: Rect,
    hit: Rect,
    maximized: bool,
    focused: bool,
) {
    let label = match control {
        Control::Minimize => "Minimise",
        Control::Maximize if maximized => "Restore",
        Control::Maximize => "Maximise",
        Control::Close => "Close",
    };
    let response = ui
        .interact(hit, Id::new(("window control", label)), Sense::click())
        .on_hover_text(label);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let pressed = response.is_pointer_button_down_on();
    let hovered = response.hovered() || pressed;
    let close = matches!(control, Control::Close);
    let fill = match (close, hovered, pressed) {
        (true, _, true) => CLOSE_PRESSED,
        (true, true, false) => CLOSE_HOVER,
        (false, _, true) => palette.text.gamma_multiply(0.16),
        (false, true, false) => palette.text.gamma_multiply(0.09),
        (_, false, _) => Color32::TRANSPARENT,
    };
    let visual = Rect::from_center_size(tile.center(), BUTTON);
    let painter = ui.painter();
    painter.rect_filled(visual, 6, fill);
    if response.has_focus() {
        painter.rect_stroke(
            visual,
            6,
            Stroke::new(1.5, palette.accent),
            StrokeKind::Inside,
        );
    }
    let color = if close && hovered {
        Color32::WHITE
    } else if focused || hovered {
        palette.text
    } else {
        palette.quiet
    };
    glyph(painter, control, maximized, visual.center(), color);

    if response.clicked() {
        ui.ctx().send_viewport_cmd(match control {
            Control::Minimize => ViewportCommand::Minimized(true),
            Control::Maximize => ViewportCommand::Maximized(!maximized),
            Control::Close => ViewportCommand::Close,
        });
    }
}

/// Thin line glyphs on a 10 point grid, snapped to physical pixels.
fn glyph(painter: &egui::Painter, control: Control, maximized: bool, center: Pos2, color: Color32) {
    let pixel = painter.pixels_per_point().recip();
    let stroke = Stroke::new(pixel.max(1.0), color);
    let ppp = painter.pixels_per_point();
    let snap = |pos: Pos2| pos.round_to_pixel_center(ppp);
    let half = 5.0;
    match control {
        Control::Minimize => {
            painter.line_segment(
                [
                    snap(center + vec2(-half, 0.0)),
                    snap(center + vec2(half, 0.0)),
                ],
                stroke,
            );
        }
        Control::Maximize if maximized => {
            let front = Rect::from_min_max(
                snap(center + vec2(-half, -half + 2.0)),
                snap(center + vec2(half - 2.0, half)),
            );
            painter.rect_stroke(front, 1, stroke, StrokeKind::Middle);
            let back = [
                snap(center + vec2(-half + 2.0, -half + 2.0)),
                snap(center + vec2(-half + 2.0, -half)),
                snap(center + vec2(half, -half)),
                snap(center + vec2(half, half - 2.0)),
                snap(center + vec2(half - 2.0, half - 2.0)),
            ];
            painter.add(egui::Shape::line(back.to_vec(), stroke));
        }
        Control::Maximize => {
            let square = Rect::from_min_max(
                snap(center + vec2(-half, -half)),
                snap(center + vec2(half, half)),
            );
            painter.rect_stroke(square, 1, stroke, StrokeKind::Middle);
        }
        Control::Close => {
            let stroke = Stroke::new(stroke.width * 1.15, color);
            painter.line_segment(
                [center + vec2(-half, -half), center + vec2(half, half)],
                stroke,
            );
            painter.line_segment(
                [center + vec2(-half, half), center + vec2(half, -half)],
                stroke,
            );
        }
    }
}

/// Whether the app draws this window's frame and its resize edges.
fn frame_is_ours(state: Option<&egui::ViewportInfo>) -> bool {
    !NATIVE_CONTROLS && !state.is_some_and(filled_screen)
}

fn filled_screen(state: &egui::ViewportInfo) -> bool {
    state.maximized.unwrap_or(false) || state.fullscreen.unwrap_or(false)
}

fn outline(palette: &Palette, theme: egui::Theme) -> Color32 {
    match theme {
        egui::Theme::Dark => {
            Color32::from_black_alpha(150).blend(palette.separator.gamma_multiply(0.6))
        }
        egui::Theme::Light => palette.border.gamma_multiply(0.45),
    }
}

fn resize_direction(screen: Rect, pos: Pos2) -> Option<ResizeDirection> {
    if !screen.contains(pos) {
        return None;
    }
    let near = |distance: f32| distance < RESIZE_BAND;
    let corner = |distance: f32| distance < RESIZE_CORNER;
    let (left, right) = (pos.x - screen.left(), screen.right() - pos.x);
    let (top, bottom) = (pos.y - screen.top(), screen.bottom() - pos.y);
    let north = near(top) || (corner(top) && (near(left) || near(right)));
    let south = near(bottom) || (corner(bottom) && (near(left) || near(right)));
    let west = near(left) || (corner(left) && (near(top) || near(bottom)));
    let east = near(right) || (corner(right) && (near(top) || near(bottom)));
    Some(match (north, south, west, east) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (true, _, _, true) => ResizeDirection::NorthEast,
        (_, true, true, _) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::North,
        (_, true, ..) => ResizeDirection::South,
        (_, _, true, _) => ResizeDirection::West,
        (_, _, _, true) => ResizeDirection::East,
        _ => return None,
    })
}

fn resize_cursor(direction: ResizeDirection) -> CursorIcon {
    match direction {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one frame of a bare window holding only the title bar, the way
    /// `Preferences` drives it, and returns the commands sent to the window.
    #[cfg(not(target_os = "macos"))]
    struct Harness {
        ctx: GuiContext,
        bar: TitleBar,
        mark: TextureHandle,
        time: f64,
        maximized: bool,
    }

    #[cfg(not(target_os = "macos"))]
    impl Harness {
        const SIZE: egui::Vec2 = vec2(800.0, 600.0);

        fn new() -> Self {
            let ctx = GuiContext::default();
            let mark = ctx.load_texture(
                "mark",
                egui::ColorImage::filled([4, 4], Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            let mut harness = Self {
                ctx,
                bar: TitleBar::new(),
                mark,
                time: 0.0,
                maximized: false,
            };
            harness.frame(Vec::new());
            harness
        }

        fn input(&mut self, events: Vec<egui::Event>) -> egui::RawInput {
            self.time += 0.05;
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Self::SIZE)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            input.viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    maximized: Some(self.maximized),
                    focused: Some(true),
                    ..Default::default()
                },
            );
            self.bar.raw_input(&mut input);
            input
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (Vec<ViewportCommand>, CursorIcon) {
            let input = self.input(events);
            let output = self.ctx.run(input, |ctx| {
                self.bar.show(ctx, &self.mark, "General settings");
                egui::CentralPanel::default().show(ctx, |_| {});
                self.bar.finish(ctx);
            });
            let commands = output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .map(|viewport| viewport.commands.clone())
                .unwrap_or_default();
            (commands, output.platform_output.cursor_icon)
        }

        fn button(pos: Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }
        }

        /// Hover, press and release at one point; returns every command sent.
        fn click(&mut self, pos: Pos2) -> Vec<ViewportCommand> {
            let mut sent = self.frame(vec![egui::Event::PointerMoved(pos)]).0;
            sent.extend(self.frame(vec![Self::button(pos, true)]).0);
            sent.extend(self.frame(vec![Self::button(pos, false)]).0);
            sent.extend(self.frame(Vec::new()).0);
            sent
        }

        fn control(index: f32) -> Pos2 {
            pos2(
                Self::SIZE.x - EDGE_PADDING - BUTTON.x / 2.0 - index * (BUTTON.x + BUTTON_GAP),
                HEIGHT / 2.0,
            )
        }
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn window_buttons_minimise_maximise_restore_and_close() {
        let mut window = Harness::new();
        assert!(
            window
                .click(Harness::control(2.0))
                .contains(&ViewportCommand::Minimized(true))
        );
        assert!(
            window
                .click(Harness::control(1.0))
                .contains(&ViewportCommand::Maximized(true))
        );
        window.maximized = true;
        assert!(
            window
                .click(Harness::control(1.0))
                .contains(&ViewportCommand::Maximized(false))
        );
        assert!(
            window
                .click(Harness::control(0.0))
                .contains(&ViewportCommand::Close)
        );
        // A maximised window's close button reaches the screen corner.
        assert!(
            window
                .click(pos2(Harness::SIZE.x - 1.0, 1.0))
                .contains(&ViewportCommand::Close)
        );
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn bar_drags_the_window_and_double_click_maximises() {
        let mut window = Harness::new();
        let grip = pos2(400.0, HEIGHT / 2.0);
        let mut sent = window.click(grip);
        sent.extend(window.click(grip));
        assert!(sent.contains(&ViewportCommand::Maximized(true)), "{sent:?}");
        assert!(!sent.contains(&ViewportCommand::StartDrag));

        window.time += 1.0;
        let mut sent = window.frame(vec![egui::Event::PointerMoved(grip)]).0;
        sent.extend(window.frame(vec![Harness::button(grip, true)]).0);
        for step in 1..=4 {
            let pos = grip + vec2(6.0 * step as f32, 3.0 * step as f32);
            sent.extend(window.frame(vec![egui::Event::PointerMoved(pos)]).0);
        }
        let drags = sent
            .iter()
            .filter(|command| **command == ViewportCommand::StartDrag)
            .count();
        assert_eq!(drags, 1, "{sent:?}");
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn edges_resize_with_matching_cursor_unless_maximised() {
        let mut window = Harness::new();
        let edge = pos2(Harness::SIZE.x - 2.0, 300.0);
        let (_, cursor) = window.frame(vec![egui::Event::PointerMoved(edge)]);
        assert_eq!(cursor, CursorIcon::ResizeEast);
        let (sent, _) = window.frame(vec![Harness::button(edge, true)]);
        assert_eq!(
            sent,
            vec![ViewportCommand::BeginResize(ResizeDirection::East)]
        );
        window.frame(vec![Harness::button(edge, false)]);

        let corner = pos2(1.0, Harness::SIZE.y - 1.0);
        window.frame(vec![egui::Event::PointerMoved(corner)]);
        let (sent, cursor) = window.frame(vec![Harness::button(corner, true)]);
        assert_eq!(
            sent,
            vec![ViewportCommand::BeginResize(ResizeDirection::SouthWest)]
        );
        assert_eq!(cursor, CursorIcon::ResizeSouthWest);
        window.frame(vec![Harness::button(corner, false)]);

        // A press on the top edge resizes instead of starting a window drag.
        let top = pos2(400.0, 1.0);
        window.frame(vec![egui::Event::PointerMoved(top)]);
        let (sent, _) = window.frame(vec![Harness::button(top, true)]);
        assert_eq!(
            sent,
            vec![ViewportCommand::BeginResize(ResizeDirection::North)]
        );
        window.frame(vec![Harness::button(top, false)]);

        window.maximized = true;
        let (_, cursor) = window.frame(vec![egui::Event::PointerMoved(edge)]);
        assert_ne!(cursor, CursorIcon::ResizeEast);
        let (sent, _) = window.frame(vec![Harness::button(edge, true)]);
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn tab_reaches_page_content_before_window_buttons() {
        let mut window = Harness::new();
        let mut focused = Vec::new();
        for _ in 0..3 {
            let input = window.input(vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            let mut page = None;
            let _ = window.ctx.run(input, |ctx| {
                window.bar.show(ctx, &window.mark, "General settings");
                egui::CentralPanel::default().show(ctx, |ui| page = Some(ui.button("Page").id));
                window.bar.finish(ctx);
            });
            focused.push((window.ctx.memory(|memory| memory.focused()), page));
        }
        let (first, page) = focused[0];
        assert_eq!(first, page, "{focused:?}");
        assert_ne!(focused[1].0, page, "{focused:?}");
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn window_buttons_are_named_for_screen_readers() {
        let mut window = Harness::new();
        window.ctx.enable_accesskit();
        window.frame(Vec::new());
        let input = window.input(Vec::new());
        let output = window.ctx.run(input, |ctx| {
            window.bar.show(ctx, &window.mark, "General settings");
            window.bar.finish(ctx);
        });
        let update = output
            .platform_output
            .accesskit_update
            .expect("accesskit tree");
        let names: Vec<_> = update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect();
        for name in ["Close", "Maximise", "Minimise"] {
            assert!(names.iter().any(|label| label == name), "{names:?}");
        }
    }

    #[test]
    fn finds_resize_edges_and_corners() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let at = |x, y| resize_direction(screen, pos2(x, y));
        assert_eq!(at(400.0, 300.0), None);
        assert_eq!(at(400.0, 1.0), Some(ResizeDirection::North));
        assert_eq!(at(400.0, 598.0), Some(ResizeDirection::South));
        assert_eq!(at(2.0, 300.0), Some(ResizeDirection::West));
        assert_eq!(at(797.0, 300.0), Some(ResizeDirection::East));
        assert_eq!(at(1.0, 1.0), Some(ResizeDirection::NorthWest));
        assert_eq!(at(790.0, 2.0), Some(ResizeDirection::NorthEast));
        assert_eq!(at(798.0, 12.0), Some(ResizeDirection::NorthEast));
        assert_eq!(at(10.0, 598.0), Some(ResizeDirection::SouthWest));
        assert_eq!(at(799.0, 590.0), Some(ResizeDirection::SouthEast));
        assert_eq!(at(900.0, 300.0), None);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn corner_grips_stay_clear_of_the_close_button() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let close = Rect::from_center_size(
            pos2(800.0 - EDGE_PADDING - BUTTON.x / 2.0, HEIGHT / 2.0),
            BUTTON,
        );
        for (x, y) in [
            (close.right() - 0.5, close.top() + 0.5),
            (close.right() - 0.5, close.bottom() - 0.5),
            (close.center().x, close.top() + 0.5),
        ] {
            assert_eq!(resize_direction(screen, pos2(x, y)), None, "{x},{y}");
        }
    }
}
