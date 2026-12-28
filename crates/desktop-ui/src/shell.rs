//! The window: navigation, account switch, status line and the open page.

use crate::material::{self, Button};
use crate::pages::{self, Destination};
use crate::session::{Changed, Session, session};
use crate::widgets::empty;
use crate::{services, text, theme};
use application::Notice;
use domain::{Language, ThemeChoice};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, TitleBar, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::collections::HashMap;

gpui_kit::actions!(
    harbor,
    [ToggleSidebar, Refresh, GoOverview, GoUpload, GoDownloads, GoLibrary, GoTransfers, GoSettings, PauseAll, ResumeAll]
);

/// The key with the main modifier of the system.
#[cfg(target_os = "macos")]
macro_rules! main_key {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! main_key {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(main_key!("b"), ToggleSidebar, None),
        KeyBinding::new("f5", Refresh, None),
        KeyBinding::new(main_key!("1"), GoOverview, None),
        KeyBinding::new(main_key!("u"), GoUpload, None),
        KeyBinding::new(main_key!("d"), GoDownloads, None),
        KeyBinding::new(main_key!("l"), GoLibrary, None),
        KeyBinding::new(main_key!("t"), GoTransfers, None),
        KeyBinding::new(main_key!(","), GoSettings, None),
    ]);
}

pub fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1240.), px(800.)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(860.), px(560.))),
        ..TitleBar::window_options()
    }
}

pub struct Shell {
    destination: Destination,
    /// Open pages. All of them belong to the current account: switching
    /// drops them, so a selection never acts on another account.
    open: HashMap<Destination, AnyView>,
    collapsed: bool,
    look: (Language, ThemeChoice),
    focus: FocusHandle,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = session(cx);
        let settings = &session.read(cx).settings;
        let look = (settings.language, settings.theme);
        theme::apply(look.1, Some(window), cx);
        let mut account = session.read(cx).account.clone();
        cx.subscribe_in(&session, window, move |this, session, change: &Changed, window, cx| match change {
            Changed::Accounts => {
                let now = session.read(cx).account.clone();
                if now != account {
                    account = now;
                    this.open.clear();
                }
                cx.notify();
            }
            Changed::Settings => this.apply_look(session, window, cx),
            Changed::Notice(notice) => announce(notice, session, window, cx),
            Changed::Transfers | Changed::Live => cx.notify(),
            Changed::Library(_) | Changed::Backup => {}
        })
        .detach();
        cx.observe_window_appearance(window, |_, window, cx| {
            let choice = crate::session::session(cx).read(cx).settings.theme;
            theme::apply(choice, Some(window), cx);
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let destination = if session.read(cx).profiles.is_empty() { Destination::Accounts } else { Destination::Overview };
        Self { destination, open: HashMap::new(), collapsed: false, look, focus }
    }

    fn apply_look(&mut self, session: &Entity<Session>, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &session.read(cx).settings;
        let look = (settings.language, settings.theme);
        if look.0 != self.look.0 {
            text::set_language(look.0);
            // Pages keep translated text in their fields and columns.
            self.open.clear();
        }
        if look.1 != self.look.1 {
            theme::apply(look.1, Some(window), cx);
        }
        self.look = look;
        cx.refresh_windows();
    }

    pub fn go(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.destination = destination;
        cx.notify();
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(view) = self.open.get(&self.destination) {
            return view.clone().into_any_element();
        }
        let account = session(cx).read(cx).account.clone();
        match pages::build(self.destination, account, window, cx) {
            Some(view) => {
                self.open.insert(self.destination, view.clone());
                view.into_any_element()
            }
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_4()
                .child(empty(IconName::CircleUserRound, t!("shell.no_account"), t!("shell.no_account_hint"), cx).h_auto())
                .child(
                    Button::new("add-first-account")
                        .primary()
                        .label(t!("accounts.add").into_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.go(Destination::Accounts, cx))),
                )
                .pb_12()
                .into_any_element(),
        }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let collapsed = self.collapsed;
        let totals = session(cx).read(cx).totals;
        let open = totals.queued + totals.running;
        let waiting = totals.awaiting_review + totals.needs_attention + totals.failed;
        let item = |destination: Destination, cx: &mut Context<Self>| {
            let badge = match destination {
                Destination::Transfers => open,
                Destination::Doctor => waiting,
                _ => 0,
            };
            let shown = self.destination == destination;
            let icon = if shown { Icon::empty().path(destination.open_icon()) } else { Icon::new(destination.icon()) };
            material::Destination::new(
                destination.id(),
                icon,
                destination.title(),
                cx.listener(move |this, _, _, cx| this.go(destination, cx)),
            )
            .open(shown)
            .collapsed(collapsed)
            .badge((badge > 0).then(|| text::count(badge)))
        };
        let group = |title: String, items: &[Destination], cx: &mut Context<Self>| {
            let items: Vec<_> = items.iter().map(|destination| item(*destination, cx)).collect();
            let title = div().px_4().pt_3().pb_1().text_sm().font_medium().text_color(cx.theme().muted_foreground).child(title);
            v_flex().when(!collapsed, |this| this.child(title)).when(collapsed, |this| this.pt_2()).children(items)
        };
        use Destination::*;
        div()
            .id("navigation")
            .flex_shrink_0()
            .h_full()
            .w(px(if collapsed { 80. } else { 264. }))
            .px_3()
            .pb_2()
            .overflow_y_scroll()
            .child(self.account_switch(cx))
            .child(group(t!("nav.group_library").into_owned(), &[Overview, Library, Transfers], cx))
            .child(group(t!("nav.group_move").into_owned(), &[Upload, Backup, Downloads, Replicate], cx))
            .child(group(t!("nav.group_tools").into_owned(), &[Recovery, Duplicates, Metadata, Doctor], cx))
            .child(group(t!("nav.group_application").into_owned(), &[Accounts, Settings], cx))
    }

