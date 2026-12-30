//! The Material 3 components of `gpui-kit-material`, behind the few names the
//! pages use. What that kit does not offer for this layout is built here: the
//! navigation, lists on cards and the surface of a dialog.

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::{Cancel, Confirm};
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_material::components::{
    ButtonSize, ButtonTone, ButtonVariant, CheckboxState, ConnectedButtonGroup, ExposedDropdown, ExtendedFab, FabColor, FilterChip,
    IconButton, LinearProgress, MaterialButton, MaterialCheckbox, MaterialMenu, MaterialMenuItem, MaterialSwitch, MaterialTabs,
    MaterialTooltip, MenuGroup, MenuPopup, SearchField, SearchFieldDensity, TabItem, TextField, TextFieldDensity, TextFieldVariant,
};
use gpui_kit_material::icons::Icon as Symbol;
use std::rc::Rc;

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

/// Starts the Material kit. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    gpui_kit_material::init(cx);
    // Every icon comes from `crate::icons`, so none is looked up elsewhere.
    gpui_kit::component::set_icon_resolver(cx, |_, _| None);
    install_fonts(cx);
}

fn symbol(icon: IconName) -> Symbol {
    Symbol::new(icon.path())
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

/// Whether the menu of an element is open.
fn open_state(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state((id.clone(), "open"), cx, |_, _| false)
}

fn set_open(state: &Entity<bool>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let state = state.clone();
    move |open, _, cx| {
        state.update(cx, |state, cx| {
            *state = *open;
            cx.notify();
        });
    }
}

/// Outlined unless told otherwise. With an icon and no label it is an icon
/// button.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    look: Look,
    small: bool,
    label: Option<SharedString>,
    icon: Option<IconName>,
    pressed: Option<bool>,
    tooltip: Option<SharedString>,
    loading: bool,
    disabled: bool,
    click: Option<Click>,
    menu: Option<Vec<MenuGroup>>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            look: Look::Outlined,
            small: false,
            label: None,
            icon: None,
            pressed: None,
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

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// What it does. An icon button is also announced with it.
    /// Makes an icon button one that stays pressed, in the color that says so.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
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

    /// Opens a menu, whose groups stand apart from each other.
    pub fn menu(mut self, groups: impl IntoIterator<Item = Vec<MaterialMenuItem>>) -> Self {
        self.menu = Some(groups.into_iter().map(|items| MenuGroup::new().items(items)).collect());
        self
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = if self.small { ButtonSize::ExtraSmall } else { ButtonSize::Small };
        let open = self.menu.is_some().then(|| open_state(&self.id, window, cx));
        let click = match (&open, self.click) {
            // The menu follows its trigger, which must not act on its own.
            (Some(_), _) | (None, None) => None,
            (None, click) => click,
        };
        let button = match (self.label, self.icon) {
            (None, Some(icon)) => IconButton::new(self.id.clone(), symbol(icon), self.tooltip.clone().unwrap_or_default())
                .button_size(size)
                .toggle(self.pressed.is_some())
                .selected(self.pressed == Some(true))
                .disabled(self.disabled || self.loading)
                .when_some(click, |this, click| this.on_click(click))
                .into_any_element(),
            (label, icon) => {
                let label = label.unwrap_or_default();
                let variant = match self.look {
                    Look::Filled | Look::Danger => ButtonVariant::Filled,
                    Look::Outlined => ButtonVariant::Outlined,
                    Look::Text => ButtonVariant::Text,
                };
                MaterialButton::new(self.id.clone())
                    .variant(variant)
                    .button_size(size)
                    .when(self.look == Look::Danger, |this| this.tone(ButtonTone::Danger))
                    .when_some(icon, |this, icon| this.icon(symbol(icon)))
                    .loading(self.loading, label.clone())
                    .disabled(self.disabled)
                    .when_some(click, |this, click| this.on_click(click))
                    .child(label)
                    .into_any_element()
            }
        };
        let button = match self.tooltip {
            Some(tooltip) => MaterialTooltip::plain((self.id.clone(), "tip"), tooltip).trigger(button).into_any_element(),
            None => button,
        };
        let (Some(groups), Some(open)) = (self.menu, open) else { return button };
        let menu = groups.into_iter().fold(MaterialMenu::new((self.id.clone(), "items")), MaterialMenu::group);
        MenuPopup::new((self.id, "menu"), button, menu)
            .open(*open.read(cx) && !self.disabled)
            .on_open_change(set_open(&open))
            .into_any_element()
    }
}

