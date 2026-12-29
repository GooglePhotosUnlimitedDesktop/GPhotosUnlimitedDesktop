#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The program is named after its repository.
#![allow(non_snake_case)]

use application::{GoogleConnector, Hub, Paths, Tuning};
use desktop_ui::background::{self, Request};
use desktop_ui::session::Session;
use desktop_ui::{NAME, former, instance, services, shell, text, theme, updates};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use storage::{MovedVault, SystemVault};

/// Next to the executable when a `portable` file is there, otherwise the
/// user's data folder.
fn data_folder() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.to_owned();
    if beside.join("portable").exists() {
        return Some(beside.join("data"));
    }
    let variable = |name| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let (base, former) = if cfg!(windows) {
        (variable("LOCALAPPDATA")?, former::NAME)
    } else if cfg!(target_os = "macos") {
        (variable("HOME")?.join("Library/Application Support"), former::NAME)
    } else {
        (variable("XDG_DATA_HOME").or_else(|| Some(variable("HOME")?.join(".local/share")))?, "photon-harbor")
    };
    Some(former::adopt(base.join(NAME), &base.join(former)))
}

fn main() {
    let given = |wanted: &str| std::env::args().any(|argument| argument == wanted);
    if given(application::TRIAL) {
        println!("{NAME} {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let Some(data) = data_folder() else {
        eprintln!("No folder for the application's data was found.");
        std::process::exit(1);
    };
    if given(application::UPDATED) {
        instance::wait_for_the_former(&data, Duration::from_secs(60));
    }
    let mut instance = match instance::claim(&data) {
        Ok(Some(instance)) => instance,
        // The running one was asked to show its window.
        Ok(None) => return,
        Err(error) => {
            eprintln!("The data folder cannot be used: {error}");
            std::process::exit(1);
        }
    };
    let (requests, received) = background::channel();
    let caller = requests.clone();
    instance.on_call(move || {
        let _ = caller.send(Request::Show);
    });
    let hidden = given(background::BACKGROUND);
    application::tidy_updates(&data);
    let paths = Paths { data };
    let log = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(NAME)
        .filename_suffix("log")
        .max_log_files(7)
        .build(paths.logs());
    // Kept until the end so that the last lines are written.
    let _writer = log.ok().map(|log| {
        let (writer, guard) = tracing_appender::non_blocking(log);
        let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
        tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_writer(writer).init();
        guard
    });

    background::autostart::adopt(former::NAME);

    let runtime = tokio::runtime::Runtime::new().expect("the operating system can start threads");
    let hub = match Hub::open(
        paths,
        Arc::new(MovedVault::new(SystemVault::new(NAME), SystemVault::new(former::NAME))),
        Arc::new(GoogleConnector),
        Tuning::default(),
    ) {
        Ok(hub) => hub,
        Err(error) => {
            tracing::error!(%error, "could not open the local data");
            eprintln!("Could not open the local data: {error}");
            std::process::exit(1);
        }
    };
    {
        let _inside = runtime.enter();
        hub.start();
    }
    let (closing, handle) = (hub.clone(), runtime.handle().clone());
    gpui_kit::application().with_assets(desktop_ui::icons::Icons).run(move |cx| {
        gpui_kit::init(cx);
        desktop_ui::material::init(cx);
        let settings = hub.settings();
        text::set_language(settings.language);
        theme::apply(settings.theme, None, cx);
        services::install(hub, handle.clone(), cx);
        Session::install(cx);
        shell::bind_keys(cx);
        cx.on_app_quit(move |_| {
            let (hub, handle) = (closing.clone(), handle.clone());
            async move {
                let _ = handle.spawn(async move { hub.shutdown().await }).await;
            }
        })
        .detach();
        background::install(requests, received, cx);
        updates::watch(cx);
        // Without an icon to bring it back, a hidden start would be lost.
        if !hidden || !background::can_hide(cx) {
            background::show(cx);
        }
    });
}
