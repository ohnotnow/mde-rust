use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime};

use futures::{channel::mpsc, StreamExt};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::input::{Editor, EditorState, Escape, Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::text::{
    MarkdownExtensions, RangeHighlight, RenderedText, TextView, TextViewState, TextViewStyle,
};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, IconName, Theme, ThemeMode, ThemeRegistry, ThemeSet,
    WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

mod recent;
mod update;
mod zed_theme;

use recent::Recent;

actions!(
    reader,
    [
        ZoomIn,
        ZoomOut,
        ZoomReset,
        NextFont,
        NextLineHeight,
        Open,
        ClearRecent,
        ToggleEditor,
        OpenExternally,
        Save,
        Find,
        FindNext,
        FindPrevious,
        OpenSettings,
        About,
        CheckForUpdates,
        CloseWindow,
        Quit
    ]
);

/// Opens one of the recent documents: the Open Recent menu holds one of these for each.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = reader, no_json)]
struct OpenRecent {
    path: PathBuf,
}

const DEFAULT_FONT_SIZE: f32 = 16.;
const MIN_FONT_SIZE: f32 = 8.;
const MAX_FONT_SIZE: f32 = 48.;
// Code blocks default to a fixed 13px, so size them from the body text instead.
const CODE_SCALE: f32 = 0.875;
const FONTS: [&str; 3] = [".SystemUIFont", "Georgia", "Menlo"];
const LINE_HEIGHTS: [f32; 3] = [1.5, 1.8, 2.2];
// What the settings window calls each of `LINE_HEIGHTS`, and the system font.
const LINE_HEIGHT_NAMES: [&str; 3] = ["Normal", "Roomy", "Extra roomy"];
const SYSTEM_FONT_NAME: &str = "System";
const PLACEMENTS: [Placement; 4] = [
    Placement::LastUsed,
    Placement::Centre,
    Placement::LeftHalf,
    Placement::RightHalf,
];
// What the settings window calls each of `PLACEMENTS`, after "New windows open".
const PLACEMENT_NAMES: [&str; 4] = [
    "Where the last one was",
    "In the centre of the screen",
    "On the left half of the screen",
    "On the right half of the screen",
];
// Editors looked for, in this order, when the settings name none. These are macOS bundle
// identifiers, the names apps are registered under.
const KNOWN_EDITORS: [&str; 9] = [
    "com.microsoft.VSCode",
    "com.todesktop.230313mzl4w4u92", // Cursor
    "dev.zed.Zed",
    "com.sublimetext.4",
    "com.barebones.bbedit",
    "com.panic.Nova",
    "org.vim.MacVim",
    "com.macromates.TextMate",
    // Part of macOS, so there is always somewhere to send the file.
    "com.apple.TextEdit",
];
// Find stops counting here: past this, more highlights only slow the window down.
const MAX_MATCHES: usize = 1000;
// The app's own themes, which it starts with: University of Glasgow colours, light and dark.
const UOG_THEMES: &str = include_str!("../themes/uog.json");
const UOG_THEME_NAMES: [&str; 2] = ["uog light", "uog dark"];
/// Every theme file built into the app, as the theme registry reads it, with the names of
/// the themes in it: the app's own pair, then the themes that come with Zed.
static BUNDLED_THEMES: LazyLock<Vec<(String, Vec<String>)>> = LazyLock::new(|| {
    let zed = zed_theme::BUNDLED.iter().map(|file| {
        let file = serde_json::from_str(file).expect("a built-in Zed theme is JSON");
        zed_theme::convert(&file).to_string()
    });
    std::iter::once(UOG_THEMES.to_string())
        .chain(zed)
        .map(|file| {
            let themes = serde_json::from_str::<ThemeSet>(&file)
                .expect("a built-in theme can be read")
                .themes;
            let names = themes.iter().map(|theme| theme.name.to_string()).collect();
            (file, names)
        })
        .collect()
});
// How often an open document is checked for changes on disk.
const RELOAD_INTERVAL: Duration = Duration::from_millis(500);
// How far down and right of the window in front a second document opens.
const CASCADE_STEP: f32 = 25.;
// How long a window has to stay still before its place is saved: a drag reports every step.
const FRAME_SAVE_DELAY: Duration = Duration::from_millis(500);

/// Where a new document window opens.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
enum Placement {
    #[default]
    LastUsed,
    Centre,
    LeftHalf,
    RightHalf,
}

/// Reading preferences, shared by every window and kept in a small JSON file.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    font_size: f32,
    font: String,
    line_height: f32,
    // The app Shift-Cmd-E opens the file in, by name or path. None looks for a known editor.
    external_editor: Option<String>,
    // The themes used when the system is in light and in dark appearance, by name.
    light_theme: String,
    dark_theme: String,
    new_windows: Placement,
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
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("mde-rust").join("settings.json"))
    }

    /// Where theme files are kept: a folder beside the settings file.
    fn themes_folder() -> Option<PathBuf> {
        Some(Self::path()?.parent()?.join("themes"))
    }

    fn load() -> Self {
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
fn write_json(path: &Path, value: &impl Serialize) {
    let text = serde_json::to_string_pretty(value).expect("only plain values are saved");
    let saved = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(path, text));
    if let Err(error) = saved {
        eprintln!("mde: could not save {}: {error}", path.display());
    }
}

impl Global for Recent {}

/// The file the recent documents are kept in, beside the settings.
fn recent_path() -> Option<PathBuf> {
    Some(Settings::path()?.parent()?.join("recent.json"))
}

