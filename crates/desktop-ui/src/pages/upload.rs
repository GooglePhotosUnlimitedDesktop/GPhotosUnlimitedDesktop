use crate::material::{Button, checkbox, text_field};
use crate::pages::accounts::storage_modes;
use crate::services;
use crate::session::session;
use crate::text;
use crate::widgets::{PAGE, Page, Tone, card, choice, note, notice, pick, setting, some_files, some_folders};
use application::UploadOptions;
use domain::{AccountId, AlbumChoice, StorageMode, UploadOrder};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::path::PathBuf;

const SHOWN: usize = 200;

pub struct Upload {
    paths: Vec<PathBuf>,
    accounts: Vec<AccountId>,
    mode: StorageMode,
    placement: Entity<Placement>,
    starting: bool,
}

impl Upload {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = account.clone();
        services::read(
            window,
            cx,
            move |hub| hub.account_settings(&own),
            |this, settings, _, cx| {
                this.mode = settings.storage_mode;
                cx.notify();
            },
        );
        cx.observe(&session(cx), |_, _, cx| cx.notify()).detach();
        let placement = cx.new(|cx| Placement::new(AlbumChoice::None, None, window, cx));
        Self { paths: Vec::new(), accounts: vec![account], mode: StorageMode::Original, placement, starting: false }
    }

    fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            if !self.paths.contains(&path) {
                self.paths.push(path);
            }
        }
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (paths, accounts) = (self.paths.clone(), self.accounts.clone());
        let placement = self.placement.read(cx);
        let options = UploadOptions { mode: self.mode, album: placement.album(cx), order: placement.order() };
        let sent = paths.clone();
        self.starting = true;
        cx.notify();
        services::run(
            window,
            cx,
            move |hub| async move { hub.upload(paths, &accounts, &options).await },
            move |this, result, window, cx| {
                this.starting = false;
                match result {
                    Ok(0) => window.push_notification(Notification::warning(t!("upload.nothing").into_owned()), cx),
                    Ok(count) => {
                        // More may have been added meanwhile.
                        this.paths.retain(|path| !sent.contains(path));
                        window.push_notification(
                            Notification::success(text::counted(&t!("upload.queued", n = text::count(count as u64)))),
                            cx,
                        );
                    }
                    Err(error) => services::show_error(&error, window, cx),
                }
                cx.notify();
            },
        );
    }

    fn drop_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (border, over) = (cx.theme().border, cx.theme().drop_target);
        let accent = cx.theme().drag_border;
        v_flex()
            .id("drop-area")
            .w_full()
            .py(px(32.))
            .gap(px(12.))
            .items_center()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_dashed()
            .border_color(border)
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(over).border_color(accent))
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| this.add(dropped.paths().to_vec(), cx)))
            .child(Icon::new(IconName::Upload).large().text_color(cx.theme().muted_foreground))
            .child(div().font_medium().child(t!("upload.drop").into_owned()))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_x(px(8.))
                    .gap_y(px(16.))
                    .child(Button::new("add-files").label(t!("upload.add_files").into_owned()).on_click(cx.listener(|_, _, window, cx| {
                        pick(some_files(), window, cx, |this, paths, _, cx| this.add(paths, cx));
                    })))
                    .child(Button::new("add-folder").label(t!("upload.add_folder").into_owned()).on_click(cx.listener(
                        |_, _, window, cx| {
                            pick(some_folders(), window, cx, |this, paths, _, cx| this.add(paths, cx));
                        },
                    ))),
            )
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.paths.iter().take(SHOWN).enumerate().map(|(index, path)| {
            h_flex()
                .gap(px(8.))
                .child(Icon::new(if path.is_dir() { IconName::Folder } else { IconName::File }).small())
                .child(div().flex_1().min_w_0().truncate().child(path.display().to_string()))
                .child(
                    Button::new(("remove-path", index))
                        .ghost()
                        .small()
                        .icon(IconName::X)
                        .tooltip(t!("common.remove").into_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if index < this.paths.len() {
                                this.paths.remove(index);
                            }
                            cx.notify();
                        })),
                )
        });
        let rows: Vec<_> = rows.collect();
        let clear =
            Button::new("clear-paths").ghost().small().label(t!("common.clear").into_owned()).on_click(cx.listener(|this, _, _, cx| {
                this.paths.clear();
                cx.notify();
            }));
        let more = self.paths.len().saturating_sub(SHOWN);
        v_flex()
            .gap(px(4.))
            .child(
                h_flex()
                    .justify_between()
                    .child(note(text::counted(&t!("upload.chosen", n = text::count(self.paths.len() as u64))), cx))
                    .child(clear),
            )
            .children(rows)
            .when(more > 0, |this| this.child(note(t!("upload.more", n = text::count(more as u64)), cx)))
    }
}

