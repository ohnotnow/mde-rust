use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::{channel::mpsc, StreamExt};
use gpui_kit::component::text::{MarkdownExtensions, TextView, TextViewStyle};
use gpui_kit::component::Theme;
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
    source: SharedString,
    // When the file on disk was last changed, as of the last load.
    modified: Option<SystemTime>,
    // Built once per window: a fresh set each render would re-parse the document.
    extensions: MarkdownExtensions,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            window: None,
            path: None,
            source: SharedString::default(),
            modified: None,
            // YAML front-matter is shown as a code block above the body.
            extensions: MarkdownExtensions::default().frontmatter(),
        }
    }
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

    fn reload_if_changed(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        // A file that is briefly missing is left alone: editors often replace a file as
        // they save it.
        let Ok(modified) = std::fs::metadata(&path).and_then(|file| file.modified()) else {
            return;
        };
        if Some(modified) != self.modified && self.load().is_ok() {
            eprintln!("mde: reloaded {}", path.display());
            cx.notify();
        }
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title(&self.title());
        let settings = cx.global::<Settings>();
        let page = div()
            .size_full()
            .p_6()
            .text_size(px(settings.font_size))
            .font_family(settings.font.clone())
            .line_height(relative(settings.line_height));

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
                    code_block: StyleRefinement::default()
                        .text_size(px(settings.font_size * CODE_SCALE)),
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
        cx.spawn(async move |reader, cx| loop {
            cx.background_executor().timer(RELOAD_INTERVAL).await;
            let alive = reader.update(cx, |reader: &mut Reader, cx| reader.reload_if_changed(cx));
            if alive.is_err() {
                break;
            }
        })
        .detach();
        Reader::default()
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
            reader.path = Some(path.clone());
            if let Err(error) = reader.load() {
                reader.source =
                    format!("# Could not open file\n\n{}\n\n{error}", path.display()).into();
            }
            cx.notify();
        });
    }
    cx.activate(true);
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
        // An action arrives while its window is mid-update, when the window cannot be
        // updated again, so the close is deferred until that update has finished.
        cx.on_action(|_: &CloseWindow, cx| {
            cx.defer(|cx| {
                if let Some(window) = cx.active_window() {
                    if let Err(error) = window.update(cx, |_, window, _| window.remove_window()) {
                        eprintln!("mde: could not close window: {error}");
                    }
                }
            });
        });
        cx.on_action(|_: &Quit, cx| cx.quit());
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
