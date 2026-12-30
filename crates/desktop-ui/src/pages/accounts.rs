use crate::field::Field;
use crate::material::{Button, list, text_field};
use crate::pages::settings::{LimitsForm, size_field};
use crate::services;
use crate::session::{Changed, session};
use crate::text;
use crate::widgets::{PAGE, Page, Question, Tone, ask, choice, note, notice, section, setting, status, switch_setting, toggle};
use application::HubError;
use domain::{AccountId, AccountSettings, Profile, StorageMode};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::rc::Rc;

/// Where Google shows the sign-in whose cookie the user pastes.
const SIGN_IN_PAGE: &str = "https://accounts.google.com/EmbeddedSetup";

pub fn storage_modes() -> Vec<(StorageMode, String)> {
    StorageMode::ALL.into_iter().map(|mode| (mode, mode_name(mode))).collect()
}

pub fn mode_name(mode: StorageMode) -> String {
    match mode {
        StorageMode::Original => t!("mode.original"),
        StorageMode::OriginalUnmetered => t!("mode.unmetered"),
        StorageMode::StorageSaver => t!("mode.saver"),
    }
    .into_owned()
}

/// The settings of the account that is open for editing.
struct Details {
    account: AccountId,
    settings: AccountSettings,
    name: Entity<Field>,
    limits: Option<Entity<LimitsForm>>,
    cache: Entity<Field>,
}

pub struct Accounts {
    token: Entity<InputState>,
    adding: bool,
    signing_in: bool,
    /// Waits for the user in the browser.
    in_browser: bool,
    /// The steps for doing it by hand are shown.
    by_hand: bool,
    details: Option<Details>,
}