/// The recent documents as they were last saved, or none if that cannot be read.
fn load_recent() -> Recent {
    recent_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Changes the list of recent documents. If `f` says it changed, the list is saved and the
/// menu that shows it is built again.
fn change_recent(cx: &mut App, f: impl FnOnce(&mut Recent) -> bool) {
    if !f(cx.global_mut::<Recent>()) {
        return;
    }
    if let Some(path) = recent_path() {
        write_json(&path, cx.global::<Recent>());
    }
    cx.set_menus(menus(cx.global::<Recent>()));
}

/// A screen's identifier, one that is still the same after a restart.
fn display_uuid(display: &dyn PlatformDisplay) -> Option<String> {
    display.uuid().ok().map(|uuid| uuid.to_string())
}

/// Where a document window was last left. It is not a setting, so it has a file of its own
/// beside the settings.
#[derive(Serialize, Deserialize)]
struct LastFrame {
    // The window's place, measured from the top left of the screen it was on, and the size
    // of its contents.
    bounds: Bounds<Pixels>,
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
    fn of(window: &Window, cx: &App) -> Option<Self> {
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

    fn save(&self) {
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
fn document_window(cx: &mut App) -> WindowOptions {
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

/// Loads the themes in the `themes` folder beside the settings file, and loads them again
/// whenever a file there changes.
fn watch_themes(cx: &mut App) {
    cx.observe_global::<ThemeRegistry>(apply_themes).detach();
    let watching =
        Settings::themes_folder().map(|folder| ThemeRegistry::watch_dir(folder, cx, apply_themes));
    if !matches!(watching, Some(Ok(()))) {
        eprintln!("mde: could not watch the themes folder, using the built-in themes");
        apply_themes(cx);
    }
}

/// Puts the light and dark themes named in the settings into use. A name that matches no
/// theme leaves the built-in theme for that appearance in place.
fn apply_themes(cx: &mut App) {
    let known = |cx: &App, name: &str| ThemeRegistry::global(cx).themes().contains_key(name);
    for (file, names) in BUNDLED_THEMES.iter() {
        if names.iter().any(|name| !known(cx, name)) {
            // A theme of the same name in the themes folder is kept in preference to this one.
            ThemeRegistry::global_mut(cx)
                .load_themes_from_str(file)
                .expect("the built-in themes are valid");
        }
    }
    assert!(
        UOG_THEME_NAMES.iter().all(|name| known(cx, name)),
        "the built-in themes have the names the app looks for"
    );

    let registry = ThemeRegistry::global(cx);
    for failed in registry.failed_files() {
        eprintln!(
            "mde: ignoring theme file {}: {}",
            failed.path.display(),
            failed.message
        );
    }
    let settings = cx.global::<Settings>();
    let wanted = [
        (UOG_THEME_NAMES[0], ThemeMode::Light),
        (UOG_THEME_NAMES[1], ThemeMode::Dark),
        (settings.light_theme.as_str(), ThemeMode::Light),
        (settings.dark_theme.as_str(), ThemeMode::Dark),
    ];
    let themes: Vec<_> = wanted
        .into_iter()
        .filter_map(|(name, mode)| {
            let Some(theme) = registry.themes().get(name) else {
                eprintln!("mde: no theme called {name:?}, using the built-in one");
                return None;
            };
            // A theme is used for the appearance the settings give it, whichever it was
            // made for: that is how one theme can be kept on in both.
            let mut theme = (**theme).clone();
            theme.mode = mode;
            Some(std::rc::Rc::new(theme))
        })
        .collect();
    Theme::update(cx, |theme| {
        for config in &themes {
            theme.apply_config(config);
        }
    });
    // Each theme has just been applied in turn: this settles on the one the system calls for.
    Theme::sync_system_appearance(None, cx);
}

/// Copies a theme file into the themes folder, where the watcher picks it up. Returns a
/// sentence for the user either way.
fn import_theme(path: &Path) -> Result<String, String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or("That is not a file")?;
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("Could not read {name}: {error}"))?;
    // A Zed theme has the same outline, so it has to be recognised before parsing. It is
    // kept in this app's format.
    let text = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(json) if zed_theme::is_zed(&json) => {
            serde_json::to_string_pretty(&zed_theme::convert(&json)).expect("JSON can be written")
        }
        _ => text,
    };
    let themes = serde_json::from_str::<ThemeSet>(&text)
        .map_err(|error| format!("{name} is not a theme this app can read: {error}"))?
        .themes;
    if themes.is_empty() {
        return Err(format!("{name} has no themes in it"));
    }
    let folder = Settings::themes_folder().ok_or("There is nowhere to keep themes")?;
    let target = folder.join(&name);
    if target.exists() {
        return Err(format!("A theme file called {name} has already been added"));
    }
    std::fs::create_dir_all(&folder)
        .and_then(|_| std::fs::write(&target, text))
        .map_err(|error| format!("Could not add {name}: {error}"))?;
    let names: Vec<_> = themes.iter().map(|theme| theme.name.to_string()).collect();
    Ok(format!("Added {}", names.join(", ")))
}

/// The theme files that have been added, each with the names of the themes it holds.
fn added_themes(cx: &App) -> Vec<(PathBuf, Vec<String>)> {
    let registry = ThemeRegistry::global(cx);
    let mut files = std::collections::BTreeMap::<PathBuf, Vec<String>>::new();
    for theme in registry.sorted_themes() {
        if let Some(file) = registry.theme_path(&theme.name) {
            files
                .entry(file.to_path_buf())
                .or_default()
                .push(theme.name.to_string());
        }
    }
    files.into_iter().collect()
}

/// Deletes an added theme file, whose themes are `names`. The watcher then drops them from
/// the lists. A setting that used one of them goes back to the app's own theme, unless a
/// built-in theme has the same name and takes its place. Returns a sentence for the user
/// either way.
fn remove_theme(file: &Path, names: &[String], cx: &mut App) -> Result<String, String> {
    let listed = names.join(", ");
    std::fs::remove_file(file).map_err(|error| format!("Could not remove {listed}: {error}"))?;
    let gone = |name: &String| {
        names.contains(name)
            && !BUNDLED_THEMES
                .iter()
                .any(|(_, built_in)| built_in.contains(name))
    };
    let settings = cx.global::<Settings>();
    let (light, dark) = (gone(&settings.light_theme), gone(&settings.dark_theme));
    if light || dark {
        let own = Settings::default();
        change(cx, |settings| {
            if light {
                settings.light_theme = own.light_theme;
            }
            if dark {
                settings.dark_theme = own.dark_theme;
            }
        });
        apply_themes(cx);
    }
    Ok(format!("Removed {listed}"))
}

fn change(cx: &mut App, f: impl FnOnce(&mut Settings)) {
    let settings = cx.global_mut::<Settings>();
    f(settings);
    settings.save();
    cx.refresh_windows();
}

/// The option after `current`, wrapping round; the first if `current` is not one of them.
fn next<'a, T: PartialEq>(options: &'a [T], current: &T) -> &'a T {
    let index = options
        .iter()
        .position(|option| option == current)
        .map_or(0, |index| (index + 1) % options.len());
    &options[index]
}

/// Hands `path` to a separate editor through macOS's `open` command: the app named in the
/// settings, or failing that the first of `KNOWN_EDITORS` that is installed.
fn open_in_external_editor(path: &Path, chosen: Option<&str>) -> Result<(), String> {
    let open = |flag: &str, app: &str| {
        std::process::Command::new("open")
            .args([flag, app])
            .arg(path)
            .output()
            .map_err(|error| format!("Could not run open: {error}"))
    };
    if let Some(app) = chosen {
        let output = open("-a", app)?;
        if output.status.success() {
            return Ok(());
        }
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Could not open {app}: {}", reason.trim()));
    }
    for id in KNOWN_EDITORS {
        if open("-b", id)?.status.success() {
            return Ok(());
        }
    }
    Err("Could not find an editor to open the file in".into())
}

/// One window's document. A window with no path yet shows the empty state.
struct Reader {
    window: Option<AnyWindowHandle>,
    path: Option<PathBuf>,
    // The document as last read from, or saved to, disk.
    source: SharedString,
    // When the file on disk was last changed, as of the last load or save.
    modified: Option<SystemTime>,
    // Built once per window: a fresh set each render would re-parse the document.
    extensions: MarkdownExtensions,
    // The rendered document. It is kept between frames so find can search and scroll it.
    view: Entity<TextViewState>,
    // Some while the find bar is showing under the viewer.
    find: Option<Finding>,
    // Some while the editor is showing in place of the viewer.
    editing: Option<Editing>,
    // Holds the keyboard while the discard warning shows, so no key can reach the text.
    warning_focus: FocusHandle,
    // Waiting to save where the window is. A newer one replaces it, which cancels it.
    frame_save: Option<Task<()>>,
}

/// The find bar for one window's document.
struct Finding {
    input: Entity<InputState>,
    // Where the search text occurs in the rendered document.
    matches: Vec<Range<usize>>,
    // The match that Return moves on from.
    current: usize,
    // The search text and document the matches belong to, so neither is searched twice.
    searched: Option<(SharedString, RenderedText)>,
    _events: Subscription,
}

/// Every place `query` occurs in `text`, up to `MAX_MATCHES`. Upper and lower case are
/// treated as the same for unaccented letters only.
fn find_matches(text: &str, query: &str) -> Vec<Range<usize>> {
    let (text, query) = (text.as_bytes(), query.as_bytes());
    let mut matches = Vec::new();
    let mut start = 0;
    while !query.is_empty() && start + query.len() <= text.len() && matches.len() < MAX_MATCHES {
        let end = start + query.len();
        if text[start..end].eq_ignore_ascii_case(query) {
            matches.push(start..end);
            start = end;
        } else {
            start += 1;
        }
    }
    matches
}

