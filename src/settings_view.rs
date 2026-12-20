//! The settings window.

use std::path::{Path, PathBuf};

use gpui_kit::component::button::Button;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{
    h_flex, v_flex, ActiveTheme as _, Icon, IconName, ThemeRegistry, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::settings::{
    change, Settings, DEFAULT_FONT_SIZE, FONTS, LINE_HEIGHTS, LINE_HEIGHT_NAMES, PLACEMENTS,
    PLACEMENT_NAMES, SYSTEM_FONT_NAME,
};
use crate::themes::{added_themes, apply_themes, import_theme, remove_theme, theme_names};
use crate::{ZoomIn, ZoomOut};

type Choices = SelectState<SearchableVec<String>>;

/// The settings window. Each list shows the current setting and changes it when picked.
struct SettingsView {
    font: Entity<Choices>,
    line_height: Entity<Choices>,
    light_theme: Entity<Choices>,
    dark_theme: Entity<Choices>,
    new_windows: Entity<Choices>,
    _subscriptions: Vec<Subscription>,
}

/// The settings window, if it is open, so a second one is never opened.
#[derive(Default)]
pub(crate) struct SettingsWindow(Option<AnyWindowHandle>);

impl Global for SettingsWindow {}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut fonts = cx.text_system().all_font_names();
        fonts.sort();
        fonts.dedup();
        fonts.insert(0, SYSTEM_FONT_NAME.into());
        let spacings = LINE_HEIGHT_NAMES.map(String::from).to_vec();
        // A list that can be long can be searched by typing: there can be hundreds of fonts.
        let list =
            |items: Vec<String>, searchable: bool, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| {
                    SelectState::new(SearchableVec::new(items), None, window, cx)
                        .searchable(searchable)
                })
            };
        let font = list(fonts, true, window, cx);
        let line_height = list(spacings, false, window, cx);
        let light_theme = list(Vec::new(), true, window, cx);
        let dark_theme = list(Vec::new(), true, window, cx);
        let placements = PLACEMENT_NAMES.map(String::from).to_vec();
        let new_windows = list(placements, false, window, cx);

        // Each list saves its setting when something is picked from it.
        let picked = |list: &Entity<Choices>,
                      save: fn(&mut Settings, &str),
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            cx.subscribe_in(
                list,
                window,
                move |_, _, event: &SelectEvent<SearchableVec<String>>, _, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        let value = value.clone();
                        change(cx, |settings| save(settings, &value));
                        apply_themes(cx);
                    }
                },
            )
        };
        let subscriptions = vec![
            picked(
                &font,
                |settings, name| {
                    settings.font = if name == SYSTEM_FONT_NAME {
                        FONTS[0].into()
                    } else {
                        name.into()
                    }
                },
                window,
                cx,
            ),
            picked(
                &line_height,
                |settings, name| {
                    if let Some(index) = LINE_HEIGHT_NAMES.iter().position(|n| *n == name) {
                        settings.line_height = LINE_HEIGHTS[index];
                    }
                },
                window,
                cx,
            ),
            picked(
                &light_theme,
                |settings, name| settings.light_theme = name.into(),
                window,
                cx,
            ),
            picked(
                &dark_theme,
                |settings, name| settings.dark_theme = name.into(),
                window,
                cx,
            ),
            picked(
                &new_windows,
                |settings, name| {
                    if let Some(index) = PLACEMENT_NAMES.iter().position(|n| *n == name) {
                        settings.new_windows = PLACEMENTS[index];
                    }
                },
                window,
                cx,
            ),
            // Keys such as Cmd-T change settings too, and a new theme file changes the lists.
            cx.observe_global_in::<Settings>(window, Self::show_settings),
            cx.observe_global_in::<ThemeRegistry>(window, Self::show_settings),
        ];
        let mut view = Self {
            font,
            line_height,
            light_theme,
            dark_theme,
            new_windows,
            _subscriptions: subscriptions,
        };
        view.show_settings(window, cx);
        view
    }

    /// Makes every list show the current setting.
    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.global::<Settings>();
        let font = if settings.font == FONTS[0] {
            SYSTEM_FONT_NAME.to_string()
        } else {
            settings.font.clone()
        };
        let spacing = LINE_HEIGHTS
            .iter()
            .position(|height| *height == settings.line_height)
            .map(|index| LINE_HEIGHT_NAMES[index].to_string());
        let placement = PLACEMENTS
            .iter()
            .position(|placement| *placement == settings.new_windows)
            .map(|index| PLACEMENT_NAMES[index].to_string());
        let (light, dark) = (settings.light_theme.clone(), settings.dark_theme.clone());
        let (lights, darks) = (theme_names(false, cx), theme_names(true, cx));
        self.font
            .update(cx, |list, cx| list.set_selected_value(&font, window, cx));
        if let Some(spacing) = spacing {
            self.line_height
                .update(cx, |list, cx| list.set_selected_value(&spacing, window, cx));
        }
        self.light_theme.update(cx, |list, cx| {
            list.set_items(SearchableVec::new(lights), window, cx);
            list.set_selected_value(&light, window, cx);
        });
        self.dark_theme.update(cx, |list, cx| {
            list.set_items(SearchableVec::new(darks), window, cx);
            list.set_selected_value(&dark, window, cx);
        });
        if let Some(placement) = placement {
            self.new_windows.update(cx, |list, cx| {
                list.set_selected_value(&placement, window, cx)
            });
        }
        // The window also shows settings outside the lists, so draw it again.
        cx.notify();
    }

    /// Asks for a file, then runs `then` on the settings with the file chosen and reports
    /// what it returns.
    fn choose_file(
        &mut self,
        prompt: &'static str,
        then: fn(&Path, &mut App) -> Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |_, cx| {
            let outcome = match chosen.await {
                Ok(Ok(Some(paths))) => match paths.first() {
                    Some(path) => cx.update(|_, cx| then(path, cx)).unwrap_or_else(|error| {
                        Err(format!("The settings window has closed: {error}"))
                    }),
                    None => return,
                },
                // The file chooser was cancelled.
                Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(format!("Could not show the file chooser: {error}")),
                Err(error) => Err(format!("Could not show the file chooser: {error}")),
            };
            // Fails only if the window has closed, when there is nowhere to show it.
            cx.update(|window, cx| window.push_notification(outcome_note(outcome), cx))
                .ok();
        })
        .detach();
    }

    /// Asks whether to remove the themes that were added from `file`, and removes them on
    /// a yes.
    fn confirm_remove(
        &mut self,
        file: PathBuf,
        names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file_name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Remove {}?", names.join(", ")),
            Some(&format!(
                "The app's copy of {file_name} is deleted. You can add the file again later."
            )),
            &["Remove", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |_, cx| {
            if answer.await != Ok(0) {
                return;
            }
            cx.update(|window, cx| {
                let outcome = remove_theme(&file, &names, cx);
                window.push_notification(outcome_note(outcome), cx)
            })
            .ok();
        })
        .detach();
    }
}

