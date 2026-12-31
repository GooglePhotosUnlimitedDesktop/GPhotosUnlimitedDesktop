use crate::grid::{Fit, Grid, View, table};
use crate::material::{Button, Segments, Tabs, dialog_surface, dialog_title, progress, search_field};
use crate::services::{self, Reading, Reload};
use crate::session::{Changed, session};
use crate::text;
use crate::widgets::{Page, Question, Tone, announce_saved, ask, clean_cache, figure, figures, note, pager, rest, save_as, tight};
use application::{Cleared, HubError, Running};
use domain::{AccountId, TransferPayload, TransferRecord, TransferState};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_material::components::MaterialMenuItem;
use rust_i18n::t;
use std::collections::HashMap;
use std::time::Duration;
use storage::{QueueTotals, TransferOrder, TransferPage};

/// Rows on a page, at first.
const ROWS: usize = 100;

/// What each column sorts by. Progress changes all the time, so it does not.
const ORDERS: [Option<TransferOrder>; 9] = [
    Some(TransferOrder::Name),
    Some(TransferOrder::State),
    None,
    Some(TransferOrder::Size),
    Some(TransferOrder::Kind),
    Some(TransferOrder::Account),
    Some(TransferOrder::Time),
    Some(TransferOrder::Attempts),
    Some(TransferOrder::Updated),
];

struct Row {
    record: TransferRecord,
    owner: String,
    live: Option<Running>,
}

const GROUPS: [(&str, &[TransferState]); 3] = [
    ("active", &[TransferState::Running, TransferState::Queued, TransferState::Paused]),
    ("attention", &[TransferState::AwaitingReview, TransferState::NeedsAttention, TransferState::Failed]),
    ("finished", &[TransferState::Completed, TransferState::Skipped, TransferState::Cancelled]),
];

pub struct Transfers {
    /// `None` shows every account.
    only: Option<AccountId>,
    group: usize,
    /// Part of a name.
    words: String,
    search: Entity<InputState>,
    /// Replaced on every key, so only the last text is searched.
    searching: Option<Task<()>>,
    /// The column and whether the last comes first.
    sort: Option<(usize, bool)>,
    page: usize,
    rows: usize,
    /// On all pages.
    all: u64,
    /// Of the accounts shown.
    totals: QueueTotals,
    grid: Entity<TableState<Grid<Row>>>,
    reload: Reload,
}

pub fn state_tone(state: TransferState) -> Tone {
    match state {
        TransferState::Completed => Tone::Good,
        TransferState::Failed => Tone::Problem,
        TransferState::NeedsAttention | TransferState::AwaitingReview => Tone::Warning,
        _ => Tone::Plain,
    }
}

fn state_text(row: &Row) -> String {
    let record = &row.record;
    let state = text::dynamic("state", record.state.as_str());
    match (record.state, &record.error) {
        (TransferState::Running, _) if !record.stage.is_empty() => text::stage(&record.stage),
        (TransferState::Queued, Some(_)) if record.next_attempt_ms > storage::now_ms() => {
            t!("transfers.retry_at", at = text::date_time(record.next_attempt_ms)).into_owned()
        }
        (TransferState::Completed | TransferState::Queued | TransferState::Running, _) | (_, None) => state,
        (_, Some(error)) => format!("{state}: {}", text::code(error)),
    }
}

fn took(row: &Row) -> Duration {
    Duration::from_millis(row.record.took_ms(storage::now_ms()))
}