/// Offers a list of options. As a filter it is a chip that fills when it
/// narrows something down.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    options: Vec<SharedString>,
    selected: usize,
    filter: bool,
    pick: Pick,
}

impl Select {
    pub fn new(
        id: impl Into<ElementId>,
        options: impl IntoIterator<Item = String>,
        selected: usize,
        pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let options = options.into_iter().map(Into::into).collect();
        Self { id: id.into(), options, selected, filter: false, pick: Rc::new(pick) }
    }

    /// In use unless it stands on the first option.
    pub fn filter(mut self) -> Self {
        self.filter = true;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = open_state(&self.id, window, cx);
        let shown = *open.read(cx);
        let label = self.options.get(self.selected).cloned().unwrap_or_default();
        let (selected, pick) = (self.selected, self.pick);
        if !self.filter {
            let field = ExposedDropdown::new(self.id.clone(), label)
                .show_label(false)
                .variant(TextFieldVariant::Outlined)
                .density(TextFieldDensity::Compact)
                .width(240.)
                .menu_max_height(360.)
                .options(self.options)
                .selected(Some(selected))
                .open(shown)
                .on_open_change(set_open(&open))
                .on_select(move |index, window, cx| pick(*index, window, cx));
            return div().id((self.id, "choice")).test_support().child(field).into_any_element();
        }
        let items = self.options.into_iter().enumerate().map(|(index, option)| {
            let pick = pick.clone();
            MaterialMenuItem::new(option).selected(index == selected).on_click(move |_, window, cx| pick(index, window, cx))
        });
        let menu = MaterialMenu::new((self.id.clone(), "items")).items(items).max_height(360.);
        let chip = FilterChip::new(self.id.clone(), label).selected(selected > 0).trailing_icon(symbol(IconName::ChevronDown));
        MenuPopup::new((self.id, "menu"), chip, menu).open(shown).on_open_change(set_open(&open)).into_any_element()
    }
}

/// One choice out of a few, side by side. The parts keep their place and
/// width whichever is chosen.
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
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let pick = self.pick;
        let name = self.labels.join(", ");
        let group = ConnectedButtonGroup::new(self.id, name)
            .options(self.labels.into_iter().enumerate().map(|(index, label)| (index.to_string(), label)))
            .selected(self.selected.to_string())
            .equal_widths(true)
            .fit_content()
            .on_change(move |value, window, cx| {
                if let Ok(index) = value.parse() {
                    pick(index, window, cx);
                }
            });
        // A column would stretch it.
        h_flex().flex_shrink_0().child(group)
    }
}

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    disabled: bool,
    name: SharedString,
    shown: bool,
    change: Change,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, on: bool, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), on, disabled: false, name: SharedString::default(), shown: false, change: Rc::new(change) }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// What it is about, shown beside it.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.shown = true;
        self.name(label)
    }

    /// What it is about, only announced.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let change = self.change;
        MaterialSwitch::new(self.id, self.name)
            .show_label(self.shown)
            .checked(self.on)
            .disabled(self.disabled)
            .on_change(move |on, window, cx| change(*on, window, cx))
    }
}

