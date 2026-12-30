use crate::catalog::{Catalog, Thumbnail};
use crate::grid::{Adapts, Columns, Fit, table};
use crate::material::{
    Button, Segments, checkbox, dialog_actions, dialog_surface, dialog_title, row_cell, row_checkbox, search_field, text_field,
};
use crate::pages::downloads::{DownloadForm, announce_queued};
use crate::services::{self, Reading, Reload};
use crate::session::{Changed, session};
use crate::text;
use crate::widgets::{
    Page, Question, announce_saved, ask, empty, filter_choice, folder_options, inside, note, pointer_area, rest, save_as, tight,
};
use application::{BatchOutcome, HubError};
use domain::{AccountId, Folder, MediaItem, MediaKind, QuotaState, folders};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, ElementExt as _, Icon, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit_material::components::MaterialCheckbox;
use gpui_kit_material::components::MaterialMenuItem;
use rust_i18n::t;
use std::collections::HashSet;
use std::ops::Range;
use std::time::Duration;
use storage::{MediaFilter, SortBy};

/// Height of the photos of the grid, and their usual width.
const TILE: (f32, f32) = (176., 208.);
const GAP: f32 = 4.;
const LINE: f32 = 52.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Grid,
    List,
    Table,
}

/// The ways to narrow the library that exclude each other.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Everything,
    Favorites,
    Archived,
    Trash,
    Charged,
    Free,
    Unknown,
}

impl Show {
    const ALL: [(Self, &'static str); 7] = [
        (Self::Everything, "everything"),
        (Self::Favorites, "favorites"),
        (Self::Archived, "archived"),
        (Self::Trash, "trash"),
        (Self::Charged, "charged"),
        (Self::Free, "free"),
        (Self::Unknown, "unknown"),
    ];

    fn of(filter: &MediaFilter) -> Self {
        match filter {
            MediaFilter { trashed: true, .. } => Self::Trash,
            MediaFilter { favorites: true, .. } => Self::Favorites,
            MediaFilter { archived: Some(true), .. } => Self::Archived,
            MediaFilter { charged: true, .. } => Self::Charged,
            MediaFilter { free: true, .. } => Self::Free,
            MediaFilter { quota_unknown: true, .. } => Self::Unknown,
            _ => Self::Everything,
        }
    }

    fn apply(self, filter: &mut MediaFilter) {
        filter.trashed = self == Self::Trash;
        filter.favorites = self == Self::Favorites;
        filter.archived = (self == Self::Archived).then_some(true);
        filter.charged = self == Self::Charged;
        filter.free = self == Self::Free;
        filter.quota_unknown = self == Self::Unknown;
    }
}

pub struct Library {
    catalog: Entity<Catalog>,
    layout: Layout,
    width: Pixels,
    search: Entity<InputState>,
    /// Replaced on every key, so only the last text is searched.
    searching: Option<Task<()>>,
    years: Vec<i32>,
    folders: Vec<Folder>,
    /// The way to the folder that is open.
    folder: Option<String>,
    table: Entity<TableState<Rows>>,
    busy: bool,
    /// The item under the pointer.
    pointed: Option<usize>,
    /// Items whose star is being changed.
    marking: HashSet<String>,
    reload: Reload,
}

pub fn quota_text(quota: QuotaState) -> String {
    match quota {
        QuotaState::Free => t!("library.quota_free").into_owned(),
        QuotaState::Unknown => t!("library.quota_unknown").into_owned(),
        QuotaState::Charged(size) => text::bytes(size),
    }
}

struct Rows(Entity<Catalog>, Columns);

impl Rows {
    fn new(catalog: Entity<Catalog>) -> Self {
        let named = |key: &'static str, width: f32| Column::new(key, text::dynamic("column", key)).width(px(width));
        let all = vec![
            named("name", 180.),
            named("taken", 150.),
            named("size", 90.),
            named("quota", 120.),
            named("dimensions", 110.),
            named("camera", 140.),
            named("uploaded", 150.),
        ];
        Self(catalog, Columns::new(all, Fit { wide: &[0, 5], leave: &[5, 4, 6, 1, 2, 3], stay: &[], named: &[1, 6] }, true))
    }

    fn text(item: &MediaItem, column: usize) -> String {
        match column {
            0 => item.file_name.clone(),
            1 => text::capture_date(item.taken_at_ms, item.timezone_offset_s),
            2 => text::bytes(item.size_bytes),
            3 => quota_text(item.quota),
            4 => item.width.zip(item.height).map(|(w, h)| format!("{w} × {h}")).unwrap_or_default(),
            5 => camera(item),
            _ => text::date_time(item.uploaded_at_ms),
        }
    }
}

impl Adapts for Rows {
    fn columns(&self) -> &Columns {
        &self.1
    }

    fn columns_mut(&mut self) -> &mut Columns {
        &mut self.1
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.1.count()
    }

    fn rows_count(&self, cx: &App) -> usize {
        self.0.read(cx).total
    }

    fn column(&self, column: usize, _: &App) -> Column {
        self.1.column(column)
    }

    fn fill_column(&self, column: usize, _: &App) -> bool {
        self.1.fills(column)
    }

