use crate::pages::upload::Placement;
use crate::services;
use crate::session::{Changed, session};
use crate::text;
use crate::widgets::{Page, Question, Tone, a_folder, ask, choice, empty, note, notice, pick, setting, some_folders, toggle};
use application::HubError;
use chrono::{Local, NaiveDate, NaiveTime, TimeZone as _, Timelike as _};
use domain::{AccountId, BackupRule, FileKinds, Schedule, parse_bytes};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogButtonProps;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::path::PathBuf;

pub struct Backup {
    account: AccountId,
    rules: Vec<BackupRule>,
    running: Vec<i64>,
}

fn schedule_text(schedule: Schedule) -> String {
    match schedule {
        Schedule::Manual => t!("backup.manual"),
        Schedule::Watch => t!("backup.watch"),
        Schedule::EveryMinutes(minutes) => t!("backup.every", every = text::duration(u64::from(minutes) * 60)),
        Schedule::DailyAt(minute) => t!("backup.daily", at = clock(minute)),
    }
    .into_owned()
}

fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

impl Backup {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe_in(&session(cx), window, |this, _, change, window, cx| {
            if *change == Changed::Backup {
                this.load(window, cx);
            }
        })
        .detach();
        let mut this = Self { account, rules: Vec::new(), running: Vec::new() };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        services::read(
            window,
            cx,
            |hub| Ok(hub.db().backup_rules()?),
            |this, rules, _, cx| {
                this.rules = rules.into_iter().filter(|rule| rule.account == this.account).collect();
                cx.notify();
            },
        );
    }

    fn run(&mut self, rule: BackupRule, window: &mut Window, cx: &mut Context<Self>) {
        let id = rule.id;
        self.running.push(id);
        cx.notify();
        services::run(
            window,
            cx,
            |hub| async move { hub.run_backup(&rule).await },
            move |this, result, window, cx| {
                this.running.retain(|running| *running != id);
                match result {
                    Ok(outcome) => {
                        let words = t!(
                            "backup.outcome",
                            queued = text::count(outcome.queued as u64),
                            unchanged = text::count(outcome.unchanged as u64),
                            unreadable = text::count(outcome.unreadable as u64)
                        );
                        window.push_notification(Notification::info(words.into_owned()), cx);
                    }
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }

    fn edit(&mut self, rule: Option<BackupRule>, window: &mut Window, cx: &mut Context<Self>) {
        let title = if rule.is_some() { t!("backup.edit") } else { t!("backup.add") }.into_owned();
        let rule = rule.unwrap_or_else(|| BackupRule {
            id: 0,
            account: self.account.clone(),
            folder: PathBuf::new(),
            recursive: true,
            album: Default::default(),
            order: None,
            filter: Default::default(),
            schedule: Schedule::Watch,
            enabled: true,
            last_run_ms: None,
        });
        let form = cx.new(|cx| RuleForm::new(rule, window, cx));
        window.open_dialog(cx, move |dialog, _, _| {
            let saved = form.clone();
            dialog
                .title(title.clone())
                .w(px(640.))
                .child(div().id("rule-form").max_h(px(460.)).overflow_y_scroll().child(form.clone()))
                .button_props(
                    DialogButtonProps::default()
                        .ok_text(t!("common.save").into_owned())
                        .cancel_text(t!("common.cancel").into_owned())
                        .show_cancel(true),
                )
                .on_ok(move |_, window, cx| match saved.read(cx).result(cx) {
                    Ok(rules) => {
                        services::act(cx, window, move |hub| rules.iter().try_for_each(|rule| hub.save_backup_rule(rule).map(drop)));
                        true
                    }
                    Err(code) => {
                        services::show_error(&HubError::Refused(code), window, cx);
                        false
                    }
                })
        });
    }

    fn remove(&mut self, rule: &BackupRule, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: t!("backup.remove_title").into_owned(),
            text: t!("backup.remove_text", folder = rule.folder.display()).into_owned(),
            accept: t!("common.remove").into_owned(),
            danger: true,
        };
        let id = rule.id;
        ask(question, window, cx, move |window, cx| services::act(cx, window, move |hub| hub.delete_backup_rule(id)));
    }

    /// Offers to recycle local files. Every one is proven to be on the server
    /// again right before it moves.
    fn clean_up(&mut self, rule: BackupRule, window: &mut Window, cx: &mut Context<Self>) {
        services::read(
            window,
            cx,
            move |hub| hub.uploaded_files(&rule),
            |this, files, window, cx| {
                if files.is_empty() {
                    window.push_notification(Notification::info(t!("backup.nothing_to_clean").into_owned()), cx);
                    return;
                }
                let question = Question {
                    title: t!("backup.clean_title", n = text::count(files.len() as u64)).into_owned(),
                    text: t!("backup.clean_text", account = session(cx).read(cx).name_of(&this.account)).into_owned(),
                    accept: t!("backup.clean_accept").into_owned(),
                    danger: true,
                };
                let view = cx.entity().downgrade();
                ask(question, window, cx, move |window, cx| {
                    let files = files.clone();
                    let _ = view.update(cx, |this, cx| this.recycle(files, window, cx));
                });
            },
        );
    }

    fn recycle(&mut self, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.account.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.recycle_backed_up(&account, files).await },
            |_, result, window, cx| match result {
                Ok(outcome) => {
                    let words = t!(
                        "backup.cleaned",
                        n = text::count(outcome.recycled as u64),
                        size = text::bytes(outcome.bytes),
                        kept = text::count(outcome.kept as u64)
                    );
                    window.push_notification(Notification::info(words.into_owned()).autohide(false), cx);
                }
                Err(error) => services::show_error(&error, window, cx),
            },
        );
    }

    fn row(&self, rule: &BackupRule, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = rule.id as usize;
        let running = self.running.contains(&rule.id);
        let details = [schedule_text(rule.schedule), t!("backup.last", at = text::date_time_or_never(rule.last_run_ms)).into_owned()];
        let (switched, ran, menu_rule) = (rule.clone(), rule.clone(), rule.clone());
        let view = cx.entity().downgrade();
        let more = Button::new(("rule-more", id))
            .ghost()
            .small()
            .icon(Icon::new(IconName::Ellipsis))
            .tooltip(t!("common.more").into_owned())
            .dropdown_menu(move |menu, _, _| {
                let act = |name: &str, act: fn(&mut Self, BackupRule, &mut Window, &mut Context<Self>)| {
                    let (view, rule) = (view.clone(), menu_rule.clone());
                    PopupMenuItem::new(text::dynamic("backup", name)).on_click(move |_, window, cx| {
                        let rule = rule.clone();
                        let _ = view.update(cx, |this, cx| act(this, rule, window, cx));
                    })
                };
                let folder = menu_rule.folder.clone();
                menu.item(act("edit", |this, rule, window, cx| this.edit(Some(rule), window, cx)))
                    .item(PopupMenuItem::new(t!("common.open_folder").into_owned()).on_click(move |_, _, cx| cx.open_with_system(&folder)))
                    .item(act("clean", |this, rule, window, cx| this.clean_up(rule, window, cx)))
                    .separator()
                    .item(act("remove", |this, rule, window, cx| this.remove(&rule, window, cx)).danger())
            });
        h_flex()
            .py_3()
            .gap_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(toggle(("rule-on", id), rule.enabled, move |on, window, cx| {
                let rule = BackupRule { enabled: on, ..switched.clone() };
                services::act(cx, window, move |hub| hub.save_backup_rule(&rule).map(drop));
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_medium().truncate().child(rule.folder.display().to_string()))
                    .child(note(details.join("  ·  "), cx)),
            )
            .child(
                Button::new(("rule-run", id))
                    .small()
                    .label(t!("backup.run").into_owned())
                    .loading(running)
                    .disabled(running)
                    .on_click(cx.listener(move |this, _, window, cx| this.run(ran.clone(), window, cx))),
            )
            .child(more)
    }
}

