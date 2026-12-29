//! A virtualized table of any kind of row, with sorting and check boxes.

use crate::material::{checkbox, row_cell, row_checkbox};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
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
type Drawn<R> = fn(&R, usize, &mut Window, &mut App) -> Option<AnyElement>;

/// How rows of one kind are shown. `usize` is the column, without the boxes.
pub struct View<R> {
    pub columns: Vec<Column>,
    pub key: fn(&R) -> String,
    pub text: fn(&R, usize) -> String,
    pub order: fn(&R, usize) -> Order,
    /// Draws a cell that is more than text.
    pub draw: Option<Drawn<R>>,
}

pub struct Grid<R> {
    view: View<R>,
    rows: Vec<R>,
    empty: SharedString,
    checked: Option<HashSet<String>>,
    menu: Option<Menu<R>>,
    sort: Option<(usize, ColumnSort)>,
}

impl<R: 'static> Grid<R> {
    pub fn new(view: View<R>, empty: impl Into<SharedString>) -> Self {
        Self { view, rows: Vec::new(), empty: empty.into(), checked: None, menu: None, sort: None }
    }

    /// Adds a column of check boxes.
    pub fn checkable(mut self) -> Self {
        self.checked = Some(HashSet::new());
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
        let Some((column, sort)) = self.sort else { return };
        let order = self.view.order;
        self.rows.sort_by_cached_key(|row| order(row, column));
        if sort == ColumnSort::Descending {
            self.rows.reverse();
        }
    }

    fn data_column(&self, column: usize) -> Option<usize> {
        if self.checked.is_some() { column.checked_sub(1) } else { Some(column) }
    }
}

/// Draws the table over the whole area it is given.
pub fn table<R: 'static>(state: &Entity<TableState<Grid<R>>>) -> impl IntoElement {
    DataTable::new(state).bordered(false).stripe(false)
}

impl<R: 'static> TableDelegate for Grid<R> {
    fn columns_count(&self, _: &App) -> usize {
        self.view.columns.len() + usize::from(self.checked.is_some())
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, column: usize, _: &App) -> Column {
        match self.data_column(column) {
            Some(column) => self.view.columns[column].clone(),
            None => Column::new("check", "").width(px(40.)).resizable(false).selectable(false),
        }
    }

    fn render_th(&mut self, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if let Some(column) = self.data_column(column) {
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
        if let Some(column) = self.data_column(column) {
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
        row_checkbox(checkbox(id, on, (self.view.text)(item, 0), toggle)).into_any_element()
    }

    fn cell_text(&self, row: usize, column: usize, _: &App) -> String {
        self.data_column(column).and_then(|column| Some((self.view.text)(self.rows.get(row)?, column))).unwrap_or_default()
    }

    fn cell_label(&self, row: usize, column: usize, cx: &App) -> Option<SharedString> {
        Some(self.cell_text(row, column, cx).into())
    }

    fn perform_sort(&mut self, column: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.sort = self.data_column(column).filter(|_| sort != ColumnSort::Default).map(|column| (column, sort));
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