    fn render_td(&mut self, row: usize, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(item) = self.0.read(cx).item(row) else { return Empty.into_any_element() };
        match self.1.at(column) {
            None => return row_checkbox(check(&self.0, item, cx), self.1.text_height()).into_any_element(),
            Some(0) => return self.1.name_cell(item.file_name.clone(), None, |column| Self::text(item, column), cx).into_any_element(),
            Some(_) => {}
        }
        row_cell(div().truncate().child(self.cell_text(row, column, cx))).into_any_element()
    }

    fn cell_text(&self, row: usize, column: usize, cx: &App) -> String {
        self.1.at(column).zip(self.0.read(cx).item(row)).map(|(column, item)| Self::text(item, column)).unwrap_or_default()
    }

    fn cell_label(&self, row: usize, column: usize, cx: &App) -> Option<SharedString> {
        Some(self.cell_text(row, column, cx).into())
    }

    fn visible_rows_changed(&mut self, rows: Range<usize>, window: &mut Window, cx: &mut Context<TableState<Self>>) {
        let catalog = self.0.clone();
        window.defer(cx, move |window, cx| catalog.update(cx, |catalog, cx| catalog.show(rows, window, cx)));
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        nothing(cx)
    }
}

fn nothing(cx: &App) -> Div {
    empty(IconName::Images, t!("library.empty"), t!("library.empty_hint"), cx)
}

fn camera(item: &MediaItem) -> String {
    [item.camera_make.as_deref(), item.camera_model.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// When an item was sent, while the library is in that order.
fn sent_at(catalog: &Catalog, item: &MediaItem) -> Option<String> {
    let known = catalog.filter.sort == SortBy::Uploaded && item.uploaded_at_ms > 0;
    known.then(|| t!("library.sent_at", at = text::date(item.uploaded_at_ms)).into_owned())
}

/// Takes a part of its row in proportion to `share`.
fn grows(mut element: Div, share: f32) -> Div {
    element.style().flex_grow = Some(share);
    element.flex_basis(px(0.)).min_w_0()
}

/// Width over height of a photo in the grid. Extreme ones are cropped.
fn shape(item: &MediaItem) -> f32 {
    match (item.width, item.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => (width as f32 / height as f32).clamp(0.7, 2.),
        _ => 1.,
    }
}

fn check(catalog: &Entity<Catalog>, item: &MediaItem, cx: &App) -> MaterialCheckbox {
    let (key, size, catalog) = (item.media_key.clone(), item.size_bytes, catalog.clone());
    let on = catalog.read(cx).selected.contains_key(&key);
    checkbox(ElementId::Name(format!("select-{key}").into()), on, item.file_name.clone(), move |_, _, cx| {
        catalog.update(cx, |catalog, cx| catalog.toggle(&key, size, cx))
    })
}

/// Marks one item, whatever is selected, and says whether that was confirmed.
fn set_favorite<V: 'static>(
    account: AccountId,
    item: MediaItem,
    on: bool,
    window: &Window,
    cx: &mut Context<V>,
    done: impl FnOnce(&mut V, bool) + 'static,
) {
    services::run(
        window,
        cx,
        move |hub| async move { hub.set_favorite(&account, &[item], on).await },
        move |view, result, window, cx| {
            let confirmed = match result {
                Ok(outcome) if outcome.unconfirmed.is_empty() => true,
                Ok(outcome) => {
                    let why = outcome.error.map(text::code).unwrap_or_default();
                    let words = format!("{} {why}", text::counted(&t!("library.unconfirmed", n = "1")));
                    window.push_notification(Notification::warning(words).autohide(false), cx);
                    false
                }
                Err(error) => {
                    services::show_error(&error, window, cx);
                    false
                }
            };
            done(view, confirmed);
            cx.notify();
        },
    );
}

#[derive(Clone, Copy)]
enum Change {
    Favorite(bool),
    Archive(bool),
    Trash,
    Restore,
}

impl Library {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = account.clone();
        cx.subscribe_in(&session(cx), window, move |this, _, change, _, cx| {
            if *change == Changed::Library(own.clone()) {
                this.reload.want(cx);
            }
        })
        .detach();
        let catalog = Catalog::new(account, window, cx);
        let table = cx.new(|cx| TableState::new(Rows::new(catalog.clone()), window, cx).col_selectable(false).col_movable(false));
        cx.observe(&catalog, |this, _, cx| {
            this.table.update(cx, |_, cx| cx.notify());
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&table, window, |this, _, event, window, cx| {
            if let TableEvent::DoubleClickedRow(row) = event
                && let Some(item) = this.catalog.read(cx).item(*row).cloned()
            {
                this.open(item, window, cx);
            }
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("library.search").into_owned()));
        cx.subscribe_in(&search, window, |this, state, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let words = state.read(cx).value().trim().to_owned();
                this.searching = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    let _ = this.update_in(cx, |this, window, cx| this.filter(window, cx, |filter| filter.search = words));
                }));
            }
        })
        .detach();
        Self {
            catalog,
            layout: Layout::Grid,
            width: px(900.),
            search,
            searching: None,
            years: Vec::new(),
            folders: Vec::new(),
            folder: None,
            table,
            busy: false,
            pointed: None,
            marking: HashSet::new(),
            reload: Reload::wanted(),
        }
    }

    fn load_groups(&mut self, reading: Reading, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.catalog.read(cx).account.clone();
        services::read(
            window,
            cx,
            move |hub| Ok((hub.db().years(&account)?, hub.db().albums(&account)?)),
            move |this, (years, albums), window, cx| {
                let _reading = reading;
                (this.years, this.folders) = (years, folders(&albums));
                // An album that is new belongs to the open folder too.
                let now = inside(&this.folders, this.folder.as_deref());
                if now.is_empty() {
                    this.folder = None;
                }
                if this.catalog.read(cx).filter.collections != now {
                    this.filter(window, cx, |f| f.collections = now);
                }
                cx.notify();
            },
        );
    }

    fn filter(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut MediaFilter)) {
        self.catalog.update(cx, |catalog, cx| {
            let mut filter = catalog.filter.clone();
            change(&mut filter);
            catalog.set_filter(filter, window, cx);
        });
        // Like the grid and the list, which are new ones on each turn.
        self.table.update(cx, |table, cx| table.scroll_to_row(0, cx));
    }

    fn filter_from(view: &WeakEntity<Self>, window: &mut Window, cx: &mut App, change: impl FnOnce(&mut MediaFilter)) {
        let _ = view.update(cx, |this, cx| this.filter(window, cx, change));
    }

    /// Changes the selected items remotely and reports what was confirmed.
    fn change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        let catalog = self.catalog.clone();
        Catalog::with_selection(&catalog, window, cx, move |this, account, items, window, cx| {
            // A second click, before the first one was seen.
            if std::mem::replace(&mut this.busy, true) {
                return;
            }
            let keys: Vec<_> = items.iter().map(|item| item.media_key.clone()).collect();
            let job = move |hub: std::sync::Arc<application::Hub>| async move {
                match change {
                    Change::Favorite(on) => hub.set_favorite(&account, &items, on).await,
                    Change::Archive(on) => hub.set_archived(&account, &items, on).await,
                    Change::Trash => hub.trash(&account, &items).await,
                    Change::Restore => hub.restore(&account, &items).await,
                }
            };
            services::run(window, cx, job, move |this, result, window, cx| this.finish(keys, result, window, cx));
        });
        cx.notify();
    }

    fn finish(&mut self, mut keys: Vec<String>, result: Result<BatchOutcome, HubError>, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(outcome) => {
                let done = text::counted(&t!("library.changed", n = text::count(outcome.done as u64)));
                // What was not confirmed stays selected, to look at it.
                keys.retain(|key| outcome.unconfirmed.iter().all(|item| item.media_key != *key));
                self.catalog.update(cx, |catalog, cx| catalog.deselect(&keys, cx));
                if outcome.unconfirmed.is_empty() {
                    window.push_notification(Notification::success(done), cx);
                } else {
                    let mut words =
                        format!("{done} {}", text::counted(&t!("library.unconfirmed", n = text::count(outcome.unconfirmed.len() as u64))));
                    if let Some(code) = outcome.error {
                        words = format!("{words} {}", text::code(code));
                    }
                    window.push_notification(Notification::warning(words).autohide(false), cx);
                }
            }
            Err(error) => services::show_error(&error, window, cx),
        }
        cx.notify();
    }

    fn ask_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let catalog = self.catalog.read(cx);
        let (count, size) = (catalog.selected.len() as u64, catalog.selected.values().sum());
        let question = Question {
            title: text::counted(&t!("library.trash_title", n = text::count(count))),
            text: t!("library.trash_text", size = text::bytes(size), account = session(cx).read(cx).name_of(&catalog.account)).into_owned(),
            accept: t!("library.trash").into_owned(),
            danger: true,
        };
        let view = cx.entity().downgrade();
        ask(question, window, cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| this.change(Change::Trash, window, cx));
        });
    }

    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (form, view) = (DownloadForm::new(cx), cx.entity().downgrade());
        window.open_dialog(cx, move |dialog, _, cx| {
            let (request, view) = (form.clone(), view.clone());
            dialog_surface(dialog, cx)
                .title(dialog_title(t!("library.download_title").into_owned()))
                .w(px(560.))
                .child(form.clone())
                .footer(dialog_actions(t!("downloads.start").into_owned(), false))
                .on_ok(move |_, window, cx| {
                    let request = request.read(cx).request.clone();
                    let _ = view.update(cx, |this, cx| {
                        let catalog = this.catalog.clone();
                        Catalog::with_selection(&catalog, window, cx, move |_, account, items, window, cx| {
                            services::read(
                                window,
                                cx,
                                move |hub| hub.download(&account, &items, &request),
                                |_, count, window, cx| {
                                    announce_queued(count, window, cx);
                                },
                            );
                        });
                    });
                    true
                })
        });
    }

    fn add_to_album(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("library.album_name").into_owned()));
        name.update(cx, |state, cx| state.focus(window, cx));
        let view = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, cx| {
            let (title, view) = (name.clone(), view.clone());
            dialog_surface(dialog, cx)
                .title(dialog_title(t!("library.album_title").into_owned()))
                .w(px(420.))
                .child(v_flex().gap(px(8.)).child(text_field(&name)).child(note(t!("library.album_hint"), cx)))
                .footer(dialog_actions(t!("library.add_to_album").into_owned(), false))
                .on_ok(move |_, window, cx| {
                    let title = title.read(cx).value().trim().to_owned();
                    if title.is_empty() {
                        return false;
                    }
                    let _ = view.update(cx, |this, cx| {
                        let catalog = this.catalog.clone();
                        Catalog::with_selection(&catalog, window, cx, move |this, account, items, window, cx| {
                            this.busy = true;
                            let count = items.len() as u64;
                            services::run(
                                window,
                                cx,
                                |hub| async move { hub.add_to_album(&account, &title, &items).await },
                                move |this, result, window, cx| {
                                    this.busy = false;
                                    match result {
                                        Ok(()) => window.push_notification(
                                            Notification::success(text::counted(&t!("library.added_to_album", n = text::count(count)))),
                                            cx,
                                        ),
                                        Err(error) => services::show_error(&error, window, cx),
                                    }
                                    cx.notify();
                                },
                            );
                        });
                    });
                    true
                })
        });
    }

    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        save_as("selection.csv", window, cx, |this, path, window, cx| {
            let catalog = this.catalog.clone();
            Catalog::with_selection(&catalog, window, cx, move |_, _, items, window, cx| {
                services::read(
                    window,
                    cx,
                    move |hub| hub.export_items(&items, &path).map(|()| path),
                    |_, path, window, cx| announce_saved(&path, window, cx),
                );
            });
        });
    }

    fn open(&mut self, item: MediaItem, window: &mut Window, cx: &mut Context<Self>) {
        let (account, catalog) = (self.catalog.read(cx).account.clone(), self.catalog.clone());
        catalog.update(cx, |catalog, cx| catalog.want_thumbnails(vec![item.media_key.clone()], window, cx));
        let name = item.file_name.clone();
        let details = cx.new(|cx| Details::new(account, item, catalog, window, cx));
        window.open_sheet(cx, move |sheet, _, _| sheet.title(name.clone()).size(px(380.)).child(details.clone()));
    }

    fn item_menu(view: WeakEntity<Self>, item: MediaItem) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
        move |menu, _, _| {
            let act = |name: &str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                let (view, item) = (view.clone(), item.clone());
                PopupMenuItem::new(text::dynamic("library", name)).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        // Outside the selection, the menu is about this item alone.
                        this.catalog.update(cx, |catalog, cx| {
                            if !catalog.selected.contains_key(&item.media_key) {
                                catalog.selected.clear();
                                catalog.toggle(&item.media_key, item.size_bytes, cx);
                            }
                        });
                        run(this, window, cx);
                    });
                })
            };
            let (details, shown) = (view.clone(), item.clone());
            let open = PopupMenuItem::new(t!("library.details").into_owned()).on_click(move |_, window, cx| {
                let _ = details.update(cx, |this, cx| this.open(shown.clone(), window, cx));
            });
            let menu = menu.item(open).separator().item(act("download", Self::download)).item(act("add_to_album", Self::add_to_album));
            let menu = if item.is_favorite {
                menu.item(act("unfavorite", |this, window, cx| this.change(Change::Favorite(false), window, cx)))
            } else {
                menu.item(act("favorite", |this, window, cx| this.change(Change::Favorite(true), window, cx)))
            };
            let menu = if item.is_archived {
                menu.item(act("unarchive", |this, window, cx| this.change(Change::Archive(false), window, cx)))
            } else {
                menu.item(act("archive", |this, window, cx| this.change(Change::Archive(true), window, cx)))
            };
            let menu = menu.separator();
            if item.is_trashed() {
                menu.item(act("restore", |this, window, cx| this.change(Change::Restore, window, cx)))
            } else {
                menu.item(act("trash", Self::ask_trash).danger())
            }
        }
    }

    /// Images are not clipped by the corners of what holds them, so they take
    /// the same `radius`.
    fn picture(catalog: &Catalog, item: &MediaItem, radius: Pixels, cx: &App) -> AnyElement {
        match catalog.thumbnail(&item.media_key) {
            Some(Thumbnail::Ready(image)) => {
                // Outside the flow, or the shape of the image would stretch it.
                img(image.clone()).absolute().inset_0().size_full().rounded(radius).object_fit(ObjectFit::Cover).into_any_element()
            }
            unready => {
                let icon = match (unready, item.kind) {
                    (Some(Thumbnail::Unavailable), _) => IconName::ImageOff,
                    (_, MediaKind::Video) => IconName::Film,
                    _ => IconName::Image,
                };
                h_flex().size_full().justify_center().child(Icon::new(icon).text_color(cx.theme().muted_foreground)).into_any_element()
            }
        }
    }

    fn tile(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let star = self.catalog.read(cx).item(index).cloned().map(|item| self.star(&item, cx));
        let pointed = self.pointed == Some(index);
        let pointer = pointer_area(pointed, Self::point_at(index, cx));
        let catalog = self.catalog.read(cx);
        let shape = catalog.item(index).map_or(1., shape);
        let frame = grows(div(), shape).h(px(TILE.0)).rounded(px(12.)).bg(cx.theme().muted).overflow_hidden();
        let Some(item) = catalog.item(index).cloned() else { return frame.into_any_element() };
        let selected = catalog.selected.contains_key(&item.media_key);
        let label =
            |words: String| div().px(px(4.)).rounded(px(3.)).bg(cx.theme().background.opacity(0.85)).text_size(px(12.)).child(words);
        let sent = sent_at(catalog, &item);
        let mut facts = Vec::new();
        if let Some(length) = item.duration_ms.filter(|_| item.kind == MediaKind::Video) {
            facts.push(label(format!("{}:{:02}", length / 60_000, length / 1000 % 60)));
        }
        facts.push(match item.quota {
            QuotaState::Charged(size) => label(text::bytes(size)),
            QuotaState::Free => label(t!("library.quota_free").into_owned()).text_color(cx.theme().success),
            // Not the same as free, so it says so.
            QuotaState::Unknown => label(t!("library.tag_unknown").into_owned()).text_color(cx.theme().muted_foreground),
        });
        let shown = item.clone();
        frame
            .id(ElementId::Name(format!("tile-{}", item.media_key).into()))
            .relative()
            .border_2()
            .border_color(if selected { cx.theme().primary } else { cx.theme().transparent })
            .child(Self::picture(catalog, &item, px(10.), cx))
            .child(pointer)
            .child(
                div()
                    .id(ElementId::Name(format!("select-area-{}", item.media_key).into()))
                    .test_support()
                    .absolute()
                    .top_2()
                    .left_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(px(16.))
                    .bg(cx.theme().background.opacity(0.7))
                    .when(!selected && !pointed && catalog.selected.is_empty(), |this| this.opacity(0.))
                    // The checkbox is larger than it looks, to be easy to hit.
                    .child(div().flex_shrink_0().child(check(&self.catalog, &item, cx))),
            )
            .child(
                div()
                    .id(ElementId::Name(format!("star-area-{}", item.media_key).into()))
                    .test_support()
                    .absolute()
                    .top_2()
                    .right_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(px(16.))
                    .bg(cx.theme().background.opacity(0.7))
                    .when(!pointed && !item.is_favorite, |this| this.opacity(0.))
                    .child(div().flex_shrink_0().children(star)),
            )
            .child(
                v_flex()
                    .absolute()
                    .bottom_2()
                    .right_2()
                    .gap(px(4.))
                    .items_end()
                    .children(sent.map(label))
                    .child(h_flex().gap(px(4.)).children(facts)),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let choosing = !this.catalog.read(cx).selected.is_empty() || event.modifiers().secondary(cx);
                if choosing {
                    this.catalog.update(cx, |catalog, cx| catalog.toggle(&shown.media_key, shown.size_bytes, cx));
                } else {
                    this.open(shown.clone(), window, cx);
                }
            }))
            .context_menu(Self::item_menu(cx.entity().downgrade(), item))
            .into_any_element()
    }

    fn line(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let star = self.catalog.read(cx).item(index).cloned().map(|item| self.star(&item, cx));
        let pointed = self.pointed == Some(index);
        let pointer = pointer_area(pointed, Self::point_at(index, cx));
        let slim = self.width < px(600.);
        let catalog = self.catalog.read(cx);
        let row = h_flex().h(px(LINE)).px(px(24.)).gap(px(12.)).border_b_1().border_color(cx.theme().border);
        let Some(item) = catalog.item(index).cloned() else { return row.into_any_element() };
        let muted = cx.theme().muted_foreground;
        let shown = item.clone();
        let date = sent_at(catalog, &item).unwrap_or_else(|| text::capture_date(item.taken_at_ms, item.timezone_offset_s));
        row.id(ElementId::Name(format!("line-{}", item.media_key).into()))
            .w_full()
            .relative()
            .when(pointed, |this| this.bg(cx.theme().list_hover))
            .child(pointer)
            .child(check(&self.catalog, &item, cx))
            .child(div().relative().size(px(40.)).rounded(px(8.)).overflow_hidden().bg(cx.theme().muted).child(Self::picture(
                catalog,
                &item,
                px(8.),
                cx,
            )))
            .child(v_flex().flex_1().min_w_0().child(div().truncate().child(item.file_name.clone())).child(
                div().text_size(px(14.)).text_color(muted).truncate().child(if slim {
                    format!("{date} · {} · {}", text::bytes(item.size_bytes), quota_text(item.quota))
                } else {
                    date
                }),
            ))
            .when(!slim, |this| {
                this.child(div().w(px(90.)).text_right().text_color(muted).child(text::bytes(item.size_bytes)))
                    .child(div().w(px(130.)).text_right().child(quota_text(item.quota)))
            })
            .children(star)
            .on_click(cx.listener(move |this, _, window, cx| this.open(shown.clone(), window, cx)))
            .context_menu(Self::item_menu(cx.entity().downgrade(), item))
            .into_any_element()
    }

    /// Remembers which item the pointer is on.
    fn point_at(index: usize, cx: &Context<Self>) -> impl Fn(bool, &mut Window, &mut App) + 'static {
        let view = cx.entity().downgrade();
        move |inside, _, cx| {
            let _ = view.update(cx, |this, cx| {
                let pointed = if inside { Some(index) } else { this.pointed.filter(|pointed| *pointed != index) };
                if pointed != this.pointed {
                    this.pointed = pointed;
                    cx.notify();
                }
            });
        }
    }

    /// The star of one item. It leaves the selection alone.
    fn star(&self, item: &MediaItem, cx: &mut Context<Self>) -> Button {
        let on = item.is_favorite;
        let (key, item) = (item.media_key.clone(), item.clone());
        Button::new(ElementId::Name(format!("star-{key}").into()))
            .small()
            .ghost()
            .icon(if on { IconName::StarFill } else { IconName::Star })
            .pressed(on)
            .tooltip(text::dynamic("library", if on { "unfavorite" } else { "favorite" }))
            .disabled(self.marking.contains(&key))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                let (account, key) = (this.catalog.read(cx).account.clone(), key.clone());
                this.marking.insert(key.clone());
                set_favorite(account, item.clone(), !on, window, cx, move |this: &mut Self, _| {
                    this.marking.remove(&key);
                });
                cx.notify();
            }))
    }

    /// Reads and draws the items `range` of the grid or the list.
    fn show(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.catalog.update(cx, |catalog, cx| {
            catalog.show(range.clone(), window, cx);
            let keys = range.filter_map(|index| catalog.item(index)).map(|item| item.media_key.clone()).collect();
            catalog.want_thumbnails(keys, window, cx);
        });
    }

    fn items(&self, cx: &mut Context<Self>) -> AnyElement {
        let total = self.catalog.read(cx).total;
        if total == 0 {
            return nothing(cx).into_any_element();
        }
        match self.layout {
            Layout::Table => table(&self.table, cx).into_any_element(),
            Layout::List => uniform_list(
                ("library-list", self.catalog.read(cx).turn),
                total,
                cx.processor(|this: &mut Self, range: Range<usize>, window, cx| {
                    this.show(range.clone(), window, cx);
                    range.map(|index| this.line(index, cx)).collect::<Vec<_>>()
                }),
            )
            .size_full()
            .into_any_element(),
            Layout::Grid => {
                let columns = (((f32::from(self.width) - 48. + GAP) / (TILE.1 + GAP)).floor() as usize).max(1);
                uniform_list(
                    ElementId::Name(format!("library-grid-{columns}-{}", self.catalog.read(cx).turn).into()),
                    total.div_ceil(columns),
                    cx.processor(move |this: &mut Self, range: Range<usize>, window, cx| {
                        this.show(range.start * columns..(range.end * columns).min(total), window, cx);
                        range
                            .map(|row| {
                                let shown = row * columns..((row + 1) * columns).min(total);
                                let missing = columns - shown.len();
                                let tiles: Vec<_> = shown.map(|index| this.tile(index, cx)).collect();
                                // The last row keeps the size of the others.
                                let rest = (missing > 0).then(|| grows(div(), missing as f32 * TILE.1 / TILE.0));
                                h_flex().w_full().px(px(24.)).pb(px(GAP)).gap(px(GAP)).children(tiles).children(rest)
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .into_any_element()
            }
        }
    }

    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filter = self.catalog.read(cx).filter.clone();
        let everything = |key: &str| text::dynamic("library", key);
        let view = || cx.entity().downgrade();
        let shows = Show::ALL.iter().map(|(show, name)| (*show, text::dynamic("library", &format!("show_{name}")))).collect();
        let kinds = vec![
            (None, everything("all_kinds")),
            (Some(MediaKind::Photo), t!("common.photos").into_owned()),
            (Some(MediaKind::Video), t!("common.videos").into_owned()),
        ];
        let years =
            std::iter::once((None, everything("all_years"))).chain(self.years.iter().map(|year| (Some(*year), year.to_string()))).collect();
        let months = std::iter::once((None, everything("all_months")))
            .chain((1..=12).map(|month| (Some(month), text::dynamic("month", &month.to_string()))))
            .collect();
        let albums = folder_options(&self.folders, everything("all_albums"));
        let sorts = vec![
            (SortBy::Newest, everything("newest")),
            (SortBy::Oldest, everything("oldest")),
            (SortBy::Uploaded, everything("uploaded")),
            (SortBy::Largest, everything("largest")),
            (SortBy::Smallest, everything("smallest")),
            (SortBy::Name, everything("by_name")),
        ];
        let (a, b, c, d, e, f) = (view(), view(), view(), view(), view(), view());
        h_flex()
            .px(px(24.))
            .pt(px(8.))
            .pb(px(16.))
            .gap(px(8.))
            .flex_wrap()
            .child(div().w(px(280.)).max_w_full().child(search_field(&self.search)))
            .child({
                let (on, view) = (filter.favorites, view());
                let button = Button::new("only-favorites")
                    .icon(if on { IconName::StarFill } else { IconName::Star })
                    .label(t!("library.show_favorites").into_owned());
                (if on { button.primary() } else { button.ghost() }).on_click(move |_, window, cx| {
                    let show = if on { Show::Everything } else { Show::Favorites };
                    Self::filter_from(&view, window, cx, |f| show.apply(f));
                })
            })
            .child(filter_choice("show", &Show::of(&filter), shows, move |show: Show, window, cx| {
                Self::filter_from(&a, window, cx, |f| show.apply(f))
            }))
            .child(filter_choice("kind", &filter.kind, kinds, move |kind, window, cx| Self::filter_from(&b, window, cx, |f| f.kind = kind)))
            .child(filter_choice("year", &filter.year, years, move |year, window, cx| {
                Self::filter_from(&c, window, cx, |f| {
                    f.year = year;
                    f.month = f.month.filter(|_| year.is_some());
                });
            }))
            .when(filter.year.is_some(), |this| {
                this.child(filter_choice("month", &filter.month, months, move |month, window, cx| {
                    Self::filter_from(&d, window, cx, |f| f.month = month)
                }))
            })
            .child(filter_choice("album", &self.folder, albums, move |folder, window, cx| {
                let _ = e.update(cx, |this, cx| this.open_folder(folder, window, cx));
            }))
            .child(filter_choice("sort", &filter.sort, sorts, move |sort, window, cx| Self::filter_from(&f, window, cx, |f| f.sort = sort)))
    }

    fn open_folder(&mut self, folder: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let collections = inside(&self.folders, folder.as_deref());
        self.folder = folder;
        self.filter(window, cx, |f| f.collections = collections);
    }

    /// The way back and the folders inside the open one.
    fn folder_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let open = self.folders.iter().find(|folder| Some(&folder.path) == self.folder.as_ref())?;
        let inner: Vec<_> = self.folders.iter().filter(|folder| folder.parent() == Some(open.path.as_str())).collect();
        if inner.is_empty() && open.depth == 0 {
            return None;
        }
        let up = open.parent().map(str::to_owned);
        let back = Button::new("folder-up")
            .small()
            .ghost()
            .icon(IconName::ArrowLeft)
            .label(up.as_deref().map_or_else(|| t!("library.all_albums").into_owned(), last_name))
            .on_click(cx.listener(move |this, _, window, cx| this.open_folder(up.clone(), window, cx)));
        let inner = inner.into_iter().enumerate().map(|(index, folder)| {
            let path = folder.path.clone();
            Button::new(("folder", index))
                .small()
                .icon(IconName::Folder)
                .label(folder.name.clone())
                .on_click(cx.listener(move |this, _, window, cx| this.open_folder(Some(path.clone()), window, cx)))
        });
        // A course can have dozens of them.
        let bar = h_flex().flex_wrap().gap_x(px(8.)).gap_y(px(16.)).child(back).children(inner);
        Some(div().id("folder-bar").flex_none().max_h(px(160.)).overflow_y_scroll().px(px(24.)).py(px(8.)).mb(px(8.)).child(bar))
    }

    fn selection_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let catalog = self.catalog.read(cx);
        let (chosen, size) = (catalog.selected.len(), catalog.selected.values().sum());
        let (trashed, favorites) = (catalog.filter.trashed, catalog.filter.favorites);
        let off = chosen == 0 || self.busy;
        let count = if chosen == 0 {
            text::counted(&t!("library.total", n = text::count(catalog.total as u64), size = text::bytes(catalog.bytes)))
        } else {
            text::counted(&t!("library.selection", n = text::count(chosen as u64), size = text::bytes(size)))
        };
        let button = |name: &'static str| Button::new(name).small().ghost().disabled(off).label(text::dynamic("library", name));
        let view = cx.entity().downgrade();
        let more = Button::new("more-actions")
            .small()
            .ghost()
            .disabled(off)
            .icon(IconName::Ellipsis)
            .tooltip(t!("common.more").into_owned())
            .menu({
                let item = |name: &str, change: Change| {
                    let view = view.clone();
                    MaterialMenuItem::new(text::dynamic("library", name)).on_click(move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| this.change(change, window, cx));
                    })
                };
                let export = view.clone();
                let export = MaterialMenuItem::new(t!("library.export").into_owned()).on_click(move |_, window, cx| {
                    let _ = export.update(cx, |this, cx| this.export(window, cx));
                });
                [
                    vec![
                        if favorites { item("favorite", Change::Favorite(true)) } else { item("unfavorite", Change::Favorite(false)) },
                        item("unarchive", Change::Archive(false)),
                    ],
                    vec![export],
                ]
            });
        // Buttons answer a little outside what they show: lines stay apart.
        h_flex()
            .px(px(24.))
            .pb(px(8.))
            .gap_x(px(4.))
            .gap_y(px(16.))
            .flex_wrap()
            .child(div().pr(px(8.)).child(note(count, cx)))
            .child(
                Button::new("select-all")
                    .small()
                    .ghost()
                    .label(if chosen == 0 { t!("common.select_all") } else { t!("common.clear") }.into_owned())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.catalog.update(
                            cx,
                            |catalog, cx| if chosen == 0 { catalog.select_all(window, cx) } else { catalog.clear_selection(cx) },
                        );
                    })),
            )
            .child(button("download").on_click(cx.listener(|this, _, window, cx| this.download(window, cx))))
            .child(button("add_to_album").on_click(cx.listener(|this, _, window, cx| this.add_to_album(window, cx))))
            .child(
                button(if favorites { "unfavorite" } else { "favorite" })
                    .on_click(cx.listener(move |this, _, window, cx| this.change(Change::Favorite(!favorites), window, cx))),
            )
            .child(button("archive").on_click(cx.listener(|this, _, window, cx| this.change(Change::Archive(true), window, cx))))
            .when(!trashed, |this| this.child(button("trash").on_click(cx.listener(|this, _, window, cx| this.ask_trash(window, cx)))))
            .when(trashed, |this| {
                this.child(button("restore").on_click(cx.listener(|this, _, window, cx| this.change(Change::Restore, window, cx))))
            })
            .child(more)
    }
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(reading) = self.reload.begin() {
            self.load_groups(reading, window, cx);
        }
        self.catalog.update(cx, |catalog, cx| catalog.catch_up(window, cx));
        let view = cx.entity().downgrade();
        let layouts = [Layout::Grid, Layout::List, Layout::Table];
        let layout = Segments::new(
            "layout",
            vec![t!("library.grid").into_owned(), t!("library.list").into_owned(), t!("library.table").into_owned()],
            layouts.iter().position(|l| *l == self.layout).unwrap_or(0),
            move |index: usize, _, cx| {
                let layout = layouts[index];
                let _ = view.update(cx, |this, cx| {
                    this.layout = layout;
                    cx.notify();
                });
            },
        );
        let view = cx.entity().downgrade();
        let area = rest(window).child(self.items(cx)).on_prepaint(move |bounds, window, cx| {
            let view = view.clone();
            // Another number of columns fits: draw again with it.
            window.defer(cx, move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    if this.width != bounds.size.width {
                        this.width = bounds.size.width;
                        cx.notify();
                    }
                });
            });
        });
        let body = v_flex()
            .map(|this| if tight(window) { this.w_full() } else { this.size_full() })
            .child(self.filters(cx))
            .children(self.folder_bar(cx))
            .child(self.selection_bar(cx))
            .child(area);
        Page::filled(t!("nav.library"), body).action(layout)
    }
}

