use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::{channel::mpsc, StreamExt};
use gpui_kit::component::input::{Editor, EditorState, Escape, Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::text::{
    MarkdownExtensions, RangeHighlight, RenderedText, TextView, TextViewState, TextViewStyle,
};
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeRegistry, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

actions!(
    reader,
    [
        ZoomIn,
        ZoomOut,
        ZoomReset,
        NextFont,
        NextLineHeight,
        ToggleEditor,
        OpenExternally,
        Save,
        Find,
        FindNext,
        FindPrevious,
        CloseWindow,
        Quit
    ]
);

const DEFAULT_FONT_SIZE: f32 = 16.;
const MIN_FONT_SIZE: f32 = 8.;
const MAX_FONT_SIZE: f32 = 48.;
// Code blocks default to a fixed 13px, so size them from the body text instead.
const CODE_SCALE: f32 = 0.875;
const FONTS: [&str; 3] = [".SystemUIFont", "Georgia", "Menlo"];
const LINE_HEIGHTS: [f32; 3] = [1.5, 1.8, 2.2];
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
// The themes built into the app: University of Glasgow colours, light and dark.
const BUNDLED_THEMES: &str = include_str!("../themes/uog.json");
const BUNDLED_THEME_NAMES: [&str; 2] = ["uog light", "uog dark"];
// How often an open document is checked for changes on disk.
const RELOAD_INTERVAL: Duration = Duration::from_millis(500);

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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            font: FONTS[0].into(),
            line_height: LINE_HEIGHTS[0],
            external_editor: None,
            light_theme: BUNDLED_THEME_NAMES[0].into(),
            dark_theme: BUNDLED_THEME_NAMES[1].into(),
        }
    }
}

impl Global for Settings {}

impl Settings {
    fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("mde-rust").join("settings.json"))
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
        let Some(path) = Self::path() else {
            return;
        };
        let text = serde_json::to_string_pretty(self).expect("settings are plain values");
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&path, text));
        if let Err(error) = saved {
            eprintln!("mde: could not save {}: {error}", path.display());
        }
    }
}

/// Loads the themes in the `themes` folder beside the settings file, and loads them again
/// whenever a file there changes.
fn watch_themes(cx: &mut App) {
    cx.observe_global::<ThemeRegistry>(apply_themes).detach();
    let folder = Settings::path().and_then(|path| Some(path.parent()?.join("themes")));
    let watching = folder.map(|folder| ThemeRegistry::watch_dir(folder, cx, apply_themes));
    if !matches!(watching, Some(Ok(()))) {
        eprintln!("mde: could not watch the themes folder, using the built-in themes");
        apply_themes(cx);
    }
}

/// Puts the light and dark themes named in the settings into use. A name that matches no
/// theme leaves the built-in theme for that appearance in place.
fn apply_themes(cx: &mut App) {
    let known = |cx: &App, name: &str| ThemeRegistry::global(cx).themes().contains_key(name);
    if BUNDLED_THEME_NAMES.iter().any(|name| !known(cx, name)) {
        // A theme of the same name in the themes folder is kept in preference to this one.
        ThemeRegistry::global_mut(cx)
            .load_themes_from_str(BUNDLED_THEMES)
            .expect("the built-in themes are valid");
        assert!(
            BUNDLED_THEME_NAMES.iter().all(|name| known(cx, name)),
            "the built-in themes have the names the app looks for"
        );
    }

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
        BUNDLED_THEME_NAMES[0],
        BUNDLED_THEME_NAMES[1],
        settings.light_theme.as_str(),
        settings.dark_theme.as_str(),
    ];
    let themes: Vec<_> = wanted
        .iter()
        .filter_map(|name| {
            let theme = registry.themes().get(*name).cloned();
            if theme.is_none() {
                eprintln!("mde: no theme called {name:?}, using the built-in one");
            }
            theme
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
                cx.notify();
            }
        });
        state.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some(Editing {
            state,
            dirty: false,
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
        } else {
            ("Saved".into(), false)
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
            return div()
                .size_full()
                .flex()
                .flex_col()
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

        let window_content = div().size_full().flex().flex_col();
        if self.path.is_none() {
            return window_content
                .child(page.child("No document open. Open a Markdown file with MDE from Finder."));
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

/// Every open window's document, so a file can be matched to a window that already shows it.
#[derive(Default)]
struct Readers(Vec<Entity<Reader>>);

impl Global for Readers {}

fn new_window(cx: &mut App) -> Entity<Reader> {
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
    gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
        // Follow the system's light or dark appearance, now and whenever it changes.
        Theme::sync_system_appearance(Some(window), cx);
        window
            .observe_window_appearance(|window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
            })
            .detach();
        content.update(cx, |reader, _| reader.window = Some(window.window_handle()));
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
        let reader = cx
            .global::<Readers>()
            .0
            .iter()
            .find(|reader| reader.read(cx).window == Some(window))
            .cloned();
        let Some(reader) = reader else {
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
            KeyBinding::new("cmd-e", ToggleEditor, None),
            KeyBinding::new("cmd-shift-e", OpenExternally, None),
            KeyBinding::new("cmd-s", Save, None),
            KeyBinding::new("cmd-f", Find, None),
            KeyBinding::new("cmd-g", FindNext, None),
            KeyBinding::new("cmd-shift-g", FindPrevious, None),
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
        cx.on_action(|_: &CloseWindow, cx| {
            with_active_reader(cx, |reader, window, cx| {
                if reader.can_close(window, cx) {
                    window.remove_window();
                }
            })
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