fn view() -> View<Row> {
    let plain = |key: &'static str, width: f32| Column::new(key, text::dynamic("transfers", key)).width(px(width));
    let column = |key: &'static str, width: f32| plain(key, width).sortable();
    View {
        columns: vec![
            column("name", 180.),
            column("state", 170.),
            plain("progress", 170.),
            column("size", 90.),
            column("kind", 130.),
            column("account", 120.),
            column("time", 80.),
            column("attempts", 90.),
            column("updated", 150.),
        ],
        fit: Fit { wide: &[0, 1, 5], leave: &[8, 7, 6, 4, 5, 3, 2, 1], stay: &[], named: &[7, 8] },
        key: |row| row.record.id.to_string(),
        text: |row, column| match column {
            0 => row.record.name.clone(),
            1 => state_text(row),
            2 => row.live.filter(|l| l.expected > 0).map(|l| format!("{:.0}%", text::percent(l.done, l.expected))).unwrap_or_default(),
            3 => text::bytes(row.record.size),
            4 => text::dynamic("transfer_kind", row.record.payload.kind().as_str()),
            5 => row.owner.clone(),
            6 => Some(took(row)).filter(|took| !took.is_zero()).map(text::clock).unwrap_or_default(),
            7 => text::count(row.record.attempts.into()),
            _ => text::date_time(row.record.updated_at_ms),
        },
        // Of the whole list, not only of this page: see `ORDERS`.
        order: None,
        mark: Some(|row| (1, state_tone(row.record.state))),
        draw: Some(|row, column, _, cx| match column {
            1 => {
                let tone = state_tone(row.record.state);
                let icon = Icon::new(tone.icon()).small().text_color(tone.color(cx));
                Some(
                    h_flex()
                        .gap(px(4.))
                        .when(tone != Tone::Plain, |this| this.child(icon))
                        .child(div().truncate().child(state_text(row)))
                        .into_any_element(),
                )
            }
            2 => {
                let live = row.live.filter(|live| live.expected > 0)?;
                let bar = progress(("sent", row.record.id as u64), text::percent(live.done, live.expected), "");
                let done = div().w(px(64.)).text_right().text_size(px(12.)).child(text::bytes(live.done));
                Some(h_flex().w_full().gap(px(8.)).child(div().flex_1().child(bar)).child(done).into_any_element())
            }
            _ => None,
        }),
    }
}

#[derive(Clone, Copy)]
enum Act {
    Pause,
    Resume,
    Retry,
    First,
    Cancel,
    Remove,
}

impl Act {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Pause, "pause"),
        (Self::Resume, "resume"),
        (Self::Retry, "retry"),
        (Self::First, "first"),
        (Self::Cancel, "cancel"),
        (Self::Remove, "remove"),
    ];

    fn applies(self, state: TransferState) -> bool {
        use TransferState::*;
        match self {
            Self::Pause => matches!(state, Queued | Running),
            Self::Resume => state == Paused,
            Self::Retry => matches!(state, Failed | NeedsAttention | Cancelled),
            Self::First => matches!(state, Queued | Paused),
            Self::Cancel => !state.is_finished(),
            Self::Remove => state.is_finished() || matches!(state, Failed | NeedsAttention),
        }
    }

    fn run(self, ids: Vec<i64>, window: &mut Window, cx: &mut App) {
        if matches!(self, Self::Remove) {
            return clear(window, cx, move |hub| hub.clear_transfers(&ids));
        }
        services::act(cx, window, move |hub| {
            let highest = if matches!(self, Self::First) {
                hub.db().transfers(None, 1000)?.iter().map(|t| t.priority).max().unwrap_or(0) + 1
            } else {
                0
            };
            ids.into_iter().try_for_each(|id| match self {
                Self::Pause => hub.pause(id),
                Self::Resume => hub.resume(id),
                Self::Retry => hub.retry(id),
                Self::First => hub.set_priority(id, highest),
                Self::Cancel => hub.cancel(id),
                Self::Remove => Ok(()),
            })
        });
    }
}

/// Tidies a list and says what came of it.
pub fn clear(window: &mut Window, cx: &mut App, job: impl FnOnce(&application::Hub) -> Result<Cleared, HubError> + Send + 'static) {
    let task = services::blocking(cx, job);
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(result)) = task.await else { return };
            let _ = cx.update(|window, cx| match result {
                Ok(Cleared { removed, kept }) => {
                    let mut words = text::counted(&t!("transfers.cleared", n = text::count(removed as u64)));
                    if kept > 0 {
                        words = format!("{words} {}", text::counted(&t!("transfers.kept", n = text::count(kept as u64))));
                    }
                    window.push_notification(Notification::success(words), cx);
                }
                Err(error) => services::show_error(&error, window, cx),
            });
        })
        .detach();
}

