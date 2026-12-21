# Technical Overview

Last updated: 2026-12-21

## What This Is

A Markdown viewer for macOS with a built-in editor for quick fixes, written in Rust on GPUI Kit. One window per file. It is a port of the Swift app [mde](https://github.com/ohnotnow/mde).

What it does for its users is in [README.md](README.md). This file is about the code.

## Stack

- Rust, 2021 edition. Developed with cargo 1.100.1.
- gpui-kit 1.0.0, which brings gpui 0.3.0 (windows, events, layout) and gpui-component 1.0.0 (buttons, lists, the Markdown view, the text editor, themes).
- serde and serde_json for the settings and theme files, dirs 7 for the settings folder, url 2, futures 0.3.
- No network library. The updater runs `curl`, `shasum` and `ditto`, and `open` hands a file to another editor.
- macOS 15 or later. The released app is built for Apple silicon only.

## Directory Structure

```
src/main.rs            actions, keys, the menu bar, the open documents, opening files, start-up
src/reader.rs          a document window: rendered view, find bar, editor, file drop
src/settings_view.rs   the settings window
src/about.rs           the About window, which also drives an update
src/settings.rs        Settings and its file, Placement, the font and spacing constants
src/themes.rs          built-in themes, applying, adding and removing themes
src/zed_theme.rs       turns a Zed theme file into GPUI Kit's format (no UI)
src/placement.rs       where a new window opens, and the last window frame
src/recent.rs          the list of recent documents (no UI)
src/update.rs          version, release lookup, checksum, install, and the command-line requests
themes/uog.json        the app's own light and dark themes
themes/zed/            Zed's One, Ayu and Gruvbox themes with their licences, unchanged
bundle/Info.plist      the app's identity and the file types it opens
scripts/mde            the command-line helper, shipped inside the app
scripts/release-notes.sh   prints one release's section of CHANGELOG.md, for the release workflow
build.sh               builds and ad-hoc signs build/MDERust.app; can also install it or remove build/
.github/workflows/release.yml   builds, tests and publishes a release when a tag is pushed
```

## How It Fits Together

- **Start-up** (`main` in src/main.rs): `update::run_command` answers `--version`, `--check-update` and `--self-update` without opening a window. Otherwise the gpui app starts, registers the actions and keys, sets the menu bar and opens one window.
- **Files from Finder** arrive as URLs outside gpui's update cycle. They are queued on a channel and opened from a task inside it.
- **Open documents**: the `Readers` global is the list of every document window. `open_path` is the one way a file gets opened, whether from Finder, Cmd-O, Open Recent or a drop. It brings an already open file forward, reuses an empty window, or calls `new_window`.
- **A document window** is a `Reader` (src/reader.rs). It holds the path, the text as last read, the rendered view, and `Some` find bar or editor while one is showing. A task per window checks the file's modification time every half second and reloads it.
- **Settings** are one `Settings` global. `change` alters it, saves the file and redraws every window.
- **Themes**: gpui-component's `ThemeRegistry` watches the themes folder. `apply_themes` loads the built-in theme files whenever their names are missing, then puts the two themes named in the settings into the light and dark slots. A theme is given the mode of the slot it is used in, which is how one theme can serve both.
- **Menus** are built by `menus` from the recent list, and set again whenever that list changes.

## Files the App Keeps

All in `~/Library/Application Support/mde-rust/`:

| File | What it holds |
| --- | --- |
| `settings.json` | `font_size`, `font`, `line_height`, `external_editor`, `light_theme`, `dark_theme`, `new_windows` (`last_used`, `centre`, `left_half`, `right_half`). Missing fields take their defaults. |
| `window.json` | Where the last document window was moved or resized to, and which screen it was on. |
| `recent.json` | A plain list of paths, newest first, ten at most. |
| `themes/` | Theme files that have been added, in GPUI Kit's format. A Zed file is converted on the way in. |

Text piped to `mde` is written under `$TMPDIR/mde-pipes` by scripts/mde and is left out of the recent list.

## Things That Are Easy to Trip Over

- **Actions arrive mid-update.** An action reaches its handler while its window is being updated, when that window cannot be updated again. Handlers call `cx.defer`, or `with_active_reader` for the front document.
- **The scroll keys only act while the keyboard is in the rendered document.** They are bound to the `Viewer` key context, a name set on the viewer in src/reader.rs, so Space and the arrows still go to the editor and the find box when the keyboard is there. `focus_viewer` puts the keyboard in the viewer when a window opens, when the editor closes and when the find bar closes. Anything new that takes the keyboard away from the viewer has to call it on the way back, or the scroll keys stop until the document is clicked.
- **gpui opens a window with the size of its contents, not of its frame.** The saved frame uses `viewport_size()`. Left to itself gpui also cascades a new window from the frame of the one in front, which makes each one a title bar taller, so `cascaded` in src/placement.rs places a second document itself.
- **There is no "finished moving" event.** Window bounds are reported at every step of a drag, so the frame is saved by a half-second timer that each new report replaces. Opening a window is not counted as moving it.
- **`use gpui_kit::*` exports a `#[test]` macro.** A test module in a file with that import must not begin with `use super::*`: the build fails with "recursion limit reached while expanding `#[test]`". Name what the tests use.
- **A theme file of the same name wins over a built-in one.** The registry skips names it already has, and files in the themes folder are loaded first.
- **Opening a document must not touch the network.** `image_source` in src/reader.rs only loads images from disk.
- **Files beside main.rs cannot see each other's private items.** Anything shared is marked `pub(crate)`. Items in src/main.rs are visible to all of them as `crate::Name`.
- **Zed's built-in themes are not files on disk.** They are compiled into Zed, which is why copies live in themes/zed.
- **A copy of the app in build/ shows up in Finder's Open With.** macOS lists every copy it has seen, so the menu offers a second MDERust, labelled 0.1.0 unless it was built with `MDE_VERSION` set. `./build.sh clean` removes the copy and has macOS forget it.

## Testing

- `cargo test` runs 37 unit tests. Each sits in a `mod tests` at the foot of the file it tests.
- They cover the parts with no window: the updater, the Zed theme conversion, adding a theme file, find matching, the recent list and a few small helpers.
- Nothing tests the windows themselves. Those are checked by hand.
- `TestFolder` in src/main.rs gives a test a fresh temporary folder and removes it afterwards.

## Releasing

Pushing a tag such as `1.2.3` runs .github/workflows/release.yml. It takes that release's section out of CHANGELOG.md with scripts/release-notes.sh and stops if there is none. Then it runs the tests and builds with `MDE_VERSION` set to the tag, which build.sh compiles into the program and writes into the app's Info.plist. It zips the app and publishes it with a `SHA256SUMS` file and the changelog section as its notes. `mde self-update` prints those notes before it installs. The app compares its own version with the latest release to offer an update, and checks a download against that checksum. A build without `MDE_VERSION` calls itself `dev` and does not update itself.

## Local Development

```sh
./build.sh && open build/MDERust.app     # the whole app
./build.sh install                       # build, then move the app into ~/Applications
./build.sh clean                         # remove build/
cargo run --release -- path/to/file.md   # without building the app
cargo fmt && cargo clippy && cargo test
MDE_APP="$PWD/build/MDERust.app" scripts/mde notes.md   # the command-line helper against a local build
```
