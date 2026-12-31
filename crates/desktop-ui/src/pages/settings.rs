use crate::background::{autostart, can_hide};
use crate::field::Field;
use crate::material::Button;
use crate::services;
use crate::session::{Changed, session};
use crate::sounds;
use crate::text;
use crate::updates::{self, VERSION};
use crate::widgets::{
    PAGE, Page, Question, Tone, a_folder, ask, card, choice, clean_cache, note, notice, pick, setting, switch_setting, toggle,
};
use application::HubError;
use domain::{Concurrency, GlobalSettings, Language, Sound, SpaceReserve, ThemeChoice, TransferLimits, parse_bytes};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rust_i18n::t;
use std::rc::Rc;

/// Saves one change of the global settings.
fn save(window: &mut Window, cx: &mut App, change: impl FnOnce(&mut GlobalSettings) + Send + 'static) {
    services::act(cx, window, move |hub| hub.update_settings(change));
}

/// A size such as "20 GB"; empty means no limit.
pub fn size_field(
    value: Option<u64>,
    window: &mut Window,
    cx: &mut App,
    store: impl Fn(Option<u64>, &mut Window, &mut App) + 'static,
) -> Entity<Field> {
    Field::new(text::optional_bytes(value), t!("settings.no_limit"), window, cx, move |typed, window, cx| match parse_bytes(typed) {
        Ok(size) => {
            store(size, window, cx);
            Some(text::optional_bytes(size))
        }
        Err(_) => {
            services::show_error(&HubError::Refused("invalid_size"), window, cx);
            None
        }
    })
}

/// A whole number inside a range.
pub fn number_field(
    value: u32,
    range: std::ops::RangeInclusive<u32>,
    window: &mut Window,
    cx: &mut App,
    store: impl Fn(u32, &mut Window, &mut App) + 'static,
) -> Entity<Field> {
    Field::new(value.to_string(), t!("settings.number"), window, cx, move |typed, window, cx| match typed.trim().parse() {
        Ok(number) if range.contains(&number) => {
            store(number, window, cx);
            Some(number.to_string())
        }
        _ => {
            services::show_error(&HubError::Refused("invalid_number"), window, cx);
            None
        }
    })
}

type StoreLimits = Rc<dyn Fn(Box<dyn FnOnce(&mut TransferLimits) + Send>, &mut Window, &mut App)>;

/// Simultaneous work and speed, for the application or one account.
pub struct LimitsForm {
    limits: TransferLimits,
    custom: [Entity<Field>; 3],
    speeds: [Entity<Field>; 2],
    store: StoreLimits,
}

