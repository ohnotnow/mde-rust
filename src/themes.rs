//! Colour themes: the ones built in, and the ones added to the themes folder.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry, ThemeSet};
use gpui_kit::*;

use crate::settings::{change, Settings};
use crate::zed_theme;

// The app's own themes, which it starts with: University of Glasgow colours, light and dark.
const UOG_THEMES: &str = include_str!("../themes/uog.json");
pub(crate) const UOG_THEME_NAMES: [&str; 2] = ["uog light", "uog dark"];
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

/// Loads the themes in the `themes` folder beside the settings file, and loads them again
/// whenever a file there changes.
pub(crate) fn watch_themes(cx: &mut App) {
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
pub(crate) fn apply_themes(cx: &mut App) {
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

/// Adds a theme file to the themes folder, where the watcher picks it up. Returns a
/// sentence for the user either way.
pub(crate) fn import_theme(path: &Path) -> Result<String, String> {
    let folder = Settings::themes_folder().ok_or("There is nowhere to keep themes")?;
    add_theme_file(path, &folder)
}

/// Copies the theme file at `path` into `folder`, unless it is not a theme or one of that
/// name is already there.
fn add_theme_file(path: &Path, folder: &Path) -> Result<String, String> {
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
    let target = folder.join(&name);
    if target.exists() {
        return Err(format!("A theme file called {name} has already been added"));
    }
    std::fs::create_dir_all(folder)
        .and_then(|_| std::fs::write(&target, text))
        .map_err(|error| format!("Could not add {name}: {error}"))?;
    let names: Vec<_> = themes.iter().map(|theme| theme.name.to_string()).collect();
    Ok(format!("Added {}", names.join(", ")))
}

/// The theme files that have been added, each with the names of the themes it holds.
pub(crate) fn added_themes(cx: &App) -> Vec<(PathBuf, Vec<String>)> {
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
pub(crate) fn remove_theme(file: &Path, names: &[String], cx: &mut App) -> Result<String, String> {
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

/// The names of every loaded theme, with those made for dark appearance first if `dark`,
/// and those made for light first if not.
pub(crate) fn theme_names(dark: bool, cx: &App) -> Vec<String> {
    let mut themes = ThemeRegistry::global(cx).sorted_themes();
    // The sort keeps the order within each half.
    themes.sort_by_key(|theme| theme.mode.is_dark() != dark);
    themes
        .into_iter()
        .map(|theme| theme.name.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui_kit::component::ThemeSet;

    use super::{add_theme_file, UOG_THEMES};
    use crate::{zed_theme, TestFolder};

    /// Writes `text` as a file called `name`, as if the user had it somewhere, and returns
    /// where it is and the themes folder to add it to.
    fn chosen(folder: &TestFolder, name: &str, text: &str) -> (PathBuf, PathBuf) {
        let from = folder.path().join("from");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join(name), text).unwrap();
        (from.join(name), folder.path().join("themes"))
    }

    #[test]
    fn a_theme_file_in_this_apps_format_is_copied_as_it_is() {
        let folder = TestFolder::new("theme-own");
        let (file, themes) = chosen(&folder, "mine.json", UOG_THEMES);
        assert_eq!(
            add_theme_file(&file, &themes),
            Ok("Added uog light, uog dark".into())
        );
        assert_eq!(
            std::fs::read_to_string(themes.join("mine.json")).unwrap(),
            UOG_THEMES
        );
    }

    #[test]
    fn a_zed_theme_file_is_converted_as_it_is_added() {
        let folder = TestFolder::new("theme-zed");
        let (file, themes) = chosen(&folder, "one.json", zed_theme::BUNDLED[0]);
        assert_eq!(
            add_theme_file(&file, &themes),
            Ok("Added One Dark, One Light".into())
        );
        let kept = std::fs::read_to_string(themes.join("one.json")).unwrap();
        assert!(!zed_theme::is_zed(&serde_json::from_str(&kept).unwrap()));
        assert_eq!(
            serde_json::from_str::<ThemeSet>(&kept)
                .unwrap()
                .themes
                .len(),
            2
        );
    }

    #[test]
    fn a_file_with_the_name_of_one_already_added_is_refused_and_the_first_is_kept() {
        let folder = TestFolder::new("theme-twice");
        let (file, themes) = chosen(&folder, "one.json", UOG_THEMES);
        add_theme_file(&file, &themes).unwrap();
        std::fs::write(&file, zed_theme::BUNDLED[0]).unwrap();
        assert_eq!(
            add_theme_file(&file, &themes),
            Err("A theme file called one.json has already been added".into())
        );
        assert_eq!(
            std::fs::read_to_string(themes.join("one.json")).unwrap(),
            UOG_THEMES
        );
    }

    #[test]
    fn a_file_that_is_not_a_theme_is_refused_and_nothing_is_kept() {
        let folder = TestFolder::new("theme-not");
        let (file, themes) = chosen(&folder, "notes.txt", "Remember the milk");
        let refused = add_theme_file(&file, &themes).unwrap_err();
        assert!(
            refused.starts_with("notes.txt is not a theme this app can read"),
            "{refused}"
        );
        assert!(!themes.exists());
    }

    #[test]
    fn a_theme_file_with_no_themes_in_it_is_refused() {
        let folder = TestFolder::new("theme-empty");
        let (file, themes) = chosen(&folder, "empty.json", r#"{"name": "Empty", "themes": []}"#);
        assert_eq!(
            add_theme_file(&file, &themes),
            Err("empty.json has no themes in it".into())
        );
        assert!(!themes.exists());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_reported() {
        let folder = TestFolder::new("theme-missing");
        let themes = folder.path().join("themes");
        let refused = add_theme_file(&folder.path().join("gone.json"), &themes).unwrap_err();
        assert!(refused.starts_with("Could not read gone.json"), "{refused}");
    }
}