impl Render for Backup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add = Button::new("add-rule")
            .primary()
            .label(t!("backup.add").into_owned())
            .on_click(cx.listener(|this, _, window, cx| this.edit(None, window, cx)));
        let title = t!("nav.backup");
        if self.rules.is_empty() {
            return Page::filled(title, empty(IconName::FolderSync, t!("backup.empty"), t!("backup.empty_hint"), cx)).action(add);
        }
        let rows: Vec<_> = self.rules.iter().map(|rule| self.row(rule, cx)).collect();
        let body = v_flex().max_w(px(900.)).gap_4().child(v_flex().children(rows)).child(note(t!("backup.kept"), cx));
        Page::scrolling(title, body).action(add)
    }
}

/// Which of the schedules is chosen, apart from its number.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Manual,
    Watch,
    Every,
    Daily,
}

struct RuleForm {
    rule: BackupRule,
    /// Further folders chosen for a new rule; each becomes its own.
    others: Vec<PathBuf>,
    placement: Entity<Placement>,
    when: When,
    every: Entity<InputState>,
    at: Entity<InputState>,
    extensions: Entity<InputState>,
    sizes: [Entity<InputState>; 2],
    dates: [Entity<InputState>; 2],
}

fn day_start(text: &str) -> Result<Option<i64>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let day =
        NaiveDate::parse_from_str(text, "%Y-%m-%d").or_else(|_| NaiveDate::parse_from_str(text, "%d/%m/%Y")).map_err(|_| "invalid_date")?;
    let start = Local.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest().ok_or("invalid_date")?;
    Ok(Some(start.timestamp_millis()))
}

