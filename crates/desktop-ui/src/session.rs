//! What the whole window knows: accounts, settings and running work. Pages
//! read it and are told what changed.

use crate::services;
use crate::updates::Updating;
use application::{Event, Hub, Live, Notice, Update};
use domain::{AccountId, GlobalSettings, Load, Pace, Profile};
use futures_util::future::{Either, select};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Global};
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};
use storage::QueueTotals;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;

const TICK: Duration = Duration::from_millis(250);
const MEASURE: Duration = Duration::from_secs(1);
const IDLE_MEASURE: Duration = Duration::from_secs(5);

/// Something to read again. Bursts of the same change arrive as one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    Accounts,
    Settings,
    Library(AccountId),
    Transfers,
    Backup,
    /// Speeds and progress; at most once a second.
    Live,
    Notice(Notice),
}

pub struct Session {
    pub profiles: Vec<Profile>,
    /// The account every account-specific page works on.
    pub account: Option<AccountId>,
    pub settings: GlobalSettings,
    pub live: Live,
    pub upload_speed: u64,
    pub download_speed: u64,
    pub totals: QueueTotals,
    /// How long the transfers take, of every account together.
    pub pace: Pace,
    opened: Instant,
    /// A newer version, when the user wants to know.
    pub update: Option<Update>,
    /// Its installation, while it runs.
    pub updating: Option<Updating>,
}

impl EventEmitter<Changed> for Session {}

struct Current(Entity<Session>);
impl Global for Current {}

pub fn session(cx: &App) -> Entity<Session> {
    cx.global::<Current>().0.clone()
}

impl Session {
    pub fn install(cx: &mut App) -> Entity<Self> {
        let hub = services::hub(cx);
        let profiles = hub.profiles().unwrap_or_default();
        let session = cx.new(|cx| {
            Self::listen(hub.clone(), cx);
            Self {
                account: default_account(&profiles, None),
                profiles,
                settings: hub.settings(),
                live: hub.live(),
                upload_speed: 0,
                download_speed: 0,
                totals: hub.db().queue_totals(None).unwrap_or_default(),
                pace: Pace::default(),
                opened: Instant::now(),
                update: None,
                updating: None,
            }
        });
        cx.set_global(Current(session.clone()));
        session
    }

    pub fn profile(&self, account: &AccountId) -> Option<&Profile> {
        self.profiles.iter().find(|profile| profile.id == *account)
    }

    pub fn name_of(&self, account: &AccountId) -> String {
        self.profile(account).map_or_else(|| account.as_str().to_owned(), |profile| profile.display_name.clone())
    }

    pub fn select(&mut self, account: AccountId, cx: &mut Context<Self>) {
        if self.account.as_ref() != Some(&account) && self.profile(&account).is_some() {
            self.account = Some(account);
            cx.emit(Changed::Accounts);
            cx.notify();
        }
    }