/// Everything known about one item.
struct Details {
    account: AccountId,
    item: MediaItem,
    catalog: Entity<Catalog>,
    caption: Entity<InputState>,
    saving: bool,
    marking: bool,
}

impl Details {
    fn new(account: AccountId, item: MediaItem, catalog: Entity<Catalog>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&catalog, |_, _, cx| cx.notify()).detach();
        let caption = item.caption.clone().unwrap_or_default();
        let caption = cx.new(|cx| InputState::new(window, cx).default_value(caption));
        cx.subscribe(&caption, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        Self { account, item, catalog, caption, saving: false, marking: false }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saving = true;
        cx.notify();
        let (account, item, caption) = (self.account.clone(), self.item.clone(), self.caption.read(cx).value().to_string());
        let saved = caption.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.set_caption(&account, &item, &caption).await },
            |this, result, window, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        this.item.caption = Some(saved).filter(|text| !text.is_empty());
                        window.push_notification(Notification::success(t!("library.caption_saved").into_owned()), cx);
                    }
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }
}

impl Render for Details {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let item = &self.item;
        let mut facts = vec![
            ("taken", text::capture_date(item.taken_at_ms, item.timezone_offset_s)),
            ("uploaded", text::date_time(item.uploaded_at_ms)),
            ("size", text::bytes(item.size_bytes)),
            ("quota", quota_text(item.quota)),
            ("quality", if item.is_original_quality { t!("library.original") } else { t!("library.compressed") }.into_owned()),
            ("dimensions", item.width.zip(item.height).map(|(w, h)| format!("{w} × {h}")).unwrap_or_default()),
            ("camera", camera(item)),
            ("place", item.latitude.zip(item.longitude).map(|(a, b)| format!("{a:.5}, {b:.5}")).unwrap_or_default()),
            ("sha1", item.content_sha1().map(|hash| hash.iter().map(|byte| format!("{byte:02x}")).collect()).unwrap_or_default()),
        ];
        facts.retain(|(_, value)| !value.is_empty());
        let facts = facts.into_iter().map(|(name, value)| {
            h_flex()
                .items_start()
                .gap(px(12.))
                .child(div().w(px(110.)).flex_shrink_0().text_color(cx.theme().muted_foreground).child(text::dynamic("column", name)))
                .child(div().flex_1().min_w_0().child(value))
        });
        let facts: Vec<_> = facts.collect();
        let unchanged = self.caption.read(cx).value().as_ref() == item.caption.as_deref().unwrap_or_default();
        v_flex()
            .gap(px(16.))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(240.))
                    .rounded(cx.theme().radius)
                    .overflow_hidden()
                    .bg(cx.theme().muted)
                    .child(Library::picture(self.catalog.read(cx), item, cx.theme().radius, cx)),
            )
            .child(
                v_flex().gap(px(8.)).child(t!("library.caption").into_owned()).child(text_field(&self.caption)).child(
                    h_flex()
                        .justify_between()
                        .child(
                            Button::new("save-caption")
                                .small()
                                .label(t!("common.save").into_owned())
                                .loading(self.saving)
                                .disabled(unchanged || self.saving)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                        .child(
                            Button::new("star-details")
                                .small()
                                .ghost()
                                .icon(if item.is_favorite { IconName::StarFill } else { IconName::Star })
                                .label(text::dynamic("library", if item.is_favorite { "unfavorite" } else { "favorite" }))
                                .loading(self.marking)
                                .disabled(self.marking)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.marking = true;
                                    let on = !this.item.is_favorite;
                                    set_favorite(
                                        this.account.clone(),
                                        this.item.clone(),
                                        on,
                                        window,
                                        cx,
                                        move |this: &mut Self, confirmed| {
                                            this.marking = false;
                                            this.item.is_favorite ^= confirmed;
                                        },
                                    );
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .child(v_flex().gap(px(8.)).text_size(px(14.)).children(facts))
    }
}

fn last_name(path: &str) -> String {
    path.rsplit(domain::FOLDER_SEPARATOR).next().unwrap_or(path).to_owned()
}
