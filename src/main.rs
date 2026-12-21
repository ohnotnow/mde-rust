use std::path::PathBuf;

use futures::{channel::mpsc, StreamExt};
use gpui_kit::component::Theme;
use gpui_kit::*;

mod about;
mod placement;
mod reader;
mod recent;
mod settings;
mod settings_view;
mod themes;
mod update;
mod zed_theme;

use about::{open_about, AboutWindow};
use placement::{document_window, LastFrame, FRAME_SAVE_DELAY};
use reader::{Reader, Scroll, RELOAD_INTERVAL, VIEWER_KEYS};
use recent::Recent;
use settings::{
    change, write_json, Settings, DEFAULT_FONT_SIZE, FONTS, LINE_HEIGHTS, MAX_FONT_SIZE,
    MIN_FONT_SIZE,
};
use settings_view::{open_settings, SettingsWindow};
use themes::watch_themes;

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
        ScrollUp,
        ScrollDown,
        ScrollPageUp,
        ScrollPageDown,
        ScrollToStart,
        ScrollToEnd,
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

/// The option after `current`, wrapping round; the first if `current` is not one of them.
fn next<'a, T: PartialEq>(options: &'a [T], current: &T) -> &'a T {
    let index = options
        .iter()
        .position(|option| option == current)
        .map_or(0, |index| (index + 1) % options.len());
    &options[index]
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
        // The scroll keys work from the start, without a click on the document first.
        content.update(cx, |reader, cx| reader.focus_viewer(window, cx));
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

/// Has `A` scroll the front document.
fn scroll_on<A: Action>(cx: &mut App, scroll: Scroll) {
    cx.on_action(move |_: &A, cx| {
        with_active_reader(cx, move |reader, _, cx| reader.scroll(scroll, cx))
    });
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

/// A fresh, empty folder for a test to work in. It is removed when the test is done.
#[cfg(test)]
struct TestFolder(PathBuf);

#[cfg(test)]
impl TestFolder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("mde-test-{name}-{}", std::process::id()));
        // Left over only if an earlier run of this test was killed.
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a test folder can be made");
        Self(folder)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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
            KeyBinding::new("up", ScrollUp, Some(VIEWER_KEYS)),
            KeyBinding::new("down", ScrollDown, Some(VIEWER_KEYS)),
            KeyBinding::new("pageup", ScrollPageUp, Some(VIEWER_KEYS)),
            KeyBinding::new("shift-space", ScrollPageUp, Some(VIEWER_KEYS)),
            KeyBinding::new("pagedown", ScrollPageDown, Some(VIEWER_KEYS)),
            KeyBinding::new("space", ScrollPageDown, Some(VIEWER_KEYS)),
            KeyBinding::new("cmd-up", ScrollToStart, Some(VIEWER_KEYS)),
            KeyBinding::new("home", ScrollToStart, Some(VIEWER_KEYS)),
            KeyBinding::new("cmd-down", ScrollToEnd, Some(VIEWER_KEYS)),
            KeyBinding::new("end", ScrollToEnd, Some(VIEWER_KEYS)),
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
        scroll_on::<ScrollUp>(cx, Scroll::Lines(-3.));
        scroll_on::<ScrollDown>(cx, Scroll::Lines(3.));
        scroll_on::<ScrollPageUp>(cx, Scroll::Pages(-1.));
        scroll_on::<ScrollPageDown>(cx, Scroll::Pages(1.));
        scroll_on::<ScrollToStart>(cx, Scroll::Start);
        scroll_on::<ScrollToEnd>(cx, Scroll::End);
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

#[cfg(test)]
mod tests {
    use super::next;

    #[test]
    fn the_next_option_follows_the_current_one_and_wraps_round() {
        let options = ["a", "b", "c"];
        assert_eq!(*next(&options, &"a"), "b");
        assert_eq!(*next(&options, &"c"), "a");
    }

    #[test]
    fn a_value_that_is_not_an_option_gives_the_first() {
        assert_eq!(*next(&[1.5, 1.8, 2.2], &9.9), 1.5);
    }
}