impl Accounts {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = session(cx);
        cx.subscribe_in(&session, window, |this, _, change, window, cx| {
            if *change == Changed::Settings
                && let Some(account) = this.details.as_ref().map(|d| d.account.clone())
            {
                this.reload(account, window, cx);
            }
            cx.notify();
        })
        .detach();
        let token = cx.new(|cx| InputState::new(window, cx).placeholder(t!("accounts.token_placeholder").into_owned()).masked(true));
        cx.subscribe_in(&token, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && this.can_sign_in(cx) {
                this.sign_in(window, cx);
            }
            cx.notify();
        })
        .detach();
        Self { token, adding: session.read(cx).profiles.is_empty(), signing_in: false, in_browser: false, by_hand: false, details: None }
    }

    fn can_sign_in(&self, cx: &App) -> bool {
        !self.token.read(cx).value().trim().is_empty() && !self.signing_in
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.token.read(cx).value().to_string();
        // The secret does not stay in the field, whatever the outcome.
        self.token.update(cx, |state, cx| state.set_value("", window, cx));
        self.signing_in = true;
        cx.notify();
        services::run(
            window,
            cx,
            |hub| async move { hub.sign_in(&token).await },
            |this, result, window, cx| this.signed_in(result.map(Some), window, cx),
        );
    }

    fn signed_in(&mut self, result: Result<Option<Profile>, HubError>, window: &mut Window, cx: &mut Context<Self>) {
        (self.signing_in, self.in_browser) = (false, false);
        match result {
            Ok(Some(profile)) => {
                self.adding = false;
                let text = t!("accounts.added", name = profile.display_name).into_owned();
                window.push_notification(Notification::success(text), cx);
                window.activate_window();
            }
            Ok(None) => {}
            Err(error) => {
                // There is another way.
                self.by_hand = true;
                services::show_error(&error, window, cx);
            }
        }
        cx.notify();
    }

    fn sign_in_with_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.signing_in, self.in_browser) = (true, true);
        cx.notify();
        services::run(
            window,
            cx,
            |hub| async move { hub.sign_in_with_browser().await },
            |this, result, window, cx| this.signed_in(result, window, cx),
        );
    }

    fn reload(&mut self, account: AccountId, window: &mut Window, cx: &mut Context<Self>) {
        let id = account.clone();
        services::read(
            window,
            cx,
            move |hub| hub.account_settings(&id),
            |this, settings, window, cx| this.edit(account, settings, window, cx),
        );
    }

    fn edit(&mut self, account: AccountId, settings: AccountSettings, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.details.as_mut().filter(|d| d.account == account && d.limits.is_some() == settings.limits.is_some()) {
            // The fields already show what was just saved.
            open.settings = settings;
            return cx.notify();
        }
        let name = session(cx).read(cx).name_of(&account);
        let id = account.clone();
        let name = Field::new(name, t!("accounts.name"), window, cx, move |typed, window, cx| {
            let (id, name) = (id.clone(), typed.trim().to_owned());
            let shown = name.clone();
            services::act(cx, window, move |hub| hub.rename_account(&id, &name));
            (!shown.is_empty()).then_some(shown)
        });
        let id = account.clone();
        let limits = settings.limits.clone().map(|limits| {
            let store = Rc::new(move |change: Box<dyn FnOnce(&mut domain::TransferLimits) + Send>, window: &mut Window, cx: &mut App| {
                save(&id, window, cx, move |s| change(s.limits.get_or_insert_default()));
            });
            cx.new(|cx| LimitsForm::new(limits, store, window, cx))
        });
        let id = account.clone();
        let cache = size_field(settings.cache_limit_bytes, window, cx, move |size, window, cx| {
            save(&id, window, cx, move |s| s.cache_limit_bytes = size)
        });
        self.details = Some(Details { account, settings, name, limits, cache });
        cx.notify();
    }

    fn remove(profile: &Profile, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: t!("accounts.remove_title", name = profile.display_name).into_owned(),
            text: t!("accounts.remove_text").into_owned(),
            accept: t!("accounts.remove").into_owned(),
            danger: true,
        };
        let (view, account) = (cx.entity().downgrade(), profile.id.clone());
        ask(question, window, cx, move |window, cx| {
            let account = account.clone();
            let _ = view.update(cx, |this, cx| {
                this.details = None;
                services::run(
                    window,
                    cx,
                    |hub| async move { hub.remove_account(&account).await },
                    |_, result, window, cx| {
                        if let Err(error) = result {
                            services::show_error(&error, window, cx);
                        }
                    },
                );
            });
        });
    }

    fn sign_in_form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = self.can_sign_in(cx);
        let several = !session(cx).read(cx).profiles.is_empty();
        let view = cx.entity().downgrade();
        let busy = self.signing_in;
        let cancel = || {
            let view = view.clone();
            several.then(|| {
                Button::new("cancel-sign-in").ghost().label(t!("common.cancel").into_owned()).disabled(busy).on_click(
                    move |_, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.token.update(cx, |state, cx| state.set_value("", window, cx));
                            this.adding = false;
                            cx.notify();
                        });
                    },
                )
            })
        };
        section(t!("accounts.add"))
            .p(px(16.))
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(cx.theme().border)
            .child(notice(Tone::Warning, t!("accounts.risk"), cx))
            .child(note(t!("accounts.browser_hint"), cx))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        Button::new("browser-sign-in")
                            .primary()
                            .label(if self.in_browser { t!("accounts.browser_waiting") } else { t!("accounts.browser") }.into_owned())
                            .loading(self.in_browser)
                            .disabled(self.signing_in)
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in_with_browser(window, cx))),
                    )
                    .when(self.in_browser, |this| {
                        this.child(Button::new("stop-browser").ghost().label(t!("common.stop").into_owned()).on_click(|_, window, cx| {
                            services::act(cx, window, |hub| {
                                hub.stop_browser_sign_in();
                                Ok(())
                            })
                        }))
                    })
                    .child(
                        Button::new("by-hand")
                            .ghost()
                            .label(if self.by_hand { t!("accounts.by_hand_hide") } else { t!("accounts.by_hand") }.into_owned())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.by_hand = !this.by_hand;
                                cx.notify();
                            })),
                    )
                    .when(!self.by_hand, |this| this.children(cancel())),
            )
            .when(self.by_hand, |this| this.child(self.steps(ready, cancel(), cx)))
            .child(note(t!("accounts.stored_hint"), cx))
    }

    /// The same without a browser that can hand over the token.
    fn steps(&self, ready: bool, cancel: Option<Button>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let step = |number: usize, text: String| {
            h_flex()
                .items_start()
                .gap(px(8.))
                .child(div().w(px(18.)).flex_shrink_0().child(format!("{number}.")))
                .child(div().flex_1().min_w_0().child(text))
        };
        v_flex()
            .gap(px(12.))
            .child(step(1, t!("accounts.step_open").into_owned()))
            .child(h_flex().pl(px(26.)).child(
                Button::new("open-sign-in").label(t!("accounts.open_page").into_owned()).on_click(|_, _, cx| cx.open_url(SIGN_IN_PAGE)),
            ))
            .child(step(2, t!("accounts.step_agree").into_owned()))
            .child(step(3, t!("accounts.step_cookie").into_owned()))
            .child(step(4, t!("accounts.step_paste").into_owned()))
            .child(
                h_flex()
                    .flex_wrap()
                    .pl(px(26.))
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(140.)).child(text_field(&self.token)))
                    .children(cancel)
                    .child(
                        Button::new("sign-in")
                            .primary()
                            .label(t!("accounts.sign_in").into_owned())
                            .loading(self.signing_in)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx))),
                    ),
            )
    }

    fn details(&self, details: &Details, profile: &Profile, cx: &mut Context<Self>) -> impl IntoElement {
        let id = profile.id.clone();
        let mode = choice("storage-mode", &details.settings.storage_mode, storage_modes(), move |picked, window, cx| {
            save(&id, window, cx, move |s| s.storage_mode = picked);
        });
        let id = profile.id.clone();
        let own_limits = toggle("own-limits", details.limits.is_some(), move |on, window, cx| {
            save(&id, window, cx, move |s| s.limits = on.then(Default::default));
        });
        let remove = {
            let profile = profile.clone();
            Button::new("remove-account")
                .danger()
                .label(t!("accounts.remove").into_owned())
                .on_click(cx.listener(move |_, _, window, cx| Self::remove(&profile, window, cx)))
        };
        v_flex()
            .pt(px(12.))
            .child(setting(t!("accounts.name"), "", div().w(px(220.)).max_w_full().child(details.name.clone()), cx))
            .child(setting(t!("accounts.mode"), t!("accounts.mode_hint"), mode, cx))
            .child(setting(t!("accounts.cache"), t!("accounts.cache_hint"), div().w(px(140.)).child(details.cache.clone()), cx))
            .child(switch_setting(t!("accounts.own_limits"), t!("accounts.own_limits_hint"), own_limits, cx))
            .children(details.limits.clone())
            .child(setting(t!("accounts.remove"), t!("accounts.remove_hint"), remove, cx))
    }

    fn row(&self, profile: &Profile, cx: &mut Context<Self>) -> Div {
        let details = self.details.as_ref().filter(|d| d.account == profile.id);
        let id = |name: &str| ElementId::Name(format!("{name}-{}", profile.id.as_str()).into());
        let (edit, make_default) = (profile.id.clone(), profile.id.clone());
        let open = details.is_some();
        let actions = h_flex()
            .flex_wrap()
            .gap_x(px(8.))
            .gap_y(px(16.))
            .when(!profile.is_default, |this| {
                this.child(Button::new(id("default")).ghost().small().label(t!("accounts.make_default").into_owned()).on_click(
                    move |_, window, cx| {
                        let account = make_default.clone();
                        services::act(cx, window, move |hub| hub.set_default_account(&account));
                    },
                ))
            })
            .when(profile.needs_sign_in, |this| {
                this.child(Button::new(id("again")).primary().small().label(t!("accounts.sign_in_again").into_owned()).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.adding = true;
                        cx.notify();
                    }),
                ))
            })
            .child(
                Button::new(id("edit"))
                    .small()
                    .label(if open { t!("common.close") } else { t!("accounts.settings") }.into_owned())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.details.take_if(|d| d.account == edit).is_none() {
                            this.reload(edit.clone(), window, cx);
                        }
                        cx.notify();
                    })),
            );
        let title = h_flex()
            .gap(px(8.))
            .child(div().font_medium().child(profile.display_name.clone()))
            .when(profile.is_default, |this| this.child(Tag::secondary().small().child(t!("accounts.default").into_owned())));
        v_flex()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(16.))
                    .justify_between()
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(title)
                            .child(note(profile.email.clone(), cx))
                            .when(profile.needs_sign_in, |this| this.child(status(Tone::Problem, text::code("sign_in_required"), cx))),
                    )
                    .child(actions),
            )
            .children(details.map(|details| self.details(details, profile, cx).into_any_element()))
    }
}

fn save(account: &AccountId, window: &mut Window, cx: &mut App, change: impl FnOnce(&mut AccountSettings) + Send + 'static) {
    let account = account.clone();
    services::act(cx, window, move |hub| hub.update_account_settings(&account, change));
}

impl Render for Accounts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let profiles = session(cx).read(cx).profiles.clone();
        let rows: Vec<_> = profiles.iter().map(|profile| self.row(profile, cx)).collect();
        let form = self.adding.then(|| self.sign_in_form(cx).into_any_element());
        let body = v_flex().max_w(PAGE).gap(px(16.)).children(form).child(list(rows, cx));
        let add = Button::new("add-account").primary().label(t!("accounts.add").into_owned()).disabled(self.adding).on_click(cx.listener(
            |this, _, _, cx| {
                this.adding = true;
                cx.notify();
            },
        ));
        Page::scrolling(t!("nav.accounts"), body).hint(t!("accounts.hint")).action(add)
    }
}
