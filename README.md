# mde-rust

A Markdown viewer for macOS with a built-in editor for quick fixes, written in Rust on [GPUI Kit](https://gpui-kit.com).

It is a port of [mde](https://github.com/ohnotnow/mde), a Swift app that does the same thing but using a web view.

## What it does

Open a `.md` file a view it rendered in a more pleasant way. The window auto-reloads if the file changes on disk.

Cmd-E brings up an editor for quick edits and fixes (Cmd-S to save, Cmd-E or Esc to get back to the viewer).

Remote images and inline `data:` images are refused just as a bit of a safety net.

YAML front-matter is shown as a code block above the document.

**Note**: So far it has only been built and run on macOS, but _should_ not be too much work to get it to run on Linux or Windows.

## Prerequisites

macOS 15 or later. The downloadable app is built for Apple silicon Macs only.

To build it yourself you also need:

- Rust and Cargo. It was developed with 1.100.1 and older versions have not been tried.
- Current Xcode.

## Getting started

### Download the app

The app is not signed with an Apple developer account, so macOS will nag you.  Download via a  Terminal might get you far enough:

```sh
curl -L -o /tmp/MDERust.zip https://github.com/ohnotnow/mde-rust/releases/latest/download/MDERust-macos-arm64.zip
ditto -x -k /tmp/MDERust.zip /Applications
open /Applications/MDERust.app
```

If you download the zip from the [releases page](https://github.com/ohnotnow/mde-rust/releases) in a browser instead, macOS refuses to open the app. But if you go to your System Settings, then  Privacy & Security, scroll to the bottom and press Open Anyway macOS might be happy.  If not - build it from source.

### Build it yourself

```sh
git clone https://github.com/ohnotnow/mde-rust.git
cd mde-rust
./build.sh
open build/MDERust.app
```

`./build.sh install` builds the app and moves it into `~/Applications`. A copy already there goes to the Bin. `./build.sh clean` removes the `build` folder.

To tell your own build apart from a release, give it a name: `MDE_VERSION=mine ./build.sh`. Finder's Open With and `mde version` then show that name. Use a name that is not three numbers like `1.2.3` to avoid confusion with real releases on GitHub.

Once the app has been opened, "MDE Rust" appears under Open With for Markdown files in Finder.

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

### Opening documents from the terminal

The app carries a small `mde` command. Link it into a folder on your PATH, eg:

```sh
ln -s ~/Applications/MDERust.app/Contents/Resources/mde ~/.local/bin/mde
```

```sh
mde notes.md other.md          # open files
git log -5 | mde               # show piped Markdown, titled from its first line
some-command | mde "My title"  # the same, with a title of your own
mde version
mde self-update
```

`MDE_APP` points the command at a different copy of the app, such as `build/MDERust.app` if you're working on the code and want to point to your own build.

### Updating

Choose Check for Updates in the app menu, or run `mde self-update`. The app doesn't check by itself.

An update is downloaded from this GitHub repository's releases, checked against the release's checksum and started once to make sure this Mac will run it, and only then swapped in for the current app.

### Settings

Cmd-, opens the settings window. Font size, theme, default window position, etc are in there.

Settings are kept in `~/Library/Application Support/mde-rust/settings.json`.

If you have the window position set to the default of 'last place it was open' then the  position is kept in `window.json` in the same directory.

### Themes

The app comes with a few themes - a custom 'uog' one and a few from GPUI-kit and Zed.  You can choose which theme you want for both light and dark mode.

To add more, use "Add a theme" in the settings window and choose a Zed theme file. It is converted** to match GPUI-kit and kept in a `themes` folder beside the settings file. 

**Zed names colours after the parts of a code editor, so the page, text, links, tables and controls are matched to the nearest of them, and GPUI Kit works out the rest.

Files in GPUI Kit's own theme format can be added the same way, and [its repository has a folder of ready-made ones](https://github.com/longbridge/gpui-kit/tree/main/themes). `themes/uog.json` in this repository is a short example: any colour it leaves out falls back to GPUI Kit's default. The themes folder is watched, so saving a file there updates the open windows.

### Opening in another editor

If you'd rather not use the built-in editor, Shift-Cmd-E will open the file in an external  editor. If you've not specified which, it tries these in order: Visual Studio Code, Cursor, Zed, Sublime Text, BBEdit, Nova, MacVim, TextMate, and failing those TextEdit.

To choose the editor yourself, use "Choose an app" in the settings window.

## Contributing

Please just post an issue about bugs or features.

## Licence

MIT. See [LICENSE](LICENSE).

The One, Ayu and Gruvbox themes in `themes/zed` are copied unchanged from [Zed's repository](https://github.com/zed-industries/zed/tree/main/assets/themes) (commit `eadffde`). They stay under their own MIT licences, which are beside them and are included in the app.


