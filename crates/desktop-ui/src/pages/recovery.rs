use crate::grid::{Fit, Grid, Order, View, table};
use crate::material::{Button, Tabs};
use crate::pages::accounts::mode_name;
use crate::pages::proof;
use crate::pages::transfers::clear;
use crate::services::{self, Reading, Reload};
use crate::session::{Changed, session};
use crate::shell::GoSettings;
use crate::text;
use crate::widgets::{
    Page, Question, Tone, a_folder, ask, choice, figure, figures, filter_choice, note, notice, pick, setting, status, switch_setting,
    tight, toggle,
};
use application::{RecoveryPlan, RecoveryStatus, plan_totals};
use domain::{
    AccountId, Connection, Ineligible, MediaItem, MediaKind, QuotaCheck, RecoveryOptions, RecoveryState, StorageMode, TransferPayload,
    TransferState, Verdict,
};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::table::{Column, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_material::components::{MaterialMenuItem, MaterialSlider, SliderAppearance, SliderColor};
use rust_i18n::t;
use storage::StoredRecovery;

const LIMIT: usize = 5000;
/// How many items the button for a first try selects.
const FEW: usize = 10;
/// More than this deserves a warning while nothing was recovered yet.
const MANY: u64 = 50;
/// After this long without a key the slider stays where it is.
const KEYS_REST: std::time::Duration = std::time::Duration::from_millis(700);

/// A recovery and the transfer that carries it out.
struct Job {
    stored: StoredRecovery,
    transfer: Option<(i64, TransferState, Option<String>)>,
}

impl Job {
    fn awaits_review(&self) -> bool {
        self.stored.state == RecoveryState::ReadyForReview && matches!(self.transfer, Some((_, TransferState::AwaitingReview, _)))
    }

    /// The transfer to run again, for one that stopped.
    fn can_retry(&self) -> Option<i64> {
        use TransferState::{Cancelled, Failed, NeedsAttention};
        let (id, state, _) = self.transfer.as_ref()?;
        (self.stored.state.is_terminal() && matches!(state, NeedsAttention | Failed | Cancelled)).then_some(*id)
    }

    fn state_text(&self) -> String {
        let state = text::dynamic("recovery_state", self.stored.state.as_str());
        match &self.transfer {
            Some((_, TransferState::Paused, None)) => format!("{state} ({})", text::dynamic("state", "paused")),
            Some((_, _, Some(error))) => format!("{state}: {}", text::code(error)),
            // The transfer may have left its list already.
            _ => match self.stored.note.as_deref() {
                Some(code) if !code.is_empty() => format!("{state}: {}", text::code(code)),
                _ => state,
            },
        }
    }
}

pub struct Recovery {
    account: AccountId,
    progress: bool,
    scanning: bool,
    checking: bool,
    plan: Option<Plan>,
    /// Shows, and so recovers, only photos or only videos.
    kind: Option<MediaKind>,
    /// Items that Google keeps compressed are recovered too.
    compressed: bool,
    options: RecoveryOptions,
    level: Entity<SliderState>,
    /// What the connection did when it was last measured.
    connection: Option<Connection>,
    measuring: bool,
    /// The level deletes forever and the user did not agree to that yet.
    unconfirmed: bool,
    /// How often the slider moved.
    moves: usize,
    status: Option<RecoveryStatus>,
    counts: Vec<(RecoveryState, u64)>,
    items: Entity<TableState<Grid<MediaItem>>>,
    jobs: Entity<TableState<Grid<Job>>>,
    reload: Reload,
}

/// The scan's result, without the items: the table holds them.
struct Plan {
    excluded: Vec<(Ineligible, u64, u64)>,
    unknown: u64,
    /// Items kept compressed, shown or not, and their size.
    compressed: (u64, u64),
}

fn reason(reason: Ineligible) -> String {
    let name = match reason {
        Ineligible::NotCharged => "not_charged",
        Ineligible::QuotaUnknown => "quota_unknown",
        Ineligible::AlbumEntry => "album_entry",
        Ineligible::Trashed => "trashed",
        Ineligible::Locked => "locked",
        Ineligible::NotOwned => "not_owned",
        Ineligible::Edited => "edited",
        Ineligible::MotionPhoto => "motion_photo",
        Ineligible::NoContentHash => "no_content_hash",
        Ineligible::SharedAlbum => "shared_album",
    };
    text::dynamic("ineligible", name)
}

pub fn check_text(check: Option<QuotaCheck>) -> String {
    let Some(check) = check else { return t!("recovery.check_waiting").into_owned() };
    let verdict = match check.verdict {
        Verdict::ConfirmedFree => t!("recovery.check_free"),
        Verdict::ConfirmedCharged(size) => t!("recovery.check_charged", size = text::bytes(size)),
        Verdict::Unknown => t!("recovery.check_unknown"),
        Verdict::NotIndexed => t!("recovery.check_not_indexed"),
        Verdict::Unavailable => t!("recovery.check_unavailable"),
        Verdict::Ambiguous => t!("recovery.check_ambiguous"),
    };
    verdict.into_owned()
}

pub fn check_tone(check: Option<QuotaCheck>) -> Tone {
    match check.map(|check| check.verdict) {
        None => Tone::Plain,
        Some(Verdict::ConfirmedFree) => Tone::Good,
        Some(Verdict::ConfirmedCharged(_)) => Tone::Problem,
        Some(_) => Tone::Warning,
    }
}

fn job_tone(state: RecoveryState) -> Tone {
    match state {
        RecoveryState::Completed => Tone::Good,
        RecoveryState::Failed => Tone::Problem,
        RecoveryState::NeedsAttention | RecoveryState::ReadyForReview => Tone::Warning,
        _ => Tone::Plain,
    }
}

fn checks_text(options: &RecoveryOptions) -> String {
    text::dynamic("recovery", &format!("checks_{}", options.checks.min(2)))
}

/// How this mode compares with the others in time, and why.
fn pace_text(options: &RecoveryOptions, settle: std::time::Duration) -> String {
    let wait = text::duration(settle.as_secs());
    match (options.checks, options.deep_verify) {
        (0, _) => t!("recovery.pace_fast"),
        (1, _) => t!("recovery.pace_middle"),
        (_, true) => t!("recovery.pace_slow", wait = wait),
        (_, false) => t!("recovery.pace_wait", wait = wait),
    }
    .into_owned()
}

fn ending_text(options: &RecoveryOptions) -> String {
    let ending = match (options.trash_authorized, options.delete_forever) {
        (true, true) => t!("recovery.end_forever"),
        (true, false) => t!("recovery.end_trash"),
        _ => t!("recovery.start_review"),
    };
    ending.into_owned()
}

fn items_view() -> View<MediaItem> {
    let column = |key: &'static str, width: f32| Column::new(key, text::dynamic("column", key)).width(px(width)).sortable();
    View {
        columns: vec![column("name", 180.), column("charged", 110.), column("size", 110.), column("kind", 90.), column("taken", 150.)],
        fit: Fit { wide: &[0], leave: &[4, 3, 2, 1], stay: &[], named: &[2] },
        key: |item| item.media_key.clone(),
        text: |item, column| match column {
            0 => item.file_name.clone(),
            1 => text::bytes(item.quota.charged_bytes()),
            2 => text::bytes(item.size_bytes),
            3 => text::dynamic("kind", item.kind.as_str()),
            _ => text::capture_date(item.taken_at_ms, item.timezone_offset_s),
        },
        order: Some(|item, column| match column {
            0 => Order::Text(item.file_name.to_lowercase()),
            1 => Order::Number(item.quota.charged_bytes() as i64),
            2 => Order::Number(item.size_bytes as i64),
            3 => Order::Text(item.kind.as_str().into()),
            _ => Order::Number(item.taken_at_ms),
        }),
        mark: None,
        draw: None,
    }
}

fn jobs_view() -> View<Job> {
    let column = |key: &'static str, width: f32| Column::new(key, text::dynamic("column", key)).width(px(width)).sortable();
    fn drawn(tone: Tone, words: String, cx: &App) -> AnyElement {
        let icon = Icon::new(tone.icon()).small().text_color(tone.color(cx));
        h_flex().gap(px(4.)).when(tone != Tone::Plain, |this| this.child(icon)).child(div().truncate().child(words)).into_any_element()
    }
    View {
        columns: vec![
            column("name", 180.),
            column("state", 180.),
            Column::new("proof", text::dynamic("column", "proof")).width(px(110.)),
            column("first_check", 160.),
            column("second_check", 160.),
            column("charged", 100.),
            column("updated", 140.),
        ],
        fit: Fit { wide: &[0, 1, 3, 4], leave: &[6, 5, 4, 3, 1], stay: &[2], named: &[3, 4, 5, 6] },
        key: |job| job.stored.id.to_string(),
        text: |job, column| match column {
            0 => job.stored.item.original.file_name.clone(),
            1 => job.state_text(),
            2 => t!("proof.see").into_owned(),
            3 => check_text(job.stored.item.first_check),
            4 => check_text(job.stored.item.second_check),
            5 => text::bytes(job.stored.item.original.quota.charged_bytes()),
            _ => text::date_time(job.stored.updated_at_ms),
        },
        order: Some(|job, column| match column {
            0 => Order::Text(job.stored.item.original.file_name.to_lowercase()),
            1 => Order::Text(job.state_text()),
            3 => Order::Text(check_text(job.stored.item.first_check)),
            4 => Order::Text(check_text(job.stored.item.second_check)),
            5 => Order::Number(job.stored.item.original.quota.charged_bytes() as i64),
            _ => Order::Number(job.stored.updated_at_ms),
        }),
        mark: Some(|job| (1, job_tone(job.stored.state))),
        draw: Some(|job, column, _, cx| match column {
            1 => Some(drawn(job_tone(job.stored.state), job.state_text(), cx)),
            2 => {
                let (id, name) = (job.stored.id, job.stored.item.original.file_name.clone());
                let see = Button::new(ElementId::Name(format!("proof-{id}").into())).ghost().small().label(t!("proof.see").into_owned());
                Some(see.on_click(move |_, window, cx| proof::show(id, name.clone(), window, cx)).into_any_element())
            }
            3 => Some(drawn(check_tone(job.stored.item.first_check), check_text(job.stored.item.first_check), cx)),
            4 => Some(drawn(check_tone(job.stored.item.second_check), check_text(job.stored.item.second_check), cx)),
            _ => None,
        }),
    }
}

impl Recovery {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(&session(cx), window, |this, _, change, _, cx| match change {
            Changed::Transfers | Changed::Settings => this.reload.want(cx),
            _ => {}
        })
        .detach();
        let items = Grid::new(items_view(), t!("recovery.empty_scan")).checkable().build(window, cx);
        let jobs = Grid::new(jobs_view(), t!("recovery.empty_jobs")).checkable().build(window, cx);
        let options = RecoveryOptions::default();
        let last = f32::from(RecoveryOptions::LEVELS);
        let level = cx.new(|_| SliderState::new().min(1.).max(last).step(1.).default_value(last));
        cx.subscribe_in(&level, window, |this, _, event, window, cx| match event {
            SliderEvent::Change(value) => {
                this.options.set_level(value.end().round() as u8);
                this.unconfirmed = this.options.delete_forever;
                // Every key reports a release: wait until they rest, so that
                // passing over a level asks nothing.
                this.moves += 1;
                if this.unconfirmed && window.last_input_was_keyboard() {
                    let moves = this.moves;
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(KEYS_REST).await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            if this.moves == moves {
                                this.warn_forever(window, cx);
                            }
                        });
                    })
                    .detach();
                }
                cx.notify();
            }
            SliderEvent::Release(_) if window.last_input_was_keyboard() => {}
            SliderEvent::Release(_) => this.warn_forever(window, cx),
        })
        .detach();
        Self {
            account,
            progress: false,
            scanning: false,
            checking: false,
            plan: None,
            kind: None,
            compressed: true,
            options,
            level,
            connection: None,
            measuring: false,
            unconfirmed: false,
            moves: 0,
            status: None,
            counts: Vec::new(),
            items,
            jobs,
            reload: Reload::wanted(),
        }
    }

    fn load(&mut self, reading: Reading, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        let read = move |hub: &application::Hub| {
            let mut transfers = std::collections::HashMap::new();
            for transfer in hub.db().transfers_in(Some(&account), &TransferState::ALL, usize::MAX)? {
                if let TransferPayload::Recovery { item_id } = transfer.payload {
                    transfers.insert(item_id, (transfer.id, transfer.state, transfer.error));
                }
            }
            let stored = hub.db().recovery_items(&account, LIMIT)?;
            let keep_in = hub.db().account_settings(&account)?.keep_originals_in;
            let jobs: Vec<_> = stored.into_iter().map(|stored| Job { transfer: transfers.remove(&stored.id), stored }).collect();
            Ok((hub.recovery_status(&account)?, hub.db().recovery_counts(&account)?, jobs, keep_in, hub.connection(&account)?))
        };
        services::read(window, cx, read, move |this, (status, counts, jobs, keep_in, connection), _, cx| {
            let _reading = reading;
            this.options.keep_in = keep_in;
            this.connection = connection;
            this.status = Some(status);
            this.counts = counts;
            this.jobs.update(cx, |grid, cx| {
                grid.delegate_mut().set_rows(jobs);
                cx.notify();
            });
            cx.notify();
        });
    }

    fn count(&self, states: impl Fn(RecoveryState) -> bool) -> u64 {
        self.counts.iter().filter(|(state, _)| states(*state)).map(|(_, count)| count).sum()
    }

    /// Selects a handful of small photos, to see everything work first.
    fn choose_few(&mut self, cx: &mut Context<Self>) {
        self.items.update(cx, |grid, cx| {
            let mut items: Vec<_> = grid.delegate().rows().iter().collect();
            items.sort_by_key(|item| (item.kind != MediaKind::Photo, item.size_bytes));
            let few: std::collections::HashSet<_> = items.into_iter().take(FEW).map(|item| item.media_key.clone()).collect();
            grid.delegate_mut().check_where(|item| few.contains(&item.media_key));
            cx.notify();
        });
    }

    fn show_plan(&mut self, plan: RecoveryPlan, cx: &mut Context<Self>) {
        let RecoveryPlan { mut eligible, excluded, unknown_quota_items } = plan;
        // What is not shown also loses its choice, so it is never recovered unseen.
        eligible.retain(|item| self.kind.is_none_or(|kind| item.kind == kind));
        let small = eligible.iter().filter(|item| !item.is_original_quality);
        let compressed = small.fold((0, 0), |(n, sum), item| (n + 1, sum + item.quota.charged_bytes()));
        eligible.retain(|item| self.compressed || item.is_original_quality);
        self.plan = Some(Plan { excluded, unknown: unknown_quota_items, compressed });
        self.items.update(cx, |grid, cx| {
            grid.delegate_mut().set_rows(eligible);
            cx.notify();
        });
        cx.notify();
    }

    /// Shows what is left once some items are on their way.
    fn plan_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        services::read(window, cx, move |hub| hub.plan_recovery(&account), |this, plan, _, cx| this.show_plan(plan, cx));
    }

    fn scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scanning = true;
        cx.notify();
        // What is known already shows at once, while the changes are read.
        let account = self.account.clone();
        services::read(
            window,
            cx,
            move |hub| hub.plan_recovery(&account),
            |this, plan, _, cx| {
                if this.scanning {
                    this.show_plan(plan, cx);
                }
            },
        );
        let account = self.account.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.scan_recovery(&account).await },
            |this, result, window, cx| {
                this.scanning = false;
                match result {
                    Ok(plan) => this.show_plan(plan, cx),
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }

    /// Repeats the choices in words before anything starts.
    fn confirm_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen: Vec<MediaItem> = self.items.read(cx).delegate().checked_rows().cloned().collect();
        let (count, size) = plan_totals(&chosen);
        let mut words = vec![text::counted(&t!(
            "recovery.start_text",
            n = text::count(count),
            size = text::bytes(size),
            mode = mode_name(self.options.mode)
        ))];
        words.push(if self.options.mark_copies { t!("recovery.start_marked") } else { t!("recovery.start_unmarked") }.into_owned());
        words.push(format!("{} {}", checks_text(&self.options), ending_text(&self.options)));
        if self.options.delete_forever {
            words.push(t!("recovery.forever_warning").into_owned());
        }
        if self.options.trash_authorized {
            words.push(t!("recovery.start_trash").into_owned());
        }
        if let Some(folder) = &self.options.keep_in {
            words.push(t!("recovery.start_keep", folder = folder.display()).into_owned());
        }
        if self.count(|state| state == RecoveryState::Completed) == 0 && (count > MANY || self.options.trash_authorized) {
            words.push(t!("recovery.start_small").into_owned());
        }
        let question = Question {
            title: t!("recovery.start_title").into_owned(),
            text: words.join("\n\n"),
            accept: if self.options.delete_forever { t!("recovery.start_forever_accept") } else { t!("recovery.start_accept") }
                .into_owned(),
            danger: self.options.trash_authorized,
        };
        let (view, options) = (cx.entity().downgrade(), self.options.clone());
        ask(question, window, cx, move |window, cx| {
            let (chosen, options) = (chosen.clone(), options.clone());
            let _ = view.update(cx, |this, cx| this.start(chosen, options, window, cx));
        });
    }

    /// Remembered for the account, so that it is not forgotten for one batch.
    fn keep_in(&mut self, folder: Option<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        let save = move |hub: &application::Hub| {
            if let Some(folder) = &folder {
                hub.may_keep_in(folder)?;
            }
            hub.update_account_settings(&account, |settings| settings.keep_originals_in = folder.clone())?;
            Ok(folder)
        };
        services::read(window, cx, save, |this, folder, _, cx| {
            this.options.keep_in = folder;
            cx.notify();
        });
    }

    fn start(&mut self, chosen: Vec<MediaItem>, options: RecoveryOptions, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        services::read(
            window,
            cx,
            move |hub| hub.start_recovery(&account, &chosen, &options),
            |this, count, window, cx| {
                // An authorization covers one reviewed selection only.
                this.set_level(RecoveryOptions::LEVELS, window, cx);
                this.progress = true;
                this.plan_again(window, cx);
                this.items.update(cx, |grid, cx| {
                    grid.delegate_mut().check_where(|_| false);
                    cx.notify();
                });
                window.push_notification(Notification::success(text::counted(&t!("recovery.queued", n = text::count(count as u64)))), cx);
                cx.notify();
            },
        );
    }

    /// Asks the server about every chosen copy, and takes the choice off those
    /// that are not proven.
    fn check_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.jobs.read(cx).delegate();
        let ids: Vec<_> = rows.checked_rows().filter(|job| job.awaits_review()).map(|job| job.stored.id).collect();
        let (account, total) = (self.account.clone(), ids.len());
        self.checking = true;
        cx.notify();
        services::run(
            window,
            cx,
            move |hub| async move { hub.recovery_doubts(&account, &ids).await },
            move |this, answer, window, cx| {
                this.checking = false;
                cx.notify();
                let doubts = match answer {
                    Ok(doubts) => doubts,
                    Err(error) => return services::show_error(&error, window, cx),
                };
                this.jobs.update(cx, |grid, cx| {
                    let grid = grid.delegate_mut();
                    let kept: Vec<_> = grid.checked_rows().map(|job| job.stored.id).filter(|id| !doubts.contains(id)).collect();
                    grid.check_where(|job| kept.contains(&job.stored.id));
                    cx.notify();
                });
                let good = text::counted(&t!("recovery.checked_good", n = text::count((total - doubts.len()) as u64)));
                window.push_notification(
                    if doubts.is_empty() {
                        Notification::success(good)
                    } else {
                        let bad = text::counted(&t!("recovery.checked_bad", n = text::count(doubts.len() as u64)));
                        Notification::warning(format!("{good} {bad}"))
                    },
                    cx,
                );
            },
        );
    }

    fn approve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready: Vec<_> = self.jobs.read(cx).delegate().checked_rows().filter(|job| job.awaits_review()).collect();
        let size: u64 = ready.iter().map(|job| job.stored.item.original.quota.charged_bytes()).sum();
        let ids: Vec<_> = ready.iter().filter_map(|job| job.transfer.as_ref().map(|(id, ..)| *id)).collect();
        let question = Question {
            title: text::counted(&t!("recovery.approve_title", n = text::count(ids.len() as u64))),
            text: t!("recovery.approve_text", size = text::bytes(size)).into_owned(),
            accept: t!("recovery.approve").into_owned(),
            danger: true,
        };
        ask(question, window, cx, move |window, cx| {
            let ids = ids.clone();
            services::act(cx, window, move |hub| hub.approve_recoveries(&ids));
        });
    }

    fn lift(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: t!("recovery.lift_title").into_owned(),
            text: t!("recovery.lift_text").into_owned(),
            accept: t!("recovery.lift").into_owned(),
            danger: false,
        };
        let account = self.account.clone();
        ask(question, window, cx, move |window, cx| {
            let account = account.clone();
            services::act(cx, window, move |hub| hub.lift_suspensions(&account));
        });
    }

    /// Whether the account has proven, recently, that copies are free.
    fn safety(&self, cx: &mut Context<Self>) -> AnyElement {
        let settings = session(cx).read(cx).settings.clone();
        if !settings.experimental_enabled {
            return h_flex()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(notice(Tone::Warning, t!("recovery.disabled"), cx)))
                .child(
                    Button::new("open-settings")
                        .label(t!("recovery.open_settings").into_owned())
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(GoSettings), cx)),
                )
                .into_any_element();
        }
        let Some(state) = &self.status else { return note(t!("common.loading"), cx).into_any_element() };
        if let Some(cause) = &state.suspended {
            return h_flex()
                .gap(px(12.))
                .child(div().flex_1().min_w_0().child(notice(Tone::Problem, t!("recovery.suspended", cause = text::code(cause)), cx)))
                .child(
                    Button::new("lift")
                        .label(t!("recovery.lift").into_owned())
                        .on_click(cx.listener(|this, _, window, cx| this.lift(window, cx))),
                )
                .into_any_element();
        }
        let line = match (&state.validation, &state.trial_item) {
            (Some((validation, until)), _) => {
                let text = t!(
                    "recovery.validated",
                    mode = mode_name(validation.mode),
                    at = text::date_time(validation.at_ms),
                    until = text::date_time(*until)
                );
                status(Tone::Good, text, cx)
            }
            (None, Some(item)) => status(Tone::Warning, t!("recovery.trial_running", item = item), cx),
            (None, None) => status(Tone::Plain, t!("recovery.trial_needed"), cx),
        };
        v_flex().gap(px(4.)).child(line).child(note(t!("recovery.watch"), cx).pl(px(24.))).into_any_element()
    }

    fn set_level(&mut self, level: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.options.set_level(level);
        self.unconfirmed = false;
        self.level.update(cx, |slider, cx| slider.set_value(f32::from(level), window, cx));
        cx.notify();
    }

    /// Asks before a level that deletes forever counts. Until the answer, and
    /// without one, it is the level with the same checks that uses the trash.
    fn warn_forever(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unconfirmed {
            return;
        }
        let level = self.options.level();
        let question = Question {
            title: t!("recovery.warn_title", n = level).into_owned(),
            text: format!("{}\n\n{}", t!("recovery.warn_text"), t!("recovery.warn_instead", n = level + 1)),
            accept: t!("recovery.warn_accept", n = level).into_owned(),
            danger: true,
        };
        self.set_level(level + 1, window, cx);
        let view = cx.entity().downgrade();
        ask(question, window, cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| this.set_level(level, window, cx));
        });
    }

    fn measure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.measuring = true;
        cx.notify();
        let account = self.account.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.measure_connection(&account).await },
            |this, result, window, cx| {
                this.measuring = false;
                match result {
                    Ok(connection) => this.connection = Some(connection),
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }

    /// About how long the chosen items take in this mode, and in the others.
    /// Without a choice, everything that can be recovered.
    fn time(&self, items: u64, size: u64, cx: &mut Context<Self>) -> Div {
        let settle = std::time::Duration::from_secs(session(cx).read(cx).settings.settle_seconds.into());
        let proven = self.status.as_ref().is_some_and(|status| status.validation.is_some());
        let button = Button::new("measure")
            .label(if self.measuring { t!("recovery.measuring") } else { t!("recovery.measure") }.into_owned())
            .loading(self.measuring)
            .disabled(self.measuring)
            .on_click(cx.listener(|this, _, window, cx| this.measure(window, cx)));
        let words = v_flex().gap(px(8.)).child(div().font_medium().child(t!("recovery.time").into_owned()));
        let words = match &self.connection {
            None => words.child(note(t!("recovery.time_unknown"), cx)),
            Some(connection) => {
                let time =
                    |options: &RecoveryOptions| text::duration(connection.recovery_time(options, items, size, settle, proven).as_secs());
                let at = |level: u8| {
                    let mut options = self.options.clone();
                    options.set_level(level);
                    time(&options)
                };
                let about = t!("recovery.time_about", time = time(&self.options), n = text::count(items), size = text::bytes(size));
                let others = t!("recovery.time_modes", fast = at(1), middle = at(3), slow = at(5));
                let measured = t!(
                    "recovery.measured",
                    down = text::speed(connection.download),
                    up = text::speed(connection.upload),
                    ms = text::count(connection.round_trip_ms),
                    at = text::date_time(connection.at_ms)
                );
                words
                    .when(items > 0, |this| this.child(div().child(text::counted(&about))).child(note(others, cx)))
                    .child(note(measured, cx))
                    .child(note(t!("recovery.time_rough"), cx))
            }
        };
        words.child(h_flex().child(button)).child(note(t!("recovery.measure_hint"), cx))
    }

    /// How much is checked, and what becomes of the old items.
    fn levels(&self, cx: &App) -> Div {
        let settle = std::time::Duration::from_secs(session(cx).read(cx).settings.settle_seconds.into());
        let level = self.options.level();
        let title = t!("recovery.level", n = level, total = RecoveryOptions::LEVELS).into_owned();
        let slider = MaterialSlider::new(&self.level, title.clone()).id("level-slider").appearance(SliderAppearance::Classic).stops(true);
        v_flex()
            .gap(px(8.))
            .child(div().font_medium().child(title))
            .child(div().id("level").px(px(10.)).test_support().child(slider.color(if self.options.delete_forever {
                SliderColor::Error
            } else {
                SliderColor::Primary
            })))
            .child(status(Tone::Plain, pace_text(&self.options, settle), cx))
            .child(note(checks_text(&self.options), cx).text_color(cx.theme().foreground))
            .child(note(ending_text(&self.options), cx).text_color(cx.theme().foreground))
            .when(self.options.delete_forever, |this| this.child(notice(Tone::Warning, t!("recovery.forever_warning"), cx)))
            .child(note(t!("recovery.level_hint"), cx))
    }

    fn find(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(plan) = &self.plan else {
            let explain = v_flex()
                .px(px(24.))
                .py(px(16.))
                .max_w(px(720.))
                .gap(px(12.))
                .child(div().font_medium().child(t!("recovery.how").into_owned()))
                .children((1..=5).map(|step| {
                    h_flex()
                        .items_start()
                        .gap(px(8.))
                        .child(div().w(px(18.)).flex_shrink_0().child(format!("{step}.")))
                        .child(div().flex_1().min_w_0().child(text::dynamic("recovery", &format!("step_{step}"))))
                }))
                .child(note(t!("recovery.read_only"), cx));
            return explain.into_any_element();
        };
        let rows = self.items.read(cx).delegate();
        let (eligible, bytes) = rows.rows().iter().fold((0, 0), |(n, sum), item| (n + 1, sum + item.quota.charged_bytes()));
        let (chosen, chosen_bytes) = rows.checked_rows().fold((0, 0), |(n, sum), item| (n + 1, sum + item.quota.charged_bytes()));
        let numbers = figures()
            .child(figure(text::bytes(bytes), t!("recovery.eligible_size"), cx))
            .child(figure(text::count(eligible), t!("recovery.eligible"), cx))
            .child(figure(text::bytes(chosen_bytes), t!("recovery.chosen_size"), cx))
            .child(figure(text::count(chosen), t!("recovery.chosen"), cx));
        let sizes = |rows: &mut dyn Iterator<Item = &MediaItem>| rows.fold((0, 0), |(n, sum), item| (n + 1, sum + item.size_bytes));
        let (items, size) = if chosen > 0 { sizes(&mut rows.checked_rows()) } else { sizes(&mut rows.rows().iter()) };
        let excluded = plan.excluded.iter().map(|(why, items, size)| {
            let line = format!("{}: {} ({})", reason(*why), text::count(*items), text::bytes(*size));
            note(line, cx)
        });
        let excluded: Vec<_> = excluded.collect();
        let time = self.time(items, size, cx);
        let change = |view: WeakEntity<Self>, set: fn(&mut RecoveryOptions, bool)| {
            move |on: bool, _: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    set(&mut this.options, on);
                    cx.notify();
                });
            }
        };
        let weak = cx.entity().downgrade();
        let (view, keep) = (weak.clone(), weak.clone());
        let modes = [StorageMode::OriginalUnmetered, StorageMode::StorageSaver].map(|mode| (mode, mode_name(mode))).to_vec();
        let mode = choice("mode", &self.options.mode, modes, move |mode, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.options.mode = mode;
                cx.notify();
            });
        });
        let options = v_flex()
            .child(self.levels(cx))
            .child(time.pt(px(16.)))
            .child(setting(t!("accounts.mode"), "", mode, cx))
            .child(switch_setting(
                t!("recovery.keep"),
                match &self.options.keep_in {
                    Some(folder) => t!("recovery.keep_on", folder = folder.display()),
                    None => t!("recovery.keep_hint"),
                },
                toggle("keep", self.options.keep_in.is_some(), move |on, window, cx| {
                    let _ = keep.update(cx, |this, cx| {
                        if !on {
                            return this.keep_in(None, window, cx);
                        }
                        pick(a_folder(), window, cx, |this, mut folders, window, cx| {
                            if let Some(folder) = folders.pop() {
                                this.keep_in(Some(folder), window, cx);
                            }
                        });
                    });
                }),
                cx,
            ))
            .child(switch_setting(
                t!("recovery.mark"),
                t!("recovery.mark_hint"),
                toggle("mark", self.options.mark_copies, change(weak.clone(), |o, on| o.mark_copies = on)),
                cx,
            ))
            // Every other level decides this by itself.
            .when(self.options.level() == RecoveryOptions::LEVELS, |this| {
                this.child(switch_setting(
                    t!("recovery.deep"),
                    t!("recovery.deep_hint"),
                    toggle("deep", self.options.deep_verify, change(weak, |o, on| o.deep_verify = on)),
                    cx,
                ))
            });
        let (small, small_size) = plan.compressed;
        let view = cx.entity().downgrade();
        let compressed = (small > 0).then(|| {
            switch_setting(
                t!("recovery.compressed"),
                text::counted(&t!("recovery.compressed_hint", n = text::count(small), size = text::bytes(small_size))),
                toggle("compressed", self.compressed, move |on, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.compressed = on;
                        this.plan_again(window, cx);
                        cx.notify();
                    });
                }),
                cx,
            )
        });
        let few = Button::new("choose-few")
            .label(t!("recovery.choose_few", n = FEW).into_owned())
            .disabled(eligible <= FEW as u64)
            .on_click(cx.listener(|this, _, _, cx| this.choose_few(cx)));
        let kinds = vec![
            (None, t!("library.all_kinds").into_owned()),
            (Some(MediaKind::Photo), t!("common.photos").into_owned()),
            (Some(MediaKind::Video), t!("common.videos").into_owned()),
        ];
        let view = cx.entity().downgrade();
        let kind = filter_choice("recovery-kind", &self.kind, kinds, move |kind, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.kind = kind;
                this.plan_again(window, cx);
                cx.notify();
            });
        });
        let side = v_flex()
            .id("recovery-options")
            .flex_shrink_0()
            .px(px(24.))
            .py(px(16.))
            .gap(px(16.))
            .border_color(cx.theme().border)
            .map(|this| if narrow { this.w_full().border_t_1() } else { this.w(px(340.)).h_full().overflow_y_scroll().border_l_1() })
            .child(h_flex().flex_wrap().gap(px(8.)).child(kind).child(few))
            .children(compressed)
            .child(options)
            .when(!excluded.is_empty(), |this| {
                this.child(v_flex().gap(px(4.)).child(div().font_medium().child(t!("recovery.left_out").into_owned())).children(excluded))
            })
            .when(plan.unknown > 0, |this| {
                this.child(
                    status(Tone::Warning, text::counted(&t!("recovery.unknown", n = text::count(plan.unknown))), cx).text_size(px(14.)),
                )
            });
        let numbers = div().flex_shrink_0().px(px(24.)).py(px(16.)).child(numbers);
        if narrow {
            // No room side by side: the options go below the table.
            let items = div().flex_shrink_0().h(px(280.)).child(table(&self.items, cx));
            return v_flex().child(numbers).child(items).child(side).into_any_element();
        }
        v_flex()
            .size_full()
            .child(numbers)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(div().flex_1().min_w_0().h_full().child(table(&self.items, cx)))
                    .child(side),
            )
            .into_any_element()
    }

    /// Takes ended recoveries off the list, after saying what that means.
    fn tidy(&self) -> impl IntoElement + use<> {
        let entry = |name: &'static str, states: &'static [RecoveryState]| {
            let account = self.account.clone();
            let count = self.count(|state| states.contains(&state));
            let label = format!("{} ({})", text::dynamic("recovery", name), text::count(count));
            MaterialMenuItem::new(label).disabled(count == 0).on_click(move |_, window, cx| {
                let question = Question {
                    title: text::dynamic("recovery", name),
                    text: t!("recovery.clear_text").into_owned(),
                    accept: t!("recovery.clear").into_owned(),
                    danger: false,
                };
                let account = account.clone();
                ask(question, window, cx, move |window, cx| {
                    let account = account.clone();
                    clear(window, cx, move |hub| hub.clear_recoveries(&account, states));
                });
            })
        };
        Button::new("clear").label(t!("recovery.clear").into_owned()).menu([vec![
            entry("clear_completed", &[RecoveryState::Completed]),
            entry("clear_stopped", &[RecoveryState::NeedsAttention, RecoveryState::Failed]),
            entry("clear_cancelled", &[RecoveryState::Cancelled]),
        ]])
    }

    fn jobs(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.jobs.read(cx).delegate();
        let ready = rows.rows().iter().filter(|job| job.awaits_review()).count();
        let chosen = rows.checked_rows().filter(|job| job.awaits_review()).count();
        let again: Vec<_> = rows.checked_rows().filter_map(Job::can_retry).collect();
        let bar = h_flex()
            .flex_none()
            .flex_wrap()
            .px(px(24.))
            .py(px(16.))
            .gap_x(px(8.))
            .gap_y(px(16.))
            .justify_end()
            .child(self.tidy())
            .child(Button::new("retry").label(t!("transfers.retry").into_owned()).disabled(again.is_empty()).on_click(
                move |_, window, cx| {
                    let again = again.clone();
                    services::act(cx, window, move |hub| again.into_iter().try_for_each(|id| hub.retry(id)));
                },
            ))
            .child(
                Button::new("check-chosen")
                    .label(t!("recovery.check_chosen").into_owned())
                    .loading(self.checking)
                    .disabled(chosen == 0 || self.checking)
                    .on_click(cx.listener(|this, _, window, cx| this.check_chosen(window, cx))),
            )
            .child(Button::new("check-ready").label(t!("recovery.check_ready").into_owned()).disabled(ready == 0).on_click(cx.listener(
                |this, _, _, cx| {
                    this.jobs.update(cx, |grid, cx| {
                        grid.delegate_mut().check_where(Job::awaits_review);
                        cx.notify();
                    });
                },
            )))
            .child(
                Button::new("approve")
                    .danger()
                    .label(t!("recovery.approve").into_owned())
                    .disabled(chosen == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.approve(window, cx))),
            );
        let total = self.count(|_| true);
        let done = self.count(|state| state == RecoveryState::Completed);
        let waiting = self.count(|state| state == RecoveryState::ReadyForReview);
        let stopped = self.count(|state| matches!(state, RecoveryState::NeedsAttention | RecoveryState::Failed));
        let open = self.count(|state| !state.is_terminal()) - waiting;
        let numbers = figures()
            .child(figure(text::count(waiting), t!("recovery.count_ready"), cx))
            .child(figure(text::count(open), t!("recovery.count_open"), cx))
            .child(figure(text::count(done), t!("recovery.count_done"), cx))
            .child(figure(text::count(stopped), t!("recovery.count_stopped"), cx));
        let shown = rows.rows().len() as u64;
        let numbers =
            v_flex().px(px(24.)).pt(px(16.)).gap(px(8.)).child(numbers).when(total > shown, |this| {
                this.child(note(t!("recovery.shown", shown = text::count(shown), total = text::count(total)), cx))
            });
        let items = div().child(table(&self.jobs, cx));
        if narrow {
            return v_flex().child(numbers).child(bar).child(items.flex_none().h(px(280.))).into_any_element();
        }
        v_flex().size_full().child(numbers).child(bar).child(items.flex_1().min_h_0()).into_any_element()
    }
}

