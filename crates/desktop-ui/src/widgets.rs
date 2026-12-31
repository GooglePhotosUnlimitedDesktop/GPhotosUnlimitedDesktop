//! Small building blocks shared by the pages.

use crate::material::{self, Select, Switch};
use crate::{services, text};
use domain::Folder;
use gpui_kit::assets::IconName;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::cell::Cell;
use std::rc::Rc;

/// A window with no room for a list below everything else. Its pages scroll as
/// a whole, and their lists have a height of their own.
pub fn tight(window: &Window) -> bool {
    let room = window.viewport_size();
    room.width < px(840.) || room.height < px(680.)
}

/// The room that a page leaves to its list.
pub fn rest(window: &Window) -> impl IntoElement + ParentElement + Styled + use<> {
    let height = window.viewport_size().height;
    let area = div().id("list").test_support().w_full().min_w_0();
    if tight(window) { area.flex_none().h((height * 0.7).clamp(px(120.), px(560.))) } else { area.flex_1().min_h_0() }
}

/// A page with a fixed header. The body decides how it scrolls.
#[derive(IntoElement)]
pub struct Page {
    title: SharedString,
    hint: Option<SharedString>,
    actions: Vec<AnyElement>,
    body: AnyElement,
    scrolls: bool,
}

impl Page {
    /// The body scrolls as a whole.
    pub fn scrolling(title: impl Into<SharedString>, body: impl IntoElement) -> Self {
        Self { scrolls: true, ..Self::filled(title, div().w_full().px(px(24.)).pb(px(24.)).pt(px(8.)).child(body)) }
    }

    /// The body fills the page and scrolls inside, as a table does.
    pub fn filled(title: impl Into<SharedString>, body: impl IntoElement) -> Self {
        Self { title: title.into(), hint: None, actions: Vec::new(), body: body.into_any_element(), scrolls: false }
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for Page {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tight = tight(window);
        let heading =
            v_flex().min_w(px(200.)).flex_1().child(div().text_size(px(24.)).child(self.title)).when_some(self.hint, |this, hint| {
                this.child(div().text_size(px(14.)).text_color(cx.theme().muted_foreground).child(hint))
            });
        // In a narrow window the actions go below the title.
        let header = h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px(px(24.))
            .pt(px(20.))
            .pb(px(12.))
            .gap(px(16.))
            .justify_between()
            .child(heading)
            .child(h_flex().gap(px(8.)).flex_wrap().children(self.actions));
        let page = v_flex().size_full().min_w_0();
        // Its own element: the scroll area takes the identity of what it holds.
        let area =
            |body: AnyElement| div().id("page-body").test_support().size_full().child(div().size_full().overflow_y_scrollbar().child(body));
        if tight {
            // The title goes with the rest: it would take most of a low window.
            let whole = v_flex().w_full().child(header).child(div().flex_none().w_full().child(self.body));
            return page.child(area(whole.into_any_element()));
        }
        let body = if self.scrolls { area(self.body).into_any_element() } else { self.body };
        page.child(header).child(div().flex_1().min_h_0().w_full().child(body))
    }
}

pub fn section(title: impl Into<SharedString>) -> Div {
    v_flex().w_full().gap(px(12.)).child(div().font_medium().child(title.into()))
}

/// Supporting text.
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(14.)).text_color(cx.theme().muted_foreground).child(text.into())
}

/// A number worth reading first, its name below.
pub fn figure(value: impl Into<SharedString>, label: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .min_w(px(132.))
        .child(div().text_size(px(24.)).child(value.into()))
        .child(div().text_size(px(14.)).text_color(cx.theme().muted_foreground).child(label.into()))
}

pub fn figures() -> Div {
    h_flex().w_full().flex_wrap().items_start().gap_x(px(32.)).gap_y(px(16.))
}

/// A titled group, on a card.
pub fn card(title: impl Into<SharedString>, cx: &App) -> Div {
    section(title).p(px(16.)).rounded(px(12.)).bg(cx.theme().group_box)
}

