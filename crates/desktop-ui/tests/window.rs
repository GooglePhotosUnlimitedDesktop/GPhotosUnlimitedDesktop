//! The real window over the real core, with a simulated Google Photos.

#[path = "../../application/tests/fake/mod.rs"]
mod fake;
mod screen;

use application::Update;
use desktop_ui::pages::Destination;
use desktop_ui::text;
use desktop_ui::updates;
use domain::{Language, TransferState};
use fake::jpeg;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, ExternalPaths, FileDropEvent, MouseDownEvent, MouseUpEvent, PlatformInput, TestAppContext, Window, point, px};
use screen::{LANGUAGE, Screen, some_photos};

#[gpui_kit::test]
fn the_window_has_the_name_of_the_program(cx: &mut TestAppContext) {
    let options = cx.update(|cx| desktop_ui::shell::window_options(cx));
    assert_eq!(options.titlebar.and_then(|bar| bar.title).as_deref(), Some("GPhotosUnlimitedDesktop"));
}

#[gpui_kit::test]
fn every_page_opens_in_every_language(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    for (language, tag, _) in text::LANGUAGES {
        screen.world.hub.update_settings(|settings| settings.language = language).unwrap();
        let title = text::in_language(tag, "nav.transfers");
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
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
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
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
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
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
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
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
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

/// Moves the slider of the recovery with a key.
fn level(screen: &Screen, cx: &mut TestAppContext, key: &str) {
    screen.click(cx, "level");
    cx.simulate_keystrokes(screen.window, key);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    screen.settle(cx);
}

/// A level that deletes forever counts only after a yes.
#[gpui_kit::test]
fn deleting_forever_is_warned_about_when_it_is_chosen(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let asked = |cx: &mut TestAppContext| screen.update(cx, |window, _| window.try_find("ok").is_some());
    let can_start = |cx: &mut TestAppContext| screen.update(cx, |window, _| window.find("start-recovery").disabled() != Some(true));
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.click(cx, "check-all");
    screen.wait(cx, "the scan", |window, _| window.find("start-recovery").disabled() != Some(true));
    // A click stands on 4, which uses the trash. Passing over 3 asks nothing.
    screen.click(cx, "level");
    screen.settle(cx);
    assert!(!asked(cx) && can_start(cx));
    level(&screen, cx, "left left");
    assert!(!asked(cx) && can_start(cx));
    // Nothing starts before the question is even there.
    cx.simulate_keystrokes(screen.window, "home");
    assert!(!can_start(cx));
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    screen.settle(cx);
    assert!(asked(cx));
    screen.click(cx, "cancel");
    screen.settle(cx);
    // With the mouse it is asked at the release.
    screen.update(cx, |window, cx| {
        let track = window.find("level").bounds();
        let position = point(track.left() + px(12.), track.center().y);
        window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { position, click_count: 1, ..Default::default() }), cx);
        window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { position, click_count: 1, ..Default::default() }), cx);
    });
    screen.settle(cx);
    assert!(asked(cx));
    screen.click(cx, "cancel");
    screen.settle(cx);
    // Without the yes it is the level beside it: the trash, and no further.
    screen.click(cx, "start-recovery");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the recoveries", |_, _| {
        let transfers = world.transfers(&world.a);
        transfers.len() == 5 && transfers.iter().all(|t| t.state == TransferState::Completed)
    });
    let state = world.server_a.state();
    assert_eq!((state.trash_requests.len(), state.delete_requests.len()), (5, 0));
    drop(state);
    screen.close(cx);
}

#[gpui_kit::test]
fn recovery_deletes_old_items_forever_only_when_turned_on(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let old: Vec<_> = screen.world.server_a.active().into_iter().map(|item| item.media_key).collect();
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    // Back at the last level the review is back, and nothing is removed.
    level(&screen, cx, "home");
    screen.click(cx, "cancel");
    level(&screen, cx, "end");
    screen.click(cx, "check-all");
    screen.click(cx, "start-recovery");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the copies", |_, _| {
        let transfers = world.transfers(&world.a);
        transfers.len() == 5 && transfers.iter().all(|t| t.state == TransferState::AwaitingReview)
    });
    assert!(world.server_a.state().delete_requests.is_empty());
    assert!(old.iter().all(|key| !world.server_a.item(key).is_trashed()));
    screen.close(cx);

    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    level(&screen, cx, "home");
    screen.click(cx, "ok");
    screen.settle(cx);
    screen.click(cx, "check-all");
    screen.click(cx, "start-recovery");
    assert!(screen.world.transfers(&screen.world.a).is_empty(), "nothing starts before the answer");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the deletion", |_, _| {
        let transfers = world.transfers(&world.a);
        transfers.len() == 5 && transfers.iter().all(|t| t.state == TransferState::Completed)
    });
    let state = world.server_a.state();
    assert_eq!(state.delete_requests.len(), 5);
    assert!(state.items.len() == 5 && state.items.iter().all(|item| !item.is_trashed()));
    drop(state);
    screen.close(cx);
}

