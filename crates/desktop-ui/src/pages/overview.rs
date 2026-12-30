use crate::material::{Button, Segments, progress};
use crate::services::{self, Reading, Reload};
use crate::session::{Changed, session};
use crate::text;
use crate::widgets::{PAGE, Page, Tone, announce_saved, card, choice, figure, figures, note, save_as, status};
use domain::{AccountId, MediaItem};

use gpui_kit::component::{ActiveTheme as _, StyledExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use storage::{Breakdown, HistoryEntry, MediaFilter, QuotaReport, SortBy};

const LARGEST: usize = 12;
const GROUPS: usize = 24;
const HISTORY: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Year,
    Month,
    Album,
    Kind,
    Format,
}

#[derive(Default)]
struct Audit {
    report: QuotaReport,
    largest: Vec<(AccountId, MediaItem)>,
    recovered: (u64, u64),
    history: Vec<HistoryEntry>,
    /// Last full reading of each account; `None` when there was none.
    read_at: Vec<(AccountId, Option<i64>)>,
}

pub struct Overview {
    account: AccountId,
    all: bool,
    by: By,
    audit: Option<Audit>,
    refreshing: bool,
    reload: Reload,
}

impl Overview {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(&session(cx), window, |this, _, change, _, cx| match change {
            Changed::Library(account) if this.all || *account == this.account => this.reload.want(cx),
            Changed::Accounts => this.reload.want(cx),
            _ => {}
        })
        .detach();
        Self { account, all: false, by: By::Year, audit: None, refreshing: false, reload: Reload::wanted() }
    }

    fn scope(&self, cx: &App) -> Vec<AccountId> {
        if self.all { session(cx).read(cx).profiles.iter().map(|p| p.id.clone()).collect() } else { vec![self.account.clone()] }
    }

    fn load(&mut self, reading: Reading, window: &mut Window, cx: &mut Context<Self>) {
        let (all, accounts, single) = (self.all, self.scope(cx), (!self.all).then(|| self.account.clone()));
        let read = move |hub: &application::Hub| {
            let db = hub.db();
            let mut audit = Audit {
                recovered: db.recovered_totals(single.as_ref())?,
                history: db.history(single.as_ref(), HISTORY)?,
                ..Default::default()
            };
            let filter = MediaFilter { charged: true, sort: SortBy::Largest, ..Default::default() };
            for account in accounts {
                audit.report.add(db.quota_report(&account)?);
                audit.read_at.push((account.clone(), db.sync_state(&account)?.synced_at_ms));
                audit.largest.extend(db.list_media(&account, &filter, LARGEST, 0)?.into_iter().map(|item| (account.clone(), item)));
            }
            audit.largest.sort_by_key(|(_, item)| std::cmp::Reverse(item.quota.charged_bytes()));
            audit.largest.truncate(LARGEST);
            Ok(audit)
        };
        services::read(window, cx, read, move |this, audit, _, cx| {
            let _reading = reading;
            if this.all == all {
                this.audit = Some(audit);
            }
            cx.notify();
        });
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refreshing = true;
        cx.notify();
        let accounts = self.scope(cx);
        let job = |hub: std::sync::Arc<application::Hub>| async move {
            for account in accounts {
                hub.refresh(&account).await?;
            }
            Ok(())
        };
        services::run(window, cx, job, |this, result, window, cx| {
            this.refreshing = false;
            match result {
                Ok(()) => {
                    use gpui_kit::component::{WindowExt as _, notification::Notification};
                    window.push_notification(Notification::success(t!("overview.refreshed").into_owned()), cx);
                }
                Err(error) => services::show_error(&error, window, cx),
            }
            cx.notify();
        });
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let single = (!self.all).then(|| self.account.clone());
        save_as("storage-audit.csv", window, cx, move |_, path, window, cx| {
            services::read(
                window,
                cx,
                move |hub| hub.export_audit(single.as_ref(), &path).map(|()| path),
                |_, path, window, cx| announce_saved(&path, window, cx),
            );
        });
    }

    fn breakdown(&self, report: &QuotaReport, cx: &mut Context<Self>) -> impl IntoElement {
        let groups: &[Breakdown] = match self.by {
            By::Year => &report.by_year,
            By::Month => &report.by_month,
            By::Album => &report.by_album,
            By::Kind => &report.by_kind,
            By::Format => &report.by_format,
        };
        let options = vec![
            (By::Year, t!("overview.by_year").into_owned()),
            (By::Month, t!("overview.by_month").into_owned()),
            (By::Album, t!("overview.by_album").into_owned()),
            (By::Kind, t!("overview.by_kind").into_owned()),
            (By::Format, t!("overview.by_format").into_owned()),
        ];
        let view = cx.entity().downgrade();
        let pick = choice("breakdown", &self.by, options, move |by, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.by = by;
                cx.notify();
            });
        });
        let most = groups.iter().map(|group| group.bytes).max().unwrap_or(0);
        let kinds = self.by == By::Kind;
        let rows = groups.iter().take(GROUPS).map(|group| {
            let label = if kinds { text::dynamic("kind", &group.label) } else { group.label.clone() };
            h_flex()
                .gap(px(16.))
                .py(px(4.))
                .child(div().w(px(180.)).min_w(px(60.)).truncate().child(label.clone()))
                .child(div().flex_1().min_w(px(24.)).child(progress(
                    ElementId::Name(format!("part-{label}").into()),
                    text::percent(group.bytes, most),
                    label.clone(),
                )))
                .child(div().w(px(90.)).text_right().text_color(cx.theme().muted_foreground).child(text::count(group.items)))
                .child(div().w(px(90.)).text_right().child(text::bytes(group.bytes)))
        });
        let hidden = groups.len().saturating_sub(GROUPS);
        card(t!("overview.where"), cx)
            .child(h_flex().flex_wrap().gap(px(8.)).justify_between().child(note(t!("overview.where_hint"), cx)).child(pick))
            .child(if groups.is_empty() { note(t!("overview.nothing_charged"), cx) } else { v_flex().children(rows) })
            .when(hidden > 0, |this| this.child(note(text::counted(&t!("overview.more_groups", n = text::count(hidden as u64))), cx)))
    }

    fn body(&self, audit: &Audit, cx: &mut Context<Self>) -> impl IntoElement {
        let report = &audit.report;
        let session = session(cx);
        let several = session.read(cx).profiles.len() > 1;
        let view = cx.entity().downgrade();
        let scope = Segments::new(
            "scope",
            vec![t!("common.this_account").into_owned(), t!("common.all_accounts").into_owned()],
            usize::from(self.all),
            move |index: usize, _, cx| {
                let all = index == 1;
                let _ = view.update(cx, |this, cx| {
                    this.all = all;
                    this.reload.want(cx);
                });
            },
        );
        let numbers = figures()
            .child(figure(text::bytes(report.charged_bytes), t!("overview.charged"), cx))
            .child(figure(text::count(report.charged_items), t!("overview.charged_items"), cx))
            .child(figure(text::count(report.free_items), t!("overview.free_items"), cx))
            .child(figure(text::count(report.unknown_items), t!("overview.unknown_items"), cx))
            .child(figure(text::count(report.photos), t!("overview.photos"), cx))
            .child(figure(text::count(report.videos), t!("overview.videos"), cx))
            .child(figure(text::bytes(audit.recovered.1), t!("overview.recovered"), cx));
        let read: Vec<_> = audit
            .read_at
            .iter()
            .map(|(account, at)| {
                let name = session.read(cx).name_of(account);
                let line = match at {
                    Some(at) => t!("overview.read_at", name = name, at = text::date_time(*at)),
                    None => t!("overview.never_read", name = name),
                };
                status(if at.is_some() { Tone::Plain } else { Tone::Warning }, line, cx).text_size(px(14.))
            })
            .collect();
        let measured = card(t!("overview.usage"), cx)
            .child(numbers)
            .when(report.trashed_charged_bytes > 0, |this| {
                this.child(note(t!("overview.in_trash", size = text::bytes(report.trashed_charged_bytes)), cx))
            })
            .when(report.unknown_items > 0, |this| {
                this.child(
                    status(Tone::Warning, t!("overview.unknown_hint", size = text::bytes(report.unknown_file_bytes)), cx)
                        .text_size(px(14.)),
                )
            })
            .child(note(t!("overview.source"), cx))
            .children(read);
        let largest = audit.largest.iter().map(|(account, item)| {
            h_flex()
                .flex_wrap()
                .gap_x(px(16.))
                .py(px(4.))
                .child(div().flex_1().min_w(px(120.)).truncate().child(item.file_name.clone()))
                .when(self.all, |this| {
                    this.child(
                        div().w(px(160.)).truncate().text_color(cx.theme().muted_foreground).child(session.read(cx).name_of(account)),
                    )
                })
                .child(
                    div()
                        .w(px(150.))
                        .text_color(cx.theme().muted_foreground)
                        .child(text::capture_date(item.taken_at_ms, item.timezone_offset_s)),
                )
                .child(div().w(px(90.)).text_right().child(text::bytes(item.quota.charged_bytes())))
        });
        let largest: Vec<_> = largest.collect();
        let history: Vec<_> = audit
            .history
            .iter()
            .map(|entry| {
                h_flex()
                    .flex_wrap()
                    .gap_x(px(16.))
                    .py(px(4.))
                    .child(div().w(px(150.)).text_color(cx.theme().muted_foreground).child(text::date_time(entry.at_ms)))
                    .child(div().w(px(230.)).truncate().child(text::dynamic("history", &entry.event)))
                    .child(div().flex_1().min_w(px(120.)).truncate().child(entry.subject.clone()))
                    .child(div().w(px(90.)).text_right().when(entry.bytes > 0, |this| this.child(text::bytes(entry.bytes))))
            })
            .collect();
        v_flex()
            .max_w(PAGE)
            .gap(px(16.))
            .when(several, |this| this.child(h_flex().child(scope)))
            .child(measured)
            .child(self.breakdown(report, cx))
            .when(!largest.is_empty(), |this| this.child(card(t!("overview.largest"), cx).child(v_flex().children(largest))))
            .when(!history.is_empty(), |this| this.child(card(t!("overview.history"), cx).child(v_flex().children(history))))
    }
}

impl Render for Overview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(reading) = self.reload.begin() {
            self.load(reading, window, cx);
        }
        let body = match &self.audit {
            Some(audit) => self.body(audit, cx).into_any_element(),
            None => note(t!("common.loading"), cx).into_any_element(),
        };
        Page::scrolling(t!("nav.overview"), div().font_normal().child(body))
            .action(
                Button::new("export-audit")
                    .label(t!("overview.export").into_owned())
                    .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
            )
            .action(
                Button::new("refresh")
                    .label(t!("common.refresh").into_owned())
                    .loading(self.refreshing)
                    .on_click(cx.listener(|this, _, window, cx| this.refresh(window, cx))),
            )
    }
}