/// The message that tells the user how something went. A failure stays up until dismissed.
fn outcome_note(outcome: Result<String, String>) -> Notification {
    match outcome {
        Ok(message) => Notification::success(message),
        Err(message) => {
            eprintln!("mde: {message}");
            Notification::error(message).autohide(false)
        }
    }
}

/// An app's name without its folder or ".app", for showing to the user.
fn editor_name(app: &str) -> String {
    Path::new(app)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| app.into())
}

/// How much bigger than usual the settings window draws itself: it follows the reading
/// size, within what still fits on a screen.
pub(crate) fn settings_scale(cx: &App) -> f32 {
    (cx.global::<Settings>().font_size / DEFAULT_FONT_SIZE).clamp(1., 1.4)
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("MDE Settings");
        // Everything below is sized in rems, so labels and controls grow together.
        window.set_rem_size(cx.theme().font_size * settings_scale(cx));
        let settings = cx.global::<Settings>();
        let reading_size = settings.font_size;
        let editor = match &settings.external_editor {
            Some(app) => editor_name(app),
            None => "the first editor it finds, such as VS Code or Zed".into(),
        };
        let editor_chosen = settings.external_editor.is_some();
        let muted = cx.theme().muted_foreground;

        // One setting: what it is on the left, the control that changes it on the right.
        let row =
            |title: SharedString, about: Option<String>, control: AnyElement| {
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .child(
                        v_flex().flex_1().min_w_0().gap_1().child(title).when_some(
                            about,
                            |this, about| {
                                this.child(div().text_sm().text_color(muted).child(about))
                            },
                        ),
                    )
                    .child(control)
            };
        let list = |state: &Entity<Choices>| {
            div()
                .w(rems(15.))
                .flex_none()
                .child(Select::new(state))
                .into_any_element()
        };
        let group = |title: &'static str| GroupBox::new().id(title).fill().title(title);

        let text_size = h_flex()
            .gap_3()
            .items_center()
            .child(
                Button::new("smaller")
                    .icon(Icon::new(IconName::Minus))
                    .accessibility_label("Smaller text")
                    .outline()
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomOut), cx)),
            )
            .child(
                div()
                    .w(rems(2.5))
                    .text_center()
                    .child(format!("{reading_size}")),
            )
            .child(
                Button::new("bigger")
                    .icon(Icon::new(IconName::Plus))
                    .accessibility_label("Bigger text")
                    .outline()
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomIn), cx)),
            )
            .into_any_element();
        let add_theme = Button::new("add-theme")
            .label("Choose a file")
            .outline()
            .on_click(cx.listener(|view, _, window, cx| {
                view.choose_file("Add theme", |path, _| import_theme(path), window, cx)
            }))
            .into_any_element();
        // One row for each theme file that has been added, to take it away again.
        let added: Vec<_> = added_themes(cx)
            .into_iter()
            .enumerate()
            .map(|(index, (file, names))| {
                let title = names.join(", ");
                let from = file
                    .file_name()
                    .map(|name| format!("Added from {}", name.to_string_lossy()));
                let remove = Button::new(("remove-theme", index))
                    .label("Remove")
                    .accessibility_label(format!("Remove {title}"))
                    .outline()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.confirm_remove(file.clone(), names.clone(), window, cx)
                    }))
                    .into_any_element();
                row(title.into(), from, remove)
            })
            .collect();
        let choose_editor = h_flex()
            .gap_2()
            .child(
                Button::new("choose-editor")
                    .label("Choose an app")
                    .outline()
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.choose_file(
                            "Use this app",
                            |path, cx| {
                                let app = path.to_string_lossy().into_owned();
                                change(cx, |settings| settings.external_editor = Some(app.clone()));
                                Ok(format!("Shift-Cmd-E now opens {}", editor_name(&app)))
                            },
                            window,
                            cx,
                        )
                    })),
            )
            // Only offered when there is a choice to undo.
            .when(editor_chosen, |this| {
                this.child(
                    Button::new("auto-editor")
                        .label("Go back to automatic")
                        .outline()
                        .on_click(|_, _, cx| {
                            change(cx, |settings| settings.external_editor = None)
                        }),
                )
            })
            .into_any_element();

        div().id("settings").size_full().overflow_y_scroll().child(
            v_flex()
                .p_6()
                .gap_6()
                .child(
                    group("Text")
                        .child(row("Text size".into(), None, text_size))
                        .child(row("Font".into(), None, list(&self.font)))
                        .child(row("Line spacing".into(), None, list(&self.line_height))),
                )
                .child(
                    group("Colours")
                        .child(row("In light mode".into(), None, list(&self.light_theme)))
                        .child(row("In dark mode".into(), None, list(&self.dark_theme)))
                        .child(row(
                            "Add a theme".into(),
                            Some(
                                "Adds the colour themes in a Zed theme file to the lists above"
                                    .into(),
                            ),
                            add_theme,
                        ))
                        .children(added),
                )
                .child(group("Windows").child(row(
                    "New windows open".into(),
                    None,
                    list(&self.new_windows),
                )))
                .child(group("Editing").child(row(
                    "Open in another editor".into(),
                    Some(format!("Shift-Cmd-E opens the file in {editor}")),
                    choose_editor,
                ))),
        )
    }
}

