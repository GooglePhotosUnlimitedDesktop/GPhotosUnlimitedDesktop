//! Life without a window: the icon in the notification area, starting with
//! the system, and notifications while nothing is open.

use crate::session::{Changed, session};
use crate::shell::{self, Shell};
use crate::{services, text};
use domain::{GlobalSettings, Sound};
use gpui_kit::{App, AppContext as _, BorrowAppContext as _, Global, QuitMode, SystemNotification, TaskExt as _};
use std::time::{Duration, Instant};
use storage::QueueTotals;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Given to the application when the system starts it.
pub const BACKGROUND: &str = "--background";

/// What the notification area or another start asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Show,
    PauseAll,
    ResumeAll,
    Quit,
}

/// Opens the window, or brings the open one to the front.
pub fn show(cx: &mut App) {
    if let Some(window) = cx.windows().first().copied() {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        return;
    }
    let options = shell::window_options(cx);
    gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Shell::new(window, cx))).detach_and_log_err(cx);
    cx.activate(true);
}

/// Whether closing the window may leave the application running: only if
/// there is an icon to bring it back or to quit.
pub fn can_hide(cx: &App) -> bool {
    cx.has_global::<Tray>()
}

fn apply_quit_mode(cx: &mut App) {
    let stay = can_hide(cx) && session(cx).read(cx).settings.close_to_tray;
    cx.set_quit_mode(if stay { QuitMode::Explicit } else { QuitMode::LastWindowClosed });
}

/// Starts the notification area and answers its requests and those of `calls`.
pub fn install(sender: UnboundedSender<Request>, mut requests: UnboundedReceiver<Request>, cx: &mut App) {
    match Tray::new(sender) {
        Ok(Some(tray)) => cx.set_global(tray),
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, "no icon in the notification area"),
    }
    apply_quit_mode(cx);
    if cfg!(windows) && can_hide(cx) {
        // Nothing reports a new taskbar theme while no window is open.
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                cx.update(|cx| cx.update_global(|tray: &mut Tray, _| tray.follow_theme()));
            }
        })
        .detach();
    }
    crate::sounds::install(cx);
    let (mut listener, awake) = (Listener::new(session(cx).read(cx).totals.completed), Awake::start());
    cx.subscribe(&session(cx), move |session, change: &Changed, cx| {
        let state = session.read(cx);
        if let Some(awake) = &awake {
            awake.keep(stays_awake(&state.settings, &state.totals));
        }
        let sound = listener.hears(change, &state.settings, &state.totals, Instant::now());
        crate::sounds::play(sound, cx);
    })
    .detach();
    cx.subscribe(&session(cx), |session, change: &Changed, cx| match change {
        Changed::Settings => {
            apply_quit_mode(cx);
            if can_hide(cx) {
                cx.update_global(|tray: &mut Tray, _| tray.translate());
            }
        }
        Changed::Live | Changed::Transfers if can_hide(cx) => {
            let state = session.read(cx);
            let running = state.live.running.iter().filter(|r| !r.parked).count() as u64;
            let line = text::tray_line(running, state.upload_speed, state.download_speed);
            cx.update_global(|tray: &mut Tray, _| tray.describe(line));
        }
        // An open window shows its own.
        Changed::Notice(notice) if cx.windows().is_empty() && session.read(cx).settings.notifications => {
            let title = notice.account.as_ref().map_or_else(|| crate::NAME.to_owned(), |account| session.read(cx).name_of(account));
            let body = shell::notice_text(notice);
            cx.show_system_notification(SystemNotification {
                tag: notice.code.into(),
                title: title.into(),
                body: body.into(),
                actions: Vec::new(),
            });
        }
        _ => {}
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Some(request) = requests.recv().await {
            cx.update(|cx| match request {
                Request::Show => show(cx),
                Request::Quit => cx.quit(),
                Request::PauseAll | Request::ResumeAll => {
                    let hub = services::hub(cx);
                    services::runtime(cx).spawn_blocking(move || {
                        let done = if request == Request::PauseAll { hub.pause_all(None) } else { hub.resume_all(None) };
                        if let Err(error) = done {
                            tracing::error!(%error, "from the notification area");
                        }
                    });
                }
            });
        }
    })
    .detach();
}

/// Decides what is heard.
struct Listener {
    completed: u64,
    /// The last item that was heard.
    item: Option<Instant>,
}

/// Many small files end every second.
const BETWEEN_ITEMS: Duration = Duration::from_secs(3);

impl Listener {
    fn new(completed: u64) -> Self {
        Self { completed, item: None }
    }

