//! Debug builds only: save a PNG of the settings window and exit.
//!
//! `DELPHISCRIBE_CAPTURE=/tmp/settings.png` turns it on. Optional:
//! `DELPHISCRIBE_CAPTURE_SIZE=600x520` resizes the window first,
//! `DELPHISCRIBE_CAPTURE_POINTER=780,20` hovers a point, and
//! `DELPHISCRIBE_CAPTURE_MAXIMIZE=1` maximises the window at start.
//!
//! `DELPHISCRIBE_TRACE=1` prints window size, state and pointer position to
//! stderr whenever they change, for checking window behaviour by hand.

use std::{env, path::PathBuf};

use eframe::egui::{self, Context as GuiContext, Pos2, Vec2, ViewportCommand, pos2, vec2};

/// Frames to wait for resizing, fonts and textures to settle.
const SETTLE_FRAMES: u32 = 40;

pub(super) struct Capture {
    path: Option<PathBuf>,
    trace: Option<String>,
    size: Option<Vec2>,
    pointer: Option<Pos2>,
    maximize: bool,
    frames: u32,
    requested: bool,
}

impl Capture {
    pub(super) fn from_env() -> Option<Self> {
        let path = env::var_os("DELPHISCRIBE_CAPTURE").map(PathBuf::from);
        let trace = env::var_os("DELPHISCRIBE_TRACE").map(|_| String::new());
        if path.is_none() && trace.is_none() {
            return None;
        }
        let pair = |name: &str, separator: char| {
            let value = env::var(name).ok()?;
            let (a, b) = value.split_once(separator)?;
            Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?))
        };
        Some(Self {
            path,
            trace,
            size: pair("DELPHISCRIBE_CAPTURE_SIZE", 'x').map(|(w, h)| vec2(w, h)),
            pointer: pair("DELPHISCRIBE_CAPTURE_POINTER", ',').map(|(x, y)| pos2(x, y)),
            maximize: env::var_os("DELPHISCRIBE_CAPTURE_MAXIMIZE").is_some(),
            frames: 0,
            requested: false,
        })
    }

    pub(super) fn raw_input(&self, input: &mut egui::RawInput) {
        if let Some(pointer) = self.pointer {
            input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::PointerMoved(_) | egui::Event::PointerGone
                )
            });
            input.events.push(egui::Event::PointerMoved(pointer));
        }
    }

    pub(super) fn update(&mut self, ctx: &GuiContext) {
        if let Some(last) = &mut self.trace {
            let line = ctx.input(|input| {
                let state = input.viewport();
                format!(
                    "size={:?} maximized={:?} minimized={:?} focused={:?} pointer={:?}",
                    input.screen_rect().size(),
                    state.maximized,
                    state.minimized,
                    state.focused,
                    input.pointer.latest_pos(),
                )
            });
            if *last != line {
                eprintln!("trace {line}");
                *last = line;
            }
        }
        self.frames += 1;
        if self.frames == 1 && self.maximize {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(true));
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        ctx.request_repaint();
        // The compositor may override an early resize with its first configure.
        let sized = self.size.is_none_or(|size| {
            (ctx.screen_rect().size() - size).length() < 1.0 || self.frames > 4 * SETTLE_FRAMES
        });
        if !sized && self.frames % 10 == 1 {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(self.size.unwrap_or_default()));
        }
        if !self.requested && sized && self.frames >= SETTLE_FRAMES {
            self.requested = true;
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [width, height] = image.size;
            let bytes: Vec<u8> = image
                .pixels
                .iter()
                .flat_map(|pixel| pixel.to_array())
                .collect();
            match image::save_buffer(
                &path,
                &bytes,
                width as u32,
                height as u32,
                image::ExtendedColorType::Rgba8,
            ) {
                Ok(()) => eprintln!("Saved {width}x{height} capture to {}", path.display()),
                Err(error) => eprintln!("Couldn’t save capture: {error}"),
            }
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}
