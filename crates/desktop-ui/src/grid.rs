//! A virtualized table of any kind of row, with sorting and check boxes.

use crate::material::{checkbox, row_cell, row_checkbox};
use crate::widgets::Tone;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, ElementExt as _, Icon, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::collections::HashSet;
use std::rc::Rc;

/// What a column sorts by.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Order {
    Number(i64),
    Text(String),
}

type Menu<R> = Rc<dyn Fn(&R, PopupMenu, &mut Window, &mut App) -> PopupMenu>;
/// The column that says how a row is doing, and how.
type Mark<R> = fn(&R) -> (usize, Tone);
type Drawn<R> = fn(&R, usize, &mut Window, &mut App) -> Option<AnyElement>;

/// How the columns share the width of the table. The first one always stays.
#[derive(Clone, Copy, Default)]
pub struct Fit {
    /// Take the width that the others leave. Theirs is the least they need.
    pub wide: &'static [usize],
    /// Move below the name when there is no room, the first of these first.
    pub leave: &'static [usize],
    /// Stay in a slim table, where all others stand below the name.
    pub stay: &'static [usize],
    /// Say what they are when they stand below the name.
    pub named: &'static [usize],
}

/// The columns of a table and which of them have room.
pub struct Columns {
    all: Vec<Column>,
    fit: Fit,
    boxes: bool,
    shown: Vec<usize>,
    width: Pixels,
}

const BOX: Pixels = px(40.);
const TEXT: Pixels = px(14.);
/// Below this the details of a row need a second line.
const SLIM: Pixels = px(560.);

impl Columns {
    pub fn new(all: Vec<Column>, fit: Fit, boxes: bool) -> Self {
        Self { shown: (0..all.len()).collect(), all, fit, boxes, width: Pixels::ZERO }
    }

    pub fn count(&self) -> usize {
        self.shown.len() + usize::from(self.boxes)
    }

    /// Which of all columns stands at a place, `None` for the boxes.
    pub fn at(&self, place: usize) -> Option<usize> {
        let place = if self.boxes { place.checked_sub(1)? } else { place };
        self.shown.get(place).copied()
    }

    pub fn column(&self, place: usize) -> Column {
        let column = match self.at(place) {
            Some(column) => self.all[column].clone(),
            None => Column::new("check", "").width(BOX).resizable(false).selectable(false),
        };
        // The table has its own for rows of a known size only.
        // The area of a box is wider than its column: only the box itself fits.
        let (left, right) = if self.at(place).is_some() { (px(12.), px(12.)) } else { (px(4.), px(0.)) };
        column.paddings(Edges { top: px(8.), bottom: px(8.), left, right })
    }

    pub fn fills(&self, place: usize) -> bool {
        self.at(place).is_some_and(|column| self.fit.wide.contains(&column))
    }

    /// Chooses the columns for a width. Returns whether they changed.
    fn choose(&mut self, width: Pixels, window: &Window) -> bool {
        if width == self.width {
            return false;
        }
        if self.width == Pixels::ZERO {
            self.widen_to_titles(window);
        }
        self.width = width;
        let mut shown: Vec<_> = (0..self.all.len()).collect();
        let boxes = if self.boxes { BOX } else { Pixels::ZERO };
        for leaving in self.fit.leave {
            if shown.iter().map(|column| self.all[*column].width).fold(boxes, |sum, width| sum + width) <= width {
                break;
            }
            shown.retain(|column| column != leaving);
        }
        // As the lists of a phone: one column, with all the rest below the name.
        if width < SLIM && shown.len() < self.all.len() {
            shown.retain(|column| *column == 0 || self.fit.stay.contains(column));
        }
        let changed = shown != self.shown;
        self.shown = shown;
        changed
    }

    /// A title is never cut, in any language.
    fn widen_to_titles(&mut self, window: &Window) {
        let style = window.text_style();
        for column in &mut self.all {
            let run = style.to_run(column.name.len());
            let title = window.text_system().shape_line(column.name.clone(), TEXT, &[run], None).width();
            // Beside it are the paddings and the arrows of the order.
            column.width = column.width.max(title.ceil() + px(44.));
        }
        for wide in self.fit.wide {
            self.all[*wide].min_width = self.all[*wide].width;
        }
    }

    /// What a row has for its text, between the paddings.
    pub fn text_height(&self) -> Pixels {
        self.row_height() - px(16.)
    }

    pub fn row_height(&self) -> Pixels {
        match (self.shown.len() == self.all.len(), self.width < SLIM) {
            (true, _) => px(40.),
            (false, false) => px(56.),
            (false, true) => px(76.),
        }
    }