impl Render for Recovery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(reading) = self.reload.begin() {
            self.load(reading, window, cx);
        }
        let view = cx.entity().downgrade();
        let ready = self.jobs.read(cx).delegate().rows().iter().filter(|job| job.awaits_review()).count() as u64;
        let review = t!("recovery.tab_progress").into_owned();
        let review = if ready > 0 { format!("{review} ({})", text::count(ready)) } else { review };
        let tabs = Tabs::new(
            "recovery-tabs",
            vec![t!("recovery.tab_find").into_owned(), review],
            usize::from(self.progress),
            move |index: usize, _, cx| {
                let progress = index == 1;
                let _ = view.update(cx, |this, cx| {
                    this.progress = progress;
                    cx.notify();
                });
            },
        );
        // A small window has no room for a list below all this: everything scrolls.
        // A low window has no room either: the header would leave a strip.
        let room = window.viewport_size();
        let tight = tight(window);
        let narrow = tight || room.width < px(900.) || room.height < px(780.);
        let content = if self.progress { self.jobs(narrow, cx) } else { self.find(narrow, cx) };
        let body = v_flex()
            .id("recovery-plan")
            .test_support()
            // A tight page scrolls by itself.
            .map(|this| if tight { this.w_full() } else { this.size_full() })
            .when(narrow && !tight, |this| this.overflow_y_scroll())
            .child(div().flex_none().px(px(24.)).py(px(16.)).child(self.safety(cx)))
            .child(div().flex_none().px(px(24.)).child(tabs))
            .child(if narrow { div().flex_none().child(content) } else { div().flex_1().min_h_0().child(content) });
        let blocked = !session(cx).read(cx).settings.experimental_enabled || self.status.as_ref().is_none_or(|s| s.suspended.is_some());
        let chosen = self.items.read(cx).delegate().checked_count();
        Page::filled(t!("nav.recovery"), body)
            .hint(t!("recovery.hint"))
            .action(Button::new("scan").label(t!("recovery.scan").into_owned()).loading(self.scanning).on_click(cx.listener(
                |this, _, window, cx| {
                    this.progress = false;
                    this.scan(window, cx);
                },
            )))
            .action(
                Button::new("start-recovery")
                    .primary()
                    .label(t!("recovery.start").into_owned())
                    .disabled(blocked || chosen == 0 || self.scanning || self.unconfirmed)
                    .on_click(cx.listener(|this, _, window, cx| this.confirm_start(window, cx))),
            )
    }
}