type Lane = (&'static str, fn(&mut TransferLimits) -> &mut Concurrency);

const LANES: [Lane; 3] = [("uploads", |l| &mut l.uploads), ("downloads", |l| &mut l.downloads), ("operations", |l| &mut l.operations)];

impl LimitsForm {
    pub fn new(limits: TransferLimits, store: StoreLimits, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut read = limits.clone();
        let form = cx.entity().downgrade();
        let custom = LANES.map(|(_, lane)| {
            let value = if let Concurrency::Custom(n) = *lane(&mut read) { n } else { 4 };
            let form = form.clone();
            number_field(value, 1..=10_000, window, cx, move |number, window, cx| {
                let _ = form.update(cx, |this, cx| this.set(window, cx, move |limits| *lane(limits) = Concurrency::Custom(number)));
            })
        });
        let speed = |index: usize| -> fn(&mut TransferLimits) -> &mut Option<u64> {
            if index == 0 { |l| &mut l.upload_bytes_per_s } else { |l| &mut l.download_bytes_per_s }
        };
        let speeds = [0, 1].map(|index| {
            let (form, speed) = (form.clone(), speed(index));
            size_field(*speed(&mut read), window, cx, move |size, window, cx| {
                let _ = form.update(cx, |this, cx| this.set(window, cx, move |limits| *speed(limits) = size));
            })
        });
        Self { limits, custom, speeds, store }
    }

    fn set(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl Fn(&mut TransferLimits) + Send + 'static) {
        change(&mut self.limits);
        (self.store.clone())(Box::new(change), window, cx);
        cx.notify();
    }
}

impl Render for LimitsForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut limits = self.limits.clone();
        let form = cx.entity().downgrade();
        let lanes = LANES.iter().zip(&self.custom).map(|((name, lane), field)| {
            let (current, form, lane) = (*lane(&mut limits), form.clone(), *lane);
            let custom = if let Concurrency::Custom(n) = current { Concurrency::Custom(n) } else { Concurrency::Custom(4) };
            let options = vec![
                (Concurrency::Automatic, t!("settings.automatic").into_owned()),
                (custom, t!("settings.custom").into_owned()),
                (Concurrency::Unlimited, t!("settings.unlimited").into_owned()),
            ];
            let pick = choice(ElementId::Name(format!("lane-{name}").into()), &current, options, move |picked, window, cx| {
                let _ = form.update(cx, |this, cx| this.set(window, cx, move |limits| *lane(limits) = picked));
            });
            let control = h_flex()
                .gap(px(8.))
                .when(matches!(current, Concurrency::Custom(_)), |this| this.child(div().w(px(84.)).child(field.clone())))
                .child(pick);
            setting(text::dynamic("settings", name), text::dynamic("settings", &format!("{name}_hint")), control, cx)
        });
        let lanes: Vec<_> = lanes.collect();
        let speeds = ["upload_speed", "download_speed"].iter().zip(&self.speeds).map(|(name, field)| {
            setting(text::dynamic("settings", name), t!("settings.speed_hint"), div().w(px(140.)).child(field.clone()), cx)
        });
        let speeds: Vec<_> = speeds.collect();
        v_flex().children(lanes).children(speeds)
    }
}

pub struct Settings {
    limits: Entity<LimitsForm>,
    cache_limit: Entity<Field>,
    batch_limit: Entity<Field>,
    reserve: Entity<Field>,
    settle: Entity<Field>,
    validation: Entity<Field>,
    proxy: Entity<Field>,
    /// As the system says; `None` where it is not supported.
    autostart: Option<bool>,
}

