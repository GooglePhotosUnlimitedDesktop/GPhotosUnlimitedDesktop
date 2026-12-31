//! The window: navigation, account switch, status line and the open page.

use crate::icons::{LOGO_FOR_DARK, LOGO_FOR_LIGHT};
use crate::material::{self, Button};
use crate::pages::{self, Destination};
use crate::session::{Changed, Session, session};
use crate::widgets::empty;
use crate::{services, text, theme, updates};
use application::Notice;
use domain::{AccountId, Language, ThemeChoice};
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
        window_min_size: Some(size(px(256.), px(144.))),
        // The name of the desktop entry, which gives the window its icon on Linux.
        app_id: Some(crate::NAME.into()),
        // Drawn by the title bar itself, but read by the taskbar and the window switcher.
        titlebar: Some(TitlebarOptions { title: Some(crate::NAME.into()), ..TitleBar::title_bar_options() }),
        ..TitleBar::window_options()
    }
}

/// Where the large window class of Material 3 starts.
const LARGE: Pixels = px(1200.);
/// Below this, in the compact class, the navigation opens over the page.
const COMPACT: Pixels = px(600.);
/// Lower windows keep their lines for the page.
const LOW: Pixels = px(420.);

/// The window classes of Material 3 that the navigation tells apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Compact,
    Medium,
    Large,
}

impl Class {
    fn of(window: &Window) -> Self {
        match window.viewport_size().width {
            width if width < COMPACT => Self::Compact,
            width if width < LARGE => Self::Medium,
            _ => Self::Large,
        }
    }
}

