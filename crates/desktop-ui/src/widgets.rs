//! Small building blocks shared by the pages.

use crate::material::{self, Select, Switch};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::rc::Rc;

/// A page with a fixed header. The body decides how it scrolls.
#[derive(IntoElement)]
pub struct Page {
    title: SharedString,
    hint: Option<SharedString>,
    actions: Vec<AnyElement>,
    body: AnyElement,
}

impl Page {
    /// The body scrolls as a whole.
    pub fn scrolling(title: impl Into<SharedString>, body: impl IntoElement) -> Self {
        let body = div().id("page-body").size_full().overflow_y_scrollbar().child(div().px_6().pb_6().pt_2().child(body));
        Self::filled(title, body)
    }

    /// The body fills the page and scrolls inside, as a table does.
    pub fn filled(title: impl Into<SharedString>, body: impl IntoElement) -> Self {
        Self { title: title.into(), hint: None, actions: Vec::new(), body: body.into_any_element() }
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let heading = v_flex()
            .min_w_0()
            .flex_1()
            .child(div().text_2xl().child(self.title))
            .when_some(self.hint, |this, hint| this.child(div().text_sm().text_color(cx.theme().muted_foreground).child(hint)));
        let header = h_flex()
            .flex_shrink_0()
            .px_6()
            .pt_5()
            .pb_3()
            .gap_4()
            .justify_between()
            .child(heading)
            .child(h_flex().gap_2().flex_shrink_0().children(self.actions));
        v_flex().size_full().min_w_0().child(header).child(div().flex_1().min_h_0().w_full().child(self.body))
    }
}

pub fn section(title: impl Into<SharedString>) -> Div {
    v_flex().w_full().gap_3().child(div().font_medium().child(title.into()))
}

/// Supporting text.
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

/// A number worth reading first, its name below.
pub fn figure(value: impl Into<SharedString>, label: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .min_w(px(132.))
        .child(div().text_2xl().child(value.into()))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(label.into()))
}

pub fn figures() -> Div {
    h_flex().w_full().flex_wrap().items_start().gap_x_8().gap_y_4()
}

/// A titled group, on a card.
pub fn card(title: impl Into<SharedString>, cx: &App) -> Div {
    section(title).p_4().rounded(px(12.)).bg(cx.theme().group_box)
}

/// Name and explanation on the left, the control on the right.
pub fn setting(label: impl Into<SharedString>, hint: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    let hint = hint.into();
    h_flex()
        .w_full()
        .py_2()
        .gap_6()
        .justify_between()
        .child(v_flex().flex_1().min_w_0().child(label.into()).when(!hint.is_empty(), |this| this.child(note(hint, cx))))
        .child(div().flex_shrink_0().child(control))
}

pub fn toggle(id: impl Into<ElementId>, on: bool, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Switch {
    Switch::new(id, on, change)
}

/// A button that shows the current option and offers the others.
pub fn choice<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    current: &T,
    options: Vec<(T, String)>,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Select {
    let label = options.iter().find(|(value, _)| value == current).map(|(_, label)| label.clone()).unwrap_or_default();
    let (current, pick) = (current.clone(), Rc::new(pick));
    Select::new(id, label, move |menu, _, _| {
        let menu = menu.scrollable(options.len() > 12).max_h(px(360.));
        options.iter().fold(menu, |menu, (value, label)| {
            let (picked, pick) = (value.clone(), pick.clone());
            let item = PopupMenuItem::new(label.clone()).checked(*value == current);
            menu.item(item.on_click(move |_, window, cx| pick(picked.clone(), window, cx)))
        })
    })
}

/// A [`choice`] that narrows a list, unless it stands on the first option.
pub fn filter_choice<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    current: &T,
    options: Vec<(T, String)>,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Select {
    let used = options.first().is_some_and(|(first, _)| first != current);
    choice(id, current, options, pick).filter(used)
}

/// Fills an area that has nothing to show, and says what to do about it.
pub fn empty(icon: IconName, title: impl Into<SharedString>, hint: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .child(Icon::new(icon).large().text_color(cx.theme().muted_foreground))
        .child(div().font_medium().child(title.into()))
        .child(note(hint, cx).max_w(px(440.)).text_center())
}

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
        .gap_2()
        .items_start()
        .min_w_0()
        .child(div().pt(px(4.)).child(Icon::new(tone.icon()).with_size(px(18.)).text_color(tone.color(cx))))
        .child(div().min_w_0().flex_1().child(text.into()))
}

/// Something the user must know before going on.
pub fn notice(tone: Tone, text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .w_full()
        .p_3()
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
    window.open_alert_dialog(cx, move |dialog, _, cx| {
        let accepted = accepted.clone();
        material::dialog_surface(dialog, cx)
            .confirm()
            .title(material::dialog_title(question.title.clone()))
            .description(question.text.clone())
            .ok_text(question.accept.clone())
            .ok_variant(if question.danger { ButtonVariant::Danger } else { ButtonVariant::Primary })
            .cancel_text(t!("common.cancel").into_owned())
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
