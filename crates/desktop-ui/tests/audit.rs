//! Goes over every control of every page.

#[path = "../../application/tests/fake/mod.rs"]
mod fake;
mod screen;

use application::Update;
use desktop_ui::pages::Destination;
use desktop_ui::session::session;
use desktop_ui::text;
use domain::Language;
use gpui_kit::test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Bounds, ElementId, MouseMoveEvent, Pixels, PlatformInput, Point, Role, TestAppContext, Window, px};
use screen::{LANGUAGE, Screen, some_photos};
use std::collections::HashMap;

fn is_control(element: &ElementSnapshot) -> bool {
    use Role::*;
    matches!(
        element.role(),
        Some(
            Button
                | CheckBox
                | Switch
                | Slider
                | Tab
                | RadioButton
                | MenuItem
                | MenuItemCheckBox
                | ComboBox
                | TextInput
                | SearchInput
                | Link
        )
    )
}

fn controls(window: &Window) -> Vec<ElementSnapshot> {
    window.elements().into_iter().filter(|e| is_control(e) && e.visible()).collect()
}

fn is_table(element: &ElementSnapshot) -> bool {
    format!("{:?}", element.path()).contains("table")
}

/// Controls that a user could not see whole, tell apart or hear named.
fn faults(window: &Window) -> Vec<String> {
    let area = Bounds::new(gpui_kit::point(px(0.), px(0.)), window.viewport_size());
    let all = controls(window);
    let mut found = Vec::new();
    // What is scrolled behind the edge of what holds it is not there to see.
    let scrolled = ["recovery-plan", "page-body", "navigation", "list"].map(ElementId::from);
    let edges: Vec<_> = scrolled.iter().filter_map(|id| Some((id, window.try_find(id.clone())?.bounds()))).collect();
    let seen =
        |e: &ElementSnapshot| edges.iter().filter(|(id, _)| e.path().contains(id)).fold(e.bounds(), |seen, (_, edge)| seen.intersect(edge));
    // A list has room for some rows, all of it on the page, and no column beside it.
    if let Some(list) = window.try_find("list").map(|list| list.bounds()) {
        if list.size.height < px(100.) || list.size.width < area.size.width * 0.5 {
            found.push(format!("squeezed list {list:?}"));
        }
        for one in window.elements().iter().filter(|e| e.role() == Some(Role::ColumnHeader)) {
            if one.bounds().right() > list.right() + px(1.) || one.bounds().left() < list.left() - px(1.) {
                found.push(format!("column beside the table {:?} {:?} in {list:?}", one.label(), one.bounds()));
            }
        }
    }
    // Scrolling down shows what is below, but nothing shows what is beside the window.
    for lost in window.elements().iter().filter(|e| is_control(e) && !is_table(e) && !e.visible()) {
        if lost.bounds().left() >= area.right() - px(8.) || lost.bounds().right() <= px(8.) {
            found.push(format!("out of the window {:?} {:?}", lost.path().last(), lost.bounds()));
        }
    }
    for (index, one) in all.iter().enumerate() {
        let (id, b) = (one.path().last(), one.bounds());
        // Tables scroll sideways.
        if !is_table(one) && (b.right() > area.right() || b.left() < area.left()) {
            found.push(format!("cut {id:?} {b:?}"));
        }
        let quiet = matches!(one.role(), Some(Role::TextInput | Role::SearchInput)) && one.placeholder().is_some();
        // What a button shows is its name.
        let quiet = quiet || one.role() == Some(Role::Button);
        if one.label().is_none_or(str::is_empty) && !quiet {
            found.push(format!("unnamed {id:?} {:?}", one.role()));
        }
        for other in &all[index + 1..] {
            let common = seen(one).intersect(&seen(other));
            let nested = one.path().starts_with(other.path()) || other.path().starts_with(one.path());
            // Rows keep their boxes to themselves: tests/flows.rs clicks between them.
            let rows = is_table(one) && is_table(other);
            if !nested && !rows && common.size.width > px(2.) && common.size.height > px(2.) {
                found.push(format!("overlap {id:?} {:?} {common:?}", other.path().last()));
            }
        }
    }
    found
}