/// The quick-fix editor for one window's document.
struct Editing {
    state: Entity<EditorState>,
    // There are edits that have not been saved.
    dirty: bool,
    // Cmd-S has been pressed, and nothing has changed since.
    saved: bool,
    // The file changed on disk while there were unsaved edits.
    changed_on_disk: bool,
    // Esc was pressed with unsaved edits: a second Esc discards them.
    confirming_discard: bool,
    save_error: Option<String>,
    _changes: Subscription,
}

/// Images load from disk only, relative to the document's folder. Anything else is
/// refused, so opening a document never makes a network request.
fn image_source(base: Option<&url::Url>, uri: &str) -> ImageSource {
    let local = base
        .and_then(|base| base.join(uri).ok())
        .filter(|url| url.scheme() == "file")
        .and_then(|url| url.to_file_path().ok());
    match local {
        Some(path) => path.into(),
        None => ImageSource::Custom(Arc::new(|_, _| {
            Some(Err(ImageCacheError::Asset(
                "only local images are shown".into(),
            )))
        })),
    }
}

impl Reader {
    fn new(cx: &mut Context<Self>) -> Self {
        let view = cx.new(|cx| TextViewState::markdown("", cx));
        // The document is parsed in the background, so find looks again once that lands.
        cx.observe(&view, |reader, _, cx| reader.refresh_find(cx))
            .detach();
        Self {
            view,
            find: None,
            window: None,
            path: None,
            source: SharedString::default(),
            modified: None,
            // YAML front-matter is shown as a code block above the body.
            extensions: MarkdownExtensions::default().frontmatter(),
            editing: None,
            warning_focus: cx.focus_handle(),
            frame_save: None,
        }
    }

    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "MDE".into())
    }

    /// Reads the document from disk, noting its modification time for `reload_if_changed`.
    fn load(&mut self, cx: &mut Context<Self>) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        // Time first, then contents: a write landing in between shows up as a newer time
        // on the next check, so it is never missed.
        let modified = std::fs::metadata(path)?.modified()?;
        self.source = std::fs::read_to_string(path)?.into();
        self.modified = Some(modified);
        self.show_source(cx);
        Ok(())
    }

    /// Hands the current text to the viewer.
    fn show_source(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        self.view.update(cx, |view, cx| view.set_text(&source, cx));
    }

    /// Loads the document, showing the reason in its place if it cannot be read.
    fn load_or_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Err(error) = self.load(cx) else {
            return true;
        };
        if let Some(path) = &self.path {
            self.source = format!("# Could not open file\n\n{}\n\n{error}", path.display()).into();
            self.show_source(cx);
        }
        false
    }

    fn reload_if_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        // A file that is briefly missing is left alone: editors often replace a file as
        // they save it.
        let Ok(modified) = std::fs::metadata(&path).and_then(|file| file.modified()) else {
            return;
        };
        if Some(modified) == self.modified {
            return;
        }
        match self.editing.as_mut() {
            // Unsaved edits are never replaced: the status strip says the file changed.
            Some(editing) if editing.dirty => {
                if !editing.changed_on_disk {
                    editing.changed_on_disk = true;
                    cx.notify();
                }
            }
            Some(editing) => {
                // What is about to be shown came from outside, not from a save made here.
                editing.saved = false;
                let state = editing.state.clone();
                if self.load(cx).is_ok() {
                    let source = self.source.clone();
                    state.update(cx, |state, cx| state.set_value(source, window, cx));
                    cx.notify();
                }
            }
            None => {
                if self.load(cx).is_ok() {
                    eprintln!("mde: reloaded {}", path.display());
                    cx.notify();
                }
            }
        }
    }

    /// Swaps the viewer for an editor on the same file.
    fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.path.is_none() || self.editing.is_some() {
            return;
        }
        cx.notify();
        self.find = None;
        self.view
            .update(cx, |view, cx| view.clear_range_highlights(cx));
        // Edit what is on disk now.
        if !self.load_or_explain(cx) {
            return;
        }
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .soft_wrap(true)
                .default_value(self.source.clone())
        });
        let changes = cx.subscribe(&state, |reader: &mut Reader, _, event: &InputEvent, cx| {
            if let (InputEvent::Change, Some(editing)) = (event, reader.editing.as_mut()) {
                editing.dirty = true;
                editing.saved = false;
                cx.notify();
            }
        });
        state.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some(Editing {
            state,
            dirty: false,
            saved: false,
            changed_on_disk: false,
            confirming_discard: false,
            save_error: None,
            _changes: changes,
        });
    }

    /// Cmd-E: into the editor from the viewer, and back out again as Esc would. While the
    /// discard warning shows it counts as any other key, and dismisses the warning.
    fn toggle_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editing {
            None => self.start_editing(window, cx),
            Some(editing) if editing.confirming_discard => self.keep_editing(window, cx),
            Some(_) => self.request_stop_editing(window, cx),
        }
    }

    /// Cmd-F: shows the find bar under the viewer, or returns the keyboard to it.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.path.is_none() || self.editing.is_some() {
            return;
        }
        if self.find.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let events = cx.subscribe(&input, |reader: &mut Reader, _, event: &InputEvent, cx| {
                match event {
                    InputEvent::Change => reader.refresh_find(cx),
                    // Return moves to the next match, Shift-Return to the one before.
                    InputEvent::PressEnter { shift, .. } => reader.step_find(!shift, cx),
                    _ => {}
                }
            });
            self.find = Some(Finding {
                input,
                matches: Vec::new(),
                current: 0,
                searched: None,
                _events: events,
            });
            cx.notify();
        }
        if let Some(find) = &self.find {
            find.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Searches again if the search text or the document has changed since the last search.
    fn refresh_find(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let searching = (
            find.input.read(cx).value(),
            self.view.read(cx).rendered_text(),
        );
        if find.searched.as_ref() == Some(&searching) {
            return;
        }
        // Only new search text moves the view: a file reloading under the bar does not.
        let new_query = find.searched.as_ref().map(|searched| &searched.0) != Some(&searching.0);
        find.matches = find_matches(searching.1.as_str(), &searching.0);
        find.current = if new_query {
            0
        } else {
            find.current.min(find.matches.len().saturating_sub(1))
        };
        find.searched = Some(searching);
        self.show_matches(new_query, cx);
    }

    /// Moves to the next match, or the one before, wrapping round at either end.
    fn step_find(&mut self, forwards: bool, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let count = find.matches.len();
        if count == 0 {
            return;
        }
        find.current = (find.current + if forwards { 1 } else { count - 1 }) % count;
        self.show_matches(true, cx);
    }

    /// Paints every match, the current one more strongly, and optionally scrolls to it.
    fn show_matches(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let colour = cx.theme().warning;
        let highlights: Vec<_> = find
            .matches
            .iter()
            .enumerate()
            .map(|(index, range)| {
                let strength = if index == find.current { 0.75 } else { 0.3 };
                RangeHighlight::new(range.clone(), colour.opacity(strength))
            })
            .collect();
        let target = find.matches.get(find.current).filter(|_| reveal).cloned();
        self.view.update(cx, |view, cx| {
            if let Err(error) = view.set_range_highlights(highlights, cx) {
                eprintln!("mde: could not highlight matches: {error}");
            }
            if let Some(range) = target {
                if let Err(error) = view.reveal_range(range, cx) {
                    eprintln!("mde: could not scroll to match: {error}");
                }
            }
        });
        cx.notify();
    }

    /// Esc: hides the find bar and its highlights, and returns the keyboard to the document.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            return;
        }
        self.view.update(cx, |view, cx| {
            view.clear_range_highlights(cx);
            view.focus_handle().clone().focus(window, cx);
        });
        cx.notify();
    }

    /// The bar under the viewer: the search text and how many matches there are.
    fn find_bar(&self, find: &Finding, font_size: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let count = find.matches.len();
        let summary = if find.input.read(cx).value().is_empty() {
            String::new()
        } else if count == 0 {
            "No matches".into()
        } else if count == MAX_MATCHES {
            format!("{} of {count} or more", find.current + 1)
        } else {
            format!("{} of {count}", find.current + 1)
        };
        div()
            .flex()
            .items_center()
            .gap_4()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_size(px(font_size))
            // The search box uses Esc itself first and passes it on when it has no use for it.
            .on_action(cx.listener(|reader, _: &Escape, window, cx| reader.close_find(window, cx)))
            .child(
                div()
                    .flex_1()
                    .child(Input::new(&find.input).text_size(px(font_size))),
            )
            .child(summary)
    }

    /// Shift-Cmd-E: opens the file in a separate editor, leaving this window as it is.
    fn open_externally(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let chosen = cx.global::<Settings>().external_editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            // Starting another app can take a moment, so it is kept off the drawing thread.
            let opened = cx
                .background_executor()
                .spawn(async move { open_in_external_editor(&path, chosen.as_deref()) })
                .await;
            if let Err(message) = opened {
                eprintln!("mde: {message}");
                // Fails only if the window has closed, when there is nowhere to show it.
                cx.update(|window, cx| {
                    window.push_notification(Notification::error(message).autohide(false), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Returns to the viewer, dropping any unsaved edits.
    fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        self.load_or_explain(cx);
        cx.notify();
    }

    /// Esc in the editor: back to the viewer, but with unsaved edits it first raises the
    /// discard warning and moves the keyboard to it.
    fn request_stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        if editing.dirty {
            editing.confirming_discard = true;
            self.warning_focus.focus(window, cx);
            cx.notify();
        } else {
            self.stop_editing(cx);
        }
    }

    /// Dismisses the discard warning and hands the keyboard back to the editor.
    fn keep_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.as_mut() else {
            return;
        };
        editing.confirming_discard = false;
        let state = editing.state.clone();
        state.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Writes the editor's text to the file and stays in the editor.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(editing)) = (self.path.clone(), self.editing.as_mut()) else {
            return;
        };
        if editing.dirty {
            let text = editing.state.read(cx).value();
            match std::fs::write(&path, text.as_str()) {
                Ok(()) => {
                    self.source = text;
                    // Noted so the watcher does not report this save as an outside change.
                    self.modified = std::fs::metadata(&path)
                        .and_then(|file| file.modified())
                        .ok();
                    editing.dirty = false;
                    editing.changed_on_disk = false;
                    editing.save_error = None;
                }
                Err(error) => editing.save_error = Some(error.to_string()),
            }
        }
        // With nothing to write, the file is still as saved as it can be.
        editing.saved = !editing.dirty;
        self.keep_editing(window, cx);
    }

    /// False, with the discard warning raised, if closing now would lose unsaved edits.
    fn can_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = self.editing.as_ref().is_some_and(|editing| editing.dirty);
        if unsaved {
            self.request_stop_editing(window, cx);
        }
        !unsaved
    }

    /// The bar under the editor: the file's state, or a warning that needs an answer.
    fn status_strip(&self, editing: &Editing, cx: &mut Context<Self>) -> impl IntoElement {
        let (message, alert): (SharedString, bool) = if editing.confirming_discard {
            (
                "Unsaved changes: Esc again to discard, any other key to keep editing".into(),
                true,
            )
        } else if let Some(error) = &editing.save_error {
            (format!("Could not save: {error}").into(), true)
        } else if editing.changed_on_disk {
            (
                "File changed on disk: \u{2318}S overwrites it, Esc Esc discards your edits".into(),
                true,
            )
        } else if editing.dirty {
            ("Unsaved changes".into(), false)
        } else if editing.saved {
            ("Saved".into(), false)
        } else {
            // Just opened, or reloaded: there is nothing to report.
            ("".into(), false)
        };
        let theme = cx.theme();
        let (border, warning, warning_foreground) =
            (theme.border, theme.warning, theme.warning_foreground);

        div()
            .flex()
            .justify_between()
            .gap_4()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(border)
            .when(alert, |strip| {
                strip.bg(warning).text_color(warning_foreground)
            })
            .track_focus(&self.warning_focus)
            .on_key_down(cx.listener(|reader, event: &KeyDownEvent, window, cx| {
                let confirming = reader
                    .editing
                    .as_ref()
                    .is_some_and(|editing| editing.confirming_discard);
                if !confirming {
                    return;
                }
                if event.keystroke.key == "escape" {
                    reader.stop_editing(cx);
                } else {
                    reader.keep_editing(window, cx);
                }
                // Whichever key it was, it has done its job: it must not reach the text.
                cx.stop_propagation();
            }))
            .child(self.title())
            .child(message)
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title(&self.title());
        let settings = cx.global::<Settings>();
        let (font_size, font, line_height) = (
            settings.font_size,
            settings.font.clone(),
            settings.line_height,
        );

        // A click back into the text also dismisses the discard warning.
        let warning_focused = self.warning_focus.is_focused(window);
        if let Some(editing) = self.editing.as_mut() {
            editing.confirming_discard &= warning_focused;
        }
        if let Some(editing) = &self.editing {
            return drop_target(cx)
                .text_size(px(font_size))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        // The editor uses Esc itself first (search, popups) and passes it
                        // on only when it has nothing left to dismiss.
                        .on_action(cx.listener(|reader, _: &Escape, window, cx| {
                            reader.request_stop_editing(window, cx)
                        }))
                        .child(
                            Editor::new(&editing.state)
                                .bordered(false)
                                .h(relative(1.))
                                .text_size(px(font_size)),
                        ),
                )
                .child(self.status_strip(editing, cx));
        }

        let page = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .p_6()
            .text_size(px(font_size))
            .font_family(font)
            .line_height(relative(line_height));

        let window_content = drop_target(cx);
        if self.path.is_none() {
            return window_content.child(page.child(
                "No document open. Choose Open from the File menu, or drop a Markdown file on \
                 this window.",
            ));
        }

        let base = self
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .and_then(|folder| url::Url::from_directory_path(folder).ok());

        let find_bar = self
            .find
            .as_ref()
            .map(|find| self.find_bar(find, font_size, cx));
        window_content
            .child(
                page.child(
                    TextView::new(&self.view)
                        .markdown_extensions(self.extensions.clone())
                        .image_source(move |uri| image_source(base.as_ref(), uri.as_ref()))
                        .style(TextViewStyle {
                            code_block: StyleRefinement::default()
                                .text_size(px(font_size * CODE_SCALE)),
                            ..Default::default()
                        })
                        .scrollable(true),
                ),
            )
            .children(find_bar)
    }
}

