//! The About window, which also looks for and installs updates.

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{v_flex, ActiveTheme as _};
use gpui_kit::*;

use crate::settings_view::{settings_scale, side_window};
use crate::update;
use crate::Quit;

/// What the About window has found out about updates.
enum UpdateStatus {
    NotChecked,
    Checking,
    Latest,
    /// A copy built from source hears which release is out, but is not offered it.
    BuiltFromSource(String),
    Available(update::Release),
    Installing(String),
    Installed(String),
    Failed(String),
}

/// The About window: which version this is, and updating it. Nothing is looked up until
/// the user asks.
struct AboutView {
    icon: Arc<Image>,
    status: UpdateStatus,
}

/// The About window and its contents, if it is open.
#[derive(Default)]
pub(crate) struct AboutWindow(Option<(AnyWindowHandle, Entity<AboutView>)>);

impl Global for AboutWindow {}

impl AboutView {
    fn new() -> Self {
        let icon = include_bytes!("../bundle/icon-256.png").to_vec();
        Self {
            icon: Arc::new(Image::from_bytes(ImageFormat::Png, icon)),
            status: UpdateStatus::NotChecked,
        }
    }

    /// Sets the status once a background job has finished.
    fn finish(this: &WeakEntity<Self>, status: UpdateStatus, cx: &mut AsyncApp) {
        // Fails only if the window was closed meanwhile, when there is no one to tell.
        this.update(cx, |view, cx| {
            view.status = status;
            cx.notify();
        })
        .ok();
    }

    /// Asks GitHub which release is the latest.
    fn check(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.status,
            UpdateStatus::Checking | UpdateStatus::Installing(_)
        ) {
            return;
        }
        self.status = UpdateStatus::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async { update::latest_release() })
                .await;
            let status = match found {
                Ok(release) if update::is_newer(&release.version, update::VERSION) => {
                    UpdateStatus::Available(release)
                }
                Ok(release) if !update::is_release() => {
                    UpdateStatus::BuiltFromSource(release.version)
                }
                Ok(_) => UpdateStatus::Latest,
                Err(error) => UpdateStatus::Failed(error),
            };
            Self::finish(&this, status, cx);
        })
        .detach();
    }

    /// Installs the release that `check` found.
    fn install(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Available(release) = &self.status else {
            return;
        };
        let release = release.clone();
        let version = release.version.clone();
        self.status = UpdateStatus::Installing(version.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async move {
                    update::updatable_app()
                        .and_then(|app| update::install(&release, &app, update::try_run))
                })
                .await;
            let status = match installed {
                Ok(()) => UpdateStatus::Installed(version),
                Err(error) => {
                    eprintln!("mde: {error}");
                    UpdateStatus::Failed(error)
                }
            };
            Self::finish(&this, status, cx);
        })
        .detach();
    }
}

impl Render for AboutView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.set_window_title("About MDE Rust");
        window.set_rem_size(cx.theme().font_size * settings_scale(cx));
        let muted = cx.theme().muted_foreground;
        let version = if update::is_release() {
            format!("Version {}", update::VERSION)
        } else {
            "Built from source".to_string()
        };
        let check = |label: &'static str, cx: &mut Context<Self>| {
            Button::new("check")
                .label(label)
                .outline()
                .on_click(cx.listener(|view, _, _, cx| view.check(cx)))
        };
        let (message, button): (String, Option<Button>) = match &self.status {
            UpdateStatus::NotChecked => (String::new(), Some(check("Check for Updates", cx))),
            UpdateStatus::Checking => ("Checking for a newer version…".into(), None),
            UpdateStatus::Latest => (
                "You have the latest version.".into(),
                Some(check("Check Again", cx)),
            ),
            UpdateStatus::BuiltFromSource(latest) => (
                format!(
                    "The latest release is {latest}. This copy was built from source: \
                     to update it, pull the latest code and run build.sh."
                ),
                Some(check("Check Again", cx)),
            ),
            UpdateStatus::Available(release) => (
                format!("Version {} is available.", release.version),
                Some(
                    Button::new("update")
                        .label("Update")
                        .primary()
                        .on_click(cx.listener(|view, _, _, cx| view.install(cx))),
                ),
            ),
            UpdateStatus::Installing(version) => (format!("Installing version {version}…"), None),
            UpdateStatus::Installed(version) => (
                format!("Version {version} is installed. Quit and reopen the app to use it."),
                Some(
                    Button::new("quit")
                        .label("Quit Now")
                        .outline()
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(Quit), cx)),
                ),
            ),
            UpdateStatus::Failed(error) => (error.clone(), Some(check("Try Again", cx))),
        };

        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .child(img(self.icon.clone()).size(rems(6.)))
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("MDE Rust"),
            )
            .child(div().text_color(muted).child(version))
            .child(
                Button::new("site")
                    .label("github.com/ohnotnow/mde-rust")
                    .link()
                    .on_click(|_, _, cx| cx.open_url(update::REPO_URL)),
            )
            .child(div().pt_4().text_center().child(message))
            .children(button)
    }
}

/// Opens the About window, or brings it forward if it is already open. With `check`, it
/// also looks for a newer version.
pub(crate) fn open_about(check: bool, cx: &mut App) {
    if let Some((window, view)) = cx.global::<AboutWindow>().0.clone() {
        if window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            if check {
                view.update(cx, |view, cx| view.check(cx));
            }
            return;
        }
    }
    gpui_kit::open_window(side_window(440., 460., cx), cx, move |window, cx| {
        let view = cx.new(|cx| {
            let mut view = AboutView::new();
            if check {
                view.check(cx);
            }
            view
        });
        cx.global_mut::<AboutWindow>().0 = Some((window.window_handle(), view.clone()));
        view
    })
    .detach_and_log_err(cx);
}
