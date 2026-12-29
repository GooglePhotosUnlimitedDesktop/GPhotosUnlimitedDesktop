//! The real window over the real core, with a simulated Google Photos.

#[path = "../../application/tests/fake/mod.rs"]
mod fake;
mod screen;

use desktop_ui::pages::Destination;
use desktop_ui::text;
use domain::{Language, TransferState};
use fake::jpeg;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, ExternalPaths, FileDropEvent, PlatformInput, TestAppContext, point, px};
use screen::{LANGUAGE, Screen, some_photos};

#[gpui_kit::test]
fn the_window_has_the_name_of_the_program(cx: &mut TestAppContext) {
    let options = cx.update(|cx| desktop_ui::shell::window_options(cx));
    assert_eq!(options.titlebar.and_then(|bar| bar.title).as_deref(), Some("GPhotosUnlimitedDesktop"));
}

#[gpui_kit::test]
fn every_page_opens_in_both_languages(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    for language in [Language::English, Language::BrazilianPortuguese] {
        screen.world.hub.update_settings(|settings| settings.language = language).unwrap();
        let title = if language == Language::English { "Transfers" } else { "Transferências" };
        screen.wait(cx, "the language", |_, _| Destination::Transfers.title() == title);
        for page in Destination::ALL {
            screen.go(cx, page);
            screen.settle(cx);
        }
    }
    text::set_language(Language::English);
    screen.close(cx);
}

#[gpui_kit::test]
fn trashing_asks_first_and_stays_in_its_account(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "select-all");
    screen.click(cx, "trash");
    cx.run_until_parked();
    assert!(screen.world.server_a.state().trash_requests.is_empty(), "nothing happens before the answer");
    // Declining changes nothing.
    screen.update(cx, |window, cx| window.press("escape", cx));
    cx.run_until_parked();
    assert!(screen.world.server_a.state().trash_requests.is_empty());

    screen.click(cx, "trash");
    screen.click(cx, "ok");
    let server = screen.world.server_a.clone();
    screen.wait(cx, "the trash", |_, _| server.active().is_empty());
    assert_eq!(screen.world.server_b.active().len(), 5);
    screen.close(cx);
}

#[gpui_kit::test]
fn a_selection_does_not_follow_to_another_account(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "select-all");
    screen.wait(cx, "the selection", |window, _| window.try_find("trash").is_some_and(|button| button.disabled() != Some(true)));
    screen.select(cx, &screen.world.b.clone());
    screen.wait(cx, "the other library", |window, _| window.try_find("trash").is_some());
    screen.update(cx, |window, _| assert_eq!(window.find("trash").disabled(), Some(true)));
    screen.close(cx);
}

#[gpui_kit::test]
fn dropped_files_reach_the_account(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, |_| {});
    let file = screen.world.file("new.jpg", &jpeg(9));
    screen.go(cx, Destination::Upload);
    screen.wait(cx, "the page", |window, _| window.try_find("add-files").is_some());
    screen.update(cx, |window, cx| {
        // The drop area surrounds this button.
        let position = window.find("add-files").bounds().center() - point(px(0.), px(50.));
        let paths = ExternalPaths(vec![file.clone()].into());
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }), cx);
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Pending { position }), cx);
        window.render_frame(cx);
        window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position }), cx);
    });
    screen.click(cx, "start-upload");
    let server = screen.world.server_a.clone();
    screen.wait(cx, "the upload", |_, _| server.active().len() == 1);
    assert!(screen.world.server_b.active().is_empty());
    assert!(file.exists());
    screen.close(cx);
}

#[gpui_kit::test]
fn a_choice_does_not_move_the_options(cx: &mut TestAppContext) {
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Overview);
    let option = ElementId::from;
    screen.wait(cx, "the options", |window, _| window.try_find(option("1")).is_some());
    screen.settle(cx);
    let places = |cx: &mut TestAppContext| screen.update(cx, |window, _| ["0", "1"].map(|value| window.find(option(value)).bounds()));
    let before = places(cx);
    screen.click(cx, option("1"));
    screen.settle(cx);
    assert_eq!(places(cx), before);
    screen.close(cx);
}

#[gpui_kit::test]
fn a_dialog_is_accepted_with_its_button(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "select-all");
    screen.click(cx, "add_to_album");
    cx.simulate_input(screen.window, "Trip");
    screen.click(cx, "ok");
    let server = screen.world.server_a.clone();
    screen.wait(cx, "the album", |_, _| server.state().albums.iter().any(|album| album.title == "Trip"));
    screen.close(cx);
}

#[gpui_kit::test]
fn recovery_waits_for_the_review(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let old: Vec<_> = screen.world.server_a.active().into_iter().map(|item| item.media_key).collect();
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.click(cx, "mark");
    screen.click(cx, "check-all");
    screen.click(cx, "start-recovery");
    assert!(screen.world.transfers(&screen.world.a).is_empty(), "nothing starts before the answer");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the copies", |_, _| {
        let transfers = world.transfers(&world.a);
        transfers.len() == 5 && transfers.iter().all(|t| t.state == TransferState::AwaitingReview)
    });
    assert!(old.iter().all(|key| !world.server_a.item(key).is_trashed()), "old items stay until the review");
    screen.settle(cx);
    screen.click(cx, "check-ready");
    screen.click(cx, "approve");
    screen.click(cx, "ok");
    screen.wait(cx, "the review", |_, _| old.iter().all(|key| world.server_a.item(key).is_trashed()));
    assert_eq!(world.server_a.active().len(), 5);
    screen.close(cx);
}

#[gpui_kit::test]
fn experimental_features_need_consent(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, |world| world.hub.update_settings(|s| s.experimental_enabled = false).unwrap());
    screen.go(cx, Destination::Settings);
    screen.click(cx, "experimental");
    cx.run_until_parked();
    assert!(!screen.world.hub.settings().experimental_enabled);
    screen.click(cx, "ok");
    let hub = screen.world.hub.clone();
    screen.wait(cx, "the setting", |_, _| hub.settings().experimental_enabled);
    screen.close(cx);
}

#[gpui_kit::test]
fn photos_are_selected_with_their_box(cx: &mut TestAppContext) {
    let _language = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Library);
    let boxes: Vec<_> = screen.world.server_a.active().iter().map(|item| named(format!("select-{}", item.media_key))).collect();
    let chosen = |cx: &mut TestAppContext| {
        screen.settle(cx);
        screen.update(cx, |window, _| boxes.iter().filter(|id| window.find((*id).clone()).checked() == Some(true)).count())
    };
    // The grid, the list and the table.
    for layout in ["0", "1", "2"] {
        screen.click(cx, ElementId::from(layout));
        screen.settle(cx);
        for (index, id) in boxes.iter().take(3).enumerate() {
            screen.click(cx, id.clone());
            assert_eq!(chosen(cx), index + 1, "layout {layout}");
        }
        // Nothing else opens because of it.
        screen.update(cx, |window, _| assert!(window.try_find("save-caption").is_none(), "layout {layout}"));
        for (index, id) in boxes.iter().take(3).enumerate() {
            screen.click(cx, id.clone());
            assert_eq!(chosen(cx), 2 - index, "layout {layout}");
        }
    }
    screen.close(cx);
}

fn named(id: String) -> ElementId {
    ElementId::Name(id.into())
}
