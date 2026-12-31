use crate::grid::{Fit, Grid, Order, View, table};
use crate::material::Button;
use crate::pages::accounts::storage_modes;
use crate::pages::upload::mode_notice;
use crate::services;
use crate::session::session;
use crate::text;
use crate::widgets::{PAGE, Page, choice, empty, note, rest, setting, switch_setting, tight, toggle};
use domain::{AccountId, MediaItem, StorageMode};
use gpui_kit::assets::IconName;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, TableState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;

pub struct Replicate {
    source: AccountId,
    target: Option<AccountId>,
    mode: StorageMode,
    albums: bool,
    comparing: bool,
    compared: bool,
    missing: Entity<TableState<Grid<MediaItem>>>,
}

impl Replicate {
    pub fn new(source: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&session(cx), |_, _, cx| cx.notify()).detach();
        let column = |key: &'static str, width: f32| Column::new(key, text::dynamic("column", key)).width(px(width)).sortable();
        let view = View {
            columns: vec![column("name", 200.), column("size", 110.), column("kind", 100.), column("taken", 160.)],
            fit: Fit { wide: &[0], leave: &[2, 3, 1], stay: &[], named: &[] },
            key: |item: &MediaItem| item.media_key.clone(),
            text: |item, column| match column {
                0 => item.file_name.clone(),
                1 => text::bytes(item.size_bytes),
                2 => text::dynamic("kind", item.kind.as_str()),
                _ => text::capture_date(item.taken_at_ms, item.timezone_offset_s),
            },
            order: Some(|item, column| match column {
                0 => Order::Text(item.file_name.to_lowercase()),
                1 => Order::Number(item.size_bytes as i64),
                2 => Order::Text(item.kind.as_str().into()),
                _ => Order::Number(item.taken_at_ms),
            }),
            mark: None,
            draw: None,
        };
        let missing = Grid::new(view, t!("replicate.nothing_missing")).checkable().build(window, cx);
        Self { source, target: None, mode: StorageMode::Original, albums: true, comparing: false, compared: false, missing }
    }

    fn compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else { return };
        self.comparing = true;
        cx.notify();
        let source = self.source.clone();
        let asked = target.clone();
        services::run(
            window,
            cx,
            |hub| async move { hub.compare_accounts(&source, &target).await },
            move |this, result, window, cx| {
                this.comparing = false;
                match result {
                    Ok(plan) if this.target.as_ref() == Some(&asked) => {
                        this.compared = true;
                        this.missing.update(cx, |grid, cx| {
                            grid.delegate_mut().set_rows(plan.missing);
                            cx.notify();
                        });
                    }
                    Ok(_) => {}
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else { return };
        let items: Vec<_> = self.missing.read(cx).delegate().checked_rows().cloned().collect();
        let (source, mode, albums) = (self.source.clone(), self.mode, self.albums);
        services::read(
            window,
            cx,
            move |hub| hub.replicate(&source, &target, &items, mode, albums),
            |this, count, window, cx| {
                this.missing.update(cx, |grid, cx| {
                    grid.delegate_mut().check_where(|_| false);
                    cx.notify();
                });
                window.push_notification(Notification::success(text::counted(&t!("replicate.queued", n = text::count(count as u64)))), cx);
            },
        );
    }
}

impl Render for Replicate {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tight = tight(window);
        let session = session(cx);
        let state = session.read(cx);
        let others: Vec<_> =
            state.profiles.iter().filter(|p| p.id != self.source).map(|p| (Some(p.id.clone()), p.display_name.clone())).collect();
        let title = t!("nav.replicate");
        if others.is_empty() {
            return Page::filled(title, empty(IconName::UsersRound, t!("replicate.needs_two"), t!("replicate.needs_two_hint"), cx));
        }
        let hint = t!("replicate.hint", account = state.name_of(&self.source)).into_owned();
        let others = std::iter::once((None, t!("replicate.choose").into_owned())).chain(others).collect();
        let (a, b, c) = (cx.entity().downgrade(), cx.entity().downgrade(), cx.entity().downgrade());
        let target = choice("target", &self.target, others, move |target, _, cx| {
            let _ = a.update(cx, |this, cx| {
                // The comparison was with another account.
                (this.target, this.compared) = (target, false);
                this.missing.update(cx, |grid, _| grid.delegate_mut().set_rows(Vec::new()));
                cx.notify();
            });
        });
        let mode = choice("mode", &self.mode, storage_modes(), move |mode, _, cx| {
            let _ = b.update(cx, |this, cx| {
                this.mode = mode;
                cx.notify();
            });
        });
        let albums = toggle("with-albums", self.albums, move |on, _, cx| {
            let _ = c.update(cx, |this, cx| {
                this.albums = on;
                cx.notify();
            });
        });
        let rows = self.missing.read(cx).delegate();
        let (missing, size) = rows.rows().iter().fold((0, 0), |(n, sum), item| (n + 1, sum + item.size_bytes));
        let chosen = rows.checked_count();
        let options = v_flex()
            .max_w(PAGE)
            .mx(px(24.))
            .my(px(16.))
            .px(px(16.))
            .py(px(8.))
            .rounded(px(12.))
            .bg(cx.theme().group_box)
            .child(setting(t!("replicate.target"), "", target, cx))
            .child(setting(t!("accounts.mode"), "", mode, cx))
            .children(mode_notice(self.mode, cx))
            .child(switch_setting(t!("replicate.albums"), t!("replicate.albums_hint"), albums, cx));
        let result = if self.compared {
            let summary = text::counted(&t!(
                "replicate.missing",
                n = text::count(missing),
                size = text::bytes(size),
                chosen = text::count(chosen as u64)
            ));
            v_flex()
                .map(|this| if tight { this.w_full() } else { this.size_full() })
                .child(div().px(px(24.)).pb(px(8.)).child(note(summary, cx)))
                .child(rest(window).child(table(&self.missing, cx)))
                .into_any_element()
        } else {
            div().px(px(24.)).child(note(t!("replicate.compare_first"), cx)).into_any_element()
        };
        let body = if tight {
            v_flex().w_full().child(options).child(result)
        } else {
            v_flex().size_full().child(options).child(div().flex_1().min_h_0().child(result))
        };
        Page::filled(title, body)
            .hint(hint)
            .action(
                Button::new("compare")
                    .label(t!("replicate.compare").into_owned())
                    .loading(self.comparing)
                    .disabled(self.target.is_none())
                    .on_click(cx.listener(|this, _, window, cx| this.compare(window, cx))),
            )
            .action(
                Button::new("start-replicate")
                    .primary()
                    .label(t!("replicate.start").into_owned())
                    .disabled(chosen == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
            )
    }
}