/// The album and the order of uploads, the same for one upload and for backup.
pub struct Placement {
    album: AlbumChoice,
    title: Entity<InputState>,
    order: Option<UploadOrder>,
}

impl Placement {
    pub fn new(album: AlbumChoice, order: Option<UploadOrder>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (album, title) = match album {
            AlbumChoice::Named(title) => (AlbumChoice::Named(String::new()), title),
            other => (other, String::new()),
        };
        let placeholder = t!("upload.album_placeholder").into_owned();
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(title));
        Self { album, title, order }
    }

    pub fn album(&self, cx: &App) -> AlbumChoice {
        match &self.album {
            AlbumChoice::Named(_) => AlbumChoice::Named(self.title.read(cx).value().trim().to_owned()),
            other => other.clone(),
        }
    }

    pub fn order(&self) -> Option<UploadOrder> {
        self.order
    }
}

impl Render for Placement {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (a, b) = (cx.entity().downgrade(), cx.entity().downgrade());
        let albums = vec![
            (AlbumChoice::None, t!("upload.album_none").into_owned()),
            (AlbumChoice::Folder, t!("upload.album_folder").into_owned()),
            (AlbumChoice::Path, t!("upload.album_path").into_owned()),
            (AlbumChoice::Named(String::new()), t!("upload.album_named").into_owned()),
        ];
        let orders = vec![
            (None, t!("upload.order_none").into_owned()),
            (Some(UploadOrder::Name), t!("upload.order_name").into_owned()),
            (Some(UploadOrder::OldestFirst), t!("upload.order_oldest").into_owned()),
        ];
        let named = matches!(self.album, AlbumChoice::Named(_));
        let hint = match &self.album {
            AlbumChoice::Path => t!("upload.album_path_hint"),
            _ => t!("upload.album_hint"),
        };
        let album = v_flex()
            .items_end()
            .gap(px(8.))
            .child(choice("album-choice", &self.album, albums, move |album, _, cx| {
                let _ = a.update(cx, |this, cx| {
                    this.album = album;
                    cx.notify();
                });
            }))
            .when(named, |this| this.child(div().w(px(260.)).max_w_full().child(text_field(&self.title))));
        let order = choice("upload-order", &self.order, orders, move |order, _, cx| {
            let _ = b.update(cx, |this, cx| {
                this.order = order;
                cx.notify();
            });
        });
        let order_hint = if self.order.is_some() { t!("upload.order_on_hint") } else { t!("upload.order_hint") };
        v_flex().child(setting(t!("upload.album"), hint, album, cx)).child(setting(t!("upload.order"), order_hint, order, cx))
    }
}

/// What a storage mode means, when it needs an explanation.
pub fn mode_notice(mode: StorageMode, cx: &App) -> Option<AnyElement> {
    if mode != StorageMode::OriginalUnmetered {
        return None;
    }
    let enabled = session(cx).read(cx).settings.experimental_enabled;
    let text = if enabled { t!("mode.unmetered_notice") } else { t!("mode.unmetered_disabled") };
    Some(notice(Tone::Warning, text, cx).into_any_element())
}

impl Render for Upload {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let profiles = session(cx).read(cx).profiles.clone();
        self.accounts.retain(|account| profiles.iter().any(|p| p.id == *account));
        let boxes = profiles.iter().map(|profile| {
            let id = profile.id.clone();
            let key = ElementId::Name(format!("to-{}", id.as_str()).into());
            let on = self.accounts.contains(&id);
            let change = cx.listener(move |this, on: &bool, _, cx| {
                this.accounts.retain(|account| *account != id);
                if *on {
                    this.accounts.push(id.clone());
                }
                cx.notify();
            });
            checkbox(key, on, profile.display_name.clone(), change).show_label(true).disabled(profile.needs_sign_in && !on)
        });
        let boxes: Vec<_> = boxes.collect();
        let view = cx.entity().downgrade();
        let mode = choice("mode", &self.mode, storage_modes(), move |mode, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.mode = mode;
                cx.notify();
            });
        });
        let ready = !self.paths.is_empty() && !self.accounts.is_empty() && !self.starting;
        let options = card(t!("upload.options"), cx)
            .gap_0()
            .child(setting(t!("upload.accounts"), t!("upload.accounts_hint"), v_flex().gap(px(4.)).children(boxes), cx))
            .child(setting(t!("accounts.mode"), "", mode, cx))
            .children(mode_notice(self.mode, cx))
            .child(self.placement.clone());
        let body = v_flex()
            .max_w(PAGE)
            .gap(px(24.))
            .child(self.drop_area(cx))
            .when(!self.paths.is_empty(), |this| this.child(self.list(cx)))
            .child(options)
            .child(note(t!("upload.kept"), cx));
        Page::scrolling(t!("nav.upload"), body).action(
            Button::new("start-upload")
                .primary()
                .label(t!("upload.start").into_owned())
                .loading(self.starting)
                .disabled(!ready)
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
        )
    }
}