/// What fills a document window. Files dropped on it are opened as they would be from
/// Finder, and its edge lights up while a file is held over it.
fn drop_target(cx: &App) -> Div {
    let lit = cx.theme().ring;
    div()
        .size_full()
        .flex()
        .flex_col()
        .border_4()
        .border_color(gpui_kit::transparent_black())
        .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(lit))
        .on_drop(|dropped: &ExternalPaths, _, cx| {
            let paths = dropped.paths().to_vec();
            // The window is mid-update here, and opening may need to update it.
            cx.defer(move |cx| {
                for path in paths.into_iter().filter(|path| path.is_file()) {
                    open_path(path, cx);
                }
            });
        })
}

type Choices = SelectState<SearchableVec<String>>;

/// The settings window. Each list shows the current setting and changes it when picked.
struct SettingsView {
    font: Entity<Choices>,
    line_height: Entity<Choices>,
    light_theme: Entity<Choices>,
    dark_theme: Entity<Choices>,
    new_windows: Entity<Choices>,
    _subscriptions: Vec<Subscription>,
}

/// The settings window, if it is open, so a second one is never opened.
#[derive(Default)]
struct SettingsWindow(Option<AnyWindowHandle>);

impl Global for SettingsWindow {}

/// The names of every loaded theme, with those made for dark appearance first if `dark`,
/// and those made for light first if not.
fn theme_names(dark: bool, cx: &App) -> Vec<String> {
    let mut themes = ThemeRegistry::global(cx).sorted_themes();
    // The sort keeps the order within each half.
    themes.sort_by_key(|theme| theme.mode.is_dark() != dark);
    themes
        .into_iter()
        .map(|theme| theme.name.to_string())
        .collect()
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut fonts = cx.text_system().all_font_names();
        fonts.sort();
        fonts.dedup();
        fonts.insert(0, SYSTEM_FONT_NAME.into());
        let spacings = LINE_HEIGHT_NAMES.map(String::from).to_vec();
        // A list that can be long can be searched by typing: there can be hundreds of fonts.
        let list =
            |items: Vec<String>, searchable: bool, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| {
                    SelectState::new(SearchableVec::new(items), None, window, cx)
                        .searchable(searchable)
                })
            };
        let font = list(fonts, true, window, cx);
        let line_height = list(spacings, false, window, cx);
        let light_theme = list(Vec::new(), true, window, cx);
        let dark_theme = list(Vec::new(), true, window, cx);
        let placements = PLACEMENT_NAMES.map(String::from).to_vec();
        let new_windows = list(placements, false, window, cx);

        // Each list saves its setting when something is picked from it.
        let picked = |list: &Entity<Choices>,
                      save: fn(&mut Settings, &str),
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            cx.subscribe_in(
                list,
                window,
                move |_, _, event: &SelectEvent<SearchableVec<String>>, _, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        let value = value.clone();
                        change(cx, |settings| save(settings, &value));
                        apply_themes(cx);
                    }
                },
            )
        };
        let subscriptions = vec![
            picked(
                &font,
                |settings, name| {
                    settings.font = if name == SYSTEM_FONT_NAME {
                        FONTS[0].into()
                    } else {
                        name.into()
                    }
                },
                window,
                cx,
            ),
            picked(
                &line_height,
                |settings, name| {
                    if let Some(index) = LINE_HEIGHT_NAMES.iter().position(|n| *n == name) {
                        settings.line_height = LINE_HEIGHTS[index];
                    }
                },
                window,
                cx,
            ),
            picked(
                &light_theme,
                |settings, name| settings.light_theme = name.into(),
                window,
                cx,
            ),
            picked(
                &dark_theme,
                |settings, name| settings.dark_theme = name.into(),
                window,
                cx,
            ),
            picked(
                &new_windows,
                |settings, name| {
                    if let Some(index) = PLACEMENT_NAMES.iter().position(|n| *n == name) {
                        settings.new_windows = PLACEMENTS[index];
                    }
                },
                window,
                cx,
            ),
            // Keys such as Cmd-T change settings too, and a new theme file changes the lists.
            cx.observe_global_in::<Settings>(window, Self::show_settings),
            cx.observe_global_in::<ThemeRegistry>(window, Self::show_settings),
        ];
        let mut view = Self {
            font,
            line_height,
            light_theme,
            dark_theme,
            new_windows,
            _subscriptions: subscriptions,
        };
        view.show_settings(window, cx);
        view
    }

    /// Makes every list show the current setting.
    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>();
        let font = if settings.font == FONTS[0] {
            SYSTEM_FONT_NAME.to_string()
        } else {
            settings.font.clone()
        };
        let spacing = LINE_HEIGHTS
            .iter()
            .position(|height| *height == settings.line_height)
            .map(|index| LINE_HEIGHT_NAMES[index].to_string());
        let placement = PLACEMENTS
            .iter()
            .position(|placement| *placement == settings.new_windows)
            .map(|index| PLACEMENT_NAMES[index].to_string());
        let (light, dark) = (settings.light_theme.clone(), settings.dark_theme.clone());
        let (lights, darks) = (theme_names(false, cx), theme_names(true, cx));
        self.font
            .update(cx, |list, cx| list.set_selected_value(&font, window, cx));
        if let Some(spacing) = spacing {
            self.line_height
                .update(cx, |list, cx| list.set_selected_value(&spacing, window, cx));
        }
        self.light_theme.update(cx, |list, cx| {
            list.set_items(SearchableVec::new(lights), window, cx);
            list.set_selected_value(&light, window, cx);
        });
        self.dark_theme.update(cx, |list, cx| {
            list.set_items(SearchableVec::new(darks), window, cx);
            list.set_selected_value(&dark, window, cx);
        });
        if let Some(placement) = placement {
            self.new_windows.update(cx, |list, cx| {
                list.set_selected_value(&placement, window, cx)
            });
        }
        // The window also shows settings outside the lists, so draw it again.
        cx.notify();
    }

    /// Asks for a file, then runs `then` on the settings with the file chosen and reports
    /// what it returns.
    fn choose_file(
        &mut self,
        prompt: &'static str,
        then: fn(&Path, &mut App) -> Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |_, cx| {
            let outcome = match chosen.await {
                Ok(Ok(Some(paths))) => match paths.first() {
                    Some(path) => cx.update(|_, cx| then(path, cx)).unwrap_or_else(|error| {
                        Err(format!("The settings window has closed: {error}"))
                    }),
                    None => return,
                },
                // The file chooser was cancelled.
                Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(format!("Could not show the file chooser: {error}")),
                Err(error) => Err(format!("Could not show the file chooser: {error}")),
            };
            // Fails only if the window has closed, when there is nowhere to show it.
            cx.update(|window, cx| window.push_notification(outcome_note(outcome), cx))
                .ok();
        })
        .detach();
    }

    /// Asks whether to remove the themes that were added from `file`, and removes them on
    /// a yes.
    fn confirm_remove(
        &mut self,
        file: PathBuf,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file_name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Remove {}?", names.join(", ")),
            Some(&format!(
                "The app's copy of {file_name} is deleted. You can add the file again later."
            )),
            &["Remove", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |_, cx| {
            if answer.await != Ok(0) {
                return;
            }
            cx.update(|window, cx| {
                let outcome = remove_theme(&file, &names, cx);
                window.push_notification(outcome_note(outcome), cx)
            })
            .ok();
        })
        .detach();
    }
}