fn row_menu(row: &Row, menu: PopupMenu, _: &mut Window, _: &mut App) -> PopupMenu {
    let (id, state) = (row.record.id, row.record.state);
    let menu = Act::ALL.iter().filter(|(act, _)| act.applies(state)).fold(menu, |menu, (act, name)| {
        let act = *act;
        menu.item(PopupMenuItem::new(text::dynamic("transfers", name)).on_click(move |_, window, cx| act.run(vec![id], window, cx)))
    });
    let local = match &row.record.payload {
        TransferPayload::Upload { path, .. } => Some(path.clone()),
        TransferPayload::Download { destination, .. } => Some(destination.clone()),
        _ => None,
    };
    let menu = match local {
        Some(path) => menu.item(PopupMenuItem::new(t!("transfers.show_file").into_owned()).on_click(move |_, _, cx| cx.reveal_path(&path))),
        None => menu,
    };
    menu.separator()
        .item(PopupMenuItem::new(t!("transfers.attempts_list").into_owned()).on_click(move |_, window, cx| show_errors(id, window, cx)))
}

/// Lists everything that went wrong with one transfer.
fn show_errors(id: i64, window: &mut Window, cx: &mut App) {
    let read = services::blocking(cx, move |hub| hub.db().transfer_errors(id));
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Ok(errors))) = read.await else { return };
            let _ = cx.update(|window, cx| {
                window.open_dialog(cx, move |dialog, _, cx| {
                    let rows = errors.iter().map(|(attempt, code, at)| {
                        let when = div().w(px(140.)).text_color(cx.theme().muted_foreground).child(text::date_time(*at));
                        h_flex()
                            .gap(px(12.))
                            .child(div().w(px(24.)).child(attempt.to_string()))
                            .child(when)
                            .child(div().flex_1().min_w_0().child(text::code(code)))
                    });
                    let body = if errors.is_empty() { note(t!("transfers.no_errors"), cx) } else { v_flex().gap(px(8.)).children(rows) };
                    dialog_surface(dialog, cx).title(dialog_title(t!("transfers.attempts_list").into_owned())).w(px(560.)).child(body)
                });
            });
        })
        .detach();
}