/// Name and explanation on the left, the control on the right.
pub fn setting(label: impl Into<SharedString>, hint: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    let hint = hint.into();
    h_flex()
        .w_full()
        .py(px(8.))
        .flex_wrap()
        .gap_x(px(24.))
        .gap_y(px(8.))
        .justify_between()
        // Without room for its words beside it, the control goes below.
        .child(v_flex().flex_1().min_w(px(140.)).child(label.into()).when(!hint.is_empty(), |this| this.child(note(hint, cx))))
        .child(div().flex_shrink_0().max_w_full().child(control))
}

/// A [`setting`] that is on or off.
pub fn switch_setting(label: impl Into<SharedString>, hint: impl Into<SharedString>, control: Switch, cx: &App) -> Div {
    let label = label.into();
    setting(label.clone(), hint, control.name(label), cx)
}

pub fn toggle(id: impl Into<ElementId>, on: bool, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Switch {
    Switch::new(id, on, change)
}

/// Shows the current option and offers the others.
pub fn choice<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    current: &T,
    options: Vec<(T, String)>,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Select {
    let selected = options.iter().position(|(value, _)| value == current).unwrap_or(0);
    let (values, labels): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    Select::new(id, labels, selected, move |index, window, cx| {
        if let Some(value) = values.get(index) {
            pick(value.clone(), window, cx);
        }
    })
}

/// A [`choice`] that narrows a list, unless it stands on the first option.
pub fn filter_choice<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    current: &T,
    options: Vec<(T, String)>,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Select {
    choice(id, current, options, pick).filter()
}

/// The pages offered as buttons, `None` for those left out between them.
fn page_numbers(page: usize, pages: usize) -> Vec<Option<usize>> {
    let near = |other: usize| other == 0 || other + 1 == pages || other.abs_diff(page) <= 1;
    let mut out = Vec::new();
    for other in 0..pages {
        if near(other) || near(other.saturating_sub(1)) && near(other + 1) {
            out.push(Some(other));
        } else if out.last() != Some(&None) {
            out.push(None);
        }
    }
    out
}

const PAGE_SIZES: [usize; 4] = [50, 100, 250, 500];

/// Turns the pages of a long list: `(page, rows on a page, rows of all)`.
/// `None` when the smallest page holds everything.
pub fn pager(
    (page, rows, all): (usize, usize, u64),
    turn: impl Fn(usize, &mut Window, &mut App) + 'static,
    resize: impl Fn(usize, &mut Window, &mut App) + 'static,
    window: &Window,
    cx: &App,
) -> Option<Div> {
    if all <= PAGE_SIZES[0] as u64 {
        return None;
    }
    let (turn, pages) = (Rc::new(turn), (all as usize).div_ceil(rows));
    let to = |id: SharedString, target: usize| {
        let turn = turn.clone();
        material::Button::new(id).small().ghost().on_click(move |_, window, cx| turn(target, window, cx))
    };
    let first = page * rows;
    let place = t!(
        "common.rows_of",
        from = text::count(first as u64 + 1),
        to = text::count((first + rows).min(all as usize) as u64),
        all = text::count(all)
    );
    let numbers = page_numbers(page, pages).into_iter().map(|number| match number {
        Some(number) => to(format!("page-{number}").into(), number)
            .label(text::count(number as u64 + 1))
            .when(number == page, material::Button::primary)
            .into_any_element(),
        None => div().px(px(4.)).child("…").into_any_element(),
    });
    let sizes = PAGE_SIZES.map(|size| (size, text::count(size as u64))).into();
    let bar = h_flex()
        .flex_none()
        .flex_wrap()
        .px(px(24.))
        .py(px(12.))
        .gap_x(px(4.))
        .gap_y(px(8.))
        .child(note(place, cx))
        .child(div().flex_1())
        .child(
            to("page-back".into(), page.saturating_sub(1))
                .icon(IconName::ChevronLeft)
                .tooltip(t!("common.page_back").into_owned())
                .disabled(page == 0),
        )
        .when(!tight(window), |this| this.children(numbers))
        .child(
            to("page-on".into(), page + 1)
                .icon(IconName::ChevronRight)
                .tooltip(t!("common.page_on").into_owned())
                .disabled(page + 1 >= pages),
        )
        .child(note(t!("common.page_rows"), cx).pl(px(16.)).pr(px(4.)))
        .child(choice("page-rows", &rows, sizes, resize));
    Some(bar)
}

/// Removes the temporary files that no transfer needs, after asking.
pub fn clean_cache(window: &mut Window, cx: &mut App) {
    let size = services::blocking(cx, |hub| hub.orphaned_cache().map(|(_, bytes)| bytes));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(size)) = size.await else { return };
            let _ = cx.update(|window, cx| match size {
                Ok(0) => window.push_notification(Notification::info(t!("settings.clean_nothing").into_owned()), cx),
                Ok(size) => {
                    let question = Question {
                        title: t!("doctor.cache_title").into_owned(),
                        text: t!("doctor.cache_text", size = text::bytes(size)).into_owned(),
                        accept: t!("doctor.cache_clean").into_owned(),
                        danger: true,
                    };
                    ask(question, window, cx, |window, cx| {
                        let cleaned = services::blocking(cx, |hub| hub.clean_orphaned_cache());
                        window
                            .spawn(cx, async move |cx| {
                                let Ok(Ok(cleaned)) = cleaned.await else { return };
                                let _ = cx.update(|window, cx| match cleaned {
                                    Ok(freed) => {
                                        let words = t!("doctor.cache_cleaned", size = text::bytes(freed)).into_owned();
                                        window.push_notification(Notification::success(words), cx);
                                    }
                                    Err(error) => services::show_error(&error, window, cx),
                                });
                            })
                            .detach();
                    });
                }
                Err(error) => services::show_error(&error, window, cx),
            });
        })
        .detach();
}

