# mde-rust

A Markdown viewer for macOS with a built-in editor for quick fixes, written in Rust on [GPUI Kit](https://gpui-kit.com).

It is a port of [mde](https://github.com/ohnotnow/mde), a Swift app that does the same job with a web view. This one draws the Markdown natively.

## What it does

Open a `.md` file from Finder, with Cmd-O, or by dropping it on a window, and it is shown rendered, one window per file. The window reloads by itself when the file changes on disk.

Cmd-E swaps the rendered view for a plain text editor on the same file. It is not meant for writing documents.

Opening a document never makes a network request. Images are loaded only from disk, relative to the document's folder. Remote images and `data:` images are refused and show as a broken image with their alt text. The app only uses the network when you ask it to check for an update.

YAML front-matter is shown as a code block above the document. Light or dark follows the system setting.

So far it has only been built and run on macOS.

## Prerequisites

macOS 15 or later. The downloadable app is built for Apple silicon Macs only.

To build it yourself you also need:

- Rust and Cargo. It was developed with 1.100.1 and older versions have not been tried.
- Xcode. The machine it was built on has the full Xcode installed. Whether the Command Line Tools alone are enough has not been tried.

## Getting started

### Download the app

The app is not signed with an Apple developer account, so macOS is suspicious of a copy downloaded in a browser. A copy downloaded in Terminal is not marked that way and opens normally:

```sh
curl -L -o /tmp/MDERust.zip https://github.com/ohnotnow/mde-rust/releases/latest/download/MDERust-macos-arm64.zip
ditto -x -k /tmp/MDERust.zip /Applications
open /Applications/MDERust.app
```

If you download the zip from the [releases page](https://github.com/ohnotnow/mde-rust/releases) in a browser instead, macOS refuses to open the app the first time and offers to move it to the Bin. Choose Done, then open System Settings, go to Privacy & Security, scroll to the bottom and press Open Anyway. It only asks once.

### Build it yourself

```sh
git clone https://github.com/ohnotnow/mde-rust.git
cd mde-rust
./build.sh
open build/MDERust.app
```

`./build.sh install` builds the app and moves it into `~/Applications`. A copy already there goes to the Bin. `./build.sh clean` removes the `build` folder.

To tell your own build apart from a release, give it a name: `MDE_VERSION=mine ./build.sh`. Finder's Open With and `mde version` then show that name. Use a name that is not three numbers like `1.2.3`, because the app takes a build with a version like that for a release and offers to replace it with the next one.

Once the app has been opened, "MDE Rust" appears under Open With for Markdown files in Finder. It does not make itself the default.

To run it without building the app:

```sh
cargo run --release -- path/to/file.md
```

## Usage

Everything in this table is also in the menu bar.

| Key | What it does |
| --- | --- |
| Cmd-O | Open a document |
| Cmd-= or Cmd-+ | Bigger text |
| Cmd-- | Smaller text |
| Cmd-0 | Text back to the default size |
| Cmd-T | Next font: system, Georgia, Menlo |
| Cmd-L | Next line spacing |
| Cmd-E | Switch to the editor, or back to the viewer |
| Shift-Cmd-E | Open the file in a separate editor |
| Cmd-S | Save, and stay in the editor |
| Cmd-F | Find in the document |
| Cmd-G, Shift-Cmd-G | Next match, previous match |
| Esc | Leave the editor |
| Cmd-, | Settings |
| Cmd-W | Close the window |
| Cmd-Q | Quit |

### Opening documents

Cmd-O asks for one or more files. Dropping files on a document window opens them too, and the edge of the window lights up while a file is held over it. Each file gets its own window, and one that is already open is brought to the front instead.

Open Recent in the File menu lists the last ten documents, newest first, each with the folder it is in. Clear Menu empties it. The list is kept in `recent.json` beside the settings file. Text piped to `mde` is not added to it.

### From the terminal

The app carries a small `mde` command. Link it into a folder on your PATH:

```sh
ln -s /Applications/MDERust.app/Contents/Resources/mde ~/.local/bin/mde
```

```sh
mde notes.md other.md          # open files
git log -5 | mde               # show piped Markdown, titled from its first line
some-command | mde "My title"  # the same, with a title of your own
mde version
mde self-update
```

Piped text is written to a temporary file under `$TMPDIR/mde-pipes`, which macOS clears out from time to time. `MDE_APP` points the command at a different copy of the app, such as `build/MDERust.app`.

### Updating

Choose Check for Updates in the app menu, or run `mde self-update`. The app never checks by itself.

An update is downloaded from this repository's releases, checked against the release's checksum and started once to make sure this Mac will run it, and only then swapped in for the current app. Quit and reopen the app to use the new version. `mde self-update` asks before it installs, and `-y` skips the question. `mde self-update --check` only reports: it exits with 0 if you are up to date, 1 if there is a newer release and 2 if it could not find out.

A copy built from source does not update itself. It tells you which release is out, and you update it with `git pull` and `./build.sh`.

### Settings

Cmd-, opens the settings window. It sets the text size, the font (any font installed on the machine), the line spacing, the colours for light and dark mode, where new windows open, and the app that Shift-Cmd-E opens files in.

Settings apply to every window and are kept in `~/Library/Application Support/mde-rust/settings.json`.

### Where windows open

A new window opens where the last one was left, at the same size. With a document already open, the next one opens a little down and right of it. Only moving or resizing a window changes the remembered place: opening a second document does not.

"New windows open" in the settings window changes this to the centre of the screen, or to the left or right half of the screen, which leaves the other half free for a terminal. With the centre chosen, a second document still opens a little down and right of the first. With a half chosen, every new window starts on that half, wherever the last one was moved to.

The last position is kept in `window.json` beside the settings file. If the screen it was on is no longer attached, the window opens in the centre.

### Themes

Colours come from a theme. The app starts with its own pair, `uog light` and `uog dark`, and also has the themes that come with Zed built in: One, Ayu and Gruvbox, each in light and dark versions.

Choose one theme for light mode and one for dark mode in the settings window, and the one that matches the system's light or dark setting is used. Both lists hold every theme and can be searched by typing, so choosing the same theme in both keeps it on whatever the system is set to. GPUI Kit's own two, Default Light and Default Dark, are in the lists as well.

To add more, use "Add a theme" in the settings window and choose a Zed theme file. It is converted and kept in a `themes` folder beside the settings file. Zed names colours after the parts of a code editor, so the page, text, links, tables and controls are matched to the nearest of them, and GPUI Kit works out the rest.

Files in GPUI Kit's own theme format can be added the same way, and [its repository has a folder of ready-made ones](https://github.com/longbridge/gpui-kit/tree/main/themes). `themes/uog.json` in this repository is a short example: any colour it leaves out falls back to GPUI Kit's default. The themes folder is watched, so saving a file there updates the open windows.

Each file you have added is listed under "Add a theme" with a Remove button. Removing one deletes the app's copy of the file, after asking, and a mode that was using one of its themes goes back to the app's own.

A file that defines a theme with the same name as a built-in one replaces it. A theme file that cannot be read is ignored, and so far that is only reported on the app's error output.

### Finding text

Cmd-F opens a find bar under the document. Matches are highlighted as you type and the view scrolls to the first one. Return or Cmd-G moves to the next match, Shift-Return or Shift-Cmd-G to the one before, and Esc closes the bar.

Upper and lower case are treated as the same, for unaccented letters only. Find stops at the first 1000 matches, so in a very long document a common word cannot be stepped through to the end.

In the editor, Cmd-F opens the editor's own search instead.

### Editing

Leaving the editor with unsaved changes turns the strip along the bottom into a warning: press Esc again to discard the changes, or any other key to carry on editing. Closing the window, or quitting with Cmd-Q, raises the same warning.

If the file changes on disk while you have unsaved changes, the strip says so. Cmd-S then overwrites the file, and Esc twice discards your changes and shows the new version.

The editor has no syntax colouring.

### Opening in another editor

Shift-Cmd-E hands the file to a separate editor and leaves the window as it is. With nothing set, it uses the first of these that is installed: Visual Studio Code, Cursor, Zed, Sublime Text, BBEdit, Nova, MacVim, TextMate, and failing those TextEdit.

To choose the editor yourself, use "Choose an app" in the settings window.

## Contributing

Fork or clone the repository, check that `./build.sh` gives you a working app, and open a pull request. Please run `cargo fmt` and `cargo test` first. The tests cover the updater, adding themes and the Zed theme conversion, finding text, and the list of recent documents.

## Licence

MIT. See [LICENSE](LICENSE).

The One, Ayu and Gruvbox themes in `themes/zed` are copied unchanged from [Zed's repository](https://github.com/zed-industries/zed/tree/main/assets/themes) (commit `eadffde`). They stay under their own MIT licences, which are beside them and are included in the app.


