use crate::material::Button;
use crate::services::{self, Reading, Reload};
use crate::session::{Changed, session};
use crate::shell::{GoRecovery, GoTransfers};
use crate::text;
use crate::widgets::{PAGE, Page, Question, Tone, ask, card, figure, figures, note, setting, status};
use application::{DoctorReport, Finding, FolderReport, Severity};
use domain::AccountId;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use storage::FailureGroup;

pub struct Doctor {
    account: AccountId,
    checking: bool,
    /// The user asked for this check, and expects an answer.
    asked: bool,
    report: Option<DoctorReport>,
    /// Size of temporary folders nothing needs any more.
    orphaned: u64,
    rebuilding: bool,
    failures: Reload,
}

fn finding_text(finding: &Finding) -> String {
    let value = match finding.code {
        "disk_ok" | "disk_low" => text::bytes(finding.value.parse().unwrap_or(0)),
        "session_failed" | "unmetered_suspended" | "recovery_suspended" => text::code(&finding.value),
        "folder_missing" => finding.value.clone(),
        _ => finding.value.parse().map_or_else(|_| finding.value.clone(), text::count),
    };
    let key = format!("finding.{}", finding.code);
    let words = t!(&key, value = value);
    // Folders and reasons are shown as they are.
    if finding.value.parse::<u64>().is_ok() { text::counted(&words) } else { words.into_owned() }
}

impl Doctor {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(&session(cx), window, |this, _, change, _, cx| {
            if *change == Changed::Transfers && this.report.is_some() {
                this.failures.want(cx);
            }
        })
        .detach();
        let mut this =
            Self { account, checking: false, asked: false, report: None, orphaned: 0, rebuilding: false, failures: Reload::default() };
        this.check(window, cx);
        this
    }

    fn check_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.asked = true;
        self.check(window, cx);
    }

    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.checking = true;
        cx.notify();
        let account = self.account.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.diagnose(&account).await },
            |this, result, window, cx| {
                this.checking = false;
                let asked = std::mem::take(&mut this.asked);
                match result {
                    Ok(report) => {
                        this.report = Some(report);
                        // The same answer as before would look as if nothing happened.
                        if asked {
                            window.push_notification(Notification::success(t!("doctor.checked").into_owned()), cx);
                        }
                    }
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
        services::read(
            window,
            cx,
            |hub| Ok(hub.orphaned_cache()?.1),
            |this, bytes, _, cx| {
                this.orphaned = bytes;
                cx.notify();
            },
        );
    }

    fn load_failures(&mut self, reading: Reading, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        services::read(
            window,
            cx,
            move |hub| Ok(hub.db().failure_groups(&account)?),
            move |this, failures, _, cx| {
                let _reading = reading;
                if let Some(report) = &mut this.report {
                    report.failures = failures;
                    cx.notify();
                }
            },
        );
    }

    fn retry(&mut self, code: String, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        services::read(
            window,
            cx,
            move |hub| hub.retry_cause(&account, &code),
            |_, count, window, cx| {
                window.push_notification(Notification::info(text::counted(&t!("doctor.retried", n = text::count(count as u64)))), cx);
            },
        );
    }

    fn clean_cache(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: t!("doctor.cache_title").into_owned(),
            text: t!("doctor.cache_text", size = text::bytes(self.orphaned)).into_owned(),
            accept: t!("doctor.cache_clean").into_owned(),
            danger: true,
        };
        let view = cx.entity().downgrade();
        ask(question, window, cx, move |window, cx| {
            let _ = view.update(cx, |_, cx| {
                services::read(
                    window,
                    cx,
                    |hub| hub.clean_orphaned_cache(),
                    |this, freed, window, cx| {
                        this.orphaned = 0;
                        window.push_notification(
                            Notification::success(t!("doctor.cache_cleaned", size = text::bytes(freed)).into_owned()),
                            cx,
                        );
                        cx.notify();
                    },
                );
            });
        });
    }

    fn rebuild(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rebuilding = true;
        cx.notify();
        let account = self.account.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.rebuild_library(&account).await },
            |this, result, window, cx| {
                this.rebuilding = false;
                match result {
                    Ok(()) => {
                        window.push_notification(Notification::success(t!("doctor.rebuilt").into_owned()), cx);
                        this.check(window, cx);
                    }
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }

    fn failure(&self, group: &FailureGroup, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let next = match group.next_attempt_ms {
            Some(at) if group.retrying > 0 => text::counted(&t!("doctor.next", n = text::count(group.retrying), at = text::date_time(at))),
            _ => t!("doctor.stopped").into_owned(),
        };
        let facts = [
            text::counted(&t!("doctor.items", n = text::count(group.items), size = text::bytes(group.bytes))),
            text::counted(&t!("doctor.attempts", n = group.attempts, at = text::date_time(group.last_attempt_ms))),
            next,
        ];
        let code = group.code.clone();
        h_flex()
            .py(px(12.))
            .gap(px(16.))
            .items_start()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().font_medium().child(text::code(&code)))
                    .child(div().child(text::advice(&code)))
                    .child(note(facts.join("  ·  "), cx)),
            )
            .child(
                Button::new(ElementId::Name(format!("retry-{code}").into()))
                    .small()
                    .label(t!("doctor.retry").into_owned())
                    .on_click(cx.listener(move |this, _, window, cx| this.retry(code.clone(), window, cx))),
            )
    }

    /// What the number beside the icon of this page counts and the causes do
    /// not show: recoveries to review, and other accounts.
    fn waiting(&self, failures: &[FailureGroup], cx: &App) -> Vec<Div> {
        let totals = session(cx).read(cx).totals;
        let here: u64 = failures.iter().map(|group| group.items.saturating_sub(group.retrying)).sum();
        let elsewhere = (totals.needs_attention + totals.failed).saturating_sub(here);
        let line = |words: String, button: Button| {
            h_flex().py(px(8.)).gap(px(16.)).child(div().flex_1().min_w_0().child(status(Tone::Warning, words, cx))).child(button)
        };
        let mut lines = Vec::new();
        if totals.awaiting_review > 0 {
            lines.push(line(
                text::counted(&t!("doctor.reviews", n = text::count(totals.awaiting_review))),
                Button::new("see-reviews")
                    .small()
                    .label(t!("doctor.review").into_owned())
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(GoRecovery), cx)),
            ));
        }
        if elsewhere > 0 {
            lines.push(line(
                text::counted(&t!("doctor.elsewhere", n = text::count(elsewhere))),
                Button::new("see-elsewhere")
                    .small()
                    .label(t!("doctor.see").into_owned())
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(GoTransfers), cx)),
            ));
        }
        lines
    }

    fn folder(folder: &FolderReport, cx: &App) -> impl IntoElement + use<> {
        let counts = [
            ("backed_up", folder.backed_up),
            ("not_backed_up", folder.not_backed_up),
            ("changed", folder.changed),
            ("missing_remotely", folder.missing_remotely),
            ("waiting", folder.waiting),
            ("failed", folder.failed),
            ("unreadable", folder.unreadable),
            ("unsupported", folder.unsupported),
            ("filtered", folder.filtered),
        ];
        let numbers = counts.into_iter().filter(|(name, n)| *n > 0 || *name == "backed_up");
        let numbers = numbers.map(|(name, n)| figure(text::count(n as u64), text::dynamic("folder", name), cx));
        let excluded = folder.excluded_folders.iter().take(20).map(|path| note(path.display().to_string(), cx));
        v_flex().gap(px(8.)).child(div().font_medium().child(folder.folder.display().to_string())).child(figures().children(numbers)).when(
            !folder.excluded_folders.is_empty(),
            |this| {
                this.child(note(text::counted(&t!("doctor.excluded", n = text::count(folder.excluded_folders.len() as u64))), cx))
                    .children(excluded)
            },
        )
    }
}