#[gpui_kit::test]
fn each_account_keeps_its_own_work(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let (a, b) = (screen.world.a.clone(), screen.world.b.clone());
    let can_start = |window: &mut Window| window.try_find("start-recovery").is_some_and(|button| button.disabled() != Some(true));
    screen.go(cx, Destination::Recovery);
    // Switched away while the scan still runs.
    screen.click(cx, "scan");
    screen.select(cx, &b);
    screen.settle(cx);
    screen.update(cx, |window, _| assert!(window.try_find("check-all").is_none(), "the other account has no scan"));
    screen.select(cx, &a);
    screen.click(cx, "check-all");
    screen.wait(cx, "the selection", |window, _| can_start(window));

    // Switching reads the other library by itself.
    screen.world.server_b.add("new.jpg", jpeg(77));
    screen.select(cx, &b);
    let world = &screen.world;
    screen.wait(cx, "the new photo", |_, _| world.hub.db().count_media(&b, &Default::default()).unwrap().0 == 6);
    screen.update(cx, |window, _| assert!(!can_start(window), "the selection stays with its account"));

    screen.select(cx, &a);
    screen.wait(cx, "the same selection", |window, _| can_start(window));
    screen.click(cx, "start-recovery");
    screen.click(cx, "ok");
    screen.wait(cx, "the recoveries", |_, _| world.transfers(&a).len() == 5);
    assert!(world.transfers(&b).is_empty());
    screen.close(cx);
}

#[gpui_kit::test]
fn recovery_waits_for_the_review(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let old: Vec<_> = screen.world.server_a.active().into_iter().map(|item| item.media_key).collect();
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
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
    // Copies are asked about together, and one that is gone loses its choice.
    let lost = world.hub.db().recovery_items(&world.a, 1).unwrap().remove(0).item;
    let (copy, kept) = (lost.new_media_key.unwrap(), lost.original.media_key);
    world.server_a.edit(&copy, |copy| copy.trashed_at_ms = 5);
    screen.click(cx, "check-chosen");
    screen.wait(cx, "the check", |window, _| window.find("check-chosen").disabled() != Some(true));
    screen.click(cx, "approve");
    screen.click(cx, "ok");
    screen.wait(cx, "the review", |_, _| old.iter().filter(|key| **key != kept).all(|key| world.server_a.item(key).is_trashed()));
    screen.settle(cx);
    assert!(!world.server_a.item(&kept).is_trashed(), "its copy is gone");
    assert_eq!(world.server_a.active().len(), 5);
    screen.close(cx);
}

#[gpui_kit::test]
fn experimental_features_need_consent(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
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
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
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

#[gpui_kit::test]
fn a_first_try_takes_few_items_and_shows_their_proof(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, |world| {
        for seed in 0..15 {
            world.server_a.add(&format!("photo-{seed}.jpg"), jpeg(seed));
        }
    });
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.click(cx, "check-all");
    screen.click(cx, "choose-few");
    screen.click(cx, "start-recovery");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the copies", |_, _| {
        let transfers = world.transfers(&world.a);
        transfers.len() == 10 && transfers.iter().all(|t| t.state == TransferState::AwaitingReview)
    });
    screen.settle(cx);
    let item = world.hub.db().recovery_items(&world.a, 1).unwrap().remove(0);
    screen.click(cx, named(format!("proof-{}", item.id)));
    screen.wait(cx, "the proof", |window, _| window.try_find("proof-holds").is_some());
    // The next look tells what changed at the server.
    world.server_a.edit(item.item.new_media_key.as_deref().unwrap(), |copy| copy.trashed_at_ms = 5);
    screen.click(cx, "check-again");
    screen.wait(cx, "the doubt", |window, _| window.try_find("proof-open").is_some());
    assert!(world.server_a.state().trash_requests.is_empty(), "looking changes nothing");
    screen.close(cx);
}