impl RuleForm {
    fn new(rule: BackupRule, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placement = cx.new(|cx| Placement::new(rule.album.clone(), rule.order, window, cx));
        let mut field =
            |value: String, placeholder: String| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value));
        let (when, minutes, at) = match rule.schedule {
            Schedule::Manual => (When::Manual, 60, 120),
            Schedule::Watch => (When::Watch, 60, 120),
            Schedule::EveryMinutes(minutes) => (When::Every, minutes, 120),
            Schedule::DailyAt(at) => (When::Daily, 60, at),
        };
        let filter = &rule.filter;
        let any = || t!("backup.any").into_owned();
        let day = |at: Option<i64>| at.map(text::date).unwrap_or_default();
        Self {
            when,
            every: field(minutes.to_string(), String::new()),
            at: field(clock(at), "02:00".into()),
            extensions: field(filter.extensions.join(", "), "jpg, heic, mp4".into()),
            sizes: [field(text::optional_bytes(filter.min_size), any()), field(text::optional_bytes(filter.max_size), any())],
            dates: [field(day(filter.modified_after_ms), any()), field(day(filter.modified_before_ms), any())],
            rule,
            others: Vec::new(),
            placement,
        }
    }

    /// The rules as typed, or the code of what is wrong with them.
    fn result(&self, cx: &App) -> Result<Vec<BackupRule>, &'static str> {
        let typed = |state: &Entity<InputState>| state.read(cx).value().trim().to_owned();
        let mut rule = self.rule.clone();
        if rule.folder.as_os_str().is_empty() {
            return Err("folder_missing");
        }
        rule.schedule = match self.when {
            When::Manual => Schedule::Manual,
            When::Watch => Schedule::Watch,
            When::Every => {
                Schedule::EveryMinutes(typed(&self.every).parse().ok().filter(|n| (1..=525_600).contains(n)).ok_or("invalid_number")?)
            }
            When::Daily => {
                let at = NaiveTime::parse_from_str(&typed(&self.at), "%H:%M").map_err(|_| "invalid_time")?;
                Schedule::DailyAt((at.hour() * 60 + at.minute()) as u16)
            }
        };
        let extensions = typed(&self.extensions).to_lowercase();
        rule.filter.extensions =
            extensions.split([',', ' ', ';']).map(|e| e.trim().trim_start_matches('.').to_owned()).filter(|e| !e.is_empty()).collect();
        let size = |index: usize| parse_bytes(&typed(&self.sizes[index])).map_err(|_| "invalid_size");
        (rule.filter.min_size, rule.filter.max_size) = (size(0)?, size(1)?);
        let day = |index: usize| day_start(&typed(&self.dates[index]));
        (rule.filter.modified_after_ms, rule.filter.modified_before_ms) = (day(0)?, day(1)?);
        let placement = self.placement.read(cx);
        (rule.album, rule.order) = (placement.album(cx), placement.order());
        let others = self.others.iter().map(|folder| BackupRule { folder: folder.clone(), ..rule.clone() });
        Ok(std::iter::once(rule.clone()).chain(others).collect())
    }

    fn change(view: &WeakEntity<Self>, cx: &mut App, change: impl FnOnce(&mut Self)) {
        let _ = view.update(cx, |this, cx| {
            change(this);
            cx.notify();
        });
    }

    fn folders(
        &self,
        name: &'static str,
        list: fn(&mut BackupRule) -> &mut Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut rule = self.rule.clone();
        let rows = list(&mut rule).iter().enumerate().map(|(index, path)| {
            h_flex().gap_2().child(div().flex_1().min_w_0().truncate().text_sm().child(path.display().to_string())).child(
                Button::new((name, index))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::X))
                    .tooltip(t!("common.remove").into_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        list(&mut this.rule).remove(index);
                        cx.notify();
                    })),
            )
        });
        let rows: Vec<_> = rows.collect();
        let add = Button::new(ElementId::Name(format!("add-{name}").into())).small().label(t!("upload.add_folder").into_owned()).on_click(
            cx.listener(move |_, _, window, cx| {
                pick(a_folder(), window, cx, move |this, paths, _, cx| {
                    for path in paths {
                        let known = list(&mut this.rule);
                        if !known.contains(&path) {
                            known.push(path);
                        }
                    }
                    cx.notify();
                });
            }),
        );
        v_flex().child(setting(text::dynamic("backup", name), text::dynamic("backup", &format!("{name}_hint")), add, cx)).children(rows)
    }
}

