//! A document window: the rendered view, the find bar and the quick-fix editor.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::input::{Editor, EditorState, Escape, Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::text::{
    MarkdownExtensions, RangeHighlight, RenderedText, TextView, TextViewState, TextViewStyle,
};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::open_path;
use crate::settings::Settings;

// Code blocks default to a fixed 13px, so size them from the body text instead.
const CODE_SCALE: f32 = 0.875;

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

// The name the scroll keys are tied to. It is set on the rendered document, so those keys
// only act while the keyboard is there, and are typed as usual in the editor and find box.
pub(crate) const VIEWER_KEYS: &str = "Viewer";

/// How far a scroll key moves the rendered document. Negative is towards the start.
#[derive(Clone, Copy)]
pub(crate) enum Scroll {
    // Lines of body text.
    Lines(f32),
    // Windowfuls.
    Pages(f32),
    Start,
    End,
}

// How often an open document is checked for changes on disk.
pub(crate) const RELOAD_INTERVAL: Duration = Duration::from_millis(500);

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
pub(crate) struct Reader {
    pub(crate) window: Option<AnyWindowHandle>,
    pub(crate) path: Option<PathBuf>,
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
    pub(crate) frame_save: Option<Task<()>>,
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
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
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

    /// Gives the keyboard to the rendered document, where the scroll keys act.
    pub(crate) fn focus_viewer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.view.read(cx).focus_handle().clone().focus(window, cx);
    }

    /// Moves the rendered document for a scroll key.
    pub(crate) fn scroll(&self, scroll: Scroll, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>();
        let line = px(settings.font_size * settings.line_height);
        self.view.update(cx, |view, cx| {
            let list = view.list_state();
            match scroll {
                Scroll::Lines(lines) => list.scroll_by(line * lines),
                Scroll::Pages(pages) => {
                    // Two lines stay in view, so the place reached is easy to find again.
                    let page = (list.viewport_bounds().size.height - line * 2.).max(line);
                    list.scroll_by(page * pages)
                }
                Scroll::Start => list.scroll_to(ListOffset::default()),
                Scroll::End => list.scroll_to_end(),
            }
            cx.notify();
        });
    }

    /// Hands the current text to the viewer.
    fn show_source(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        self.view.update(cx, |view, cx| view.set_text(&source, cx));
    }

    /// Loads the document, showing the reason in its place if it cannot be read.
    pub(crate) fn load_or_explain(&mut self, cx: &mut Context<Self>) -> bool {
        let Err(error) = self.load(cx) else {
            return true;
        };
        if let Some(path) = &self.path {
            self.source = format!("# Could not open file\n\n{}\n\n{error}", path.display()).into();
            self.show_source(cx);
        }
        false
    }

    pub(crate) fn reload_if_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(crate) fn toggle_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editing {
            None => self.start_editing(window, cx),
            Some(editing) if editing.confirming_discard => self.keep_editing(window, cx),
            Some(_) => self.request_stop_editing(window, cx),
        }
    }

    /// Cmd-F: shows the find bar under the viewer, or returns the keyboard to it.
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(crate) fn step_find(&mut self, forwards: bool, cx: &mut Context<Self>) {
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
        self.view
            .update(cx, |view, cx| view.clear_range_highlights(cx));
        self.focus_viewer(window, cx);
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
    pub(crate) fn open_externally(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.load_or_explain(cx);
        self.focus_viewer(window, cx);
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
            self.stop_editing(window, cx);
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
    pub(crate) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(crate) fn can_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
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
                    reader.stop_editing(window, cx);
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
                page.key_context(VIEWER_KEYS).child(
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

#[cfg(test)]
mod tests {
    use super::{find_matches, MAX_MATCHES};

    #[test]
    fn every_place_the_text_occurs_is_found_whatever_its_case() {
        assert_eq!(
            find_matches("Save, then save AGAIN: SAVE", "save"),
            [0..4, 11..15, 23..27]
        );
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(find_matches("aaaaa", "aa"), [0..2, 2..4]);
    }

    #[test]
    fn nothing_to_look_for_finds_nothing() {
        assert!(find_matches("some text", "").is_empty());
        assert!(find_matches("", "text").is_empty());
        assert!(find_matches("short", "much longer than the text").is_empty());
    }

    #[test]
    fn accented_letters_match_only_in_the_same_case() {
        let text = "Café, CAFÉ, café";
        let found = find_matches(text, "café");
        // Each match can be cut out of the text: it starts and ends between characters.
        let words: Vec<_> = found.iter().map(|range| &text[range.clone()]).collect();
        assert_eq!(words, ["Café", "café"]);
    }

    #[test]
    fn counting_stops_at_the_limit() {
        let text = "a".repeat(MAX_MATCHES + 50);
        assert_eq!(find_matches(&text, "a").len(), MAX_MATCHES);
    }
}
