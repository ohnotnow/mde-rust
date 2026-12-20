//! Turns a Zed theme file into the theme format this app reads, which is GPUI Kit's.
//!
//! The two have the same outline: a named set of themes, each of them light or dark. Zed
//! keeps a theme's colours under "style", named after the parts of a code editor. This
//! app's format keeps the window's colours under "colors" with names of its own, and takes
//! the editor and syntax colours under "highlight" as Zed writes them.

use serde_json::{Map, Value};

/// A colour this app's format names, and where a Zed theme keeps it: the first of the Zed
/// names that the theme sets is used. GPUI Kit works out the colours not listed here from
/// the ones that are.
const COLOURS: &[(&str, &[&str])] = &[
    // The page is Zed's editor, not the frame around it.
    ("background", &["editor.background", "background"]),
    ("foreground", &["editor.foreground", "text"]),
    ("border", &["border"]),
    (
        "muted.background",
        &["surface.background", "element.background"],
    ),
    ("muted.foreground", &["text.muted"]),
    ("primary.background", &["text.accent"]),
    ("secondary.background", &["element.background"]),
    ("secondary.hover.background", &["element.hover"]),
    ("secondary.active.background", &["element.active"]),
    ("accent.background", &["element.hover"]),
    ("link", &["text.accent"]),
    ("link.hover", &["link_text.hover"]),
    ("link.active", &["link_text.hover"]),
    ("popover.background", &["elevated_surface.background"]),
    // A table's rows are drawn on the muted colour, so its head needs another: the frame
    // of Zed's window is a step further from the page.
    ("table.head.background", &["background"]),
    ("table.head.foreground", &["text", "editor.foreground"]),
    ("ring", &["border.focused"]),
    (
        "scrollbar.thumb.background",
        &["scrollbar.thumb.background"],
    ),
    (
        "scrollbar.thumb.hover.background",
        &["scrollbar.thumb.hover_background"],
    ),
    ("danger.background", &["error"]),
    ("warning.background", &["warning"]),
    ("success.background", &["success"]),
    ("info.background", &["info"]),
];

/// The theme files that come with Zed, as Zed publishes them. Their licences are beside
/// them in themes/zed.
pub const BUNDLED: [&str; 3] = [
    include_str!("../themes/zed/one/one.json"),
    include_str!("../themes/zed/ayu/ayu.json"),
    include_str!("../themes/zed/gruvbox/gruvbox.json"),
];

/// The solid colours that have text drawn on them.
const SOLIDS: [&str; 5] = ["primary", "danger", "warning", "success", "info"];

/// Whether `file` is a Zed theme file. This app's own format has the same outline, but
/// only Zed's has a "style" in each theme.
pub fn is_zed(file: &Value) -> bool {
    file["themes"][0]["style"].is_object()
}

/// The Zed theme file `file` in this app's format.
pub fn convert(file: &Value) -> Value {
    let mut set = Map::new();
    copy_text(&mut set, "name", &file["name"]);
    copy_text(&mut set, "author", &file["author"]);
    let themes = file["themes"].as_array().into_iter().flatten().map(theme);
    set.insert("themes".into(), themes.collect());
    set.into()
}

fn theme(zed: &Value) -> Value {
    let style = &zed["style"];
    let mut colours = Map::new();
    for (ours, theirs) in COLOURS {
        if let Some(colour) = theirs.iter().find(|name| style[**name].is_string()) {
            copy_text(&mut colours, ours, &style[*colour]);
        }
    }
    // Zed keeps the text cursor and the selection with the colours of the people sharing a
    // document. The first of them is the user.
    let user = &style["players"][0];
    copy_text(&mut colours, "caret", &user["cursor"]);
    copy_text(&mut colours, "selection.background", &user["selection"]);

    // Zed has no colour for text on a solid colour, such as the unsaved-changes warning.
    // Of the page and its text, the one that stands out more against the solid is used.
    let page: Vec<Value> = ["background", "foreground"]
        .iter()
        .filter_map(|name| colours.get(*name).cloned())
        .collect();
    for solid in SOLIDS {
        let Some(behind) = colours
            .get(&format!("{solid}.background"))
            .and_then(Value::as_str)
            .and_then(brightness)
        else {
            continue;
        };
        let clearest = page
            .iter()
            .filter_map(|colour| Some((colour, (brightness(colour.as_str()?)? - behind).abs())))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((colour, _)) = clearest {
            colours.insert(format!("{solid}.foreground"), colour.clone());
        }
    }

    let mut theme = Map::new();
    copy_text(&mut theme, "name", &zed["name"]);
    copy_text(&mut theme, "mode", &zed["appearance"]);
    theme.insert("colors".into(), colours.into());
    theme.insert("highlight".into(), style.clone());
    theme.into()
}

/// Puts `value` into `map` under `name`, if it is text.
fn copy_text(map: &mut Map<String, Value>, name: &str, value: &Value) {
    if value.is_string() {
        map.insert(name.into(), value.clone());
    }
}

