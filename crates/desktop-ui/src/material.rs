//! Material 3 components on top of the kit's: its measures, shapes and color
//! roles. Behavior, focus and accessibility stay with the kit.
//!
//! The theme maps the roles: `border` is outline variant, `input` outline,
//! `muted_foreground` on surface variant, `accent` surface container highest,
//! `muted` surface container high and `secondary` secondary container.

use gpui_kit::assets::IconName;
use gpui_kit::base::{Switch as BaseSwitch, SwitchThumb, SwitchTrack, spring};
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// Opacity of the content and of the container of something disabled.
const DISABLED: (f32, f32) = (0.38, 0.12);

/// Makes Roboto available to the theme.
pub fn install_fonts(cx: &App) {
    let fonts: [&[u8]; 3] = [
        include_bytes!("../assets/fonts/Roboto-Regular.ttf"),
        include_bytes!("../assets/fonts/Roboto-Medium.ttf"),
        include_bytes!("../assets/fonts/Roboto-Bold.ttf"),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts.map(Into::into).to_vec()) {
        tracing::warn!(%error, "Roboto is not available, the system font is used");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Filled,
    Danger,
    Outlined,
    Text,
}

type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type Change = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type Menu = Box<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// Outlined unless told otherwise. With an icon and no label it is an icon
/// button.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    look: Look,
    small: bool,
    label: Option<SharedString>,
    icon: Option<Icon>,
    tooltip: Option<SharedString>,
    loading: bool,
    disabled: bool,
    click: Option<Click>,
    menu: Option<Menu>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            look: Look::Outlined,
            small: false,
            label: None,
            icon: None,
            tooltip: None,
            loading: false,
            disabled: false,
            click: None,
            menu: None,
        }
    }

    /// The main action of a page.
    pub fn primary(mut self) -> Self {
        self.look = Look::Filled;
        self
    }

    pub fn danger(mut self) -> Self {
        self.look = Look::Danger;
        self
    }

    /// Only text, for the least important actions.
    pub fn ghost(mut self) -> Self {
        self.look = Look::Text;
        self
    }

    /// 32 pixels high instead of 40.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Box::new(click));
        self
    }

    pub fn dropdown_menu(mut self, menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Box::new(menu));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let height = px(if self.small { 32. } else { 40. });
        let only_icon = self.label.is_none();
        let look = if only_icon && self.look == Look::Outlined { Look::Text } else { self.look };
        let button = KitButton::new(self.id);
        let button = match look {
            Look::Filled => button.primary(),
            Look::Danger => button.danger(),
            Look::Outlined | Look::Text => button.ghost(),
        };
        let button = button
            .rounded(height / 2.)
            .h(height)
            .font_medium()
            .map(|this| if only_icon { this.w(height) } else { this.px(px(if self.small { 12. } else { 16. })) })
            .when(look == Look::Outlined, |this| this.border_1().border_color(theme.border).text_color(theme.muted_foreground))
            .when(look == Look::Text, |this| this.text_color(if only_icon { theme.muted_foreground } else { theme.primary }))
            .when(self.disabled, |this| {
                let (content, container) = (theme.foreground.opacity(DISABLED.0), theme.foreground.opacity(DISABLED.1));
                this.text_color(content).when(matches!(look, Look::Filled | Look::Danger), |this| this.bg(container))
            })
            .when_some(self.label, |this, label| this.label(label))
            .when_some(self.icon, |this, icon| this.icon(icon.with_size(px(if only_icon { 24. } else { 20. }))))
            .when_some(self.tooltip, |this, tooltip| this.tooltip(tooltip))
            .loading(self.loading)
            .disabled(self.disabled)
            .when_some(self.click, |this, click| this.on_click(click));
        match self.menu {
            Some(menu) => button.dropdown_menu(menu).into_any_element(),
            None => button.into_any_element(),
        }
    }
}

/// Opens a list of options. As a filter it is a chip that fills when it
/// narrows something down.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    label: SharedString,
    /// Whether it is a filter, and whether that filter is in use.
    filter: Option<bool>,
    menu: Menu,
}

impl Select {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        menu: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        Self { id: id.into(), label: label.into(), filter: None, menu: Box::new(menu) }
    }

    pub fn filter(mut self, used: bool) -> Self {
        self.filter = Some(used);
        self
    }
}

impl RenderOnce for Select {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let used = self.filter == Some(true);
        let (height, corner) = if self.filter.is_some() { (32., 8.) } else { (40., 20.) };
        let color = if used { theme.secondary_foreground } else { theme.muted_foreground };
        let button = KitButton::new(self.id);
        if used { button.secondary() } else { button.ghost() }
            .rounded(px(corner))
            .h(px(height))
            .pl(px(16.))
            .pr(px(8.))
            .font_medium()
            .text_color(color)
            .when(!used, |this| this.border_1().border_color(theme.border))
            .accessibility_label(self.label.clone())
            .child(h_flex().gap_2().child(self.label).child(Icon::new(IconName::ChevronDown).with_size(px(18.))))
            .dropdown_menu(self.menu)
    }
}

