//! The real window over the real core, with a simulated Google Photos.

#[path = "../../application/tests/fake/mod.rs"]
mod fake;

use desktop_ui::pages::Destination;
use desktop_ui::session::{Session, session};
use desktop_ui::shell::{self, Shell};
use desktop_ui::{services, text};
use domain::{AccountId, Language, TransferState};
use fake::{World, jpeg};
use futures_util::FutureExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, ElementId, Entity, ExternalPaths, FileDropEvent, PlatformInput, ScrollDelta,
    ScrollEvent, TestAppContext, Window, WindowBounds, WindowOptions, point, px, size,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The language is one for the whole process.
static LANGUAGE: Mutex<()> = Mutex::new(());

struct Screen {
    world: World,
    runtime: tokio::runtime::Runtime,
    window: AnyWindowHandle,
    shell: Entity<Shell>,
}

impl Screen {
    fn open(cx: &mut TestAppContext, prepare: impl FnOnce(&World)) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let world = runtime.block_on(async {
            let world = World::new().await;
            prepare(&world);
            for account in [&world.a, &world.b] {
                world.hub.refresh(account).await.unwrap();
            }
            world.hub.update_settings(|settings| settings.language = Language::English).unwrap();
            world
        });
        let (hub, handle) = (world.hub.clone(), runtime.handle().clone());
        let opening = cx.update(|cx| {
            gpui_kit::init(cx);
            text::set_language(Language::English);
            services::install(hub, handle, cx);
            Session::install(cx);
            shell::bind_keys(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1280.), px(900.)) })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(window, cx)))
        });
        cx.run_until_parked();
        let (window, shell) = opening.now_or_never().expect("the window opened").unwrap();
        Self { world, runtime, window, shell }
    }

    /// Lets the core work for a moment.
    fn turn(&self) {
        self.runtime.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
    }

    fn update<T>(&self, cx: &mut TestAppContext, change: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            change(window, cx)
        })
        .unwrap()
    }

    /// The core advances on this thread, in turns with the window, whose clock
    /// is simulated.
    fn wait(&self, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut Window, &mut App) -> bool) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
            if self.update(cx, &mut done) {
                return;
            }
            self.turn();
        }
        panic!("still waiting for {what}");
    }

    /// Time for the window to show what the core already did.
    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
            self.update(cx, |_, _| {});
            self.turn();
        }
    }

    fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        self.wait(cx, &format!("{id:?}"), |window, _| window.try_find(id.clone()).is_some_and(|found| found.disabled() != Some(true)));
        // What is further down the page is scrolled to, as a user would.
        self.wait(cx, &format!("{id:?} in view"), |window, cx| {
            // Half behind the status line is not in view: the click would land there.
            let found = window.find(id.clone());
            let visible = found.visible() && found.bounds().bottom() < px(864.);
            if !visible {
                let position = point(found.bounds().center().x, px(600.));
                let delta = ScrollDelta::Pixels(point(px(0.), px(-200.)));
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position, delta, ..Default::default() }), cx);
            }
            visible
        });
        self.update(cx, |window, cx| window.click(id, cx));
        cx.run_until_parked();
    }

    fn go(&self, cx: &mut TestAppContext, page: Destination) {
        self.update(cx, |_, cx| self.shell.update(cx, |shell, cx| shell.go(page, cx)));
    }

    fn select(&self, cx: &mut TestAppContext, account: &AccountId) {
        self.update(cx, |_, cx| session(cx).update(cx, |session, cx| session.select(account.clone(), cx)));
        cx.run_until_parked();
    }

    fn close(self, cx: &mut TestAppContext) {
        self.update(cx, |window, _| window.remove_window());
        cx.run_until_parked();
        self.runtime.block_on(self.world.hub.shutdown());
    }
}

fn some_photos(world: &World) {
    for seed in 1..=5 {
        world.server_a.add(&format!("a{seed}.jpg"), jpeg(seed));
        world.server_b.add(&format!("b{seed}.jpg"), jpeg(seed + 100));
    }
}

#[gpui_kit::test]
fn every_page_opens_in_both_languages(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    for language in [Language::English, Language::BrazilianPortuguese] {
        screen.world.hub.update_settings(|settings| settings.language = language).unwrap();
        let title = if language == Language::English { "Transfers" } else { "Transferências" };
        screen.wait(cx, "the language", |_, _| Destination::Transfers.title() == title);
        for page in Destination::ALL {
            screen.go(cx, page);
            screen.settle(cx);
        }
    }
    text::set_language(Language::English);
    screen.close(cx);
}

