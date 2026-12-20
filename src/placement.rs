//! Where a new document window opens.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::settings::{write_json, Placement, Settings};
use crate::Readers;

// How far down and right of the window in front a second document opens.
const CASCADE_STEP: f32 = 25.;
// How long a window has to stay still before its place is saved: a drag reports every step.
pub(crate) const FRAME_SAVE_DELAY: Duration = Duration::from_millis(500);

/// A screen's identifier, one that is still the same after a restart.
fn display_uuid(display: &dyn PlatformDisplay) -> Option<String> {
    display.uuid().ok().map(|uuid| uuid.to_string())
}

/// Where a document window was last left. It is not a setting, so it has a file of its own
/// beside the settings.
#[derive(Serialize, Deserialize)]
pub(crate) struct LastFrame {
    // The window's place, measured from the top left of the screen it was on, and the size
    // of its contents.
    pub(crate) bounds: Bounds<Pixels>,
    display: Option<String>,
}

impl LastFrame {
    fn path() -> Option<PathBuf> {
        Some(Settings::path()?.parent()?.join("window.json"))
    }

    fn load() -> Option<Self> {
        let text = std::fs::read_to_string(Self::path()?).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Where `window` is now, unless it is full screen: that is not somewhere to open the
    /// next one.
    pub(crate) fn of(window: &Window, cx: &App) -> Option<Self> {
        let WindowBounds::Windowed(bounds) = window.window_bounds() else {
            return None;
        };
        Some(Self {
            // The size without the title bar: that is the size a window is opened with.
            bounds: Bounds::new(bounds.origin, window.viewport_size()),
            display: window
                .display(cx)
                .and_then(|display| display_uuid(&*display)),
        })
    }

    pub(crate) fn save(&self) {
        if let Some(path) = Self::path() {
            write_json(&path, self);
        }
    }

    /// The frame and its screen, if that screen is still attached and the frame is on it.
    fn placed(self, cx: &App) -> Option<(Bounds<Pixels>, DisplayId)> {
        let display = match &self.display {
            Some(uuid) => cx
                .displays()
                .into_iter()
                .find(|display| display_uuid(&**display).as_ref() == Some(uuid))?,
            None => cx.primary_display()?,
        };
        display
            .bounds()
            .intersects(&self.bounds)
            .then(|| (self.bounds, display.id()))
    }
}

/// A place a little down and right of the document window in front, with contents of the
/// same size. Left to itself gpui does this from the size of the whole window, so each new
/// window comes out taller by a title bar.
fn cascaded(cx: &mut App) -> Option<(Bounds<Pixels>, DisplayId)> {
    let front = cx.active_window();
    let windows: Vec<_> = cx
        .global::<Readers>()
        .0
        .iter()
        .filter_map(|reader| reader.read(cx).window)
        .collect();
    // The newest document window when the one in front is not a document, such as Settings.
    let window = windows
        .iter()
        .find(|window| Some(**window) == front)
        .or(windows.last())?;
    window
        .update(cx, |_, window, cx| {
            let WindowBounds::Windowed(frame) = window.window_bounds() else {
                return None;
            };
            let display = window.display(cx)?;
            let screen = display.visible_bounds();
            let mut origin = frame.origin + point(px(CASCADE_STEP), px(CASCADE_STEP));
            // Back to the left or the top edge rather than off the screen.
            if origin.x + frame.size.width > screen.right() {
                origin.x = screen.left();
            }
            if origin.y + frame.size.height > screen.bottom() {
                origin.y = screen.top();
            }
            Some((Bounds::new(origin, window.viewport_size()), display.id()))
        })
        .ok()
        .flatten()
}

/// Options for a document window, which opens where the settings say.
pub(crate) fn document_window(cx: &mut App) -> WindowOptions {
    let has_documents = !cx.global::<Readers>().0.is_empty();
    let placed = match cx.global::<Settings>().new_windows {
        // A second document opens beside the one in front, so that it does not hide it.
        Placement::Centre | Placement::LastUsed if has_documents => cascaded(cx),
        // Left to gpui, which centres it.
        Placement::Centre => None,
        Placement::LastUsed => LastFrame::load().and_then(|frame| frame.placed(cx)),
        half @ (Placement::LeftHalf | Placement::RightHalf) => {
            // The screen the window in front is on, or the main one when there is none.
            let display = cx
                .active_window()
                .and_then(|window| {
                    window
                        .update(cx, |_, window, cx| window.display(cx))
                        .ok()
                        .flatten()
                })
                .or_else(|| cx.primary_display());
            display.map(|display| {
                // The screen without the menu bar and the Dock.
                let mut area = display.visible_bounds();
                area.size.width *= 0.5;
                if half == Placement::RightHalf {
                    area.origin.x += area.size.width;
                }
                (area, display.id())
            })
        }
    };
    WindowOptions {
        window_bounds: placed.map(|(bounds, _)| WindowBounds::Windowed(bounds)),
        display_id: placed.map(|(_, display)| display),
        ..Default::default()
    }
}