/// One choice out of a few, side by side.
#[derive(IntoElement)]
pub struct Segments {
    id: SharedString,
    labels: Vec<String>,
    selected: usize,
    pick: Pick,
}

impl Segments {
    pub fn new(id: &'static str, labels: Vec<String>, selected: usize, pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), labels, selected, pick: Rc::new(pick) }
    }
}

impl RenderOnce for Segments {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let last = self.labels.len().saturating_sub(1);
        let segments = self.labels.into_iter().enumerate().map(|(index, label)| {
            let chosen = index == self.selected;
            let pick = self.pick.clone();
            let button = KitButton::new(ElementId::Name(format!("{}-{index}", self.id).into()));
            if chosen { button.secondary() } else { button.ghost() }
                .rounded(px(0.))
                .when(index == 0, |this| this.rounded_l(px(20.)))
                .when(index == last, |this| this.rounded_r(px(20.)))
                .h(px(40.))
                .px(px(16.))
                .font_medium()
                .border_1()
                .border_color(theme.input)
                .when(index > 0, |this| this.ml(px(-1.)))
                .text_color(if chosen { theme.secondary_foreground } else { theme.foreground })
                .when(chosen, |this| this.icon(Icon::new(IconName::Check).with_size(px(18.))))
                .label(label)
                .aria_selected(chosen)
                .on_click(move |_, window, cx| pick(index, window, cx))
        });
        h_flex().flex_shrink_0().children(segments.collect::<Vec<_>>())
    }
}

/// A switch whose handle grows when it is on.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    disabled: bool,
    label: Option<SharedString>,
    change: Change,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, on: bool, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), on, disabled: false, label: None, change: Rc::new(change) }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What it is about, shown after it.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window.use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        let motion = cx.theme().motion_tokens().spring_move;
        // From a 16 pixel handle 8 pixels in, to a 24 pixel one at the other end.
        let shift = spring((self.id.clone(), "handle"), px(if self.on { 1. } else { 0. }) * 100., motion, window, cx) / px(100.);
        let size = px(16. + 8. * shift.clamp(0., 1.));
        let left = px(6. + 16. * shift);
        let theme = cx.theme();
        let (track, outline, handle) =
            if self.on { (theme.primary, theme.primary, theme.primary_foreground) } else { (theme.accent, theme.input, theme.input) };
        let disabled = self.disabled;
        let faint = theme.foreground;
        let fade = move |color: Hsla, opacity: f32| if disabled { faint.opacity(opacity) } else { color };
        let change = self.change;
        BaseSwitch::new(self.id.clone())
            .checked(self.on)
            .disabled(self.disabled)
            .when_some(self.label.clone(), |this, label| this.accessibility_label(label))
            .on_change(move |next, _, window, cx| change(next, window, cx))
            .track_focus(&focus)
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(18.))
            .border_2()
            .border_color(if focused { theme.ring } else { theme.transparent })
            .child(
                SwitchTrack::new((self.id, "track"))
                    .checked(self.on)
                    .relative()
                    .w(px(52.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .rounded(px(16.))
                    .border_2()
                    .border_color(fade(outline, DISABLED.1))
                    .bg(fade(track, DISABLED.1))
                    .child(
                        SwitchThumb::new(self.on)
                            .absolute()
                            .left(left)
                            .top((px(28.) - size) / 2.)
                            .size(size)
                            .rounded(size / 2.)
                            .bg(fade(handle, DISABLED.0)),
                    ),
            )
            .children(self.label)
    }
}

/// An outlined text field.
pub fn text_field(state: &Entity<InputState>) -> Input {
    Input::new(state).h(px(40.)).px(px(16.)).rounded(px(16.))
}

/// A search bar.
pub fn search_field(state: &Entity<InputState>, cx: &App) -> Input {
    let icon = Icon::new(IconName::Search).with_size(px(20.)).text_color(cx.theme().muted_foreground);
    Input::new(state).bordered(false).prefix(icon).h(px(40.)).px(px(16.)).rounded(px(20.)).bg(cx.theme().muted)
}

/// The sections of a page, with a line under the open one.
#[derive(IntoElement)]
pub struct Tabs {
    id: SharedString,
    labels: Vec<String>,
    selected: usize,
    pick: Pick,
}

impl Tabs {
    pub fn new(id: &'static str, labels: Vec<String>, selected: usize, pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), labels, selected, pick: Rc::new(pick) }
    }
}