/// The message that tells the user how something went. A failure stays up until dismissed.
fn outcome_note(outcome: Result<String, String>) -> Notification {
    match outcome {
        Ok(message) => Notification::success(message),
        Err(message) => {
            eprintln!("mde: {message}");
            Notification::error(message).autohide(false)
        }
    }
}

/// An app's name without its folder or ".app", for showing to the user.
fn editor_name(app: &str) -> String {
    Path::new(app)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| app.into())
}

/// How much bigger than usual the settings window draws itself: it follows the reading
/// size, within what still fits on a screen.
fn settings_scale(cx: &App) -> f32 {
    (cx.global::<Settings>().font_size / DEFAULT_FONT_SIZE).clamp(1., 1.4)
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("MDE Settings");
        // Everything below is sized in rems, so labels and controls grow together.
        window.set_rem_size(cx.theme().font_size * settings_scale(cx));
        let settings = cx.global::<Settings>();
        let reading_size = settings.font_size;
        let editor = match &settings.external_editor {
            Some(app) => editor_name(app),
            None => "the first editor it finds, such as VS Code or Zed".into(),
        };
        let editor_chosen = settings.external_editor.is_some();
        let muted = cx.theme().muted_foreground;

        // One setting: what it is on the left, the control that changes it on the right.
        let row =
            |title: SharedString, about: Option<String>, control: AnyElement| {
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .child(
                        v_flex().flex_1().min_w_0().gap_1().child(title).when_some(
                            about,
                            |this, about| {
                                this.child(div().text_sm().text_color(muted).child(about))
                            },
                        ),
                    )
                    .child(control)
            };
        let list = |state: &Entity<Choices>| {
            div()
                .w(rems(15.))
                .flex_none()
                .child(Select::new(state))
                .into_any_element()
        };
        let group = |title: &'static str| GroupBox::new().id(title).fill().title(title);

        let text_size = h_flex()
            .gap_3()
            .items_center()
            .child(
                Button::new("smaller")
                    .icon(Icon::new(IconName::Minus))
                    .accessibility_label("Smaller text")
                    .outline()
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomOut), cx)),
            )
            .child(
                div()
                    .w(rems(2.5))
                    .text_center()
                    .child(format!("{reading_size}")),
            )
            .child(
                Button::new("bigger")
                    .icon(Icon::new(IconName::Plus))
                    .accessibility_label("Bigger text")
                    .outline()
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomIn), cx)),
            )
            .into_any_element();
        let add_theme = Button::new("add-theme")
            .label("Choose a file")
            .outline()
            .on_click(cx.listener(|view, _, window, cx| {
                view.choose_file("Add theme", |path, _| import_theme(path), window, cx)
            }))
            .into_any_element();
        // One row for each theme file that has been added, to take it away again.
        let added: Vec<_> = added_themes(cx)
            .into_iter()
            .enumerate()
            .map(|(index, (file, names))| {
                let title = names.join(", ");
                let from = file
                    .file_name()
                    .map(|name| format!("Added from {}", name.to_string_lossy()));
                let remove = Button::new(("remove-theme", index))
                    .label("Remove")
                    .accessibility_label(format!("Remove {title}"))
                    .outline()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.confirm_remove(file.clone(), names.clone(), window, cx)
                    }))
                    .into_any_element();
                row(title.into(), from, remove)
            })
            .collect();
        let choose_editor = h_flex()
            .gap_2()
            .child(
                Button::new("choose-editor")
                    .label("Choose an app")
                    .outline()
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.choose_file(
                            "Use this app",
                            |path, cx| {
                                let app = path.to_string_lossy().into_owned();
                                change(cx, |settings| settings.external_editor = Some(app.clone()));
                                Ok(format!("Shift-Cmd-E now opens {}", editor_name(&app)))
                            },
                            window,
                            cx,
                        )
                    })),
            )
            // Only offered when there is a choice to undo.
            .when(editor_chosen, |this| {
                this.child(
                    Button::new("auto-editor")
                        .label("Go back to automatic")
                        .outline()
                        .on_click(|_, _, cx| {
                            change(cx, |settings| settings.external_editor = None)
                        }),
                )
            })
            .into_any_element();

        div().id("settings").size_full().overflow_y_scroll().child(
            v_flex()
                .p_6()
                .gap_6()
                .child(
                    group("Text")
                        .child(row("Text size".into(), None, text_size))
                        .child(row("Font".into(), None, list(&self.font)))
                        .child(row("Line spacing".into(), None, list(&self.line_height))),
                )
                .child(
                    group("Colours")
                        .child(row("In light mode".into(), None, list(&self.light_theme)))
                        .child(row("In dark mode".into(), None, list(&self.dark_theme)))
                        .child(row(
                            "Add a theme".into(),
                            Some(
                                "Adds the colour themes in a Zed theme file to the lists above"
                                    .into(),
                            ),
                            add_theme,
                        ))
                        .children(added),
                )
                .child(group("Windows").child(row(
                    "New windows open".into(),
                    None,
                    list(&self.new_windows),
                )))
                .child(group("Editing").child(row(
                    "Open in another editor".into(),
                    Some(format!("Shift-Cmd-E opens the file in {editor}")),
                    choose_editor,
                ))),
        )
    }
}

