use crate::grid::{Fit, Grid, Order, View, table};
use crate::material::{Button, Tabs, checkbox, row_checkbox};
use crate::services;
use crate::session::session;
use crate::text;
use crate::widgets::{Page, Question, Tone, a_folder, ask, empty, note, pick, rest, status, tight, toggle};
use application::{Discard, Progress, RemoteDuplicate};
use gpui_kit::assets::IconName;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, TableState};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use media_engine::{DuplicateGroup, DuplicateKind};
use rust_i18n::t;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// One line of the list: a group's heading, or one of its files.
#[derive(Clone, Copy)]
enum Line {
    Heading(usize),
    File(usize, usize),
}

pub struct Duplicates {
    accounts: bool,
    folder: Option<PathBuf>,
    similar: bool,
    looking: Option<Arc<Progress>>,
    looked: bool,
    groups: Vec<DuplicateGroup>,
    lines: Vec<Line>,
    /// Files to discard, as group and position.
    marked: HashSet<(usize, usize)>,
    remote: Entity<TableState<Grid<Shared>>>,
}

struct Shared {
    duplicate: RemoteDuplicate,
    accounts: String,
}

impl Duplicates {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let column = |key: &'static str, width: f32| Column::new(key, text::dynamic("column", key)).width(px(width)).sortable();
        let view = View {
            columns: vec![column("name", 200.), column("size", 110.), column("accounts", 200.)],
            fit: Fit { wide: &[0, 2], leave: &[1, 2], stay: &[], named: &[] },
            key: |row: &Shared| format!("{}-{}", row.duplicate.file_name, row.duplicate.size),
            text: |row, column| match column {
                0 => row.duplicate.file_name.clone(),
                1 => text::bytes(row.duplicate.size),
                _ => row.accounts.clone(),
            },
            order: Some(|row, column| match column {
                0 => Order::Text(row.duplicate.file_name.to_lowercase()),
                1 => Order::Number(row.duplicate.size as i64),
                _ => Order::Text(row.accounts.clone()),
            }),
            mark: None,
            draw: None,
        };
        let remote = Grid::new(view, t!("duplicates.none_shared")).build(window, cx);
        cx.on_release(|this, _| {
            if let Some(progress) = &this.looking {
                progress.stop();
            }
        })
        .detach();
        Self {
            accounts: false,
            folder: None,
            similar: false,
            looking: None,
            looked: false,
            groups: Vec::new(),
            lines: Vec::new(),
            marked: HashSet::new(),
            remote,
        }
    }

    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder.clone() else { return };
        let (progress, similar) = (Arc::new(Progress::default()), self.similar);
        self.looking = Some(progress.clone());
        self.set_groups(Vec::new());
        self.looked = false;
        follow(&progress, window, cx);
        services::run(
            window,
            cx,
            |hub| async move { (hub.find_duplicates(folder, similar, progress.clone()).await, progress.is_stopped()) },
            |this, (result, stopped), window, cx| {
                this.looking = None;
                match result {
                    Ok(groups) => {
                        this.looked = !stopped;
                        this.set_groups(groups);
                    }
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    fn set_groups(&mut self, groups: Vec<DuplicateGroup>) {
        self.marked.clear();
        self.lines = groups
            .iter()
            .enumerate()
            .flat_map(|(group, found)| {
                std::iter::once(Line::Heading(group)).chain((0..found.files.len()).map(move |file| Line::File(group, file)))
            })
            .collect();
        self.groups = groups;
    }

    /// Whether another file of the group may go: one always stays.
    fn can_mark(&self, group: usize) -> bool {
        self.marked.iter().filter(|(g, _)| *g == group).count() + 1 < self.groups[group].files.len()
    }

    /// Marks a file, unless it is the last one its group would keep.
    fn mark(&mut self, group: usize, file: usize, on: bool) {
        if !on {
            self.marked.remove(&(group, file));
        } else if self.can_mark(group) {
            self.marked.insert((group, file));
        }
    }

    /// Only equal bytes are ever suggested; looks are for a person to judge.
    fn mark_exact(&mut self) {
        for (group, found) in self.groups.iter().enumerate().filter(|(_, found)| found.kind == DuplicateKind::Exact) {
            self.marked.retain(|(g, _)| *g != group);
            self.marked.extend((1..found.files.len()).map(|file| (group, file)));
        }
    }

    fn discards(&self) -> Vec<Discard> {
        let discard = |&(group, file): &(usize, usize)| {
            let files = &self.groups[group].files;
            let kept = (0..files.len()).find(|other| !self.marked.contains(&(group, *other)))?;
            Some(Discard { file: files[file].path.clone(), kept: files[kept].path.clone() })
        };
        self.marked.iter().filter_map(discard).collect()
    }

    fn recycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let discards = self.discards();
        let question = Question {
            title: text::counted(&t!("duplicates.recycle_title", n = text::count(discards.len() as u64))),
            text: t!("duplicates.recycle_text", size = text::bytes(self.marked_size())).into_owned(),
            accept: t!("duplicates.recycle").into_owned(),
            danger: true,
        };
        let view = cx.entity().downgrade();
        ask(question, window, cx, move |window, cx| {
            let discards = discards.clone();
            let _ = view.update(cx, |_, cx| {
                services::run(
                    window,
                    cx,
                    |hub| async move { hub.recycle_duplicates(discards).await },
                    |this, result, window, cx| match result {
                        Ok((moved, kept)) => {
                            let words =
                                text::counted(&t!("duplicates.recycled", n = text::count(moved as u64), kept = text::count(kept as u64)));
                            window.push_notification(Notification::info(words), cx);
                            this.look(window, cx);
                        }
                        Err(error) => services::show_error(&error, window, cx),
                    },
                );
            });
        });
    }

    fn marked_size(&self) -> u64 {
        self.marked.iter().map(|(group, file)| self.groups[*group].files[*file].size).sum()
    }

    fn compare_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        services::read(
            window,
            cx,
            |hub| hub.duplicates_between_accounts(),
            |this, found, _, cx| {
                let state = session(cx);
                let state = state.read(cx);
                let rows = found.into_iter().map(|duplicate| {
                    let names: Vec<_> = duplicate.accounts.iter().map(|account| state.name_of(account)).collect();
                    Shared { accounts: names.join(", "), duplicate }
                });
                let rows = rows.collect();
                this.remote.update(cx, |grid, cx| {
                    grid.delegate_mut().set_rows(rows);
                    cx.notify();
                });
            },
        );
    }

    fn line(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let row = h_flex().w_full().h(px(36.)).px(px(24.)).gap(px(12.)).border_b_1().border_color(cx.theme().border);
        match self.lines[index] {
            Line::Heading(group) => {
                let found = &self.groups[group];
                let kind = if found.kind == DuplicateKind::Exact { t!("duplicates.exact") } else { t!("duplicates.similar_group") };
                row.bg(cx.theme().muted).font_medium().child(format!("{kind} ({})", found.files.len())).into_any_element()
            }
            Line::File(group, file) => {
                let image = &self.groups[group].files[file];
                let (path, open, reveal) = (image.path.display().to_string(), image.path.clone(), image.path.clone());
                let marked = self.marked.contains(&(group, file));
                let id = index;
                let discard = checkbox(
                    ("discard", id),
                    marked,
                    path.clone(),
                    cx.listener(move |this, on: &bool, _, cx| {
                        this.mark(group, file, *on);
                        cx.notify();
                    }),
                );
                row.child(row_checkbox(discard.disabled(!marked && !self.can_mark(group)), px(24.)))
                    .child(div().flex_1().min_w_0().truncate().when(marked, |this| this.line_through()).child(path))
                    .when(file == 0, |this| this.child(note(t!("duplicates.suggested"), cx).min_w(px(0.)).truncate()))
                    .child(div().w(px(80.)).text_right().child(text::bytes(image.size)))
                    .child(
                        Button::new(("open", id))
                            .ghost()
                            .small()
                            .icon(IconName::Eye)
                            .tooltip(t!("common.open").into_owned())
                            .on_click(move |_, _, cx| cx.open_with_system(&open)),
                    )
                    .child(
                        Button::new(("reveal", id))
                            .ghost()
                            .small()
                            .icon(IconName::FolderOpen)
                            .tooltip(t!("common.open_folder").into_owned())
                            .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                    )
                    .into_any_element()
            }
        }
    }

    fn local(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let tight = tight(window);
        let view = cx.entity().downgrade();
        let folder = self.folder.as_ref().map_or_else(|| t!("duplicates.choose").into_owned(), |folder| folder.display().to_string());
        let bar = h_flex()
            .flex_wrap()
            .px(px(24.))
            .py(px(16.))
            .gap(px(12.))
            .child(Button::new("folder").label(t!("common.choose_folder").into_owned()).disabled(self.looking.is_some()).on_click(
                cx.listener(|_, _, window, cx| {
                    pick(a_folder(), window, cx, |this, mut paths, window, cx| {
                        this.folder = paths.pop();
                        this.look(window, cx);
                    });
                }),
            ))
            .child(div().flex_1().min_w(px(160.)).truncate().child(folder))
            .child(
                toggle("similar", self.similar, move |on, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.similar = on;
                        this.look(window, cx);
                        cx.notify();
                    });
                })
                .disabled(self.looking.is_some())
                .label(t!("duplicates.similar").into_owned()),
            );
        let content = if let Some(progress) = &self.looking {
            let (done, total) = progress.read();
            let stop = progress.clone();
            h_flex()
                .px(px(24.))
                .gap(px(12.))
                .child(note(t!("duplicates.looking", done = text::count(done as u64), total = text::count(total as u64)), cx))
                .child(Button::new("stop").small().label(t!("common.stop").into_owned()).on_click(move |_, _, _| stop.stop()))
                .into_any_element()
        } else if self.groups.is_empty() {
            let (title, hint) = if self.looked {
                (t!("duplicates.none"), t!("duplicates.none_hint"))
            } else {
                (t!("duplicates.start"), t!("duplicates.start_hint"))
            };
            empty(IconName::CopyCheck, title, hint, cx).into_any_element()
        } else {
            let summary = text::counted(&t!(
                "duplicates.found",
                n = text::count(self.groups.len() as u64),
                marked = text::count(self.marked.len() as u64),
                size = text::bytes(self.marked_size())
            ));
            let bar = h_flex()
                .px(px(24.))
                .pb(px(8.))
                .flex_wrap()
                .gap_x(px(8.))
                .gap_y(px(16.))
                .child(div().flex_1().min_w(px(160.)).child(note(summary, cx)))
                .child(Button::new("mark-exact").small().label(t!("duplicates.mark_exact").into_owned()).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.mark_exact();
                        cx.notify();
                    },
                )))
                .child(
                    Button::new("unmark").small().ghost().label(t!("common.clear").into_owned()).disabled(self.marked.is_empty()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.marked.clear();
                            cx.notify();
                        }),
                    ),
                );
            let lines = uniform_list(
                "duplicate-lines",
                self.lines.len(),
                cx.processor(|this: &mut Self, range: Range<usize>, _, cx| range.map(|index| this.line(index, cx)).collect::<Vec<_>>()),
            );
            v_flex()
                .map(|this| if tight { this.w_full() } else { this.size_full() })
                .child(bar)
                .child(rest(window).child(lines.size_full()))
                .into_any_element()
        };
        v_flex()
            .map(|this| if tight { this.w_full() } else { this.size_full() })
            .child(bar)
            .when(self.similar, |this| {
                this.child(div().px(px(24.)).pb(px(12.)).child(status(Tone::Plain, t!("duplicates.similar_hint"), cx).text_size(px(14.))))
            })
            .child(if tight { div().w_full().child(content) } else { div().flex_1().min_h_0().child(content) })
            .into_any_element()
    }
}