    /// The name of a row and, below it, what the missing columns would say.
    pub fn name_cell(&self, name: String, mark: Option<(usize, Tone)>, text: impl Fn(usize) -> String, cx: &App) -> Div {
        if self.shown.len() == self.all.len() {
            return row_cell(div().truncate().child(name));
        }
        let missing = (0..self.all.len()).filter(|column| !self.shown.contains(column));
        let details: Vec<_> = missing
            .filter_map(|column| {
                let text = Some(text(column)).filter(|text| !text.is_empty())?;
                Some(if self.fit.named.contains(&column) { format!("{}: {text}", self.all[column].name) } else { text })
            })
            .collect();
        let lines = if self.width < SLIM { 2 } else { 1 };
        // The mark of a missing column goes before the name.
        let mark = mark.filter(|(column, tone)| *tone != Tone::Plain && !self.shown.contains(column));
        let mark = mark.map(|(_, tone)| Icon::new(tone.icon()).small().text_color(tone.color(cx)));
        div()
            .w_full()
            .child(h_flex().gap(px(4.)).children(mark).child(div().flex_1().min_w_0().truncate().line_height(px(22.)).child(name)))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_normal()
                    .line_clamp(lines)
                    .text_ellipsis()
                    .child(details.join(" · ")),
            )
    }
}

/// A table that shows as many columns as there is room for.
pub trait Adapts: TableDelegate {
    fn columns(&self) -> &Columns;
    fn columns_mut(&mut self) -> &mut Columns;
}

/// How rows of one kind are shown. `usize` is the column, without the boxes.
pub struct View<R> {
    pub columns: Vec<Column>,
    pub fit: Fit,
    pub key: fn(&R) -> String,
    pub text: fn(&R, usize) -> String,
    /// `None` when the rows already come in the order of [`Grid::sort`].
    pub order: Option<fn(&R, usize) -> Order>,
    /// The column that says how the row is doing, and how.
    pub mark: Option<Mark<R>>,
    /// Draws a cell that is more than text.
    pub draw: Option<Drawn<R>>,
}

pub struct Grid<R> {
    view: View<R>,
    columns: Columns,
    rows: Vec<R>,
    empty: SharedString,
    checked: Option<HashSet<String>>,
    menu: Option<Menu<R>>,
    sort: Option<(usize, ColumnSort)>,
}

impl<R: 'static> Grid<R> {
    pub fn new(view: View<R>, empty: impl Into<SharedString>) -> Self {
        let columns = Columns::new(view.columns.clone(), view.fit, false);
        Self { view, columns, rows: Vec::new(), empty: empty.into(), checked: None, menu: None, sort: None }
    }

    /// Adds a column of check boxes.
    pub fn checkable(mut self) -> Self {
        self.checked = Some(HashSet::new());
        self.columns.boxes = true;
        self
    }

    pub fn menu(mut self, menu: impl Fn(&R, PopupMenu, &mut Window, &mut App) -> PopupMenu + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    pub fn build<V: 'static>(self, window: &mut Window, cx: &mut Context<V>) -> Entity<TableState<Self>> {
        let state = cx.new(|cx| TableState::new(self, window, cx).col_selectable(false).col_movable(false));
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        state
    }

    /// The column that was chosen to sort by, and whether the last comes first.
    pub fn sort(&self) -> Option<(usize, bool)> {
        self.sort.map(|(column, sort)| (column, sort == ColumnSort::Descending))
    }

    pub fn rows(&self) -> &[R] {
        &self.rows
    }

    /// Changes rows in place, without sorting them again.
    pub fn update_rows(&mut self, change: impl FnMut(&mut R)) {
        self.rows.iter_mut().for_each(change);
    }

    /// Replaces the rows, keeping the order and the checks that still apply.
    pub fn set_rows(&mut self, rows: Vec<R>) {
        self.rows = rows;
        self.sort_rows();
        if let Some(checked) = self.checked.as_mut().filter(|checked| !checked.is_empty()) {
            let present: HashSet<_> = self.rows.iter().map(self.view.key).collect();
            checked.retain(|key| present.contains(key));
        }
    }

    pub fn checked_rows(&self) -> impl Iterator<Item = &R> {
        let checked = self.checked.as_ref();
        self.rows.iter().filter(move |row| checked.is_some_and(|checked| checked.contains(&(self.view.key)(row))))
    }

    pub fn checked_count(&self) -> usize {
        self.checked.as_ref().map_or(0, HashSet::len)
    }

    pub fn check_where(&mut self, wanted: impl Fn(&R) -> bool) {
        self.checked = Some(self.rows.iter().filter(|row| wanted(row)).map(self.view.key).collect());
    }

    pub fn set_checked(&mut self, key: String, on: bool) {
        if let Some(checked) = &mut self.checked {
            if on {
                checked.insert(key);
            } else {
                checked.remove(&key);
            }
        }
    }

    fn sort_rows(&mut self) {
        let (Some((column, sort)), Some(order)) = (self.sort, self.view.order) else { return };
        self.rows.sort_by_cached_key(|row| order(row, column));
        if sort == ColumnSort::Descending {
            self.rows.reverse();
        }
    }
}

