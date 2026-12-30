//! Newer versions of the program: looking for them, offering them and showing
//! how far the installation is.

use crate::material::Button;
use crate::session::{Changed, session};
use crate::widgets::{Question, ask};
use crate::{services, text};
use application::{Notice, Package, Update};
use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, Context, Window};
use rust_i18n::t;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const A_DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// An update on its way.
pub struct Updating {
    done: Arc<AtomicU64>,
    size: u64,
}

impl Updating {
    fn percent(&self) -> u64 {
        (self.done.load(Ordering::Relaxed) * 100 / self.size.max(1)).min(100)
    }
}

/// Looks for a newer version now and once a day, while the user wants it.
pub fn watch(cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            let check = cx.update(|cx| {
                session(cx).read(cx).settings.auto_check_updates.then(|| {
                    let hub = services::hub(cx);
                    services::runtime(cx).spawn(async move { hub.check_for_update(VERSION).await })
                })
            });
            if let Some(check) = check
                && let Ok(Ok(Some(update))) = check.await
            {
                cx.update(|cx| found(update, cx));
            }
            cx.background_executor().timer(A_DAY).await;
        }
    })
    .detach();
}

/// Remembers a newer version and says so, once for each.
pub fn found(update: Update, cx: &mut App) {
    session(cx).update(cx, |session, cx| {
        if session.update.as_ref() != Some(&update) {
            session.update = Some(update);
            cx.emit(Changed::Notice(Notice { account: None, code: "update", subject: String::new() }));
            cx.emit(Changed::Live);
        }
    });
}

/// Asks GitHub because the user wants to know now.
pub fn check<V: 'static>(window: &mut Window, cx: &mut Context<V>) {
    services::run(
        window,
        cx,
        |hub| async move { hub.check_for_update(VERSION).await },
        |_, result, window, cx| match result {
            Ok(Some(update)) => {
                session(cx).update(cx, |session, cx| {
                    session.update = Some(update.clone());
                    cx.emit(Changed::Live);
                });
                offer(update, window, cx);
            }
            Ok(None) => window.push_notification(Notification::success(t!("settings.up_to_date").into_owned()), cx),
            Err(error) => services::show_error(&error, window, cx),
        },
    );
}

/// Asks before installing. A copy that cannot replace itself offers the page.
fn offer(update: Update, window: &mut Window, cx: &mut App) {
    if session(cx).read(cx).updating.is_some() {
        return;
    }
    let (text, accept) = match &update.package {
        Some(package) => (t!("settings.update_install", size = text::bytes(package.size)), t!("settings.update_now")),
        None => (t!("settings.update_text"), t!("settings.update_open")),
    };
    let question = Question {
        title: t!("settings.update_title", version = update.version).into_owned(),
        text: text.into_owned(),
        accept: accept.into_owned(),
        danger: false,
    };
    ask(question, window, cx, move |_, cx| match &update.package {
        Some(package) => install(package.clone(), cx),
        None => cx.open_url(&update.page),
    });
}

/// Goes on when the window is closed. Ends the program once the new version
/// is in place.
fn install(package: Package, cx: &mut App) {
    let session = session(cx);
    if session.read(cx).updating.is_some() {
        return;
    }
    let done = Arc::new(AtomicU64::new(0));
    session.update(cx, |session, cx| {
        session.updating = Some(Updating { done: done.clone(), size: package.size });
        cx.emit(Changed::Live);
    });
    let hub = services::hub(cx);
    let work = services::runtime(cx).spawn(async move { hub.install_update(package, done).await });
    cx.spawn(async move |cx| {
        while !work.is_finished() {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            session.update(cx, |_, cx| cx.emit(Changed::Live));
        }
        let result = work.await.unwrap_or(Err(application::HubError::Refused("internal")));
        cx.update(|cx| {
            let Err(error) = result else { return cx.quit() };
            session.update(cx, |session, cx| {
                session.updating = None;
                cx.emit(Changed::Live);
            });
            tracing::warn!(%error, "the update was not installed");
            if let Some(window) = cx.windows().first().copied() {
                let _ = window.update(cx, |_, window, cx| services::show_error(&error, window, cx));
            }
        });
    })
    .detach();
}

/// The button of the top bar, only while there is something to update to.
/// Without its words where the account needs the room.
pub fn button(narrow: bool, cx: &App) -> Option<Button> {
    let state = session(cx).read(cx);
    let update = state.update.clone()?;
    let button = Button::new("update").primary().icon(IconName::Download);
    Some(match &state.updating {
        Some(updating) => button.label(format!("{}%", updating.percent())).tooltip(t!("settings.updating").into_owned()).disabled(true),
        None => if narrow { button } else { button.label(t!("settings.update_button").into_owned()) }
            .tooltip(t!("settings.update_title", version = update.version).into_owned())
            .on_click(move |_, window, cx| offer(update.clone(), window, cx)),
    })
}