pub struct Shell {
    destination: Destination,
    /// Open pages, each account with its own: work goes on where it was left
    /// after switching, and a selection never acts on another account.
    open: HashMap<(Option<AccountId>, Destination), AnyView>,
    /// What the user chose. Unset, it follows the width of the window.
    collapsed: Option<bool>,
    /// The class of the window when last drawn.
    class: Class,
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
                let state = session.read(cx);
                this.open.retain(|(owner, _), _| owner.as_ref().is_none_or(|owner| state.profile(owner).is_some()));
                let now = state.account.clone();
                if now != account {
                    let signed_in = now.as_ref().and_then(|now| state.profile(now)).is_some_and(|profile| !profile.needs_sign_in);
                    account = now;
                    if signed_in {
                        refresh(window, cx);
                    }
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
        // What had the focus may be gone, or on a page that is not shown.
        // Without any focus the shortcuts would reach nobody.
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)).detach();
        let destination = if session.read(cx).profiles.is_empty() { Destination::Accounts } else { Destination::Overview };
        Self { destination, open: HashMap::new(), collapsed: None, class: Class::Large, look, focus }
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
        if self.class == Class::Compact {
            self.collapsed = None;
        }
        cx.notify();
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let account = session(cx).read(cx).account.clone();
        let key = (account.clone().filter(|_| self.destination.is_of_an_account()), self.destination);
        if let Some(view) = self.open.get(&key) {
            return view.clone().into_any_element();
        }
        match pages::build(self.destination, account, window, cx) {
            Some(view) => {
                self.open.insert(key, view.clone());
                view.into_any_element()
            }
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(16.))
                .child(empty(IconName::CircleUserRound, t!("shell.no_account"), t!("shell.no_account_hint"), cx).h_auto())
                .child(
                    Button::new("add-first-account")
                        .primary()
                        .label(t!("accounts.add").into_owned())
                        .on_click(cx.listener(|this, _, _, cx| this.go(Destination::Accounts, cx))),
                )
                .pb(px(48.))
                .into_any_element(),
        }
    }

    /// Below the large window class of Material 3 the navigation shows only
    /// icons, and in the compact one nothing, until the user says otherwise.
    fn is_collapsed(&self, window: &Window) -> bool {
        self.collapsed.unwrap_or_else(|| Class::of(window) != Class::Large)
    }

    fn toggle_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.collapsed = Some(!self.is_collapsed(window));
        cx.notify();
    }

    fn sidebar(&self, collapsed: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let totals = session(cx).read(cx).totals;
        let open = totals.queued + totals.running;
        let item = |destination: Destination, cx: &mut Context<Self>| {
            let badge = if destination == Destination::Transfers { open } else { 0 };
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
            let muted = cx.theme().muted_foreground;
            let title = div().px(px(16.)).pt(px(12.)).pb(px(4.)).text_size(px(14.)).font_medium().text_color(muted).child(title);
            v_flex().items_start().when(!collapsed, |this| this.child(title)).when(collapsed, |this| this.pt(px(8.))).children(items)
        };
        use Destination::*;
        let upload = cx.listener(|this, _, _, cx| this.go(Upload, cx));
        div()
            .id("navigation")
            .flex_shrink_0()
            .h_full()
            .w(px(if collapsed { 80. } else { 240. }))
            .px(px(12.))
            .pb(px(8.))
            .overflow_y_scroll()
            .child(h_flex().pt(px(8.)).pb(px(8.)).child(material::main_action(
                Upload.id(),
                Upload.icon(),
                Upload.title(),
                !collapsed,
                upload,
            )))
            .child(group(t!("nav.group_library").into_owned(), &[Overview, Library, Transfers], cx))
            .child(group(t!("nav.group_move").into_owned(), &[Backup, Downloads, Replicate], cx))
            .child(group(t!("nav.group_tools").into_owned(), &[Recovery, Duplicates, Metadata], cx))
            // The top bar of a compact window has no room for these.
            .when(self.class == Class::Compact, |this| {
                let items = [Settings, About].map(|destination| item(destination, cx));
                this.child(v_flex().items_start().pt(px(12.)).children(items))
            })
    }

    /// The navigation over the page, which takes no clicks meanwhile.
    fn drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.collapsed = None;
            cx.notify();
        });
        let theme = cx.theme();
        let (surface, scrim) = (theme.sidebar, theme.overlay);
        h_flex()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .items_stretch()
            .occlude()
            .bg(scrim)
            .child(div().h_full().flex_shrink_0().bg(surface).child(self.sidebar(false, cx)))
            .child(div().id("close-navigation").test_support().flex_1().h_full().on_mouse_down(MouseButton::Left, close))
    }

    /// The switch of the navigation and the account on one side, what needs
    /// attention, the settings and the program on the other.
    fn top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let totals = session(cx).read(cx).totals;
        let waiting = totals.awaiting_review + totals.needs_attention + totals.failed;
        let place = |destination: Destination, cx: &mut Context<Self>| {
            Button::new(destination.id())
                .icon(destination.icon())
                .tooltip(destination.title())
                .on_click(cx.listener(move |this, _, _, cx| this.go(destination, cx)))
        };
        let doctor = div().relative().child(place(Destination::Doctor, cx)).when(waiting > 0, |this| {
            this.child(div().absolute().top_0().right_0().child(material::count_badge(text::count(waiting), cx)))
        });
        // Not in the title bar: Windows takes a press there for moving the window.
        let toggle = Button::new("toggle-sidebar")
            .ghost()
            .icon(IconName::PanelLeft)
            .tooltip(t!("shell.toggle_sidebar").into_owned())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx)));
        let divider = div().w(px(1.)).h(px(24.)).flex_shrink_0().bg(cx.theme().border);
        let compact = self.class == Class::Compact;
        h_flex()
            .flex_shrink_0()
            .w_full()
            .px(px(if compact { 8. } else { 16. }))
            .when(window.viewport_size().height >= LOW, |this| this.pt(px(8.)))
            .justify_between()
            .child(h_flex().flex_1().min_w_0().gap(px(8.)).child(toggle).child(divider).child(self.account_switch(cx)))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.))
                    .children(updates::button(crate::widgets::tight(window), cx))
                    .child(doctor)
                    .when(!compact, |this| this.child(place(Destination::Settings, cx)).child(place(Destination::About, cx))),
            )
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
        let button = KitButton::new("account").ghost().min_w_0().rounded(px(24.)).h(px(48.)).accessibility_label(label.clone());
        let caret = Icon::new(IconName::ChevronDown).with_size(px(20.));
        let name = div().min_w_0().max_w(px(260.)).truncate().font_medium().child(label);
        let button = button.px(px(8.)).child(h_flex().min_w_0().gap(px(12.)).child(avatar).child(name).child(caret));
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
        let part = |icon: IconName, text: String| h_flex().gap(px(4.)).child(Icon::new(icon).xsmall()).child(text);
        let running = state.live.running.iter().filter(|r| !r.parked).count() as u64;
        h_flex()
            .h(px(26.))
            .overflow_hidden()
            .whitespace_nowrap()
            .flex_shrink_0()
            .px(px(12.))
            .gap(px(16.))
            .text_size(px(12.))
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
            .when_some(state.pace.left(), |this, left| this.child(t!("shell.left", time = text::duration(left.as_secs())).into_owned()))
            .child(div().flex_1())
            // The first to give way in a narrow window.
            .child(div().min_w_0().truncate().pr(px(4.)).child(t!("shell.unofficial").into_owned()))
    }
}

