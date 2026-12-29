//! The bridge between the window's thread and the application core.

use crate::text;
use application::{Hub, HubError};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, Context, Global, Window};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::runtime::Handle;
use tokio::task::{JoinError, JoinHandle};

pub struct Services {
    hub: Arc<Hub>,
    runtime: Handle,
}

impl Global for Services {}

pub fn install(hub: Arc<Hub>, runtime: Handle, cx: &mut App) {
    cx.set_global(Services { hub, runtime });
}

pub fn hub(cx: &App) -> Arc<Hub> {
    cx.global::<Services>().hub.clone()
}

pub fn runtime(cx: &App) -> Handle {
    cx.global::<Services>().runtime.clone()
}

/// Runs short work that blocks. The window is always woken by the runtime
/// itself, never by one of its blocking threads.
pub fn blocking<T: Send + 'static>(cx: &App, job: impl FnOnce(&Hub) -> T + Send + 'static) -> JoinHandle<Result<T, JoinError>> {
    let hub = hub(cx);
    runtime(cx).spawn(async move { tokio::task::spawn_blocking(move || job(&hub)).await })
}

/// Runs `job` away from the window and hands its result back to the view,
/// unless the view is gone by then.
pub fn run<V: 'static, T: Send + 'static, F: Future<Output = T> + Send + 'static>(
    window: &Window,
    cx: &mut Context<V>,
    job: impl FnOnce(Arc<Hub>) -> F,
    done: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) {
    let task = runtime(cx).spawn(job(hub(cx)));
    cx.spawn_in(window, async move |view, cx| match task.await {
        Ok(value) => {
            let _ = view.update_in(cx, |view, window, cx| done(view, value, window, cx));
        }
        Err(error) => tracing::error!(%error, "background task"),
    })
    .detach();
}

/// Like [`run`], for short work that blocks, such as reading the database.
/// Failures are shown to the user.
pub fn read<V: 'static, T: Send + 'static>(
    window: &Window,
    cx: &mut Context<V>,
    job: impl FnOnce(&Hub) -> Result<T, HubError> + Send + 'static,
    done: impl FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
) {
    let job = |hub: Arc<Hub>| async move { tokio::task::spawn_blocking(move || job(&hub)).await };
    run(window, cx, job, |view, result, window, cx| match result {
        Ok(Ok(value)) => done(view, value, window, cx),
        Ok(Err(error)) => show_error(&error, window, cx),
        Err(error) => tracing::error!(%error, "background task"),
    });
}

/// When a page reads its data again. Changes only mark it: the reading starts
/// when the page is drawn, so pages nobody sees cost nothing, and never while
/// an earlier one runs, so a burst of changes does not pile up.
#[derive(Default)]
pub struct Reload {
    wanted: bool,
    running: Arc<AtomicBool>,
}

/// Dropped with the result, or with the error, of the reading.
pub struct Reading(Arc<AtomicBool>);

impl Reload {
    pub fn wanted() -> Self {
        Self { wanted: true, ..Default::default() }
    }

    pub fn want<V: 'static>(&mut self, cx: &mut Context<V>) {
        self.wanted = true;
        cx.notify();
    }

    pub fn begin(&mut self) -> Option<Reading> {
        if !self.wanted || self.running.swap(true, Ordering::Relaxed) {
            return None;
        }
        self.wanted = false;
        Some(Reading(self.running.clone()))
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Changes something in the core; only failures need an answer.
pub fn act(cx: &mut App, window: &mut Window, job: impl FnOnce(&Hub) -> Result<(), HubError> + Send + 'static) {
    let task = blocking(cx, job);
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Err(error))) = task.await {
                let _ = cx.update(|window, cx| show_error(&error, window, cx));
            }
        })
        .detach();
}

pub fn show_error(error: &HubError, window: &mut Window, cx: &mut App) {
    tracing::warn!(code = error.code(), "shown to the user");
    window.push_notification(Notification::error(text::code(error.code())), cx);
}