/// Options for a window beside the documents, such as Settings: centred, and big enough to
/// show everything at the size it will be drawn, if the screen allows.
pub(crate) fn side_window(width: f32, height: f32, cx: &App) -> WindowOptions {
    let scale = settings_scale(cx);
    let mut wanted = size(px(width * scale), px(height * scale));
    if let Some(display) = cx.primary_display() {
        wanted.height = wanted.height.min(display.bounds().size.height - px(120.));
    }
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, wanted, cx))),
        ..Default::default()
    }
}

/// Opens the settings window, or brings it forward if it is already open.
pub(crate) fn open_settings(cx: &mut App) {
    if let Some(window) = cx.global::<SettingsWindow>().0 {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
    }
    gpui_kit::open_window(side_window(640., 760., cx), cx, |window, cx| {
        cx.global_mut::<SettingsWindow>().0 = Some(window.window_handle());
        cx.new(|cx| SettingsView::new(window, cx))
    })
    .detach_and_log_err(cx);
}

#[cfg(test)]
mod tests {
    use super::editor_name;

    #[test]
    fn an_app_is_shown_by_its_name_alone() {
        assert_eq!(
            editor_name("/Applications/Visual Studio Code.app"),
            "Visual Studio Code"
        );
        assert_eq!(editor_name("Zed.app"), "Zed");
        assert_eq!(editor_name("BBEdit"), "BBEdit");
    }
}