#[gpui_kit::test]
fn the_list_of_recoveries_is_tidied(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.go(cx, Destination::Recovery);
    // Without a modified copy the server gives the old item back.
    screen.click(cx, "scan");
    screen.click(cx, "mark");
    screen.click(cx, "check-all");
    screen.click(cx, "start-recovery");
    screen.click(cx, "ok");
    let world = &screen.world;
    let refused = || world.transfers(&world.a).iter().filter(|t| t.state == TransferState::NeedsAttention).count();
    screen.wait(cx, "three refusals", |_, _| refused() == 3);
    screen.settle(cx);
    let stopped = refused();
    // From the transfers, only the chosen one leaves.
    screen.go(cx, Destination::Transfers);
    screen.settle(cx);
    let before = world.transfers(&world.a).len();
    screen.update(cx, |window, _| assert_eq!(window.find("remove").disabled(), Some(true), "nothing is chosen"));
    assert!(stopped == 3 && before == 5);
    let failed = world.transfers(&world.a).into_iter().find(|t| t.state == TransferState::NeedsAttention).unwrap();
    screen.click(cx, ElementId::NamedChild(std::sync::Arc::new("groups".into()), "1".into()));
    screen.click(cx, named(format!("check-{}", failed.id)));
    screen.click(cx, "remove");
    screen.wait(cx, "the shorter list", |_, _| world.transfers(&world.a).len() == before - 1);
    assert_eq!(world.server_a.active().len(), 5, "only the list changed");
    screen.go(cx, Destination::Recovery);
    screen.settle(cx);
    screen.update(cx, |window, _| {
        assert!(window.try_find("clear").is_some());
        assert_eq!(window.find("retry").disabled(), Some(true), "nothing is chosen");
        assert_eq!(window.find("check-chosen").disabled(), Some(true), "nothing is ready");
    });
    screen.close(cx);
}

/// A press on the title bar moves the window and never reaches a button on it.
#[gpui_kit::test]
fn the_sidebar_folds_from_the_top_of_the_page(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let place = |id: &'static str, cx: &mut TestAppContext| screen.update(cx, |window, _| window.find(id).bounds());
    let open = place("toggle-sidebar", cx);
    // Only Windows and some Linux desktops draw their buttons inside the window.
    #[cfg(windows)]
    assert!(open.top() >= place("close", cx).bottom(), "{open:?} is on the title bar");
    assert!(open.top() >= gpui_kit::component::TITLE_BAR_HEIGHT, "{open:?} is on the title bar");
    assert!(open.right() <= place("account", cx).left() && open.left() >= px(240.), "{open:?} is not first on the page");
    screen.click(cx, "toggle-sidebar");
    screen.settle(cx);
    assert_eq!(place("toggle-sidebar", cx).left(), open.left() - px(160.));
    screen.click(cx, "toggle-sidebar");
    screen.settle(cx);
    assert_eq!(place("toggle-sidebar", cx), open);
    screen.close(cx);
}

#[gpui_kit::test]
fn a_newer_version_is_offered_and_waits_for_a_yes(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.settle(cx);
    assert!(screen.update(cx, |window, _| window.try_find("update").is_none()), "nothing to update to");
    let page = "https://github.com/own/releases/tag/v9.0.0".to_owned();
    let update = Update { version: "9.0.0".into(), page: page.clone(), package: None };
    screen.update(cx, |_, cx| updates::found(update, cx));
    screen.click(cx, "update");
    screen.wait(cx, "the question", |window, _| window.try_find("ok").is_some());
    assert_eq!(cx.opened_url(), None, "nothing happens before the answer");
    // A copy built here cannot replace itself.
    screen.click(cx, "ok");
    assert_eq!(cx.opened_url(), Some(page));
    screen.close(cx);
}

#[gpui_kit::test]
fn the_about_page_leads_to_the_project(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    screen.click(cx, "about");
    let project = env!("CARGO_PKG_REPOSITORY");
    for (link, path) in [
        ("open-source", ""),
        ("open-news", "/releases"),
        ("open-problem", "/issues"),
        ("open-license", "/blob/main/LICENSE"),
        ("open-third-party", "/blob/main/THIRD_PARTY_NOTICES.md"),
    ] {
        screen.click(cx, link);
        assert_eq!(cx.opened_url(), Some(format!("{project}{path}")), "{link}");
    }
    screen.click(cx, "copy-details");
    let copied = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    assert!(copied.contains(env!("CARGO_PKG_VERSION")), "{copied}");
    screen.close(cx);
}