    fn account_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = session(cx);
        let state = session.read(cx);
        let current = state.account.as_ref().and_then(|account| state.profile(account)).cloned();
        let profiles = state.profiles.clone();
        let label = current.as_ref().map_or_else(|| t!("shell.no_account").into_owned(), |p| p.display_name.clone());
        let alert = current.as_ref().is_some_and(|p| p.needs_sign_in);
        let theme = cx.theme();
        let initial =
            if alert { "!".into() } else { label.chars().next().map(|first| first.to_uppercase().to_string()).unwrap_or_default() };
        let (color, on_color) = if alert { (theme.danger, theme.danger_foreground) } else { (theme.primary, theme.primary_foreground) };
        let avatar = h_flex().size(px(32.)).flex_shrink_0().justify_center().rounded(px(16.)).bg(color).text_color(on_color).child(initial);
        let button = KitButton::new("account").ghost().rounded(px(24.)).h(px(48.)).w_full().accessibility_label(label.clone());
        let button = if self.collapsed {
            button.tooltip(label).child(avatar)
        } else {
            let caret = Icon::new(IconName::ChevronDown).with_size(px(20.));
            let name = div().flex_1().min_w_0().text_ellipsis().font_medium().child(label);
            button.px_3().child(h_flex().w_full().gap_3().child(avatar).child(name).child(caret))
        };
        button.dropdown_menu(move |menu, _, _| {
            let menu = profiles.iter().fold(menu.min_w(px(220.)), |menu, profile| {
                let (id, session) = (profile.id.clone(), session.clone());
                let item = PopupMenuItem::new(profile.display_name.clone()).checked(current.as_ref().is_some_and(|c| c.id == id));
                menu.item(item.on_click(move |_, _, cx| session.update(cx, |session, cx| session.select(id.clone(), cx))))
            });
            let manage = PopupMenuItem::new(t!("shell.manage_accounts").into_owned());
            menu.separator().item(manage.action(Box::new(GoAccounts)))
        })
    }

    fn status_line(&self, cx: &App) -> impl IntoElement {
        let session = session(cx);
        let state = session.read(cx);
        let muted = cx.theme().muted_foreground;
        let part = |icon: IconName, text: String| h_flex().gap_1().child(Icon::new(icon).xsmall()).child(text);
        let running = state.live.running.iter().filter(|r| !r.parked).count() as u64;
        h_flex()
            .h(px(26.))
            .flex_shrink_0()
            .px_3()
            .gap_4()
            .text_xs()
            .text_color(muted)
            .bg(cx.theme().status_bar)
            .border_t_1()
            .border_color(cx.theme().status_bar_border)
            .child(part(IconName::ArrowUp, text::speed(state.upload_speed)))
            .child(part(IconName::ArrowDown, text::speed(state.download_speed)))
            .child(t!("shell.running", n = text::count(running)).into_owned())
            .child(t!("shell.queued", n = text::count(state.totals.queued)).into_owned())
            .when(state.live.cache_in_use > 0, |this| {
                this.child(t!("shell.cache", size = text::bytes(state.live.cache_in_use)).into_owned())
            })
            .child(div().flex_1())
            .when_some(state.update.clone(), |this, update| {
                let label = t!("settings.update_title", version = update.version).into_owned();
                this.child(KitButton::new("update").link().xsmall().label(label).on_click(move |_, _, cx| cx.open_url(&update.page)))
            })
            .child(t!("shell.unofficial").into_owned())
    }
}