/// A checkbox without text; `label` is only announced. Its click ends there:
/// what it stands on, such as a photo or a row, must not act on it too.
pub fn checkbox(
    id: impl Into<ElementId>,
    on: bool,
    label: impl Into<SharedString>,
    change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> MaterialCheckbox {
    MaterialCheckbox::new(id, label).show_label(false).checked(on).on_change(move |state, window, cx| {
        cx.stop_propagation();
        change(&(*state == CheckboxState::Checked), window, cx);
    })
}

/// A checkbox in a row of a table, which is lower than the area it answers in.
/// As high as the text beside it, it stays centered instead of cut, and it never
/// takes the clicks of the rows next to it.
pub fn row_checkbox(checkbox: MaterialCheckbox, height: Pixels) -> Div {
    div().w(px(48.)).h(height).flex_shrink_0().overflow_hidden().flex().items_center().child(div().flex_shrink_0().child(checkbox))
}

/// What a row of a table shows, centered on its checkbox.
pub fn row_cell(content: impl IntoElement) -> Div {
    h_flex().h(px(24.)).w_full().child(div().flex_1().min_w_0().child(content))
}

/// An outlined text field.
pub fn text_field(state: &Entity<InputState>) -> TextField {
    TextField::new(("field", state.entity_id()), state).outlined().density(TextFieldDensity::Compact).w_full()
}

/// A search bar.
pub fn search_field(state: &Entity<InputState>) -> SearchField {
    SearchField::new(state).density(SearchFieldDensity::Dense).leading(symbol(IconName::Search))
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
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let pick = self.pick;
        let name = self.labels.join(", ");
        MaterialTabs::new(self.id, name)
            .items(self.labels.into_iter().enumerate().map(|(index, label)| TabItem::new(index.to_string(), label)))
            .selected(self.selected.to_string())
            .on_change(move |value, window, cx| {
                if let Ok(index) = value.parse() {
                    pick(index, window, cx);
                }
            })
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
        // Beside an icon alone there is room for four characters.
        let short = |badge: String| if self.collapsed && badge.len() > 3 { "999+".into() } else { badge };
        let badge = self.badge.map(|badge| count_badge(short(badge), cx));
        let button = KitButton::new(self.id);
        let button = if self.open { button.secondary() } else { button.ghost() }
            .rounded(px(24.))
            .h(px(48.))
            .flex_shrink_0()
            .font_medium()
            .text_color(color)
            .accessibility_label(self.label.clone())
            .aria_selected(self.open)
            .on_click(self.click);
        if self.collapsed {
            // Over a corner of the icon, which stays recognizable.
            let badge = badge.map(|badge| div().absolute().top(px(-8.)).left(px(14.)).child(badge));
            return button.w(px(56.)).child(div().relative().size(px(24.)).child(icon).children(badge)).tooltip(self.label);
        }
        // Only as wide as its content.
        button.px(px(16.)).child(h_flex().gap(px(8.)).child(icon).child(self.label).children(badge))
    }
}

/// A count drawn over or beside what it is about.
pub fn count_badge(count: String, cx: &App) -> Div {
    let theme = cx.theme();
    let label = div().text_size(px(11.)).line_height(px(16.)).text_color(theme.danger_foreground).child(count);
    h_flex().h(px(16.)).min_w(px(16.)).px(px(4.)).justify_center().rounded(px(8.)).bg(theme.danger).child(label)
}

/// The main action of the application, above the navigation.
pub fn main_action(
    id: &'static str,
    icon: IconName,
    label: impl Into<SharedString>,
    expanded: bool,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> ExtendedFab {
    ExtendedFab::new(id, symbol(icon), label).color(FabColor::PrimaryContainer).lowered(true).expanded(expanded).on_click(click)
}

/// Items of a list, each on its own surface with a hair of space between.
pub fn list(items: Vec<Div>, cx: &App) -> Div {
    let last = items.len().saturating_sub(1);
    let background = cx.theme().group_box;
    let items = items.into_iter().enumerate().map(move |(index, item)| {
        item.px(px(16.))
            .py(px(12.))
            .bg(background)
            .rounded(px(4.))
            .when(index == 0, |this| this.rounded_t(px(16.)))
            .when(index == last, |this| this.rounded_b(px(16.)))
    });
    v_flex().w_full().gap(px(2.)).children(items.collect::<Vec<_>>())
}

/// The surface of a dialog.
pub fn dialog_surface<T: Styled>(dialog: T, cx: &App) -> T {
    // Dialogs are drawn outside the view that sets these for everything else.
    let mut dialog = dialog;
    dialog.style().text.font_fallbacks = crate::text::script_fonts();
    dialog.p(px(24.)).rounded(px(28.)).bg(cx.theme().muted)
}

pub fn dialog_title(title: impl Into<SharedString>) -> Div {
    div().text_size(px(24.)).font_weight(FontWeight::NORMAL).line_height(px(32.)).child(title.into())
}

/// The buttons of a dialog: one that gives up and one that accepts, which runs
/// the dialog's `on_ok`. They do what Escape and Enter do inside it.
pub fn dialog_actions(accept: impl Into<SharedString>, danger: bool) -> DialogFooter {
    let cancel = Button::new("cancel").ghost().label(rust_i18n::t!("common.cancel").into_owned());
    let accept = Button::new("ok").label(accept);
    let accept = if danger { accept.danger() } else { accept.primary() };
    DialogFooter::new()
        .child(cancel.on_click(|_, window, cx| window.dispatch_action(Box::new(Cancel), cx)))
        .child(accept.on_click(|_, window, cx| window.dispatch_action(Box::new(Confirm { secondary: false }), cx)))
}

/// How much of something is done, from 0 to 100. A dot marks the end.
pub fn progress(id: impl Into<ElementId>, value: f32, label: impl Into<SharedString>) -> LinearProgress {
    LinearProgress::new(id, label).value(Some((value / 100.).clamp(0., 1.)))
}