/// Options for a window beside the documents, such as Settings: centred, and big enough to
/// show everything at the size it will be drawn, if the screen allows.
fn side_window(width: f32, height: f32, cx: &App) -> WindowOptions {
    let scale = settings_scale(cx);
    let mut wanted = size(px(width * scale), px(height * scale));
    if let Some(display) = cx.primary_display() {
        wanted.height = wanted.height.min(display.bounds().size.height - px(120.));
    }
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, wanted, cx))),
        ..Default::default()
    }
}

/// What the About window has found out about updates.
enum UpdateStatus {
    NotChecked,
    Checking,
    Latest,
    /// A copy built from source hears which release is out, but is not offered it.
    BuiltFromSource(String),
    Available(update::Release),
    Installing(String),
    Installed(String),
    Failed(String),
}

/// The About window: which version this is, and updating it. Nothing is looked up until
/// the user asks.
struct AboutView {
    icon: Arc<Image>,
    status: UpdateStatus,
}

/// The About window and its contents, if it is open.
#[derive(Default)]
struct AboutWindow(Option<(AnyWindowHandle, Entity<AboutView>)>);

impl Global for AboutWindow {}

impl AboutView {
    fn new() -> Self {
        let icon = include_bytes!("../bundle/icon-256.png").to_vec();
        Self {
            icon: Arc::new(Image::from_bytes(ImageFormat::Png, icon)),
            status: UpdateStatus::NotChecked,
        }
    }

    /// Sets the status once a background job has finished.
    fn finish(this: &WeakEntity<Self>, status: UpdateStatus, cx: &mut AsyncApp) {
        // Fails only if the window was closed meanwhile, when there is no one to tell.
        this.update(cx, |view, cx| {
            view.status = status;
            cx.notify();
        })
        .ok();
    }

    /// Asks GitHub which release is the latest.
    fn check(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.status,
            UpdateStatus::Checking | UpdateStatus::Installing(_)
        ) {
            return;
        }
        self.status = UpdateStatus::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async { update::latest_release() })
                .await;
            let status = match found {
                Ok(release) if update::is_newer(&release.version, update::VERSION) => {
                    UpdateStatus::Available(release)
                }
                Ok(release) if !update::is_release() => {
                    UpdateStatus::BuiltFromSource(release.version)
                }
                Ok(_) => UpdateStatus::Latest,
                Err(error) => UpdateStatus::Failed(error),
            };
            Self::finish(&this, status, cx);
        })
        .detach();
    }

    /// Installs the release that `check` found.
    fn install(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Available(release) = &self.status else {
            return;
        };
        let release = release.clone();
        let version = release.version.clone();
        self.status = UpdateStatus::Installing(version.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async move {
                    update::updatable_app()
                        .and_then(|app| update::install(&release, &app, update::try_run))
                })
                .await;
            let status = match installed {
                Ok(()) => UpdateStatus::Installed(version),
                Err(error) => {
                    eprintln!("mde: {error}");
                    UpdateStatus::Failed(error)
                }
            };
            Self::finish(&this, status, cx);
        })
        .detach();
    }
}