/// Fills an area that has nothing to show, and says what to do about it.
pub fn empty(icon: IconName, title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .w_full()
        .h_full()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(32.))
        .child(Icon::new(icon).large().text_color(cx.theme().muted_foreground))
        .child(div().font_medium().child(title.into()))
        .child(note(hint, cx).max_w(px(440.)).text_center())
}

/// Covers its parent and tells when the pointer enters and leaves it. Unlike
/// `hover` and `group_hover`, it knows that the pointer is still inside while
/// it is over a button, which takes the hover for itself. `known` is what was
/// told last.
pub fn pointer_area(known: bool, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, cx| {
            let change = Rc::new(change);
            let left = change.clone();
            let inside = Cell::new(known);
            // Scrolling moves what is under a pointer that stands still.
            let now = hitbox.should_handle_scroll(window);
            if now != known && window.is_window_hovered() {
                let change = change.clone();
                window.defer(cx, move |window, cx| change(now, window, cx));
            }
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                // What is above and takes everything, such as a dialog, is outside.
                let now = hitbox.should_handle_scroll(window);
                if phase == DispatchPhase::Capture && inside.replace(now) != now {
                    change(now, window, cx);
                }
            });
            window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    left(false, window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// The widest a page of cards gets, the same on every page.
pub const PAGE: Pixels = px(1000.);

/// How much something needs the user's eyes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    Warning,
    Problem,
}

impl Tone {
    pub fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Plain => cx.theme().muted_foreground,
            Self::Good => cx.theme().success,
            Self::Warning => cx.theme().warning,
            Self::Problem => cx.theme().danger,
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Plain => IconName::Info,
            Self::Good => IconName::CircleCheck,
            Self::Warning => IconName::TriangleAlert,
            Self::Problem => IconName::CircleX,
        }
    }
}

/// One line with an icon, so the meaning does not depend on color alone.
pub fn status(tone: Tone, text: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .gap(px(8.))
        .items_start()
        .min_w_0()
        .child(div().pt(px(4.)).child(Icon::new(tone.icon()).with_size(px(18.)).text_color(tone.color(cx))))
        .child(div().min_w_0().flex_1().child(text.into()))
}

/// Something the user must know before going on.
pub fn notice(tone: Tone, text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .w_full()
        .p(px(12.))
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(tone.color(cx).opacity(0.4))
        .bg(tone.color(cx).opacity(0.08))
        .child(status(tone, text, cx))
}