impl Transfers {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(&session(cx), window, |this, session, change, _, cx| match change {
            Changed::Transfers | Changed::Accounts => this.reload.want(cx),
            Changed::Live => {
                let live: HashMap<_, _> = session.read(cx).live.running.iter().map(|r| (r.id, *r)).collect();
                this.grid.update(cx, |state, cx| {
                    state.delegate_mut().update_rows(|row| row.live = live.get(&row.record.id).copied());
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
        let grid = Grid::new(view(), t!("transfers.empty")).checkable().menu(row_menu).build(window, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("transfers.search").into_owned()));
        cx.subscribe_in(&search, window, |this, state, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let words = state.read(cx).value().trim().to_owned();
                this.searching = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    let _ = this.update_in(cx, |this, _, cx| this.show(cx, |this| this.words = words));
                }));
            }
        })
        .detach();
        Self {
            only: None,
            group: 0,
            words: String::new(),
            search,
            searching: None,
            sort: None,
            page: 0,
            rows: ROWS,
            all: 0,
            totals: session(cx).read(cx).totals,
            grid,
            reload: Reload::wanted(),
        }
    }

    /// Shows another part of the list, from its first page.
    fn show(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Self)) {
        self.page = 0;
        change(self);
        self.reload.want(cx);
    }

    fn load(&mut self, reading: Reading, window: &mut Window, cx: &mut Context<Self>) {
        let asked = (self.only.clone(), self.group, self.words.clone(), self.sort, self.page, self.rows);
        let (only, group, words, sort, page, rows) = asked.clone();
        let read = move |hub: &application::Hub| {
            let order = sort.and_then(|(column, last_first)| Some((ORDERS[column]?, last_first)));
            let page =
                TransferPage { account: only.as_ref(), states: GROUPS[group].1, words: &words, order, offset: page * rows, limit: rows };
            Ok((hub.db().transfers_page(&page)?, hub.db().queue_totals(only.as_ref())?))
        };
        services::read(window, cx, read, move |this, ((records, all), totals), _, cx| {
            let _reading = reading;
            cx.notify();
            if (this.only.clone(), this.group, this.words.clone(), this.sort, this.page, this.rows) != asked {
                return;
            }
            (this.all, this.totals) = (all, totals);
            let last = (all as usize).div_ceil(this.rows).saturating_sub(1);
            if this.page > last {
                // The list got shorter than that.
                this.page = last;
                this.reload.want(cx);
                return;
            }
            let session = session(cx);
            let state = session.read(cx);
            let rows = records.into_iter().map(|record| Row {
                owner: state.name_of(&record.account),
                live: state.live.running.iter().find(|r| r.id == record.id).copied(),
                record,
            });
            let rows = rows.collect();
            this.grid.update(cx, |grid, cx| {
                grid.delegate_mut().set_rows(rows);
                cx.notify();
            });
        });
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let only = self.only.clone();
        save_as("transfers.csv", window, cx, move |_, path, window, cx| {
            services::read(
                window,
                cx,
                move |hub| hub.export_transfers(only.as_ref(), &path).map(|()| path),
                |_, path, window, cx| announce_saved(&path, window, cx),
            );
        });
    }

    fn more(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (only, view) = (self.only.clone(), cx.entity().downgrade());
        Button::new("more").icon(IconName::Ellipsis).tooltip(t!("common.more").into_owned()).menu({
            let (retry, tidy, cancel) = (only.clone(), only.clone(), only);
            let retry_all = MaterialMenuItem::new(t!("transfers.retry_failed").into_owned()).on_click(move |_, window, cx| {
                let only = retry.clone();
                services::act(cx, window, move |hub| hub.retry_failed(only.as_ref()));
            });
            let tidy = |name: &str, states: &'static [TransferState]| {
                let only = tidy.clone();
                MaterialMenuItem::new(text::dynamic("transfers", name)).on_click(move |_, window, cx| {
                    let only = only.clone();
                    clear(window, cx, move |hub| hub.clear_transfers_in(only.as_ref(), states));
                })
            };
            let completed = tidy("clear_completed", &[TransferState::Completed, TransferState::Skipped]);
            let cancelled = tidy("clear_cancelled", &[TransferState::Cancelled]);
            let failed = tidy("clear_failed", &[TransferState::Failed, TransferState::NeedsAttention]);
            let export = MaterialMenuItem::new(t!("transfers.export").into_owned()).on_click(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.export(window, cx));
            });
            let cancel_all = MaterialMenuItem::new(t!("transfers.cancel_all").into_owned()).on_click(move |_, window, cx| {
                let only = cancel.clone();
                let question = Question {
                    title: t!("transfers.cancel_all_title").into_owned(),
                    text: t!("transfers.cancel_all_text").into_owned(),
                    accept: t!("transfers.cancel_all_accept").into_owned(),
                    danger: true,
                };
                ask(question, window, cx, move |window, cx| {
                    let only = only.clone();
                    services::act(cx, window, move |hub| hub.cancel_all(only.as_ref(), None));
                });
            });
            let cache = MaterialMenuItem::new(t!("settings.clean_cache").into_owned()).on_click(|_, window, cx| clean_cache(window, cx));
            [vec![retry_all, export], vec![completed, cancelled, failed, cache], vec![cancel_all]]
        })
    }
}