fn fits(width: f32, height: f32, cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::sized(cx, width, height, rich);
    // Its button takes room in the top bar.
    screen.update(cx, |_, cx| {
        let update = Update { version: "10.20.30".into(), page: String::new(), package: None };
        session(cx).update(cx, |session, _| session.update = Some(update));
    });
    let mut found = Vec::new();
    for (language, ..) in text::LANGUAGES {
        screen.world.hub.update_settings(|settings| settings.language = language).unwrap();
        screen.settle(cx);
        for experimental in [false, true] {
            // Off, recovery explains itself with a button to turn it on.
            screen.world.hub.update_settings(|settings| settings.experimental_enabled = experimental).unwrap();
            screen.go(cx, Destination::Recovery);
            screen.settle(cx);
            let offers = screen.update(cx, |window, _| window.try_find("open-settings").is_some());
            assert_ne!(offers, experimental, "the way to the settings");
            let here = screen.update(cx, |window, _| faults(window));
            found.extend(here.into_iter().map(|fault| format!("{language:?} recovery, experimental {experimental}: {fault}")));
        }
        for page in Destination::ALL {
            screen.go(cx, page);
            screen.settle(cx);
            let here = screen.update(cx, |window, _| faults(window));
            found.extend(here.into_iter().map(|fault| format!("{language:?} {page:?} {fault}")));
        }
        screen.go(cx, Destination::Recovery);
        screen.click(cx, "scan");
        screen.settle(cx);
        // The first level has the most to say.
        screen.click(cx, "level");
        cx.simulate_keystrokes(screen.window, "home");
        screen.wait(cx, "the warning", |window, _| window.try_find("ok").is_some());
        let here = screen.update(cx, |window, _| faults(window));
        // It lies over the page on purpose.
        let here = here.into_iter().filter(|fault| !fault.starts_with("overlap"));
        found.extend(here.map(|fault| format!("{language:?} the warning: {fault}")));
        screen.click(cx, "ok");
        screen.settle(cx);
        let here = screen.update(cx, |window, _| faults(window));
        found.extend(here.into_iter().map(|fault| format!("{language:?} the found items: {fault}")));
        // Its list is usable, not squeezed out by what is above it.
        let id = ElementId::NamedChild(std::sync::Arc::new("recovery-tabs".into()), "1".into());
        screen.click(cx, id);
        screen.settle(cx);
        let here = screen.update(cx, |window, _| faults(window));
        found.extend(here.into_iter().map(|fault| format!("{language:?} the progress: {fault}")));
        let tab = |n: &str| ElementId::NamedChild(std::sync::Arc::new("recovery-tabs".into()), n.to_owned().into());
        screen.click(cx, tab("0"));
    }
    text::set_language(Language::English);
    screen.close(cx);
    assert!(found.is_empty(), "{width} x {height}:\n{}", found.join("\n"));
}