/// How bright a colour written as "#rrggbb" looks, from 0 to 255. Anything after the
/// first six digits is ignored.
fn brightness(colour: &str) -> Option<f32> {
    let hex = colour.strip_prefix('#')?;
    let part = |at: usize| {
        let digits = hex.get(at..at + 2)?;
        u8::from_str_radix(digits, 16).ok().map(f32::from)
    };
    Some(0.299 * part(0)? + 0.587 * part(2)? + 0.114 * part(4)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn zed_file() -> Value {
        json!({
            "$schema": "https://zed.dev/schema/themes/v0.2.0.json",
            "name": "Test",
            "author": "Somebody",
            "themes": [
                {
                    "name": "Test Dark",
                    "appearance": "dark",
                    "style": {
                        "background": "#111111ff",
                        "editor.background": "#202020ff",
                        "editor.foreground": "#e0e0e0ff",
                        "text": "#ffffffff",
                        "text.muted": "#909090ff",
                        "text.accent": "#70a0ffff",
                        "border": "#404040ff",
                        "surface.background": "#282828ff",
                        "warning": "#ffd000ff",
                        "error": "#701010ff",
                        "icon": null,
                        "players": [
                            { "cursor": "#70a0ffff", "background": "#70a0ffff", "selection": "#70a0ff40" },
                            { "cursor": "#ff0000ff", "background": "#ff0000ff", "selection": "#ff000040" }
                        ],
                        "syntax": {
                            "comment": { "color": "#808080ff", "font_style": "italic", "font_weight": null },
                            "keyword": { "color": "#c080ffff", "font_style": null, "font_weight": 700 }
                        }
                    }
                },
                {
                    "name": "Test Light",
                    "appearance": "light",
                    "style": {
                        "background": "#fafafaff",
                        "text": "#202020ff",
                        "syntax": {}
                    }
                }
            ]
        })
    }

    #[test]
    fn a_zed_file_is_told_apart_from_this_apps_own_format() {
        assert!(is_zed(&zed_file()));
        let ours: Value = serde_json::from_str(include_str!("../themes/uog.json")).unwrap();
        assert!(!is_zed(&ours));
        assert!(!is_zed(&json!("not a theme")));
    }

    #[test]
    fn each_theme_keeps_its_name_and_whether_it_is_light_or_dark() {
        let converted = convert(&zed_file());
        assert_eq!(converted["name"], "Test");
        assert_eq!(converted["author"], "Somebody");
        assert_eq!(converted["themes"][0]["name"], "Test Dark");
        assert_eq!(converted["themes"][0]["mode"], "dark");
        assert_eq!(converted["themes"][1]["name"], "Test Light");
        assert_eq!(converted["themes"][1]["mode"], "light");
    }

    #[test]
    fn the_page_takes_the_editors_colours_and_falls_back_to_the_windows() {
        let converted = convert(&zed_file());
        let dark = &converted["themes"][0]["colors"];
        assert_eq!(dark["background"], "#202020ff");
        assert_eq!(dark["foreground"], "#e0e0e0ff");
        assert_eq!(dark["muted.foreground"], "#909090ff");
        assert_eq!(dark["link"], "#70a0ffff");
        assert_eq!(dark["table.head.background"], "#111111ff");
        // The second theme sets no editor colours.
        let light = &converted["themes"][1]["colors"];
        assert_eq!(light["background"], "#fafafaff");
        assert_eq!(light["foreground"], "#202020ff");
    }

    #[test]
    fn a_colour_the_zed_theme_leaves_out_or_sets_to_null_is_left_out() {
        let converted = convert(&zed_file());
        // The second theme sets a background and a text colour, which feed these four.
        let light = converted["themes"][1]["colors"].as_object().unwrap();
        let mut names: Vec<_> = light.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "background",
                "foreground",
                "table.head.background",
                "table.head.foreground"
            ]
        );
        let dark = converted["themes"][0]["colors"].as_object().unwrap();
        assert!(!dark.contains_key("popover.background"));
    }

    #[test]
    fn the_caret_and_selection_are_the_first_players() {
        let converted = convert(&zed_file());
        let dark = &converted["themes"][0]["colors"];
        assert_eq!(dark["caret"], "#70a0ffff");
        assert_eq!(dark["selection.background"], "#70a0ff40");
    }

    #[test]
    fn text_on_a_solid_colour_is_whichever_page_colour_stands_out_more() {
        let converted = convert(&zed_file());
        let dark = &converted["themes"][0]["colors"];
        // On bright yellow the dark page colour is clearer; on dark red the pale text is.
        assert_eq!(dark["warning.foreground"], "#202020ff");
        assert_eq!(dark["danger.foreground"], "#e0e0e0ff");
    }

    #[test]
    fn the_themes_that_come_with_zed_convert_into_ones_the_app_can_load() {
        let mut names = Vec::new();
        for file in BUNDLED {
            let file: Value = serde_json::from_str(file).unwrap();
            assert!(is_zed(&file));
            let set: gpui_kit::component::ThemeSet =
                serde_json::from_value(convert(&file)).unwrap();
            for theme in &set.themes {
                assert!(
                    theme.colors.background.is_some(),
                    "{} has a page colour",
                    theme.name
                );
                names.push(theme.name.to_string());
            }
        }
        assert_eq!(names.len(), 11, "{names:?}");
        assert!(names.contains(&"One Dark".to_string()));
        assert!(names.contains(&"Gruvbox Light".to_string()));
    }

    #[test]
    fn the_converted_file_is_one_the_app_can_load() {
        let converted = convert(&zed_file());
        let set: gpui_kit::component::ThemeSet = serde_json::from_value(converted).unwrap();
        assert_eq!(set.themes.len(), 2);
        assert!(set.themes[0].mode.is_dark());
        assert!(set.themes[0].highlight.is_some());
    }
}