impl RenderOnce for Tabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tabs = self.labels.into_iter().enumerate().map(|(index, label)| {
            let open = index == self.selected;
            let pick = self.pick.clone();
            div()
                .relative()
                .child(
                    KitButton::new(ElementId::Name(format!("{}-{index}", self.id).into()))
                        .ghost()
                        .rounded(px(8.))
                        .h(px(48.))
                        .px(px(16.))
                        .font_medium()
                        .text_color(if open { theme.primary } else { theme.muted_foreground })
                        .label(label)
                        .aria_selected(open)
                        .on_click(move |_, window, cx| pick(index, window, cx)),
                )
                .when(open, |this| {
                    this.child(div().absolute().bottom_0().left(px(16.)).right(px(16.)).h(px(3.)).rounded_t(px(3.)).bg(theme.primary))
                })
        });
        h_flex().border_b_1().border_color(theme.border).children(tabs.collect::<Vec<_>>())
    }
}

/// A destination of the navigation: a pill with an icon, a name and a count.
#[derive(IntoElement)]
pub struct Destination {
    id: ElementId,
    icon: Icon,
    label: SharedString,
    badge: Option<String>,
    open: bool,
    collapsed: bool,
    click: Click,
}

impl Destination {
    pub fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        label: impl Into<SharedString>,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), icon, label: label.into(), badge: None, open: false, collapsed: false, click: Box::new(click) }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    pub fn badge(mut self, badge: Option<String>) -> Self {
        self.badge = badge;
        self
    }
}

impl RenderOnce for Destination {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let color = if self.open { theme.sidebar_accent_foreground } else { theme.sidebar_foreground };
        let icon = self.icon.with_size(px(24.));
        let badge = self.badge.map(|badge| {
            let label = div().text_size(px(11.)).line_height(px(16.)).text_color(theme.danger_foreground).child(badge);
            h_flex().h(px(16.)).min_w(px(16.)).px_1().justify_center().rounded(px(8.)).bg(theme.danger).child(label)
        });
        let button = KitButton::new(self.id);
        let button = if self.open { button.secondary() } else { button.ghost() }
            .rounded(px(20.))
            .h(px(40.))
            .flex_shrink_0()
            .font_medium()
            .text_color(color)
            .accessibility_label(self.label.clone())
            .aria_selected(self.open)
            .on_click(self.click);
        if self.collapsed {
            return button.w(px(56.)).child(icon).tooltip(self.label);
        }
        button
            .w_full()
            .pl(px(16.))
            .pr(px(20.))
            .child(h_flex().w_full().gap_2().child(icon).child(div().flex_1().min_w_0().text_ellipsis().child(self.label)).children(badge))
    }
}

/// Items of a list, each on its own surface with a hair of space between.
pub fn list(items: Vec<Div>, cx: &App) -> Div {
    let last = items.len().saturating_sub(1);
    let background = cx.theme().group_box;
    let items = items.into_iter().enumerate().map(move |(index, item)| {
        item.px_4()
            .py_3()
            .bg(background)
            .rounded(px(4.))
            .when(index == 0, |this| this.rounded_t(px(16.)))
            .when(index == last, |this| this.rounded_b(px(16.)))
    });
    v_flex().w_full().gap(px(2.)).children(items.collect::<Vec<_>>())
}

/// The surface of a dialog.
pub fn dialog_surface<T: Styled>(dialog: T, cx: &App) -> T {
    dialog.p(px(24.)).rounded(px(28.)).bg(cx.theme().muted)
}

pub fn dialog_title(title: impl Into<SharedString>) -> Div {
    div().text_2xl().font_weight(FontWeight::NORMAL).line_height(px(32.)).child(title.into())
}

/// The buttons of a dialog: one that gives up and one that accepts, which runs
/// the dialog's `on_ok`. The kit draws them by itself only for alerts.
pub fn dialog_actions(accept: impl Into<SharedString>, cx: &App) -> DialogFooter {
    let primary = cx.theme().primary;
    let cancel = DialogClose::new().trigger(|button| {
        button.ghost().rounded(px(20.)).h(px(40.)).px(px(16.)).text_color(primary).label(rust_i18n::t!("common.cancel").into_owned())
    });
    let accept = DialogAction::new().child(Button::new("ok").primary().label(accept));
    DialogFooter::new().child(div().child(cancel)).child(div().child(accept))
}

/// How much of something is done, from 0 to 100. A dot marks the end.
pub fn progress(value: f32, cx: &App) -> Div {
    let theme = cx.theme();
    let done = (value / 100.).clamp(0., 1.);
    let bar = |color: Hsla| div().h(px(4.)).min_w(px(4.)).rounded(px(2.)).bg(color);
    let end = div().absolute().right_0().size(px(4.)).rounded(px(2.)).bg(theme.primary);
    h_flex()
        .w_full()
        .gap(px(4.))
        .when(done > 0., |this| this.child(bar(theme.primary).w(relative(done))))
        .when(done < 1., |this| this.child(bar(theme.secondary).flex_1().relative().child(end)))
}
