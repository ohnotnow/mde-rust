use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::{channel::mpsc, StreamExt};
use gpui_kit::component::input::{Editor, EditorState, Escape, InputEvent};
use gpui_kit::component::text::{MarkdownExtensions, TextView, TextViewStyle};
use gpui_kit::component::{ActiveTheme as _, Theme};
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
        Save,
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
// How often an open document is checked for changes on disk.
const RELOAD_INTERVAL: Duration = Duration::from_millis(500);

/// Reading preferences, shared by every window and kept in a small JSON file.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    font_size: f32,
    font: String,
    line_height: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            font: FONTS[0].into(),
            line_height: LINE_HEIGHTS[0],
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
    // Some while the editor is showing in place of the viewer.
    editing: Option<Editing>,
    // Holds the keyboard while the discard warning shows, so no key can reach the text.
    warning_focus: FocusHandle,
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
        Self {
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
    fn load(&mut self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        // Time first, then contents: a write landing in between shows up as a newer time
        // on the next check, so it is never missed.
        let modified = std::fs::metadata(path)?.modified()?;
        self.source = std::fs::read_to_string(path)?.into();
        self.modified = Some(modified);
        Ok(())
    }

    /// Loads the document, showing the reason in its place if it cannot be read.
    fn load_or_explain(&mut self) -> bool {
        let Err(error) = self.load() else {
            return true;
        };
        if let Some(path) = &self.path {
            self.source = format!("# Could not open file\n\n{}\n\n{error}", path.display()).into();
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
                if self.load().is_ok() {
                    let source = self.source.clone();
                    state.update(cx, |state, cx| state.set_value(source, window, cx));
                    cx.notify();
                }
            }
            None => {
                if self.load().is_ok() {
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
        // Edit what is on disk now.
        if !self.load_or_explain() {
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

    /// Returns to the viewer, dropping any unsaved edits.
    fn stop_editing(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        self.load_or_explain();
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
            .size_full()
            .p_6()
            .text_size(px(font_size))
            .font_family(font)
            .line_height(relative(line_height));

        if self.path.is_none() {
            return page.child("No document open. Open a Markdown file with MDE from Finder.");
        }

        let base = self
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .and_then(|folder| url::Url::from_directory_path(folder).ok());

        page.child(
            TextView::markdown("doc", self.source.clone())
                .markdown_extensions(self.extensions.clone())
                .image_source(move |uri| image_source(base.as_ref(), uri.as_ref()))
                .style(TextViewStyle {
                    code_block: StyleRefinement::default().text_size(px(font_size * CODE_SCALE)),
                    ..Default::default()
                })
                .scrollable(true),
        )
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
            reader.load_or_explain();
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
        cx.bind_keys([
            KeyBinding::new("cmd-=", ZoomIn, None),
            KeyBinding::new("cmd-+", ZoomIn, None),
            KeyBinding::new("cmd--", ZoomOut, None),
            KeyBinding::new("cmd-0", ZoomReset, None),
            KeyBinding::new("cmd-t", NextFont, None),
            KeyBinding::new("cmd-l", NextLineHeight, None),
            KeyBinding::new("cmd-e", ToggleEditor, None),
            KeyBinding::new("cmd-s", Save, None),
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