/// Draws the table over the whole area it is given.
pub fn table<D: Adapts>(state: &Entity<TableState<D>>, cx: &App) -> impl IntoElement + use<D> {
    let height = state.read(cx).delegate().columns().row_height();
    let table = DataTable::new(state).bordered(false).stripe(false).with_size(height).header_row_height(px(40.));
    let state = state.downgrade();
    div().size_full().text_size(TEXT).child(table).on_prepaint(move |bounds, window, cx| {
        let width = bounds.size.width;
        if state.upgrade().is_none_or(|state| state.read(cx).delegate().columns().width == width) {
            return;
        }
        let state = state.clone();
        // Other columns fit: draw again with them.
        window.defer(cx, move |window, cx| {
            let _ = state.update(cx, |state, cx| {
                let first = state.delegate().columns().width == Pixels::ZERO;
                if state.delegate_mut().columns_mut().choose(width, window) || first {
                    state.refresh(cx);
                }
                cx.notify();
            });
        });
    })
}

impl<R: 'static> Adapts for Grid<R> {
    fn columns(&self) -> &Columns {
        &self.columns
    }

    fn columns_mut(&mut self) -> &mut Columns {
        &mut self.columns
    }
}

impl<R: 'static> TableDelegate for Grid<R> {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.count()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        let shown = self.columns.column(column);
        match self.sort {
            // Other columns came or went, the order stays.
            Some((sorted, sort)) if self.columns.at(column) == Some(sorted) => shown.sort(sort),
            _ => shown,
        }
    }

    fn fill_column(&self, column: usize, _: &App) -> bool {
        self.columns.fills(column)
    }

    fn render_th(&mut self, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if let Some(column) = self.columns.at(column) {
            return self.view.columns[column].name.clone().into_any_element();
        }
        let all = !self.rows.is_empty() && self.checked_count() == self.rows.len();
        let toggle = cx.listener(|state, on: &bool, _, cx| {
            let on = *on;
            state.delegate_mut().check_where(|_| on);
            cx.notify();
        });
        checkbox("check-all", all, t!("common.select_all").into_owned(), toggle).into_any_element()
    }

    fn render_td(&mut self, row: usize, column: usize, window: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(item) = self.rows.get(row) else { return Empty.into_any_element() };
        if let Some(column) = self.columns.at(column) {
            if column == 0 {
                return self
                    .columns
                    .name_cell(
                        (self.view.text)(item, 0),
                        self.view.mark.map(|mark| mark(item)),
                        |column| (self.view.text)(item, column),
                        cx,
                    )
                    .into_any_element();
            }
            let drawn = self.view.draw.and_then(|draw| draw(item, column, window, cx));
            let drawn = drawn.unwrap_or_else(|| div().truncate().child((self.view.text)(item, column)).into_any_element());
            return row_cell(drawn).into_any_element();
        }
        let key = (self.view.key)(item);
        let on = self.checked.as_ref().is_some_and(|checked| checked.contains(&key));
        let id = ElementId::Name(format!("check-{key}").into());
        let toggle = cx.listener(move |state, on: &bool, _, cx| {
            state.delegate_mut().set_checked(key.clone(), *on);
            cx.notify();
        });
        row_checkbox(checkbox(id, on, (self.view.text)(item, 0), toggle), self.columns.text_height()).into_any_element()
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.columns.at(column).and_then(|column| Some((self.view.text)(self.rows.get(row)?, column))).unwrap_or_default()
    }

    fn cell_label(&self, row: usize, column: usize, cx: &App) -> Option<SharedString> {
        Some(self.cell_text(row, column, cx).into())
    }

    fn perform_sort(&mut self, column: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.sort = self.columns.at(column).filter(|_| sort != ColumnSort::Default).map(|column| (column, sort));
        self.sort_rows();
        cx.notify();
    }

    fn context_menu(&mut self, row: usize, menu: PopupMenu, window: &mut Window, cx: &mut Context<TableState<Self>>) -> PopupMenu {
        match (&self.menu, self.rows.get(row)) {
            (Some(build), Some(item)) => build.clone()(item, menu, window, cx),
            _ => menu,
        }
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let hint = (!self.empty.is_empty()).then(|| self.empty.clone());
        h_flex()
            .size_full()
            .justify_center()
            .p(px(24.))
            .text_color(cx.theme().muted_foreground)
            .when_some(hint, |this, hint| this.child(hint))
    }
}