#[gpui_kit::test]
fn trashing_asks_first_and_stays_in_its_account(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "select-all");
    screen.click(cx, "trash");
    cx.run_until_parked();
    assert!(screen.world.server_a.state().trash_requests.is_empty(), "nothing happens before the answer");
    // Declining changes nothing.
    screen.update(cx, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert!(screen.world.server_a.state().trash_requests.is_empty());

    screen.click(cx, "trash");
    screen.click(cx, "ok");
    let server = screen.world.server_a.clone();
    screen.wait(cx, "the trash", |_, _| server.active().is_empty());
    assert_eq!(screen.world.server_b.active().len(), 5);
    screen.close(cx);
}

#[gpui_kit::test]
fn a_selection_does_not_follow_to_another_account(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "select-all");
    screen.wait(cx, "the selection", |window, _| window.try_find("trash").is_some_and(|button| button.disabled() != Some(true)));
    screen.select(cx, &screen.world.b.clone());
    screen.wait(cx, "the other library", |window, _| window.try_find("trash").is_some());
    screen.update(cx, |window, _| assert_eq!(window.find("trash").disabled(), Some(true)));
    screen.close(cx);
}

#[gpui_kit::test]
fn dropped_files_reach_the_account(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, |_| {});
    let file = screen.world.file("new.jpg", &jpeg(9));
    screen.go(cx, Destination::Upload);
    screen.wait(cx, "the page", |window, _| window.try_find("add-files").is_some());
    screen.update(cx, |window, cx| {
        // The drop area surrounds this button.
        let position = window.find("add-files").bounds().center() - point(px(0.), px(50.));
        let paths = ExternalPaths(vec![file.clone()].into());
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }), cx);
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Pending { position }), cx);
        window.render_frame(cx);
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position }), cx);
    });
    screen.click(cx, "start-upload");
    let server = screen.world.server_a.clone();
    screen.wait(cx, "the upload", |_, _| server.active().len() == 1);
    assert!(screen.world.server_b.active().is_empty());
    assert!(file.exists());
    screen.close(cx);
}

#[gpui_kit::test]
fn a_choice_does_not_move_the_options(cx: &mut TestAppContext) {
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Overview);
    let option = ElementId::from;
    screen.wait(cx, "the options", |window, _| window.try_find(option("1")).is_some());
    screen.settle(cx);
    let places = |cx: &mut TestAppContext| screen.update(cx, |window, _| ["0", "1"].map(|value| window.find(option(value)).bounds()));
    let before = places(cx);
    screen.click(cx, option("1"));
    screen.settle(cx);
    assert_eq!(places(cx), before);
    screen.close(cx);
}

#[gpui_kit::test]
fn a_dialog_is_accepted_with_its_button(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "select-all");
    screen.click(cx, "add_to_album");
    cx.simulate_input(screen.window, "Trip");
    screen.click(cx, "ok");
    let server = screen.world.server_a.clone();
    screen.wait(cx, "the album", |_, _| server.state().albums.iter().any(|album| album.title == "Trip"));
    screen.close(cx);
}

#[gpui_kit::test]
fn recovery_waits_for_the_review(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let old: Vec<_> = screen.world.server_a.active().into_iter().map(|item| item.media_key).collect();
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.click(cx, "mark");
    screen.click(cx, "check-all");
    screen.click(cx, "start-recovery");
    assert!(screen.world.transfers(&screen.world.a).is_empty(), "nothing starts before the answer");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the copies", |_, _| {
        let transfers = world.transfers(&world.a);
        transfers.len() == 5 && transfers.iter().all(|t| t.state == TransferState::AwaitingReview)
    });
    assert!(old.iter().all(|key| !world.server_a.item(key).is_trashed()), "old items stay until the review");
    screen.settle(cx);
    screen.click(cx, "check-ready");
    screen.click(cx, "approve");
    screen.click(cx, "ok");
    screen.wait(cx, "the review", |_, _| old.iter().all(|key| world.server_a.item(key).is_trashed()));
    assert_eq!(world.server_a.active().len(), 5);
    screen.close(cx);
}

#[gpui_kit::test]
fn experimental_features_need_consent(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, |world| world.hub.update_settings(|s| s.experimental_enabled = false).unwrap());
    screen.go(cx, Destination::Settings);
    screen.click(cx, "experimental");
    cx.run_until_parked();
    assert!(!screen.world.hub.settings().experimental_enabled);
    screen.click(cx, "ok");
    let hub = screen.world.hub.clone();
    screen.wait(cx, "the setting", |_, _| hub.settings().experimental_enabled);
    screen.close(cx);
}