    fn listen(hub: Arc<Hub>, cx: &mut Context<Self>) {
        // Handed over by the runtime: the core reports from many threads, and
        // only the runtime itself wakes the window. A full channel makes the
        // core's own one overflow, which is noticed and answered.
        let mut source = hub.subscribe();
        let (sender, mut events) = mpsc::channel(256);
        services::runtime(cx).spawn(async move {
            loop {
                let event = match source.recv().await {
                    Ok(event) => Some(event),
                    Err(RecvError::Lagged(_)) => None,
                    Err(RecvError::Closed) => break,
                };
                if sender.send(event).await.is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |session, cx| {
            let mut measured = Instant::now();
            let mut busy = false;
            loop {
                // Asleep until something happens; only running transfers are
                // measured every second.
                let measure = cx.background_executor().timer(if busy { MEASURE } else { IDLE_MEASURE });
                let mut first = match select(pin!(events.recv()), measure).await {
                    Either::Left((event, _)) => {
                        // Changes come in bursts, and are answered together.
                        cx.background_executor().timer(TICK).await;
                        event
                    }
                    Either::Right(_) => None,
                };
                let mut changes: Vec<Changed> = Vec::new();
                let mut add = |change| {
                    if !changes.contains(&change) {
                        changes.push(change);
                    }
                };
                while let Some(event) = first.take().or_else(|| events.try_recv().ok()) {
                    match event {
                        Some(Event::Accounts) => add(Changed::Accounts),
                        Some(Event::Settings) => add(Changed::Settings),
                        Some(Event::Library(account)) => add(Changed::Library(account)),
                        Some(Event::Transfers) => add(Changed::Transfers),
                        Some(Event::Backup) => add(Changed::Backup),
                        Some(Event::Notice(notice)) => add(Changed::Notice(notice)),
                        None => {
                            // Too much happened to follow it: read everything.
                            [Changed::Accounts, Changed::Settings, Changed::Transfers, Changed::Backup].into_iter().for_each(&mut add);
                            for profile in hub.profiles().unwrap_or_default() {
                                add(Changed::Library(profile.id));
                            }
                        }
                    }
                }
                let live =
                    (measured.elapsed() >= MEASURE).then(|| (hub.live(), std::mem::replace(&mut measured, Instant::now()).elapsed()));
                if let Some((live, _)) = &live {
                    busy = !live.running.is_empty();
                }
                if changes.is_empty() && live.is_none() {
                    continue;
                }
                let stored = if changes.iter().any(|c| matches!(c, Changed::Accounts | Changed::Transfers)) {
                    let hub = hub.clone();
                    let read = move || Some((hub.profiles().ok()?, hub.db().queue_totals(None).ok()?));
                    cx.background_executor().spawn(async move { read() }).await
                } else {
                    None
                };
                let alive = session.update(cx, |session, cx| session.apply(&hub, changes, stored, live, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply(
        &mut self,
        hub: &Hub,
        changes: Vec<Changed>,
        stored: Option<(Vec<Profile>, QueueTotals)>,
        live: Option<(Live, Duration)>,
        cx: &mut Context<Self>,
    ) {
        let cancelled = self.totals.cancelled;
        if let Some((profiles, totals)) = stored {
            self.account = default_account(&profiles, self.account.take());
            (self.profiles, self.totals) = (profiles, totals);
        }
        if changes.contains(&Changed::Settings) {
            self.settings = hub.settings();
        }
        if let Some((live, passed)) = live {
            let per_second = |now: u64, before: u64| (now.saturating_sub(before) as f64 / passed.as_secs_f64()) as u64;
            // Averaged with the last value, so the number can be read.
            let up = (self.upload_speed + per_second(live.uploaded, self.live.uploaded)) / 2;
            let down = (self.download_speed + per_second(live.downloaded, self.live.downloaded)) / 2;
            let idle = live.running.is_empty() && self.live.running.is_empty() && up == self.upload_speed && down == self.download_speed;
            (self.upload_speed, self.download_speed, self.live) = (up, down, live);
            if !idle {
                cx.emit(Changed::Live);
                cx.notify();
            }
        }
        let before = self.pace.last();
        self.measure();
        // Not when the user ended it.
        if let Some(run) = self.pace.last().filter(|_| before.is_none() && self.totals.cancelled <= cancelled) {
            let (code, subject) = if run.stopped > 0 { ("queue_problems", run.stopped.to_string()) } else { ("queue", String::new()) };
            cx.emit(Changed::Notice(Notice { account: None, code, subject }));
        }
        if !changes.is_empty() {
            cx.notify();
        }
        for change in changes {
            cx.emit(change);
        }
    }
}

impl Session {
    fn measure(&mut self) {
        let totals = &self.totals;
        let settle = if totals.recoveries > 0 { self.settings.settle_seconds } else { 0 };
        let load = Load {
            open: totals.queued + totals.running,
            open_bytes: totals.queued_bytes + totals.running_bytes,
            running_bytes: totals.running_bytes,
            paused: totals.paused,
            paused_bytes: totals.paused_bytes,
            finished: totals.completed + totals.awaiting_review,
            stopped: totals.needs_attention + totals.failed,
            moved: self.live.uploaded + self.live.downloaded,
            wait: Duration::from_secs(settle.into()),
        };
        self.pace.observe(self.opened.elapsed(), load);
    }
}

/// Keeps the current account while it exists.
fn default_account(profiles: &[Profile], current: Option<AccountId>) -> Option<AccountId> {
    let known = |id: &AccountId| profiles.iter().any(|profile| profile.id == *id);
    let preferred = || profiles.iter().find(|p| p.is_default).or(profiles.first()).map(|p| p.id.clone());
    current.filter(known).or_else(preferred)
}