gpui_kit::actions!(harbor, [GoAccounts]);

pub fn notice_text(notice: &Notice) -> String {
    let message = text::dynamic("notice", notice.code);
    if notice.subject.is_empty() { message } else { format!("{message} {}", notice.subject) }
}

/// Shows a notice of the core inside the window and, when the window is not
/// in front and the user agreed, as a system notification.
fn announce(notice: &Notice, session: &Entity<Session>, window: &mut Window, cx: &mut App) {
    let state = session.read(cx);
    let message = notice_text(notice);
    let calm = matches!(notice.code, "backup" | "queue");
    let kind = if calm { NotificationType::Info } else { NotificationType::Warning };
    let mut shown = Notification::new().message(message).with_type(kind).autohide(calm);
    if let Some(account) = &notice.account {
        shown = shown.title(state.name_of(account));
    }
    if state.settings.notifications && !window.is_window_active() {
        shown = shown.in_app_and_system();
    }
    window.push_notification(shown, cx);
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page(window, cx);
        let go = |destination| move |this: &mut Self, cx: &mut Context<Self>| this.go(destination, cx);
        macro_rules! go_on {
            ($element:expr, $($action:ident => $destination:ident),*) => {
                $element$(.on_action(cx.listener(move |this, _: &$action, _, cx| go(Destination::$destination)(this, cx))))*
            };
        }
        let root = v_flex().size_full().track_focus(&self.focus).bg(cx.theme().sidebar).text_color(cx.theme().foreground);
        let root = go_on!(root, GoOverview => Overview, GoUpload => Upload, GoDownloads => Downloads, GoLibrary => Library,
            GoTransfers => Transfers, GoSettings => Settings, GoAccounts => Accounts);
        root.on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
            this.collapsed = !this.collapsed;
            cx.notify();
        }))
        .on_action(cx.listener(|_, _: &Refresh, window, cx| refresh(window, cx)))
        .on_action(cx.listener(|_, _: &PauseAll, window, cx| services::act(cx, window, |hub| hub.pause_all(None))))
        .on_action(cx.listener(|_, _: &ResumeAll, window, cx| services::act(cx, window, |hub| hub.resume_all(None))))
        .child(
            TitleBar::new().child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("toggle-sidebar")
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::PanelLeft))
                            .tooltip(t!("shell.toggle_sidebar").into_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.collapsed = !this.collapsed;
                                cx.notify();
                            })),
                    )
                    .child(div().text_sm().font_medium().child("Photon Harbor")),
            ),
        )
        .child(
            // The page is one rounded surface on top of the navigation.
            h_flex().flex_1().min_h_0().items_stretch().child(self.sidebar(cx)).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr_2()
                    .child(div().size_full().rounded(cx.theme().radius_lg).overflow_hidden().bg(cx.theme().background).child(page)),
            ),
        )
        .child(self.status_line(cx))
    }
}

/// Reads the current account's library again.
fn refresh(window: &mut Window, cx: &mut Context<Shell>) {
    let Some(account) = session(cx).read(cx).account.clone() else { return };
    services::run(
        window,
        cx,
        |hub| async move { hub.refresh(&account).await },
        |_, result, window, cx| {
            if let Err(error) = result {
                services::show_error(&error, window, cx);
            }
        },
    );
}