impl Settings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = session(cx);
        cx.subscribe(&session, |_, _, change, cx| {
            if *change == Changed::Settings {
                cx.notify();
            }
        })
        .detach();
        let current = session.read(cx).settings.clone();
        let store: StoreLimits = Rc::new(|change, window, cx| save(window, cx, move |s| change(&mut s.limits)));
        let reserve = if let SpaceReserve::Custom(bytes) = current.free_space_reserve { Some(bytes) } else { None };
        Self {
            limits: cx.new(|cx| LimitsForm::new(current.limits.clone(), store, window, cx)),
            cache_limit: size_field(current.cache_limit_bytes, window, cx, |size, window, cx| {
                save(window, cx, move |s| s.cache_limit_bytes = size)
            }),
            batch_limit: size_field(current.batch_limit_bytes, window, cx, |size, window, cx| {
                save(window, cx, move |s| s.batch_limit_bytes = size)
            }),
            reserve: size_field(reserve, window, cx, |size, window, cx| {
                save(window, cx, move |s| s.free_space_reserve = size.map_or(SpaceReserve::Automatic, SpaceReserve::Custom));
            }),
            settle: number_field(current.settle_seconds, 30..=86_400, window, cx, |n, window, cx| {
                save(window, cx, move |s| s.settle_seconds = n)
            }),
            validation: number_field(current.validation_minutes, 5..=10_080, window, cx, |n, window, cx| {
                save(window, cx, move |s| s.validation_minutes = n);
            }),
            proxy: Field::new(current.proxy.clone().unwrap_or_default(), t!("settings.proxy_example"), window, cx, |typed, window, cx| {
                let proxy = Some(typed.trim().to_owned()).filter(|p| !p.is_empty());
                if proxy.as_ref().is_some_and(|p| !["http://", "https://", "socks5://"].iter().any(|scheme| p.starts_with(scheme))) {
                    services::show_error(&HubError::Refused("invalid_proxy"), window, cx);
                    return None;
                }
                let shown = proxy.clone().unwrap_or_default();
                save(window, cx, move |s| s.proxy = proxy);
                Some(shown)
            }),
            autostart: autostart::is_on(),
        }
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current = session(cx).read(cx).settings.clone();
        let label = |key: &str| text::dynamic("settings", key);
        let field = |field: &Entity<Field>| div().w(px(140.)).child(field.clone());
        let own_names = text::LANGUAGES.map(|(language, _, name)| (language, name.to_owned()));
        let languages = std::iter::once((Language::System, label("system"))).chain(own_names).collect();
        let themes = vec![
            (ThemeChoice::System, label("system")),
            (ThemeChoice::Light, label("light")),
            (ThemeChoice::Dark, label("dark")),
            (ThemeChoice::Black, label("black")),
        ];
        let appearance = card(label("appearance"), cx)
            .gap_0()
            .child(setting(
                label("language"),
                "",
                choice("language", &current.language, languages, |picked, window, cx| save(window, cx, move |s| s.language = picked)),
                cx,
            ))
            .child(setting(
                label("theme"),
                "",
                choice("theme", &current.theme, themes, |picked, window, cx| save(window, cx, move |s| s.theme = picked)),
                cx,
            ));

        let behavior = card(label("behavior"), cx)
            .gap_0()
            .when_some(self.autostart, |this, on| {
                let view = cx.entity().downgrade();
                let control = toggle("autostart", on, move |on, window, cx| {
                    if !autostart::set(on) {
                        services::show_error(&HubError::Refused("autostart_refused"), window, cx);
                    }
                    let _ = view.update(cx, |this, cx| {
                        this.autostart = autostart::is_on();
                        cx.notify();
                    });
                });
                this.child(switch_setting(label("autostart"), label("autostart_hint"), control, cx))
            })
            .when(can_hide(cx), |this| {
                let control =
                    toggle("close-to-tray", current.close_to_tray, |on, window, cx| save(window, cx, move |s| s.close_to_tray = on));
                this.child(switch_setting(label("close_to_tray"), label("close_to_tray_hint"), control, cx))
            })
            .child(switch_setting(
                label("notifications"),
                label("notifications_hint"),
                toggle("notifications", current.notifications, |on, window, cx| save(window, cx, move |s| s.notifications = on)),
                cx,
            ))
            .child(switch_setting(
                label("keep_awake"),
                label("keep_awake_hint"),
                toggle("keep-awake", current.keep_awake, |on, window, cx| save(window, cx, move |s| s.keep_awake = on)),
                cx,
            ))
            .child(switch_setting(
                label("pause_on_battery"),
                label("pause_on_battery_hint"),
                toggle("pause-on-battery", current.pause_on_battery, |on, window, cx| save(window, cx, move |s| s.pause_on_battery = on)),
                cx,
            ));

        let sound = |id: &'static str, now: Sound, change: fn(&mut GlobalSettings, Sound)| {
            let offered = Sound::ALL.map(|sound| (sound, text::dynamic("sound", sound.as_str()))).into();
            let control = choice(id, &now, offered, move |picked, window, cx| {
                sounds::play(picked, cx);
                save(window, cx, move |s| change(s, picked));
            });
            setting(label(id), label(&format!("{id}_hint")), control, cx)
        };
        let sounds = card(label("sounds"), cx)
            .gap_0()
            .child(note(label("sounds_hint"), cx))
            .child(sound("sound_finished", current.sound_finished, |s, sound| s.sound_finished = sound))
            .child(sound("sound_item", current.sound_item, |s, sound| s.sound_item = sound))
            .child(sound("sound_attention", current.sound_attention, |s, sound| s.sound_attention = sound));

        let folder = h_flex()
            .gap(px(8.))
            .child(Button::new("cache-folder").label(t!("common.choose_folder").into_owned()).on_click(cx.listener(|_, _, window, cx| {
                pick(a_folder(), window, cx, |_, mut paths, window, cx| {
                    let folder = paths.pop();
                    save(window, cx, move |s| s.cache_dir = folder);
                });
            })))
            .when(current.cache_dir.is_some(), |this| {
                this.child(
                    Button::new("cache-folder-default")
                        .label(label("use_default"))
                        .on_click(|_, window, cx| save(window, cx, |s| s.cache_dir = None)),
                )
            });
        let cache_dir = services::hub(cx).cache_dir().display().to_string();
        let storage = card(label("temporary_files"), cx)
            .gap_0()
            .child(setting(label("cache_folder"), cache_dir, folder, cx))
            .child(setting(
                label("clean_cache"),
                label("clean_cache_hint"),
                Button::new("clean-cache").label(t!("common.clear").into_owned()).on_click(|_, window, cx| clean_cache(window, cx)),
                cx,
            ))
            .child(setting(label("cache_limit"), label("cache_limit_hint"), field(&self.cache_limit), cx))
            .child(setting(label("batch_limit"), label("batch_limit_hint"), field(&self.batch_limit), cx))
            .child(setting(label("reserve"), label("reserve_hint"), field(&self.reserve), cx))
            .child(switch_setting(
                label("oversized"),
                label("oversized_hint"),
                toggle("oversized", current.allow_oversized_alone, |on, window, cx| {
                    save(window, cx, move |s| s.allow_oversized_alone = on)
                }),
                cx,
            ));

        let experimental = toggle("experimental", current.experimental_enabled, |on, window, cx| {
            if !on {
                return save(window, cx, |s| s.experimental_enabled = false);
            }
            let question = Question {
                title: t!("settings.experimental_title").into_owned(),
                text: t!("settings.experimental_text").into_owned(),
                accept: t!("settings.experimental_accept").into_owned(),
                danger: false,
            };
            ask(question, window, cx, |window, cx| save(window, cx, |s| s.experimental_enabled = true));
        });
        let unmetered = card(label("unmetered"), cx)
            .gap_0()
            .child(notice(Tone::Warning, label("unmetered_warning"), cx))
            .child(switch_setting(label("experimental"), label("experimental_hint"), experimental, cx))
            .child(setting(label("settle"), label("settle_hint"), field(&self.settle), cx))
            .child(setting(label("validation"), label("validation_hint"), field(&self.validation), cx));

        let network = card(label("network"), cx).gap_0().child(setting(
            label("proxy"),
            label("proxy_hint"),
            div().w(px(260.)).max_w_full().child(self.proxy.clone()),
            cx,
        ));

        let about = card(label("about"), cx)
            .gap_0()
            .child(setting(
                format!("{} {}", crate::NAME, VERSION),
                label("about_hint"),
                Button::new("check-updates").label(label("check_now")).on_click(cx.listener(|_, _, window, cx| updates::check(window, cx))),
                cx,
            ))
            .child(switch_setting(
                label("check_updates"),
                label("check_updates_hint"),
                toggle("check-updates-auto", current.auto_check_updates, |on, window, cx| {
                    save(window, cx, move |s| s.auto_check_updates = on)
                }),
                cx,
            ))
            .child(setting(
                label("logs"),
                label("logs_hint"),
                Button::new("open-logs").label(t!("common.open_folder").into_owned()).on_click(|_, _, cx| {
                    let logs = services::hub(cx).paths().logs();
                    cx.open_with_system(&logs);
                }),
                cx,
            ));

        let body = v_flex()
            .max_w(PAGE)
            .gap(px(16.))
            .child(appearance)
            .child(behavior)
            .child(sounds)
            .child(card(label("limits"), cx).gap_0().child(note(label("limits_hint"), cx)).child(self.limits.clone()))
            .child(storage)
            .child(unmetered)
            .child(network)
            .child(about);
        Page::scrolling(t!("nav.settings"), body)
    }
}
