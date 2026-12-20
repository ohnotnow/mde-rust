//! The reading preferences and the file they are kept in.

use std::path::{Path, PathBuf};

use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::themes::UOG_THEME_NAMES;

pub(crate) const DEFAULT_FONT_SIZE: f32 = 16.;
pub(crate) const MIN_FONT_SIZE: f32 = 8.;
pub(crate) const MAX_FONT_SIZE: f32 = 48.;

pub(crate) const FONTS: [&str; 3] = [".SystemUIFont", "Georgia", "Menlo"];
pub(crate) const LINE_HEIGHTS: [f32; 3] = [1.5, 1.8, 2.2];
// What the settings window calls each of `LINE_HEIGHTS`, and the system font.
pub(crate) const LINE_HEIGHT_NAMES: [&str; 3] = ["Normal", "Roomy", "Extra roomy"];
pub(crate) const SYSTEM_FONT_NAME: &str = "System";
pub(crate) const PLACEMENTS: [Placement; 4] = [
    Placement::LastUsed,
    Placement::Centre,
    Placement::LeftHalf,
    Placement::RightHalf,
];
// What the settings window calls each of `PLACEMENTS`, after "New windows open".
pub(crate) const PLACEMENT_NAMES: [&str; 4] = [
    "Where the last one was",
    "In the centre of the screen",
    "On the left half of the screen",
    "On the right half of the screen",
];

/// Where a new document window opens.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Placement {
    #[default]
    LastUsed,
    Centre,
    LeftHalf,
    RightHalf,
}

/// Reading preferences, shared by every window and kept in a small JSON file.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub(crate) font_size: f32,
    pub(crate) font: String,
    pub(crate) line_height: f32,
    // The app Shift-Cmd-E opens the file in, by name or path. None looks for a known editor.
    pub(crate) external_editor: Option<String>,
    // The themes used when the system is in light and in dark appearance, by name.
    pub(crate) light_theme: String,
    pub(crate) dark_theme: String,
    pub(crate) new_windows: Placement,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            font: FONTS[0].into(),
            line_height: LINE_HEIGHTS[0],
            external_editor: None,
            light_theme: UOG_THEME_NAMES[0].into(),
            dark_theme: UOG_THEME_NAMES[1].into(),
            new_windows: Placement::default(),
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub(crate) fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("mde-rust").join("settings.json"))
    }

    /// Where theme files are kept: a folder beside the settings file.
    pub(crate) fn themes_folder() -> Option<PathBuf> {
        Some(Self::path()?.parent()?.join("themes"))
    }

    pub(crate) fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let mut settings = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                eprintln!("mde: ignoring {}: {error}", path.display());
                Self::default()
            }),
            // No file yet is the normal first run.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                eprintln!("mde: could not read {}: {error}", path.display());
                Self::default()
            }
        };
        settings.font_size = settings.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        settings
    }

    fn save(&self) {
        if let Some(path) = Self::path() {
            write_json(&path, self);
        }
    }
}

/// Writes `value` to `path` as JSON, making the folder first. A failure is only reported.
pub(crate) fn write_json(path: &Path, value: &impl Serialize) {
    let text = serde_json::to_string_pretty(value).expect("only plain values are saved");
    let saved = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(path, text));
    if let Err(error) = saved {
        eprintln!("mde: could not save {}: {error}", path.display());
    }
}

pub(crate) fn change(cx: &mut App, f: impl FnOnce(&mut Settings)) {
    let settings = cx.global_mut::<Settings>();
    f(settings);
    settings.save();
    cx.refresh_windows();
}
