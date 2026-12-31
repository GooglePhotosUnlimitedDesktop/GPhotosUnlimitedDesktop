//! Opens the application on a simulated Google Photos, with made-up photos and
//! no network. Everything lives in a temporary folder.
//!
//! `cargo run -p desktop-ui --example demo -- library dark pt`

#[path = "../../application/tests/fake/mod.rs"]
mod fake;

use desktop_ui::pages::Destination;
use desktop_ui::session::Session;
use desktop_ui::shell::{self, Shell};
use desktop_ui::{services, text, theme};
use domain::{Language, MediaKind, QuotaState, StorageMode, ThemeChoice};
use fake::{World, jpeg, mp4};
use gpui_kit::*;

const PLACES: [&str; 6] = ["Praia do Rosa", "Birthday", "Serra trip", "Garden", "Concert", "Family lunch"];

fn fill(server: &fake::Server, seed: u64, items: u64) {
    for index in 0..items {
        let mix = (index + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(17) ^ seed;
        let video = mix.is_multiple_of(7);
        let name = if video { format!("VID_{index:05}.mp4") } else { format!("IMG_{index:05}.jpg") };
        let mut content = jpeg((mix >> 8) as u8);
        // Told apart by what follows the picture.
        content.extend((index + (seed << 32)).to_le_bytes());
        let item = server.add(&name, if video { mp4(index as u8, 4000 + index as usize) } else { content });
        server.edit(&item.media_key, |item| {
            item.taken_at_ms = chrono::Utc::now().timestamp_millis() - (mix % 220_000_000_000) as i64;
            item.uploaded_at_ms = item.taken_at_ms + 3_600_000;
            let (width, height) = [(4032, 3024), (3024, 4032), (4000, 2250), (3000, 3000)][(mix % 4) as usize];
            item.width = Some(width);
            item.height = Some(height);
            item.camera_make = Some("Example".into());
            item.camera_model = Some(["One", "Two", "Three"][(mix % 3) as usize].into());
            item.is_favorite = mix.is_multiple_of(11);
            item.caption = (mix.is_multiple_of(5)).then(|| PLACES[(mix % 6) as usize].into());
            if video {
                item.duration_ms = Some((mix % 300_000) as _);
            }
            if index >= 12 {
                item.is_original_quality = !mix.is_multiple_of(4);
                item.size_bytes =
                    if item.kind == MediaKind::Video { 90_000_000 + mix % 2_000_000_000 } else { 1_500_000 + mix % 9_000_000 };
                item.quota = match mix % 10 {
                    0..5 => QuotaState::Charged(item.size_bytes),
                    5 => QuotaState::Unknown,
                    _ => QuotaState::Free,
                };
            }
        });
    }
}

async fn prepare(world: &World, slow: bool) {
    let hub = &world.hub;
    fill(&world.server_a, 1, 4000);
    fill(&world.server_b, 2, 300);
    world.server_a.state().upload_delay = std::time::Duration::from_millis(if slow { 6000 } else { 700 });
    hub.rename_account(&world.a, "Family").unwrap();
    hub.rename_account(&world.b, "Work").unwrap();
    for account in [&world.a, &world.b] {
        hub.refresh(account).await.unwrap();
    }
    let trip: Vec<_> = (0..40).map(|index| world.server_a.active()[100 + index].clone()).collect();
    hub.add_to_album(&world.a, "Serra trip", &trip).await.unwrap();
    for (index, title) in ["Course / 01 HTML", "Course / 02 CSS", "Course / 02 CSS / Grid", "Course / 10 JavaScript"].iter().enumerate() {
        let lessons: Vec<_> = (0..8).map(|lesson| world.server_a.active()[200 + index * 8 + lesson].clone()).collect();
        hub.add_to_album(&world.a, title, &lessons).await.unwrap();
    }
    // The first items are small and whole, so they can really be recovered.
    let small: Vec<_> = world.server_a.active().into_iter().take(6).collect();
    let options = domain::RecoveryOptions {
        mode: StorageMode::OriginalUnmetered,
        mark_copies: true,
        deep_verify: true,
        trash_authorized: false,
        ..Default::default()
    };
    let _ = hub.start_recovery(&world.a, &small, &options);
    let photos: Vec<_> = (0..60).map(|index| world.file(&format!("Camera/DSC_{index:04}.jpg"), &jpeg(200 - index))).collect();
    for (index, photo) in (1_u64..).zip(&photos) {
        let taken = std::time::SystemTime::now() - std::time::Duration::from_secs(index * 900_000);
        std::fs::File::options().write(true).open(photo).and_then(|file| file.set_modified(taken)).unwrap();
    }
    world.file("Camera/copy of DSC_0001.jpg", &jpeg(199));
    world.file("Camera/notes.txt", b"not a photo");
    let camera = application::UploadOptions { album: domain::AlbumChoice::Named("Camera".into()), ..Default::default() };
    let _ = hub.upload(photos[..30].to_vec(), std::slice::from_ref(&world.a), &camera).await;
    let rule = domain::BackupRule {
        id: 0,
        account: world.a.clone(),
        folder: world.dir.path().join("files").join("Camera"),
        recursive: true,
        album: domain::AlbumChoice::Folder,
        order: None,
        filter: Default::default(),
        schedule: domain::Schedule::DailyAt(150),
        enabled: true,
        last_run_ms: None,
    };
    let _ = hub.save_backup_rule(&rule);
}

fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let page = Destination::ALL.into_iter().find(|page| has(page.id())).unwrap_or(Destination::Overview);
    let look = if has("dark") {
        ThemeChoice::Dark
    } else if has("black") {
        ThemeChoice::Black
    } else {
        ThemeChoice::Light
    };
    // By the start of its tag: "pt", "es", "zh".
    let known = text::LANGUAGES.iter().find(|(_, tag, _)| has(tag.split('-').next().unwrap_or(tag)));
    let language = known.map_or(Language::English, |(language, ..)| *language);

    // Transfers that last, to see their progress.
    let slow = has("slow");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let world = runtime.block_on(async {
        let world = World::new().await;
        prepare(&world, slow).await;
        world
    });
    world
        .hub
        .update_settings(|settings| {
            settings.theme = look;
            settings.language = language;
            settings.experimental_enabled = !has("stable");
        })
        .unwrap();
    // As after a long night: more rows than fit on a page.
    if has("long") {
        let mut new = Vec::new();
        for n in 0..26_000u64 {
            new.push(storage::NewTransfer {
                account: world.a.clone(),
                batch: "long".into(),
                name: format!("IMG_{n:05}.jpg"),
                size: 2_000_000 + n * 97 % 5_000_000,
                priority: 0,
                payload: domain::TransferPayload::Recovery { item_id: 0 },
                lane: None,
            });
        }
        world.hub.db().enqueue(&new).unwrap();
        world.hub.cancel_all(None, None).unwrap();
    }
    // Opens without taking the keyboard, to capture pages while working.
    let behind = has("behind");
    // The medium window class of Material 3.
    let narrow = has("narrow");
    let update = has("update");
    let (hub, handle) = (world.hub.clone(), runtime.handle().clone());
    gpui_kit::application().with_assets(desktop_ui::icons::Icons).run(move |cx| {
        gpui_kit::init(cx);
        desktop_ui::material::init(cx);
        text::set_language(language);
        theme::apply(look, None, cx);
        services::install(hub, handle, cx);
        Session::install(cx);
        shell::bind_keys(cx);
        if update {
            let page = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases").into();
            desktop_ui::updates::found(application::Update { version: "9.0.0".into(), page, package: None }, cx);
        }
        let mut options = gpui_kit::WindowOptions { focus: !behind, ..shell::window_options(cx) };
        if narrow {
            let bounds = Bounds::centered(None, size(px(700.), px(800.)), cx);
            options.window_bounds = Some(WindowBounds::Windowed(bounds));
        }
        // Any other size, as "360x640".
        let sides = |argument: &String| argument.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        if let Some((width, height)) = arguments.iter().find_map(sides) {
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(None, size(px(width), px(height)), cx)));
        }
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut shell = Shell::new(window, cx);
                shell.go(page, cx);
                shell
            })
        })
        .detach_and_log_err(cx);
        if !behind {
            cx.activate(true);
        }
    });
}