/// Every page at every size, in a window that the user resizes.
fn fits_sizes(sizes: &[(f32, f32)], cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::sized(cx, 1280., 900., rich);
    queue_some(&screen);
    let mut found = Vec::new();
    // The longest words, and three scripts.
    for (language, layout) in [(Language::German, "2"), (Language::Russian, "0"), (Language::Japanese, "1")] {
        screen.world.hub.update_settings(|settings| settings.language = language).unwrap();
        cx.simulate_window_resize(screen.window, gpui_kit::size(px(1280.), px(900.)));
        screen.settle(cx);
        screen.go(cx, Destination::Library);
        screen.click(cx, layout);
        for (width, height) in sizes {
            cx.simulate_window_resize(screen.window, gpui_kit::size(px(*width), px(*height)));
            for page in Destination::ALL {
                screen.go(cx, page);
                screen.settle(cx);
                let here = screen.update(cx, |window, _| faults(window));
                found.extend(here.into_iter().map(|fault| format!("{width} x {height} {language:?} {page:?} {fault}")));
            }
        }
    }
    text::set_language(Language::English);
    screen.close(cx);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// 140p, 240p and phones, upright and on their side.
#[gpui_kit::test]
fn every_page_fits_tiny_screens_and_phones(cx: &mut TestAppContext) {
    fits_sizes(&[(256., 144.), (320., 240.), (360., 640.), (390., 844.), (640., 360.), (844., 390.)], cx);
}

/// Tablets and notebooks, HD and Full HD.
#[gpui_kit::test]
fn every_page_fits_tablets_and_notebooks(cx: &mut TestAppContext) {
    fits_sizes(&[(600., 960.), (768., 1024.), (1024., 768.), (1280., 720.), (1366., 768.), (1920., 1080.)], cx);
}

/// 2K, ultrawide, 4K, 5K and 8K without scaling, where everything is smallest.
#[gpui_kit::test]
fn every_page_fits_big_screens(cx: &mut TestAppContext) {
    fits_sizes(&[(2560., 1440.), (3440., 1440.), (3840., 2160.), (5120., 2880.), (7680., 4320.)], cx);
}

#[gpui_kit::test]
fn everything_fits_the_smallest_window(cx: &mut TestAppContext) {
    fits(600., 560., cx);
}

#[gpui_kit::test]
fn everything_fits_a_medium_window(cx: &mut TestAppContext) {
    fits(900., 700., cx);
}

#[gpui_kit::test]
fn everything_fits_a_large_window(cx: &mut TestAppContext) {
    fits(1280., 900., cx);
    fits(1920., 1000., cx);
}

fn point(screen: &Screen, at: Point<Pixels>, cx: &mut TestAppContext) {
    screen.update(cx, |window, cx| {
        let event = MouseMoveEvent { position: at, pressed_button: None, modifiers: Default::default() };
        window.dispatch_event(PlatformInput::MouseMove(event), cx);
    });
    screen.settle(cx);
}

/// What is on screen and where, by the path of each element.
fn shown(screen: &Screen, cx: &mut TestAppContext) -> HashMap<String, Bounds<Pixels>> {
    screen.update(cx, |window, _| {
        window.elements().into_iter().filter(|e| e.visible()).map(|e| (format!("{:?}", e.path()), e.bounds())).collect()
    })
}

/// Pointing at a control must not hide or move it, nor anything around it.
fn steady_under_the_pointer(pages: &[Destination], cx: &mut TestAppContext) {
    let _language = LANGUAGE.read().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::sized(cx, 1280., 900., rich);
    queue_some(&screen);
    let mut found = Vec::new();
    for page in pages {
        screen.go(cx, *page);
        (0..4).for_each(|_| screen.settle(cx));
        let targets = screen.update(cx, |window, _| controls(window));
        for target in targets {
            // Arrives from the edge, where nothing is.
            point(&screen, target.bounds().origin + gpui_kit::point(px(1.), px(1.)), cx);
            let before = shown(&screen, cx);
            point(&screen, target.bounds().center(), cx);
            let after = shown(&screen, cx);
            for (path, bounds) in before.iter().filter(|(path, _)| !path.contains("tip")) {
                if after.get(path) != Some(bounds) {
                    found.push(format!("{page:?}, on {:?}: {path} {bounds:?} is now {:?}", target.path().last(), after.get(path)));
                }
            }
        }
    }
    screen.close(cx);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[gpui_kit::test]
fn library_and_transfers_stay_under_the_pointer(cx: &mut TestAppContext) {
    steady_under_the_pointer(&[Destination::Library, Destination::Transfers, Destination::Recovery], cx);
}

#[gpui_kit::test]
fn the_other_pages_stay_under_the_pointer(cx: &mut TestAppContext) {
    let known = [Destination::Library, Destination::Transfers, Destination::Recovery];
    let others: Vec<_> = Destination::ALL.into_iter().filter(|page| !known.contains(page)).collect();
    steady_under_the_pointer(&others, cx);
}

/// Everything a click may change, on screen or behind it.
fn picture(screen: &Screen, cx: &mut TestAppContext) -> Vec<String> {
    let mut all = screen.update(cx, |window, _| {
        let of = |e: ElementSnapshot| {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                e.path(),
                e.role(),
                e.label(),
                e.checked(),
                e.selected(),
                e.expanded(),
                e.value(),
                e.disabled(),
                e.visible()
            )
        };
        window.elements().into_iter().map(of).collect::<Vec<_>>()
    });
    let world = &screen.world;
    all.push(format!("{:?}", world.hub.settings()));
    for account in [&world.a, &world.b] {
        all.push(format!("{:?}", world.hub.account_settings(account).unwrap()));
        all.push(format!("{:?}", world.transfers(account).iter().map(|t| (t.id, t.state)).collect::<Vec<_>>()));
    }
    all.push(format!("{:?}", world.hub.profiles().unwrap()));
    all.push(format!("{:?}", world.hub.db().backup_rules().unwrap()));
    all
}

fn rich(world: &fake::World) {
    some_photos(world);
    for item in world.server_a.active().into_iter().take(3) {
        world.server_a.edit(&item.media_key, |item| item.quota = domain::QuotaState::Charged(item.size_bytes));
    }
    let first = world.server_a.active().remove(0);
    world.server_a.edit(&first.media_key, |item| item.is_original_quality = false);
}

/// These would change this computer or reach the network.
const OUTSIDE: [&str; 3] = ["autostart", "check-updates", "browser-sign-in"];

/// The frame around the page, which every page has.
const FRAME: [&str; 18] = [
    "toggle-sidebar",
    "minimize",
    "maximize",
    "close",
    "upload",
    "account",
    "doctor",
    "settings",
    "about",
    "overview",
    "library",
    "transfers",
    "backup",
    "downloads",
    "replicate",
    "recovery",
    "duplicates",
    "metadata",
];

/// One paused transfer and one that takes long.
fn queue_some(screen: &Screen) {
    let world = &screen.world;
    world.server_a.state().upload_delay = std::time::Duration::from_secs(60);
    let files = (20..22).map(|n| world.file(&format!("{n}.jpg"), &fake::jpeg(n))).collect();
    screen.block(async { world.hub.upload(files, std::slice::from_ref(&world.a), &Default::default()).await.unwrap() });
    world.hub.pause(world.transfers(&world.a)[0].id).unwrap();
}

/// Clicks every control of a page, each in a fresh window, and expects each to
/// do something.
fn every_control_answers(page: Destination, cx: &mut TestAppContext) {
    // Words of another width would move a button between finding and clicking it.
    let _language = LANGUAGE.read().unwrap_or_else(|e| e.into_inner());
    let mut silent = Vec::new();
    for index in 0.. {
        let screen = Screen::sized(cx, 1280., 2600., rich);
        if page == Destination::Transfers {
            queue_some(&screen);
        }
        screen.go(cx, page);
        (0..3).for_each(|_| screen.settle(cx));
        let found = screen.update(cx, |window, _| {
            let of_page = |e: &ElementSnapshot| {
                let id = format!("{:?}", e.path().last().unwrap());
                // Rows that are alike look the same in any order: tests/flows.rs sorts others.
                e.disabled() != Some(true)
                    && !id.contains("icon-sort")
                    && !FRAME.iter().chain(&OUTSIDE).any(|name| id == format!("Name({name:?})"))
            };
            controls(window).into_iter().filter(of_page).nth(index)
        });
        let Some(target) = found else {
            screen.close(cx);
            break;
        };
        let at = target.bounds().center();
        // Without the pointer there, its arrival would count as an answer.
        screen.update(cx, |window, cx| {
            let event = MouseMoveEvent { position: at, pressed_button: None, modifiers: Default::default() };
            window.dispatch_event(PlatformInput::MouseMove(event), cx);
        });
        (0..3).for_each(|_| screen.settle(cx));
        let before = picture(&screen, cx);
        screen.update(cx, |window, cx| window.drag(at, at, cx));
        (0..3).for_each(|_| screen.settle(cx));
        let chosen = target.selected() == Some(true) || target.role() == Some(Role::RadioButton) && target.checked() == Some(true);
        let typing = matches!(target.role(), Some(Role::TextInput | Role::SearchInput));
        let asked = cx.did_prompt_for_paths() || cx.did_prompt_for_new_path() || cx.opened_path().is_some() || cx.opened_url().is_some();
        if !chosen && !typing && !asked && picture(&screen, cx) == before {
            silent.push(format!("{:?} {:?}", target.path().last().unwrap(), target.label()));
        }
        screen.close(cx);
        if asked {
            // An unanswered question would count for the next control too.
            if cx.did_prompt_for_paths() {
                cx.simulate_path_prompt_response(|_| None);
            }
            if cx.did_prompt_for_new_path() {
                cx.simulate_new_path_selection(|_| None);
            }
        }
    }
    assert!(silent.is_empty(), "{page:?} does not answer to\n{}", silent.join("\n"));
}

macro_rules! every_page {
    ($($name:ident $page:ident),* $(,)?) => {
        $(#[gpui_kit::test] fn $name(cx: &mut TestAppContext) { every_control_answers(Destination::$page, cx); })*
    };
}
every_page!(
    overview_answers Overview, upload_answers Upload, backup_answers Backup, downloads_answers Downloads, library_answers Library,
    recovery_answers Recovery, replicate_answers Replicate, duplicates_answers Duplicates, metadata_answers Metadata,
    doctor_answers Doctor, transfers_answers Transfers, accounts_answers Accounts, settings_answers Settings, about_answers About,
);