pub struct Question {
    pub title: String,
    pub text: String,
    pub accept: String,
    pub danger: bool,
}

pub fn ask(question: Question, window: &mut Window, cx: &mut App, accepted: impl Fn(&mut Window, &mut App) + 'static) {
    let (question, accepted) = (Rc::new(question), Rc::new(accepted));
    window.open_dialog(cx, move |dialog, _, cx| {
        let accepted = accepted.clone();
        material::dialog_surface(dialog, cx)
            .title(material::dialog_title(question.title.clone()))
            .w(px(440.))
            .child(div().text_color(cx.theme().muted_foreground).child(question.text.clone()))
            .footer(material::dialog_actions(question.accept.clone(), question.danger))
            .on_ok(move |_, window, cx| {
                accepted(window, cx);
                true
            })
    });
}

/// Asks for files or folders and gives them to the view.
pub fn pick<V: 'static>(
    what: PathPromptOptions,
    window: &Window,
    cx: &mut Context<V>,
    picked: impl FnOnce(&mut V, Vec<std::path::PathBuf>, &mut Window, &mut Context<V>) + 'static,
) {
    let answer = cx.prompt_for_paths(what);
    cx.spawn_in(window, async move |view, cx| {
        if let Ok(Ok(Some(paths))) = answer.await {
            let _ = view.update_in(cx, |view, window, cx| picked(view, paths, window, cx));
        }
    })
    .detach();
}

pub fn a_folder() -> PathPromptOptions {
    PathPromptOptions { files: false, directories: true, multiple: false, prompt: None }
}

pub fn some_folders() -> PathPromptOptions {
    PathPromptOptions { multiple: true, ..a_folder() }
}

pub fn some_files() -> PathPromptOptions {
    PathPromptOptions { files: true, directories: false, multiple: true, prompt: None }
}

/// Says that a file the user asked for is there.
pub fn announce_saved(path: &std::path::Path, window: &mut Window, cx: &mut App) {
    let message = rust_i18n::t!("common.saved_file", path = path.display()).into_owned();
    window.push_notification(gpui_kit::component::notification::Notification::success(message), cx);
}

/// Asks where to save a file.
pub fn save_as<V: 'static>(
    name: &str,
    window: &Window,
    cx: &mut Context<V>,
    chosen: impl FnOnce(&mut V, std::path::PathBuf, &mut Window, &mut Context<V>) + 'static,
) {
    let home = std::env::home_dir().unwrap_or_default();
    let answer = cx.prompt_for_new_path(&home, Some(name));
    cx.spawn_in(window, async move |view, cx| {
        if let Ok(Ok(Some(path))) = answer.await {
            let _ = view.update_in(cx, |view, window, cx| chosen(view, path, window, cx));
        }
    })
    .detach();
}

/// Albums to choose from, those inside a folder set in below it.
pub fn folder_options(folders: &[Folder], everything: String) -> Vec<(Option<String>, String)> {
    let option = |folder: &Folder| (Some(folder.path.clone()), format!("{}{}", "\u{2003}".repeat(folder.depth), folder.name));
    std::iter::once((None, everything)).chain(folders.iter().map(option)).collect()
}

/// The albums of a folder and of all folders in it.
pub fn inside(folders: &[Folder], path: Option<&str>) -> Vec<String> {
    folders.iter().find(|folder| Some(folder.path.as_str()) == path).map(|folder| folder.collections.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::page_numbers;

    #[test]
    fn far_pages_are_left_out() {
        let shown = |page, pages| -> String {
            let numbers = page_numbers(page, pages).into_iter();
            numbers.map(|number| number.map_or("…".into(), |number| (number + 1).to_string())).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(shown(0, 1), "1");
        assert_eq!(shown(0, 5), "1 2 … 5");
        assert_eq!(shown(2, 5), "1 2 3 4 5");
        assert_eq!(shown(3, 7), "1 2 3 4 5 6 7", "a gap of one page is that page");
        assert_eq!(shown(130, 261), "1 … 130 131 132 … 261");
        assert_eq!(shown(260, 261), "1 … 260 261");
    }
}