    fn hears(&mut self, change: &Changed, settings: &GlobalSettings, totals: &QueueTotals, now: Instant) -> Sound {
        match change {
            Changed::Notice(notice) if notice.code == "queue" => settings.sound_finished,
            Changed::Notice(notice) if !shell::is_calm(notice) => settings.sound_attention,
            Changed::Transfers => {
                let more = totals.completed > std::mem::replace(&mut self.completed, totals.completed);
                let quiet = self.item.is_some_and(|at| now.duration_since(at) < BETWEEN_ITEMS);
                // The last one has the sound of the end.
                if !more || quiet || totals.queued + totals.running == 0 {
                    return Sound::Off;
                }
                self.item = Some(now);
                settings.sound_item
            }
            _ => Sound::Off,
        }
    }
}

fn stays_awake(settings: &GlobalSettings, totals: &QueueTotals) -> bool {
    // On battery the queue may be standing still.
    settings.keep_awake && (totals.running > 0 || totals.queued > 0 && !settings.pause_on_battery)
}

/// Keeps the computer from falling asleep by itself. The system ties that to
/// one thread, so it has its own.
struct Awake {
    wanted: std::sync::mpsc::Sender<bool>,
}

impl Awake {
    fn start() -> Option<Self> {
        let (wanted, asked) = std::sync::mpsc::channel::<bool>();
        let work = move || {
            let mut held: Option<Option<keepawake::KeepAwake>> = None;
            while let Ok(on) = asked.recv() {
                if on == held.is_some() {
                    continue;
                }
                held = on.then(Self::hold);
            }
        };
        std::thread::Builder::new().name("awake".into()).spawn(work).ok().map(|_| Self { wanted })
    }

    /// `None` inside when the system refused; asking again would not help.
    fn hold() -> Option<keepawake::KeepAwake> {
        let mut request = keepawake::Builder::default();
        request.idle(true).reason("Transferring photos").app_name(crate::NAME).app_reverse_domain(crate::NAME);
        request.create().inspect_err(|error| tracing::warn!(%error, "the computer may fall asleep")).ok()
    }

    fn keep(&self, on: bool) {
        let _ = self.wanted.send(on);
    }
}

/// Starting with the system. The system's own record is the only one.
pub mod autostart {
    fn entry(name: &str) -> Option<auto_launch::AutoLaunch> {
        let program = std::env::current_exe().ok()?;
        let mut entry = auto_launch::AutoLaunchBuilder::new();
        entry.set_app_name(name).set_app_path(program.to_str()?).set_args(&[super::BACKGROUND]);
        #[cfg(windows)]
        entry.set_windows_enable_mode(auto_launch::WindowsEnableMode::CurrentUser);
        entry.build().ok()
    }

    /// `None` where the system offers no way this application supports.
    pub fn is_on() -> Option<bool> {
        entry(crate::NAME)?.is_enabled().ok()
    }

    pub fn set(on: bool) -> bool {
        entry(crate::NAME).is_some_and(|entry| if on { entry.enable() } else { entry.disable() }.is_ok())
    }

    /// Keeps the choice made under a former name, which points at a program
    /// that is gone.
    pub fn adopt(former: &str) {
        let Some(former) = entry(former) else { return };
        if former.is_enabled().unwrap_or(false) && set(true) {
            let _ = former.disable();
        }
    }
}

/// The taskbar has a theme of its own, apart from the one of applications.
#[cfg(windows)]
fn dark_taskbar() -> bool {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    let light = windows_registry::CURRENT_USER.open(KEY).and_then(|key| key.get_u32("SystemUsesLightTheme"));
    light.map_or(true, |light| light == 0)
}

/// macOS colors a template image by itself.
#[cfg(target_os = "macos")]
fn dark_taskbar() -> bool {
    false
}

