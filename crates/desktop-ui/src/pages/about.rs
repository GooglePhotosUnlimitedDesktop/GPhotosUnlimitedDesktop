use crate::icons::{LOGO_FOR_DARK, LOGO_FOR_LIGHT};
use crate::material::Button;
use crate::services;
use crate::widgets::{PAGE, Page, Question, Tone, ask, card, note, notice, setting};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;
use rust_i18n::t;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// What the program is, who is behind it and where to ask for help.
pub struct About;

/// Asks GitHub for a newer version and offers its page.
pub fn check_updates<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    services::run(
        window,
        cx,
        |hub| async move { hub.check_for_update(VERSION).await },
        |_, result, window, cx| match result {
            Ok(Some(update)) => {
                let question = Question {
                    title: t!("settings.update_title", version = update.version).into_owned(),
                    text: t!("settings.update_text").into_owned(),
                    accept: t!("settings.update_open").into_owned(),
                    danger: false,
                };
                ask(question, window, cx, move |_, cx| cx.open_url(&update.page));
            }
            Ok(None) => window.push_notification(Notification::success(t!("settings.up_to_date").into_owned()), cx),
            Err(error) => services::show_error(&error, window, cx),
        },
    );
}

/// What a report of a problem needs, and nothing about the user.
fn details() -> String {
    format!("{} {VERSION} ({} {})", crate::NAME, std::env::consts::OS, std::env::consts::ARCH)
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let link = |id: &'static str, path: &'static str| {
            Button::new(id).label(t!("common.open").into_owned()).on_click(move |_, _, cx| cx.open_url(&format!("{REPOSITORY}{path}")))
        };
        let logo = img(if cx.theme().is_dark() { LOGO_FOR_DARK } else { LOGO_FOR_LIGHT }).size(px(64.)).flex_shrink_0();
        let name = v_flex()
            .min_w(px(200.))
            .flex_1()
            .child(div().text_size(px(22.)).child(crate::NAME))
            .child(note(t!("about.version", version = VERSION), cx));
        let program = v_flex()
            .w_full()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(12.))
            .bg(cx.theme().group_box)
            .child(h_flex().gap(px(16.)).child(logo).child(name))
            .child(t!("about.what").into_owned())
            .child(notice(Tone::Warning, t!("about.unofficial"), cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        Button::new("check-updates")
                            .label(t!("settings.check_now").into_owned())
                            .on_click(cx.listener(|_, _, window, cx| check_updates(window, cx))),
                    )
                    .child(Button::new("copy-details").label(t!("about.copy").into_owned()).on_click(|_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(details()));
                        window.push_notification(Notification::success(t!("about.copied").into_owned()), cx);
                    })),
            );
        let project = card(t!("about.project"), cx)
            .gap_0()
            .child(setting(t!("about.source"), t!("about.source_hint"), link("open-source", ""), cx))
            .child(setting(t!("about.news"), t!("about.news_hint"), link("open-news", "/releases"), cx))
            .child(setting(t!("about.problem"), t!("about.problem_hint"), link("open-problem", "/issues"), cx));
        let legal = card(t!("about.legal"), cx)
            .gap_0()
            .child(setting(t!("about.privacy"), t!("about.privacy_hint"), div(), cx))
            .child(setting(t!("about.license"), t!("about.license_hint"), link("open-license", "/blob/main/LICENSE"), cx))
            .child(setting(
                t!("about.third_party"),
                t!("about.third_party_hint"),
                link("open-third-party", "/blob/main/THIRD_PARTY_NOTICES.md"),
                cx,
            ));
        Page::scrolling(t!("nav.about"), v_flex().max_w(PAGE).gap(px(16.)).child(program).child(project).child(legal))
    }
}