/// Redraws the view while the work goes on.
pub fn follow<V: 'static>(progress: &Arc<Progress>, window: &Window, cx: &mut Context<V>) {
    let progress = Arc::downgrade(progress);
    cx.spawn_in(window, async move |view, cx| {
        while progress.strong_count() > 0 && view.update(cx, |_, cx| cx.notify()).is_ok() {
            cx.background_executor().timer(Duration::from_millis(300)).await;
        }
    })
    .detach();
}

impl Render for Duplicates {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tight = tight(window);
        let view = cx.entity().downgrade();
        let tabs = Tabs::new(
            "duplicate-tabs",
            vec![t!("duplicates.here").into_owned(), t!("duplicates.between").into_owned()],
            usize::from(self.accounts),
            move |index: usize, window, cx| {
                let accounts = index == 1;
                let _ = view.update(cx, |this, cx| {
                    this.accounts = accounts;
                    if accounts {
                        this.compare_accounts(window, cx);
                    }
                    cx.notify();
                });
            },
        );
        let content = if self.accounts {
            v_flex()
                .map(|this| if tight { this.w_full() } else { this.size_full() })
                .child(div().px(px(24.)).py(px(16.)).child(note(t!("duplicates.between_hint"), cx)))
                .child(rest(window).child(table(&self.remote, cx)))
                .into_any_element()
        } else {
            self.local(window, cx)
        };
        let body = v_flex().child(div().px(px(24.)).pt(px(8.)).child(tabs));
        let body = if tight { body.w_full().child(content) } else { body.size_full().child(div().flex_1().min_h_0().child(content)) };
        let page = Page::filled(t!("nav.duplicates"), body);
        if self.accounts {
            return page;
        }
        page.action(
            Button::new("recycle")
                .danger()
                .label(t!("duplicates.recycle").into_owned())
                .disabled(self.marked.is_empty() || self.looking.is_some())
                .on_click(cx.listener(|this, _, window, cx| this.recycle(window, cx))),
        )
    }
}