impl Render for AboutView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("About MDE Rust");
        window.set_rem_size(cx.theme().font_size * settings_scale(cx));
        let muted = cx.theme().muted_foreground;
        let version = if update::is_release() {
            format!("Version {}", update::VERSION)
        } else {
            "Built from source".to_string()
        };
        let check = |label: &'static str, cx: &mut Context<Self>| {
            Button::new("check")
                .label(label)
                .outline()
                .on_click(cx.listener(|view, _, _, cx| view.check(cx)))
        };
        let (message, button): (String, Option<Button>) = match &self.status {
            UpdateStatus::NotChecked => (String::new(), Some(check("Check for Updates", cx))),
            UpdateStatus::Checking => ("Checking for a newer version…".into(), None),
            UpdateStatus::Latest => (
                "You have the latest version.".into(),
                Some(check("Check Again", cx)),
            ),
            UpdateStatus::BuiltFromSource(latest) => (
                format!(
                    "The latest release is {latest}. This copy was built from source: \
                     to update it, pull the latest code and run build.sh."
                ),
                Some(check("Check Again", cx)),
            ),
            UpdateStatus::Available(release) => (
                format!("Version {} is available.", release.version),
                Some(
                    Button::new("update")
                        .label("Update")
                        .primary()
                        .on_click(cx.listener(|view, _, _, cx| view.install(cx))),
                ),
            ),
            UpdateStatus::Installing(version) => (format!("Installing version {version}…"), None),
            UpdateStatus::Installed(version) => (
                format!("Version {version} is installed. Quit and reopen the app to use it."),
                Some(
                    Button::new("quit")
                        .label("Quit Now")
                        .outline()
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(Quit), cx)),
                ),
            ),
            UpdateStatus::Failed(error) => (error.clone(), Some(check("Try Again", cx))),
        };

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .child(img(self.icon.clone()).size(rems(6.)))
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("MDE Rust"),
            )
            .child(div().text_color(muted).child(version))
            .child(
                Button::new("site")
                    .label("github.com/ohnotnow/mde-rust")
                    .link()
                    .on_click(|_, _, cx| cx.open_url(update::REPO_URL)),
            )
            .child(div().pt_4().text_center().child(message))
            .children(button)
    }
}

/// Opens the About window, or brings it forward if it is already open. With `check`, it
/// also looks for a newer version.
fn open_about(check: bool, cx: &mut App) {
    if let Some((window, view)) = cx.global::<AboutWindow>().0.clone() {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            if check {
                view.update(cx, |view, cx| view.check(cx));
            }
            return;
        }
    }
    gpui_kit::open_window(side_window(440., 460., cx), cx, move |window, cx| {
        let view = cx.new(|cx| {
            let mut view = AboutView::new();
            if check {
                view.check(cx);
            }
            view
        });
        cx.global_mut::<AboutWindow>().0 = Some((window.window_handle(), view.clone()));
        view
    })
    .detach_and_log_err(cx);
}

/// The menu bar. Every item is an action that also has a key or a button elsewhere.
fn menus(recent: &Recent) -> Vec<Menu> {
    use gpui_kit::component::input;
    let home = dirs::home_dir();
    let mut recent_items: Vec<MenuItem> = recent
        .paths()
        .iter()
        .map(|path| {
            let path = path.clone();
            MenuItem::action(recent::label(&path, home.as_deref()), OpenRecent { path })
        })
        .collect();
    let none = recent_items.is_empty();
    if !none {
        recent_items.push(MenuItem::separator());
    }
    recent_items.push(MenuItem::action("Clear Menu", ClearRecent).disabled(none));
    vec![
        Menu::new("MDE Rust").items([
            MenuItem::action("About MDE Rust", About),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Quit MDE Rust", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Open…", Open),
            MenuItem::submenu(Menu::new("Open Recent").items(recent_items)),
            MenuItem::separator(),
            MenuItem::action("Edit or Stop Editing", ToggleEditor),
            MenuItem::action("Save", Save),
            MenuItem::action("Open in Another Editor", OpenExternally),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find…", Find),
            MenuItem::action("Find Next", FindNext),
            MenuItem::action("Find Previous", FindPrevious),
        ]),
        Menu::new("View").items([
            MenuItem::action("Bigger Text", ZoomIn),
            MenuItem::action("Smaller Text", ZoomOut),
            MenuItem::action("Default Text Size", ZoomReset),
            MenuItem::separator(),
            MenuItem::action("Next Font", NextFont),
            MenuItem::action("Next Line Spacing", NextLineHeight),
        ]),
    ]
}

/// Opens the settings window, or brings it forward if it is already open.
fn open_settings(cx: &mut App) {
    if let Some(window) = cx.global::<SettingsWindow>().0 {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
    }
    gpui_kit::open_window(side_window(640., 760., cx), cx, |window, cx| {
        cx.global_mut::<SettingsWindow>().0 = Some(window.window_handle());
        cx.new(|cx| SettingsView::new(window, cx))
    })
    .detach_and_log_err(cx);
}

/// The reader shown in `window`, if it is a document window.
fn reader_in(window: AnyWindowHandle, cx: &App) -> Option<Entity<Reader>> {
    cx.global::<Readers>()
        .0
        .iter()
        .find(|reader| reader.read(cx).window == Some(window))
        .cloned()
}

/// Every open window's document, so a file can be matched to a window that already shows it.
#[derive(Default)]
struct Readers(Vec<Entity<Reader>>);

impl Global for Readers {}

fn new_window(cx: &mut App) -> Entity<Reader> {
    let options = document_window(cx);
    let opened_at = options.window_bounds.map(|bounds| bounds.get_bounds());
    let reader = cx.new(|cx| {
        // Watch the file for as long as the window lives.
        cx.spawn(async move |reader: WeakEntity<Reader>, cx| loop {
            cx.background_executor().timer(RELOAD_INTERVAL).await;
            let Some(reader) = reader.upgrade() else {
                break;
            };
            if let Some(window) = cx.update(|cx| reader.read(cx).window) {
                window
                    .update(cx, |_, window, cx| {
                        reader.update(cx, |reader, cx| reader.reload_if_changed(window, cx))
                    })
                    .ok();
            }
        })
        .detach();
        Reader::new(cx)
    });
    cx.global_mut::<Readers>().0.push(reader.clone());
    let content = reader.clone();
    gpui_kit::open_window(options, cx, move |window, cx| {
        // Follow the system's light or dark appearance, now and whenever it changes.
        Theme::sync_system_appearance(Some(window), cx);
        window
            .observe_window_appearance(|window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
            })
            .detach();
        content.update(cx, |reader, cx| {
            reader.window = Some(window.window_handle());
            // Where the window is moved or resized to is where the next one opens.
            cx.observe_window_bounds(window, move |reader, window, cx| {
                let Some(frame) = LastFrame::of(window, cx) else {
                    return;
                };
                // Opening a window is not moving it. Without this, each second document
                // would shift where the next launch opens.
                if Some(frame.bounds) == opened_at {
                    return;
                }
                reader.frame_save = Some(cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(FRAME_SAVE_DELAY).await;
                    frame.save();
                }));
            })
            .detach();
        });
        // The close button asks first when there are unsaved edits.
        let closing = content.clone();
        window.on_window_should_close(cx, move |window, cx| {
            closing.update(cx, |reader, cx| reader.can_close(window, cx))
        });
        content
    })
    .detach_and_log_err(cx);
    reader
}

/// Shows `path` in its own window. A file that is already open has its window brought
/// forward instead, and a window still showing the empty state is reused.
fn open_path(path: PathBuf, cx: &mut App) {
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    eprintln!("mde: opening {}", path.display());
    // A file that is no longer there is not one to offer again.
    change_recent(cx, |recent| match path.is_file() {
        true => recent.note(&path),
        false => recent.forget(&path),
    });
    let readers = cx.global::<Readers>().0.clone();
    let showing = |wanted: Option<&PathBuf>| {
        readers
            .iter()
            .find(|reader| reader.read(cx).path.as_ref() == wanted)
            .cloned()
    };

    if let Some(reader) = showing(Some(&path)) {
        if let Some(window) = reader.read(cx).window {
            window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        }
    } else {
        let reader = showing(None).unwrap_or_else(|| new_window(cx));
        reader.update(cx, |reader, cx| {
            reader.path = Some(path);
            reader.load_or_explain(cx);
            cx.notify();
        });
    }
    cx.activate(true);
}