impl Render for Transfers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sort = self.grid.read(cx).delegate().sort();
        if sort != self.sort {
            self.show(cx, |this| this.sort = sort);
        }
        if let Some(reading) = self.reload.begin() {
            self.load(reading, window, cx);
        }
        let session = session(cx);
        let state = session.read(cx);
        let (current, several, totals) = (state.account.clone(), state.profiles.len() > 1, state.totals);
        let numbers = figures()
            .child(figure(text::speed(state.upload_speed), t!("transfers.uploading"), cx))
            .child(figure(text::speed(state.download_speed), t!("transfers.downloading"), cx))
            .child(figure(text::bytes(state.live.cache_in_use), t!("transfers.cache"), cx))
            .when_some(state.pace.elapsed(), |this, elapsed| {
                let left = state.pace.left();
                let ends = left.map(|left| t!("transfers.left_until", at = text::done_at(left)));
                let left = left.map_or_else(|| "–".to_owned(), |left| text::duration(left.as_secs()));
                this.child(figure(text::clock(elapsed), t!("transfers.elapsed"), cx)).child(figure(
                    left,
                    ends.unwrap_or_else(|| t!("transfers.left")),
                    cx,
                ))
            })
            .when_some(state.pace.last().filter(|last| last.items > 0), |this, last| {
                let what = text::counted(&t!("transfers.took", n = text::count(last.items)));
                this.child(figure(text::clock(last.took), what, cx))
            });
        let shown = self.totals;
        let counts = [
            shown.running + shown.queued + shown.paused,
            shown.awaiting_review + shown.needs_attention + shown.failed,
            shown.completed + shown.cancelled,
        ];
        let tabs =
            GROUPS.iter().zip(counts).map(|((name, _), count)| format!("{} ({})", text::dynamic("transfers", name), text::count(count)));
        let view = cx.entity().downgrade();
        let tabs = Tabs::new("groups", tabs.collect(), self.group, move |index: usize, _, cx| {
            let _ = view.update(cx, |this, cx| this.show(cx, |this| this.group = index));
        });
        let view = cx.entity().downgrade();
        let scope = Segments::new(
            "scope",
            vec![t!("common.this_account").into_owned(), t!("common.all_accounts").into_owned()],
            usize::from(self.only.is_none()),
            move |index: usize, _, cx| {
                let only = current.clone().filter(|_| index == 0);
                let _ = view.update(cx, |this, cx| this.show(cx, |this| this.only = only));
            },
        );
        let rows = self.grid.read(cx).delegate();
        let checked: Vec<_> = rows.checked_rows().map(|row| (row.record.id, row.record.state)).collect();
        let acts = Act::ALL.iter().map(|(act, name)| {
            let ids: Vec<_> = checked.iter().filter(|(_, state)| act.applies(*state)).map(|(id, _)| *id).collect();
            let act = *act;
            Button::new(*name)
                .small()
                .ghost()
                .label(text::dynamic("transfers", name))
                .disabled(ids.is_empty())
                .on_click(move |_, window, cx| act.run(ids.clone(), window, cx))
        });
        let search = || div().w(px(260.)).max_w_full().child(search_field(&self.search));
        let selection = h_flex()
            .flex_none()
            .flex_wrap()
            .px(px(24.))
            .pt(px(8.))
            // Room for the touch area of a last line of buttons.
            .pb(px(20.))
            .gap_x(px(8.))
            .gap_y(px(16.))
            .child(note(text::counted(&t!("common.selected", n = text::count(checked.len() as u64))), cx))
            // With nothing chosen they do nothing, and a small window needs the room.
            .when(!tight(window) || !checked.is_empty(), |this| this.children(acts.collect::<Vec<_>>()))
            .when(!several, |this| this.child(div().flex_1()).child(search()));
        let (turn, resize) = (cx.entity().downgrade(), cx.entity().downgrade());
        let pages = pager(
            (self.page, self.rows, self.all),
            move |page, _, cx| {
                let _ = turn.update(cx, |this, cx| this.show(cx, |this| this.page = page));
            },
            move |rows, _, cx| {
                let _ = resize.update(cx, |this, cx| this.show(cx, |this| this.rows = rows));
            },
            window,
            cx,
        );
        let only = self.only.clone();
        let (pause, resume) = (only.clone(), only);
        let body = v_flex()
            .map(|this| if tight(window) { this.w_full() } else { this.size_full() })
            .child(div().px(px(24.)).py(px(16.)).child(numbers))
            .child(
                h_flex()
                    .flex_wrap()
                    .px(px(24.))
                    .gap(px(8.))
                    .justify_between()
                    .child(tabs)
                    .when(several, |this| this.child(scope).child(search())),
            )
            .child(selection)
            .child(rest(window).child(table(&self.grid, cx)))
            .children(pages);
        Page::filled(t!("nav.transfers"), body)
            .action(
                Button::new("pause-all")
                    .icon(IconName::Pause)
                    .label(t!("transfers.pause_all").into_owned())
                    .disabled(totals.running + totals.queued == 0)
                    .on_click(move |_, window, cx| {
                        let only = pause.clone();
                        services::act(cx, window, move |hub| hub.pause_all(only.as_ref()));
                    }),
            )
            .action(
                Button::new("resume-all")
                    .icon(IconName::Play)
                    .label(t!("transfers.resume_all").into_owned())
                    .disabled(totals.paused == 0)
                    .on_click(move |_, window, cx| {
                        let only = resume.clone();
                        services::act(cx, window, move |hub| hub.resume_all(only.as_ref()));
                    }),
            )
            .action(self.more(cx))
    }
}
