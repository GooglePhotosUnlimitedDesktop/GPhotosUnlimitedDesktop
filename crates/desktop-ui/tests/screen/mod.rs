//! A real window over the real core, driven as a user would.
#![allow(dead_code, reason = "each test program uses a part of it")]

use crate::fake::{World, jpeg};
use desktop_ui::pages::Destination;
use desktop_ui::session::{Session, session};
use desktop_ui::shell::{self, Shell};
use desktop_ui::{services, text};
use domain::{AccountId, Language};
use futures_util::FutureExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, ElementId, Entity, PlatformInput, ScrollDelta, ScrollEvent, TestAppContext, Window,
    WindowBounds, WindowOptions, point, px, size,
};
use std::sync::RwLock;
use std::time::{Duration, Instant};

/// The language is one for the whole process: tests that change it, or that
/// would notice, take turns.
pub static LANGUAGE: RwLock<()> = RwLock::new(());

pub struct Screen {
    pub world: World,
    runtime: tokio::runtime::Runtime,
    pub window: AnyWindowHandle,
    pub shell: Entity<Shell>,
}

impl Screen {
    pub fn open(cx: &mut TestAppContext, prepare: impl FnOnce(&World)) -> Self {
        Self::sized(cx, 1280., 900., prepare)
    }

    pub fn sized(cx: &mut TestAppContext, width: f32, height: f32, prepare: impl FnOnce(&World)) -> Self {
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
                window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(width), px(height)) })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(window, cx)))
        });
        cx.run_until_parked();
        let (window, shell) = opening.now_or_never().expect("the window opened").unwrap();
        Self { world, runtime, window, shell }
    }

    /// Lets the core work for a moment.
    pub fn turn(&self) {
        self.runtime.block_on(async { tokio::time::sleep(Duration::from_millis(5)).await });
    }

    pub fn block<T>(&self, job: impl Future<Output = T>) -> T {
        self.runtime.block_on(job)
    }

    pub fn update<T>(&self, cx: &mut TestAppContext, change: impl FnOnce(&mut Window, &mut App) -> T) -> T {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            change(window, cx)
        })
        .unwrap()
    }

    /// The core advances on this thread, in turns with the window, whose clock
    /// is simulated.
    pub fn wait(&self, cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut Window, &mut App) -> bool) {
        let start = Instant::now();
        // Long, since the computers of the CI can be many times slower.
        while start.elapsed() < Duration::from_secs(60) {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
            if self.update(cx, &mut done) {
                return;
            }
            self.turn();
        }
        let work: Vec<_> = self.world.transfers(&self.world.a).into_iter().map(|t| (t.state, t.error)).collect();
        panic!("still waiting for {what}; the transfers: {work:?}");
    }

    /// Time for the window to show what the core already did.
    pub fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(300));
            cx.run_until_parked();
            self.update(cx, |_, _| {});
            self.turn();
        }
    }

    pub fn click(&self, cx: &mut TestAppContext, id: impl Into<ElementId>) {
        let id = id.into();
        self.wait(cx, &format!("{id:?}"), |window, _| window.try_find(id.clone()).is_some_and(|found| found.disabled() != Some(true)));
        // What is further down or up the page is scrolled to, as a user would.
        self.wait(cx, &format!("{id:?} in view"), |window, cx| {
            // Half behind the status line is not in view: the click would land there.
            let found = window.find(id.clone());
            // Nor is what the page scrolled partly behind the top bar.
            let page = window.try_find("page-body").filter(|page| found.path().starts_with(page.path()));
            let below_the_bar = page.is_none_or(|page| found.bounds().center().y > page.bounds().top() + px(8.));
            let visible = found.visible() && below_the_bar && found.bounds().bottom() < window.viewport_size().height - px(36.);
            if !visible {
                let position = point(found.bounds().center().x, px(600.).min(window.viewport_size().height - px(100.)));
                let up = found.bounds().top() < window.viewport_size().height / 2.;
                let delta = ScrollDelta::Pixels(point(px(0.), px(if up { 200. } else { -200. })));
                window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position, delta, ..Default::default() }), cx);
            }
            visible
        });
        self.update(cx, |window, cx| window.click(id, cx));
        cx.run_until_parked();
    }

    pub fn go(&self, cx: &mut TestAppContext, page: Destination) {
        self.update(cx, |_, cx| self.shell.update(cx, |shell, cx| shell.go(page, cx)));
    }

    pub fn select(&self, cx: &mut TestAppContext, account: &AccountId) {
        self.update(cx, |_, cx| session(cx).update(cx, |session, cx| session.select(account.clone(), cx)));
        cx.run_until_parked();
    }

    pub fn close(self, cx: &mut TestAppContext) {
        self.update(cx, |window, _| window.remove_window());
        cx.run_until_parked();
        self.runtime.block_on(self.world.hub.shutdown());
    }
}

pub fn some_photos(world: &World) {
    for seed in 1..=5 {
        world.server_a.add(&format!("a{seed}.jpg"), jpeg(seed));
        world.server_b.add(&format!("b{seed}.jpg"), jpeg(seed + 100));
    }
}