#[cfg(any(windows, target_os = "macos"))]
struct Tray {
    icon: tray_icon::TrayIcon,
    dark: bool,
    items: [(tray_icon::menu::MenuItem, &'static str); 4],
}

#[cfg(any(windows, target_os = "macos"))]
impl Tray {
    fn new(sender: UnboundedSender<Request>) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        let requests = [("show", Request::Show), ("pause", Request::PauseAll), ("resume", Request::ResumeAll), ("quit", Request::Quit)];
        let items = requests.map(|(name, _)| (MenuItem::with_id(name, text::dynamic("tray", name), true, None), name));
        let menu = Menu::new();
        menu.append(&items[0].0)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&items[1].0)?;
        menu.append(&items[2].0)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&items[3].0)?;
        let dark = dark_taskbar();
        let builder = TrayIconBuilder::new();
        #[cfg(windows)]
        let builder = builder.with_icon(Self::image(dark)?);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(Self::image(dark)?);
        let icon = builder.with_tooltip(crate::NAME).with_menu(Box::new(menu)).with_menu_on_left_click(false).build()?;
        let clicks = sender.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                let _ = clicks.send(Request::Show);
            }
        }));
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if let Some((_, request)) = requests.iter().find(|(name, _)| event.id == *name) {
                let _ = sender.send(*request);
            }
        })));
        Ok(Some(Self { icon, dark, items }))
    }

    fn image(dark: bool) -> Result<tray_icon::Icon, tray_icon::BadIcon> {
        let pixels: &[u8] = if dark { include_bytes!("../assets/tray-light.rgba") } else { include_bytes!("../assets/tray-dark.rgba") };
        tray_icon::Icon::from_rgba(pixels.to_vec(), 32, 32)
    }

    /// Takes the logo that is visible on the taskbar.
    fn follow_theme(&mut self) {
        let dark = dark_taskbar();
        if dark != self.dark
            && let Ok(image) = Self::image(dark)
            && self.icon.set_icon(Some(image)).is_ok()
        {
            self.dark = dark;
        }
    }

    fn translate(&mut self) {
        for (item, name) in &self.items {
            item.set_text(text::dynamic("tray", name));
        }
    }

    fn describe(&mut self, line: String) {
        let _ = self.icon.set_tooltip(Some(line));
    }
}

/// Never made here: without a supported notification area, closing the
/// window quits.
#[cfg(not(any(windows, target_os = "macos")))]
struct Tray;

#[cfg(not(any(windows, target_os = "macos")))]
impl Tray {
    fn new(_: UnboundedSender<Request>) -> Result<Option<Self>, std::convert::Infallible> {
        Ok(None)
    }

    fn follow_theme(&mut self) {}

    fn translate(&mut self) {}

    fn describe(&mut self, _: String) {}
}

impl Global for Tray {}

pub fn channel() -> (UnboundedSender<Request>, UnboundedReceiver<Request>) {
    unbounded_channel()
}

#[cfg(test)]
mod tests {
    use super::*;
    use application::Notice;

    #[test]
    fn each_happening_has_its_own_sound() {
        let settings = GlobalSettings { sound_item: Sound::Drop, ..Default::default() };
        let mut listener = Listener::new(5);
        let start = Instant::now();
        let mut hears = |change: Changed, completed, queued, seconds| {
            let totals = QueueTotals { completed, queued, ..Default::default() };
            listener.hears(&change, &settings, &totals, start + Duration::from_secs(seconds))
        };
        let notice = |code| Changed::Notice(Notice { account: None, code, subject: String::new() });
        assert_eq!(hears(Changed::Transfers, 5, 9, 0), Sound::Off, "nothing new is done");
        assert_eq!(hears(Changed::Transfers, 6, 8, 1), Sound::Drop);
        assert_eq!(hears(Changed::Transfers, 7, 7, 2), Sound::Off, "too soon after the last");
        assert_eq!(hears(Changed::Transfers, 8, 6, 9), Sound::Drop);
        assert_eq!(hears(Changed::Transfers, 2, 6, 19), Sound::Off, "the list was cleared");
        assert_eq!(hears(Changed::Transfers, 9, 0, 29), Sound::Off, "the end has its own");
        assert_eq!(hears(notice("queue"), 9, 0, 29), Sound::Chime);
        assert_eq!(hears(notice("queue_problems"), 9, 0, 29), Sound::Alert);
        assert_eq!(hears(notice("sign_in_required"), 9, 0, 29), Sound::Alert);
        assert_eq!(hears(notice("update"), 9, 0, 29), Sound::Off);
    }

    #[test]
    fn it_stays_awake_only_for_work_and_only_if_wanted() {
        let on = GlobalSettings { keep_awake: true, ..Default::default() };
        let work = |queued, running, paused| QueueTotals { queued, running, paused, ..Default::default() };
        assert!(stays_awake(&on, &work(1, 0, 0)) && stays_awake(&on, &work(0, 1, 0)));
        assert!(!stays_awake(&on, &work(0, 0, 3)));
        assert!(!stays_awake(&GlobalSettings::default(), &work(1, 1, 0)));
        let saving = GlobalSettings { pause_on_battery: true, ..on };
        assert!(!stays_awake(&saving, &work(1, 0, 0)) && stays_awake(&saving, &work(1, 1, 0)));
    }

    #[test]
    #[cfg(windows)]
    fn the_system_lets_it_stay_awake() {
        assert!(Awake::hold().is_some());
    }
}
