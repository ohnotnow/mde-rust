# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.4] - 2026-12-25
### Changed
- Releases are built with the current stable Rust, instead of whichever version GitHub's build machine has. Nothing else has changed.

## [0.3.3] - 2026-12-21
### Added
- The arrow keys now scroll the document. Yes, in a document viewer. We are as surprised as you are that they didn't before.
- While we were in there: Page Up and Page Down, Space and Shift-Space, and Cmd-Up, Cmd-Down, Home and End for the start and end of the document.

## [0.3.2] - 2026-12-21
### Fixed
- Forgot to update the changelog...

## [0.3.1] - 2026-12-21
### Added
- build script now has an install and clean commands
- MDE_VERSION environment variable controls the version in the apps Info.plist

## [0.3.0] - 2026-12-20
### Added
- Open (Cmd-O) in the File menu, for one or more files.
- Open Recent in the File menu, listing the last ten documents, with Clear Menu.
- Files dropped on a document window are opened.
- A new window opens where the last one was left, at the same size.
- A "New windows open" setting: where the last one was, the centre of the screen, or the left or right half.
- The themes that come with Zed are built in: One, Ayu and Gruvbox.
- "Add a theme" takes a Zed theme file and converts it.
- A Remove button for each theme file that has been added.

### Changed
- Both theme lists hold every theme and can be searched, so one theme can be used in light and dark mode.
- A window with no document says how to open one.

### Fixed
- A second document window no longer opens a title bar taller than the first.

## [0.2.0] - 2026-12-19

## [0.1.1] - 2026-12-19

## [0.1.0] - 2026-12-19

[Unreleased]: https://github.com/ohnotnow/mde-rust/compare/0.3.4...HEAD
[0.3.4]: https://github.com/ohnotnow/mde-rust/compare/0.3.3...0.3.4
[0.3.3]: https://github.com/ohnotnow/mde-rust/compare/0.3.2...0.3.3
[0.3.2]: https://github.com/ohnotnow/mde-rust/compare/0.3.1...0.3.2
[0.3.1]: https://github.com/ohnotnow/mde-rust/compare/0.3.0...0.3.1
[0.3.0]: https://github.com/ohnotnow/mde-rust/compare/0.2.0...0.3.0
[0.2.0]: https://github.com/ohnotnow/mde-rust/compare/0.1.1...0.2.0
[0.1.1]: https://github.com/ohnotnow/mde-rust/compare/0.1.0...0.1.1
[0.1.0]: https://github.com/ohnotnow/mde-rust/releases/tag/0.1.0