impl Render for Doctor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(reading) = self.failures.begin() {
            self.load_failures(reading, window, cx);
        }
        let mut body = v_flex().max_w(PAGE).gap(px(24.));
        if let Some(report) = &self.report {
            let findings = report.findings.iter().map(|finding| {
                let tone = match finding.severity {
                    Severity::Good => Tone::Good,
                    Severity::Warning => Tone::Warning,
                    Severity::Problem => Tone::Problem,
                };
                status(tone, finding_text(finding), cx)
            });
            body = body.child(card(t!("doctor.checks"), cx).children(findings));
            let failures: Vec<_> = report.failures.iter().map(|group| self.failure(group, cx)).collect();
            let waiting = self.waiting(&report.failures, cx);
            body = body.child(
                card(t!("doctor.failures"), cx)
                    .gap_0()
                    .when(failures.is_empty() && waiting.is_empty(), |this| {
                        this.child(div().pt(px(8.)).child(note(t!("doctor.no_failures"), cx)))
                    })
                    .children(waiting)
                    .children(failures),
            );
            let folders: Vec<_> = report.folders.iter().map(|folder| Self::folder(folder, cx)).collect();
            if !folders.is_empty() {
                body = body.child(card(t!("doctor.folders"), cx).gap(px(24.)).children(folders));
            }
        } else if self.checking {
            body = body.child(note(t!("doctor.checking"), cx));
        }
        let clean = Button::new("clean-cache")
            .label(t!("doctor.cache_clean").into_owned())
            .disabled(self.orphaned == 0)
            .on_click(cx.listener(|this, _, window, cx| this.clean_cache(window, cx)));
        let rebuild = Button::new("rebuild")
            .label(t!("doctor.rebuild").into_owned())
            .loading(self.rebuilding)
            .disabled(self.rebuilding)
            .on_click(cx.listener(|this, _, window, cx| this.rebuild(window, cx)));
        let tools = card(t!("doctor.tools"), cx)
            .gap_0()
            .child(setting(t!("doctor.cache"), t!("doctor.cache_hint", size = text::bytes(self.orphaned)), clean, cx))
            .child(setting(t!("doctor.rebuild_name"), t!("doctor.rebuild_hint"), rebuild, cx));
        Page::scrolling(t!("nav.doctor"), body.child(tools)).hint(t!("doctor.hint")).action(
            Button::new("check")
                .primary()
                .label(t!("doctor.check").into_owned())
                .loading(self.checking)
                .disabled(self.checking)
                .on_click(cx.listener(|this, _, window, cx| this.check_again(window, cx))),
        )
    }
}