impl Render for RuleForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let (a, b, d) = (view.clone(), view.clone(), view);
        let folder =
            Button::new("rule-folder").label(t!("common.choose_folder").into_owned()).on_click(cx.listener(|this, _, window, cx| {
                // An existing rule keeps one folder; a new one may start several.
                let options = if this.rule.id == 0 { some_folders() } else { a_folder() };
                pick(options, window, cx, |this, mut paths, _, cx| {
                    if !paths.is_empty() {
                        this.rule.folder = paths.remove(0);
                        this.others = paths;
                        cx.notify();
                    }
                });
            }));
        let whens = vec![
            (When::Watch, t!("backup.watch").into_owned()),
            (When::Every, t!("backup.when_every").into_owned()),
            (When::Daily, t!("backup.when_daily").into_owned()),
            (When::Manual, t!("backup.manual").into_owned()),
        ];
        let kinds = vec![
            (FileKinds::All, t!("common.everything").into_owned()),
            (FileKinds::PhotosOnly, t!("common.photos").into_owned()),
            (FileKinds::VideosOnly, t!("common.videos").into_owned()),
        ];
        let small = |state: &Entity<InputState>| div().w(px(130.)).child(Input::new(state));
        let when = h_flex()
            .gap_2()
            .when(self.when == When::Every, |this| this.child(small(&self.every)).child(t!("backup.minutes").into_owned()))
            .when(self.when == When::Daily, |this| this.child(small(&self.at)))
            .child(choice("rule-when", &self.when, whens, move |when, _, cx| Self::change(&a, cx, |this| this.when = when)));
        let range = |ends: &[Entity<InputState>; 2]| h_flex().gap_2().child(small(&ends[0])).child("–").child(small(&ends[1]));
        let chosen =
            std::iter::once(&self.rule.folder).chain(&self.others).map(|path| path.display().to_string()).collect::<Vec<_>>().join("\n");
        v_flex()
            .pr_3()
            .child(setting(t!("backup.folder"), chosen, folder, cx))
            .child(setting(t!("backup.when"), "", when, cx))
            .child(setting(
                t!("backup.recursive"),
                "",
                toggle("recursive", self.rule.recursive, move |on, _, cx| Self::change(&b, cx, |this| this.rule.recursive = on)),
                cx,
            ))
            .child(self.placement.clone())
            .child(setting(
                t!("backup.kinds"),
                "",
                choice("rule-kinds", &self.rule.filter.kinds, kinds, move |kinds, _, cx| {
                    Self::change(&d, cx, |this| this.rule.filter.kinds = kinds)
                }),
                cx,
            ))
            .child(setting(
                t!("backup.extensions"),
                t!("backup.extensions_hint"),
                div().w(px(220.)).child(Input::new(&self.extensions)),
                cx,
            ))
            .child(setting(t!("backup.sizes"), t!("backup.sizes_hint"), range(&self.sizes), cx))
            .child(setting(t!("backup.dates"), t!("backup.dates_hint"), range(&self.dates), cx))
            .child(self.folders("allow", |rule| &mut rule.filter.allow_dirs, cx))
            .child(self.folders("block", |rule| &mut rule.filter.block_dirs, cx))
            .when(self.when == When::Watch, |this| this.child(div().pt_2().child(notice(Tone::Plain, t!("backup.watch_hint"), cx))))
    }
}

#[cfg(test)]
mod tests {
    use super::day_start;

    #[test]
    fn days_are_read_in_both_formats() {
        assert_eq!(day_start(" "), Ok(None));
        assert_eq!(day_start("2026-03-09"), day_start("09/03/2026"));
        assert!(day_start("2026-03-09").unwrap().is_some());
        assert_eq!(day_start("yesterday"), Err("invalid_date"));
    }
}
