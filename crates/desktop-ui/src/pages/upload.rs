use crate::pages::accounts::storage_modes;
use crate::services;
use crate::session::session;
use crate::text;
use crate::widgets::{Page, Tone, a_folder, choice, note, notice, pick, section, setting, some_files};
use domain::{AccountId, StorageMode};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::path::PathBuf;

const SHOWN: usize = 200;

pub struct Upload {
    paths: Vec<PathBuf>,
    accounts: Vec<AccountId>,
    mode: StorageMode,
    album: Entity<InputState>,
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
        let album = cx.new(|cx| InputState::new(window, cx).placeholder(t!("upload.album_placeholder").into_owned()));
        Self { paths: Vec::new(), accounts: vec![account], mode: StorageMode::Original, album, starting: false }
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
        let (paths, accounts, mode) = (self.paths.clone(), self.accounts.clone(), self.mode);
        let album = Some(self.album.read(cx).value().to_string()).filter(|title| !title.trim().is_empty());
        self.starting = true;
        cx.notify();
        services::run(
            window,
            cx,
            move |hub| async move { hub.upload(paths, &accounts, mode, album).await },
            |this, result, window, cx| {
                this.starting = false;
                match result {
                    Ok(0) => window.push_notification(Notification::warning(t!("upload.nothing").into_owned()), cx),
                    Ok(count) => {
                        this.paths.clear();
                        window
                            .push_notification(Notification::success(t!("upload.queued", n = text::count(count as u64)).into_owned()), cx);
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
            .py_8()
            .gap_3()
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
                    .gap_2()
                    .child(Button::new("add-files").label(t!("upload.add_files").into_owned()).on_click(cx.listener(|_, _, window, cx| {
                        pick(some_files(), window, cx, |this, paths, _, cx| this.add(paths, cx));
                    })))
                    .child(Button::new("add-folder").label(t!("upload.add_folder").into_owned()).on_click(cx.listener(
                        |_, _, window, cx| {
                            pick(a_folder(), window, cx, |this, paths, _, cx| this.add(paths, cx));
                        },
                    ))),
            )
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.paths.iter().take(SHOWN).enumerate().map(|(index, path)| {
            h_flex()
                .gap_2()
                .child(Icon::new(if path.is_dir() { IconName::Folder } else { IconName::File }).small())
                .child(div().flex_1().min_w_0().truncate().child(path.display().to_string()))
                .child(
                    Button::new(("remove-path", index))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(IconName::X))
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
            .gap_1()
            .child(h_flex().justify_between().child(note(t!("upload.chosen", n = text::count(self.paths.len() as u64)), cx)).child(clear))
            .children(rows)
            .when(more > 0, |this| this.child(note(t!("upload.more", n = text::count(more as u64)), cx)))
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
            Checkbox::new(ElementId::Name(format!("to-{}", id.as_str()).into()))
                .label(profile.display_name.clone())
                .checked(self.accounts.contains(&id))
                .disabled(profile.needs_sign_in)
                .on_change(cx.listener(move |this, on: &bool, _, cx| {
                    this.accounts.retain(|account| *account != id);
                    if *on {
                        this.accounts.push(id.clone());
                    }
                    cx.notify();
                }))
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
        let options = section(t!("upload.options"))
            .gap_0()
            .child(setting(t!("upload.accounts"), t!("upload.accounts_hint"), v_flex().gap_1().children(boxes), cx))
            .child(setting(t!("accounts.mode"), "", mode, cx))
            .children(mode_notice(self.mode, cx))
            .child(setting(t!("upload.album"), t!("upload.album_hint"), div().w(px(260.)).child(Input::new(&self.album)), cx));
        let body = v_flex()
            .max_w(px(820.))
            .gap_6()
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