/// Asks which documents to open, and opens each one chosen.
fn choose_documents(cx: &mut App) {
    let chosen = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
    cx.spawn(async move |cx| match chosen.await {
        Ok(Ok(Some(paths))) => cx.update(|cx| {
            for path in paths {
                open_path(path, cx);
            }
        }),
        // The file chooser was cancelled.
        Ok(Ok(None)) => {}
        Ok(Err(error)) => eprintln!("mde: could not show the file chooser: {error}"),
        Err(error) => eprintln!("mde: could not show the file chooser: {error}"),
    })
    .detach();
}

/// Runs `f` on the front window's reader once the current update has finished. An action
/// arrives while its window is mid-update, when the window cannot be updated again.
fn with_active_reader(
    cx: &mut App,
    f: impl FnOnce(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
) {
    cx.defer(move |cx| {
        let Some(window) = cx.active_window() else {
            return;
        };
        let Some(reader) = reader_in(window, cx) else {
            return;
        };
        let updated = window.update(cx, |_, window, cx| {
            reader.update(cx, |reader, cx| f(reader, window, cx))
        });
        if let Err(error) = updated {
            eprintln!("mde: could not reach the window: {error}");
        }
    });
}

/// Quits unless a window has unsaved edits, in which case that window asks first.
fn quit(cx: &mut App) {
    for reader in cx.global::<Readers>().0.clone() {
        let Some(window) = reader.read(cx).window else {
            continue;
        };
        let can_close = window
            .update(cx, |_, window, cx| {
                let can_close = reader.update(cx, |reader, cx| reader.can_close(window, cx));
                if !can_close {
                    window.activate_window();
                }
                can_close
            })
            .unwrap_or(true);
        if !can_close {
            return;
        }
    }
    cx.quit();
}

fn path_from_url(url: &str) -> Option<PathBuf> {
    url::Url::parse(url).ok()?.to_file_path().ok()
}

fn main() {
    // Requests about the app itself, such as --version, are answered without a window.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = update::run_command(&args) {
        std::process::exit(code);
    }

    // Finder (and `open`) hand files over as URLs, outside the app's own update cycle,
    // so they are queued here and opened from a task inside it. The handler has to be
    // registered before the app runs or a file passed at launch is dropped.
    let (url_tx, mut url_rx) = mpsc::unbounded::<Vec<String>>();
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.on_open_urls(move |urls| {
        let _ = url_tx.unbounded_send(urls);
    });

    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.set_global(Settings::load());
        watch_themes(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd-+", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
            KeyBinding::new("cmd-0", ZoomReset, None),
            KeyBinding::new("cmd-t", NextFont, None),
            KeyBinding::new("cmd-l", NextLineHeight, None),
            KeyBinding::new("cmd-o", Open, None),
            KeyBinding::new("cmd-e", ToggleEditor, None),
            KeyBinding::new("cmd-shift-e", OpenExternally, None),
            KeyBinding::new("cmd-s", Save, None),
            KeyBinding::new("cmd-f", Find, None),
            KeyBinding::new("cmd-g", FindNext, None),
            KeyBinding::new("cmd-shift-g", FindPrevious, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.on_action(|_: &ZoomIn, cx| {
            change(cx, |s| s.font_size = (s.font_size + 2.).min(MAX_FONT_SIZE))
        });
        cx.on_action(|_: &ZoomOut, cx| {
            change(cx, |s| s.font_size = (s.font_size - 2.).max(MIN_FONT_SIZE))
        });
        cx.on_action(|_: &ZoomReset, cx| change(cx, |s| s.font_size = DEFAULT_FONT_SIZE));
        cx.on_action(|_: &NextFont, cx| {
            change(cx, |s| s.font = next(&FONTS, &s.font.as_str()).to_string())
        });
        cx.on_action(|_: &NextLineHeight, cx| {
            change(cx, |s| s.line_height = *next(&LINE_HEIGHTS, &s.line_height))
        });
        cx.on_action(|_: &Open, cx| cx.defer(choose_documents));
        cx.on_action(|open: &OpenRecent, cx| {
            let path = open.path.clone();
            cx.defer(move |cx| open_path(path, cx));
        });
        cx.on_action(|_: &ClearRecent, cx| cx.defer(|cx| change_recent(cx, Recent::clear)));
        cx.on_action(|_: &ToggleEditor, cx| {
            with_active_reader(cx, |reader, window, cx| reader.toggle_editor(window, cx))
        });
        cx.on_action(|_: &OpenExternally, cx| {
            with_active_reader(cx, |reader, window, cx| reader.open_externally(window, cx))
        });
        cx.on_action(|_: &Find, cx| {
            with_active_reader(cx, |reader, window, cx| reader.open_find(window, cx))
        });
        cx.on_action(|_: &FindNext, cx| {
            with_active_reader(cx, |reader, _, cx| reader.step_find(true, cx))
        });
        cx.on_action(|_: &FindPrevious, cx| {
            with_active_reader(cx, |reader, _, cx| reader.step_find(false, cx))
        });
        cx.on_action(|_: &Save, cx| {
            with_active_reader(cx, |reader, window, cx| reader.save(window, cx))
        });
        cx.on_action(|_: &OpenSettings, cx| cx.defer(open_settings));
        cx.on_action(|_: &About, cx| cx.defer(|cx| open_about(false, cx)));
        cx.on_action(|_: &CheckForUpdates, cx| cx.defer(|cx| open_about(true, cx)));
        cx.set_global(load_recent());
        cx.set_menus(menus(cx.global::<Recent>()));
        cx.on_action(|_: &CloseWindow, cx| {
            cx.defer(|cx| {
                let Some(window) = cx.active_window() else {
                    return;
                };
                // A document window asks first if it has unsaved edits; any other just closes.
                let reader = reader_in(window, cx);
                let closed = window.update(cx, |_, window, cx| {
                    let can_close = reader
                        .is_none_or(|reader| reader.update(cx, |r, cx| r.can_close(window, cx)));
                    if can_close {
                        window.remove_window();
                    }
                });
                if let Err(error) = closed {
                    eprintln!("mde: could not close window: {error}");
                }
            });
        });
        cx.on_action(|_: &Quit, cx| cx.defer(quit));
        cx.on_window_closed(|cx, closed| {
            let mut readers = std::mem::take(&mut cx.global_mut::<Readers>().0);
            readers.retain(|reader| {
                reader.read(cx).window.map(|window| window.window_id()) != Some(closed)
            });
            let none_left = readers.is_empty();
            cx.global_mut::<Readers>().0 = readers;
            if none_left {
                cx.quit();
            }
        })
        .detach();

        cx.set_global(SettingsWindow::default());
        cx.set_global(AboutWindow::default());
        cx.set_global(Readers::default());
        // Always start with a window: a file passed on the command line or by Finder fills it.
        new_window(cx);
        if let Some(path) = std::env::args().nth(1) {
            open_path(PathBuf::from(path), cx);
        }
        cx.spawn(async move |cx| {
            while let Some(urls) = url_rx.next().await {
                if let Some(path) = urls.iter().find_map(|url| path_from_url(url)) {
                    cx.update(|cx| open_path(path, cx));
                }
            }
        })
        .detach();
    });
}