gpui_kit::actions!(harbor, [GoAccounts, GoRecovery]);

pub fn notice_text(notice: &Notice) -> String {
    let message = text::dynamic("notice", notice.code);
    if notice.subject.is_empty() { message } else { format!("{message} {}", notice.subject) }
}

/// Whether a notice only tells how things went.
pub fn is_calm(notice: &Notice) -> bool {
    matches!(notice.code, "backup" | "queue" | "update")
}

/// Shows a notice of the core inside the window and, when the window is not
/// in front and the user agreed, as a system notification.
fn announce(notice: &Notice, session: &Entity<Session>, window: &mut Window, cx: &mut App) {
    let state = session.read(cx);
    let mut message = notice_text(notice);
    if let Some(last) = state.pace.last().filter(|last| notice.code == "queue" && last.items > 0) {
        let what = text::counted(&t!("transfers.took", n = text::count(last.items)));
        message = format!("{message} {what}: {}", text::clock(last.took));
    }
    let calm = is_calm(notice);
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
        let class = Class::of(window);
        if class != self.class {
            (self.class, self.collapsed) = (class, None);
        }
        let compact = class == Class::Compact;
        let collapsed = self.is_collapsed(window);
        let page = self.page(window, cx);
        let go = |destination| move |this: &mut Self, cx: &mut Context<Self>| this.go(destination, cx);
        macro_rules! go_on {
            ($element:expr, $($action:ident => $destination:ident),*) => {
                $element$(.on_action(cx.listener(move |this, _: &$action, _, cx| go(Destination::$destination)(this, cx))))*
            };
        }
        let mut root =
            v_flex().size_full().track_focus(&self.focus).bg(cx.theme().sidebar).text_color(cx.theme().foreground).text_size(px(16.));
        root.style().text.font_fallbacks = text::script_fonts();
        let root = go_on!(root, GoOverview => Overview, GoUpload => Upload, GoDownloads => Downloads, GoLibrary => Library,
            GoTransfers => Transfers, GoSettings => Settings, GoAccounts => Accounts, GoRecovery => Recovery);
        root.on_action(cx.listener(|this, _: &ToggleSidebar, window, cx| this.toggle_sidebar(window, cx)))
            .on_action(cx.listener(|_, _: &Refresh, window, cx| refresh(window, cx)))
            .on_action(cx.listener(|_, _: &PauseAll, window, cx| services::act(cx, window, |hub| hub.pause_all(None))))
            .on_action(cx.listener(|_, _: &ResumeAll, window, cx| services::act(cx, window, |hub| hub.resume_all(None))))
            .child(
                TitleBar::new().child(
                    h_flex()
                        .gap(px(8.))
                        .child(img(if cx.theme().is_dark() { LOGO_FOR_DARK } else { LOGO_FOR_LIGHT }).size(px(18.)).flex_shrink_0())
                        .min_w_0()
                        .child(div().min_w_0().truncate().text_size(px(14.)).font_medium().child(crate::NAME)),
                ),
            )
            .child(
                // The page is one rounded surface on top of the navigation.
                h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .when(!compact, |this| this.child(self.sidebar(collapsed, cx)))
                    .child(
                        div().flex_1().min_w_0().h_full().when(!compact, |this| this.pr(px(8.))).child(
                            v_flex()
                                .size_full()
                                .rounded(cx.theme().radius_lg)
                                .overflow_hidden()
                                .bg(cx.theme().background)
                                .child(self.top_bar(window, cx))
                                .child(div().flex_1().min_h_0().child(page)),
                        ),
                    )
                    .when(compact && !collapsed, |this| this.child(self.drawer(cx))),
            )
            .when(window.viewport_size().height >= LOW, |this| this.child(self.status_line(cx)))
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
