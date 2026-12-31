//! What a user does on each page, click by click.

#[path = "../../application/tests/fake/mod.rs"]
mod fake;
mod screen;

use desktop_ui::pages::Destination;
use desktop_ui::text;
use domain::{Language, QuotaState, ThemeChoice, TransferState};
use fake::{World, jpeg, mp4};
use gpui_kit::test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{ElementId, MouseMoveEvent, PlatformInput, Role, TestAppContext, Window, point, px};
use screen::{LANGUAGE, Screen, some_photos};

fn named(id: impl Into<String>) -> ElementId {
    ElementId::Name(id.into().into())
}

fn charged(world: &World) {
    some_photos(world);
    for (item, size) in world.server_a.active().into_iter().zip([500, 300, 900, 100, 700]) {
        world.server_a.edit(&item.media_key, |item| item.quota = QuotaState::Charged(size));
    }
}

impl Screen {
    /// Chooses an option of a list that opens on a click.
    fn choose(&self, cx: &mut TestAppContext, id: &'static str, option: &str) {
        self.update(cx, |window, _| assert!(options(window).is_empty(), "{id}: another menu is open"));
        self.click(cx, (named(id), "choice"));
        self.pick(cx, option);
    }

    fn pick(&self, cx: &mut TestAppContext, option: &str) {
        self.settle(cx);
        let item = self.update(cx, |window, _| options(window).into_iter().find(|item| item.label() == Some(option)));
        let item = item.unwrap_or_else(|| {
            let all = self.update(cx, |window, _| options(window).iter().map(|i| i.label().map(str::to_owned)).collect::<Vec<_>>());
            panic!("no option {option:?} in {all:?}")
        });
        let at = item.bounds().center();
        self.update(cx, |window, cx| window.drag(at, at, cx));
        self.settle(cx);
        self.update(cx, |window, _| assert!(options(window).is_empty(), "the menu closes"));
    }
}

fn options(window: &Window) -> Vec<ElementSnapshot> {
    let kinds = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio, Role::ListBoxOption];
    window.elements().into_iter().filter(|e| e.visible() && e.role().is_some_and(|role| kinds.contains(&role))).collect()
}

fn english(cx: &mut TestAppContext, prepare: impl FnOnce(&World)) -> Screen {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    text::set_language(Language::English);
    Screen::open(cx, prepare)
}

#[gpui_kit::test]
fn columns_sort_with_a_click(cx: &mut TestAppContext) {
    let screen = english(cx, charged);
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.settle(cx);
    let order = |cx: &mut TestAppContext| {
        screen.settle(cx);
        screen.update(cx, |window, _| {
            let boxes = window.find_all_by_role(Role::CheckBox).into_iter();
            boxes.filter_map(|b| b.label().map(str::to_owned)).filter(|l| l.ends_with(".jpg")).collect::<Vec<_>>()
        })
    };
    let first = order(cx);
    assert_eq!(first.len(), 5);
    screen.click(cx, ("icon-sort", 2_usize));
    let once = order(cx);
    screen.click(cx, ("icon-sort", 2_usize));
    let twice = order(cx);
    assert_ne!(once, twice, "{first:?}");
    assert_eq!(once.iter().rev().collect::<Vec<_>>(), twice.iter().collect::<Vec<_>>());
    screen.close(cx);
}

#[gpui_kit::test]
fn recovery_takes_only_photos_or_only_videos(cx: &mut TestAppContext) {
    let screen = english(cx, |world| {
        some_photos(world);
        for seed in 1..=2 {
            world.server_a.add(&format!("v{seed}.mp4"), mp4(seed, 4000));
        }
        for item in world.server_a.active() {
            world.server_a.edit(&item.media_key, |item| item.quota = QuotaState::Charged(500));
        }
    });
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.settle(cx);
    let names = |cx: &mut TestAppContext| {
        screen.settle(cx);
        let mut names = screen.update(cx, |window, _| {
            let boxes = window.find_all_by_role(Role::CheckBox).into_iter();
            boxes.filter_map(|b| b.label().map(str::to_owned)).filter(|l| l.contains(".jpg") || l.contains(".mp4")).collect::<Vec<_>>()
        });
        names.sort();
        names
    };
    assert_eq!(names(cx).len(), 7);
    // One of them is kept compressed, and can be left out.
    let packed = screen.world.server_a.active().into_iter().find(|item| item.file_name.ends_with(".jpg")).unwrap();
    screen.world.server_a.edit(&packed.media_key, |item| item.is_original_quality = false);
    screen.click(cx, "scan");
    screen.wait(cx, "the choice", |window, _| window.try_find("compressed").is_some());
    screen.click(cx, "compressed");
    assert_eq!(names(cx).len(), 6);
    assert!(!names(cx).iter().any(|name| name.contains(&packed.file_name)));
    screen.click(cx, "compressed");
    assert_eq!(names(cx).len(), 7);
    screen.click(cx, "check-all");
    screen.click(cx, "recovery-kind");
    screen.pick(cx, "Videos");
    assert_eq!(names(cx), ["v1.mp4", "v2.mp4"]);
    screen.click(cx, "start-recovery");
    screen.click(cx, "ok");
    let world = &screen.world;
    screen.wait(cx, "the start", |_, _| !world.transfers(&world.a).is_empty());
    let mut sent: Vec<_> = world.transfers(&world.a).into_iter().map(|transfer| transfer.name).collect();
    sent.sort();
    assert_eq!(sent, ["v1.mp4", "v2.mp4"], "the photos chosen before were left alone");
    screen.go(cx, Destination::Recovery);
    screen.settle(cx);
    screen.close(cx);
}

#[gpui_kit::test]
fn boxes_stand_in_the_middle_of_their_row(cx: &mut TestAppContext) {
    let screen = english(cx, charged);
    let centers = |cx: &mut TestAppContext, prefix: &str| {
        screen.settle(cx);
        screen.update(cx, |window, _| {
            let boxes = window.find_all_by_role(Role::CheckBox).into_iter();
            let boxes = boxes.filter(|b| format!("{:?}", b.path().last()).contains(prefix));
            let rows = window.elements().into_iter().filter(|e| e.role() == Some(Role::Row)).collect::<Vec<_>>();
            boxes
                .map(|b| {
                    let row = rows.iter().find(|row| b.path().starts_with(row.path())).expect("a box in a row").bounds();
                    f32::from(b.bounds().center().y - row.center().y).abs()
                })
                .collect::<Vec<_>>()
        })
    };
    screen.go(cx, Destination::Recovery);
    screen.click(cx, "scan");
    screen.wait(cx, "the rows", |window, _| window.find_all_by_role(Role::CheckBox).len() > 5);
    let recovery = centers(cx, "check-item");
    assert!(recovery.len() == 5 && recovery.iter().all(|off| *off < 2.), "{recovery:?}");
    // The area of a box is higher than its row, but may not reach the next one.
    let boxes = |cx: &mut TestAppContext| {
        screen.settle(cx);
        screen.update(cx, |window, _| {
            let boxes = window.find_all_by_role(Role::CheckBox).into_iter();
            boxes.filter(|b| format!("{:?}", b.path().last()).contains("check-item")).collect::<Vec<_>>()
        })
    };
    for edge in [-14., -8., 0., 8., 14.] {
        let mut at = boxes(cx)[2].bounds().center();
        at.y += gpui_kit::px(edge);
        let before: Vec<_> = boxes(cx).iter().map(|b| b.checked()).collect();
        screen.update(cx, |window, cx| window.drag(at, at, cx));
        let after: Vec<_> = boxes(cx).iter().map(|b| b.checked()).collect();
        let changed: Vec<_> = (0..5).filter(|n| before[*n] != after[*n]).collect();
        assert!(changed == [2] || edge.abs() > 8. && changed.is_empty(), "{edge}: {changed:?}");
    }
    screen.close(cx);
}

#[gpui_kit::test]
fn settings_are_saved_as_chosen(cx: &mut TestAppContext) {
    let screen = english(cx, some_photos);
    let hub = screen.world.hub.clone();
    screen.go(cx, Destination::Settings);
    screen.choose(cx, "theme", "Dark");
    screen.wait(cx, "the theme", |_, _| hub.settings().theme == ThemeChoice::Dark);
    screen.choose(cx, "lane-uploads", "Unlimited");
    screen.wait(cx, "the limit", |_, _| hub.settings().limits.uploads == domain::Concurrency::Unlimited);
    screen.close(cx);
}

#[gpui_kit::test]
fn the_library_is_narrowed(cx: &mut TestAppContext) {
    let screen = english(cx, |world| {
        charged(world);
        world.server_a.edit(&world.server_a.active()[0].media_key.clone(), |item| item.quota = QuotaState::Free);
    });
    screen.go(cx, Destination::Library);
    let shows = |cx: &mut TestAppContext, count: usize, what: &str| {
        screen.wait(cx, what, |window, _| window.find_all_by_role(Role::CheckBox).len() == count);
    };
    shows(cx, 5, "the library");
    for (option, count) in [("Free", 1), ("Takes up quota", 4), ("Everything", 5)] {
        screen.click(cx, "show");
        screen.pick(cx, option);
        shows(cx, count, option);
    }
    screen.close(cx);
}

#[gpui_kit::test]
fn the_last_uploads_are_shown_first(cx: &mut TestAppContext) {
    let screen = english(cx, |world| {
        some_photos(world);
        for (item, at) in world.server_a.active().into_iter().zip([3, 1, 5, 2, 4]) {
            world.server_a.edit(&item.media_key, |item| item.uploaded_at_ms = 1_700_000_000_000 + at);
        }
    });
    screen.go(cx, Destination::Library);
    screen.settle(cx);
    screen.click(cx, "sort");
    screen.pick(cx, "Recently uploaded");
    screen.settle(cx);
    let mut items = screen.world.server_a.active();
    items.sort_by_key(|item| std::cmp::Reverse(item.uploaded_at_ms));
    let at = screen.update(cx, |window, _| {
        items.iter().map(|item| window.find(named(format!("select-{}", item.media_key))).bounds().origin).collect::<Vec<_>>()
    });
    assert!(at.is_sorted_by_key(|at| (at.y, at.x)), "{at:?}");
    screen.close(cx);
}

#[gpui_kit::test]
fn a_photo_opens_and_its_menu_works(cx: &mut TestAppContext) {
    let screen = english(cx, some_photos);
    let server = screen.world.server_a.clone();
    let key = server.active()[1].media_key.clone();
    screen.go(cx, Destination::Library);
    screen.wait(cx, "the photo", |window, _| window.try_find(named(format!("select-{key}"))).is_some());
    screen.settle(cx);
    let at = screen.update(cx, |window, _| window.find(named(format!("select-{key}"))).bounds().center())
        + gpui_kit::point(gpui_kit::px(80.), gpui_kit::px(60.));
    screen.update(cx, |window, cx| window.drag(at, at, cx));
    screen.wait(cx, "the details", |window, _| window.try_find("save-caption").is_some());
    screen.settle(cx);
    screen.update(cx, |window, cx| window.press("escape", cx));
    screen.wait(cx, "the details to close", |window, _| window.try_find("save-caption").is_none());
    screen.settle(cx);
    screen.update(cx, |window, cx| {
        use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Right,
                position: at,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Right,
                position: at,
                modifiers: Default::default(),
                click_count: 1,
            }),
            cx,
        );
    });
    screen.pick(cx, "Favorite");
    screen.wait(cx, "the favorite", |_, _| server.item(&key).is_favorite);
    screen.close(cx);
}

#[gpui_kit::test]
fn favorites_are_shown_added_and_removed(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let (a, server) = (screen.world.a.clone(), screen.world.server_a.clone());
    let keys: Vec<_> =
        screen.world.hub.db().list_media(&a, &Default::default(), 10, 0).unwrap().into_iter().map(|item| item.media_key).collect();
    screen.go(cx, Destination::Library);
    let star = named(format!("star-{}", keys[0]));
    screen.wait(cx, "the photos", |window, _| window.try_find(star.clone()).is_some());
    screen.click(cx, star.clone());
    screen.wait(cx, "the favorite", |_, _| server.item(&keys[0]).is_favorite);
    assert_eq!(keys.iter().filter(|key| server.item(key).is_favorite).count(), 1);

    screen.click(cx, "only-favorites");
    screen.wait(cx, "only the favorite", |window, _| {
        window.try_find(star.clone()).is_some() && window.try_find(named(format!("star-{}", keys[1]))).is_none()
    });
    screen.click(cx, named(format!("select-{}", keys[0])));
    screen.click(cx, "unfavorite");
    screen.wait(cx, "none left", |window, _| !server.item(&keys[0]).is_favorite && window.try_find(star.clone()).is_none());
    screen.close(cx);
}

/// The rows were as wide as their text, and half of the page was empty.
#[gpui_kit::test]
fn the_rows_of_the_list_fill_the_page(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let star = named(format!("star-{}", screen.world.server_a.active()[0].media_key));
    screen.go(cx, Destination::Library);
    screen.wait(cx, "the photos", |window, _| window.try_find(star.clone()).is_some());
    let list = screen.update(cx, |window, _| {
        let all = window.elements();
        all.iter().find(|e| e.label() == Some("List")).expect("the list").path().last().unwrap().clone()
    });
    screen.click(cx, list);
    screen.settle(cx);
    screen.update(cx, |window, _| {
        let (star, page) = (window.find(star.clone()).bounds(), window.viewport_size().width);
        assert!(star.right() > page - px(80.), "{star:?} of {page:?}");
    });
    screen.close(cx);
}

#[gpui_kit::test]
fn repeated_files_fill_the_page_and_one_always_stays(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, |world| {
        world.file("one.jpg", &fake::jpeg(1));
        world.file("two.jpg", &fake::jpeg(1));
    });
    let folder = screen.world.file("three.jpg", &fake::jpeg(1)).parent().unwrap().to_path_buf();
    screen.go(cx, Destination::Duplicates);
    screen.click(cx, named("folder"));
    cx.simulate_path_prompt_response(|_| Some(vec![folder]));
    let reveal = |line: usize| ElementId::from(("reveal", line));
    screen.wait(cx, "the files", |window, _| window.try_find(reveal(3)).is_some());
    screen.update(cx, |window, _| {
        let (last, page) = (window.find(reveal(3)).bounds(), window.viewport_size().width);
        assert!(last.right() > page - px(80.), "{last:?} of {page:?}");
    });
    let discard = |line: usize| ElementId::from(("discard", line));
    screen.click(cx, discard(1));
    screen.click(cx, discard(2));
    screen.settle(cx);
    screen.update(cx, |window, _| {
        assert_eq!([1, 2, 3].map(|line| window.find(discard(line)).checked()), [Some(true), Some(true), Some(false)]);
        assert_eq!(window.find(discard(3)).disabled(), Some(true));
    });
    screen.close(cx);
}

/// Buttons take the pointer for themselves, which hid what belongs to the
/// photo exactly when one pointed at it.
#[gpui_kit::test]
fn the_controls_of_a_photo_stay_while_they_are_used(cx: &mut TestAppContext) {
    let _language = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    let screen = Screen::open(cx, some_photos);
    let key = screen.world.server_a.active()[0].media_key.clone();
    let (star, area) = (named(format!("star-{key}")), named(format!("star-area-{key}")));
    let (tick, tick_area) = (named(format!("select-{key}")), named(format!("select-area-{key}")));
    screen.go(cx, Destination::Library);
    screen.wait(cx, "the photos", |window, _| window.try_find(star.clone()).is_some());
    let seen = |window: &Window| [&area, &tick_area].map(|id| window.find(id.clone()).visible());
    screen.update(cx, |window, _| assert_eq!(seen(window), [false, false], "a quiet photo"));
    // Straight onto each control, then out of the photo again.
    for id in [&star, &tick] {
        let at = screen.update(cx, |window, _| window.find(id.clone()).bounds().center());
        for (at, expected) in [(at, true), (point(px(700.), px(2.)), false)] {
            screen.update(cx, |window, cx| {
                let event = MouseMoveEvent { position: at, pressed_button: None, modifiers: Default::default() };
                window.dispatch_event(PlatformInput::MouseMove(event), cx);
            });
            screen.settle(cx);
            screen.update(cx, |window, _| assert_eq!(seen(window), [expected; 2], "{id:?}"));
        }
    }
    screen.close(cx);
}

#[gpui_kit::test]
fn shortcuts_work_wherever_the_focus_was(cx: &mut TestAppContext) {
    let screen = english(cx, some_photos);
    let open = |cx: &mut TestAppContext, id: &'static str| {
        screen.settle(cx);
        screen.update(cx, |window, _| window.try_find(id).is_some())
    };
    let main = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };
    let press = |cx: &mut TestAppContext, key: &str| {
        let key = format!("{main}-{key}");
        screen.update(cx, |window, cx| window.press(&key, cx));
    };
    press(cx, "l");
    assert!(open(cx, "select-all"), "from the start");
    // The focus was in a page that is gone.
    screen.click(cx, "input-state");
    screen.select(cx, &screen.world.b.clone());
    screen.settle(cx);
    press(cx, "t");
    assert!(open(cx, "pause-all"), "after switching the account");
    press(cx, "l");
    screen.click(cx, "input-state");
    press(cx, "u");
    assert!(open(cx, "start-upload"), "from a text field");
    press(cx, "l");
    assert!(open(cx, "select-all"), "from a hidden text field");
    // After a dialog.
    screen.click(cx, "select-all");
    screen.click(cx, "trash");
    screen.click(cx, "cancel");
    screen.settle(cx);
    press(cx, "t");
    assert!(open(cx, "pause-all"), "after a dialog");
    screen.close(cx);
}

#[gpui_kit::test]
fn the_account_menu_works(cx: &mut TestAppContext) {
    let screen = english(cx, some_photos);
    screen.go(cx, Destination::Library);
    screen.click(cx, "input-state");
    screen.click(cx, "account");
    screen.pick(cx, "Manage accounts");
    screen.settle(cx);
    screen.update(cx, |window, _| assert!(window.try_find("add-account").is_some()));
    screen.close(cx);
}

#[gpui_kit::test]
fn transfers_are_steered(cx: &mut TestAppContext) {
    let screen = english(cx, |world| {
        some_photos(world);
        world.server_a.state().upload_delay = std::time::Duration::from_secs(60);
    });
    let world = &screen.world;
    let files: Vec<_> = (20..24).map(|n| world.file(&format!("{n}.jpg"), &jpeg(n))).collect();
    screen.block(async { world.hub.upload(files, std::slice::from_ref(&world.a), &Default::default()).await.unwrap() });
    screen.go(cx, Destination::Transfers);
    screen.wait(cx, "the rows", |window, _| window.find_all_by_role(Role::CheckBox).len() == 5);
    let id = world.transfers(&world.a)[0].id;
    screen.click(cx, named(format!("check-{id}")));
    screen.click(cx, "pause");
    let state = || world.transfers(&world.a).iter().find(|t| t.id == id).unwrap().state;
    screen.wait(cx, "the pause", |_, _| state() == TransferState::Paused);
    screen.click(cx, "resume");
    screen.wait(cx, "the resumption", |_, _| state() != TransferState::Paused);
    screen.click(cx, "cancel");
    screen.wait(cx, "the cancellation", |_, _| state() == TransferState::Cancelled);
    screen.close(cx);
}

#[gpui_kit::test]
fn a_long_list_of_transfers_is_paged_searched_and_sorted(cx: &mut TestAppContext) {
    let screen = english(cx, |world| {
        let new = |n: u64| storage::NewTransfer {
            account: world.a.clone(),
            batch: "b".into(),
            name: format!("IMG_{n:03}.jpg"),
            size: 1000 - n,
            priority: 0,
            payload: domain::TransferPayload::Recovery { item_id: 0 },
            lane: None,
        };
        world.hub.db().enqueue(&(0..230).map(new).collect::<Vec<_>>()).unwrap();
        world.hub.cancel_all(None, None).unwrap();
    });
    let world = &screen.world;
    screen.wait(cx, "the end of all", |_, _| world.transfers(&world.a).iter().all(|t| t.state == TransferState::Cancelled));
    let named_as = |n: usize| {
        let name = format!("IMG_{n:03}.jpg");
        named(format!("check-{}", world.transfers(&world.a).iter().find(|t| t.name == name).unwrap().id))
    };
    screen.go(cx, Destination::Transfers);
    screen.click(cx, ElementId::NamedChild(std::sync::Arc::new("groups".into()), "2".into()));
    screen.wait(cx, "the pages", |window, _| window.try_find("page-2").is_some() && window.try_find("page-3").is_none());
    // Largest first: the smallest are on the last page.
    screen.click(cx, ("icon-sort", 4_usize));
    screen.wait(cx, "the largest", |window, _| window.try_find(named_as(0)).is_some() && window.try_find(named_as(229)).is_none());
    screen.click(cx, "page-2");
    screen.wait(cx, "the last page", |window, _| window.find("page-on").disabled() == Some(true));
    screen.wait(cx, "its first row", |window, _| window.try_find(named_as(200)).is_some());
    // Another order starts from its first page.
    screen.click(cx, ("icon-sort", 4_usize));
    screen.wait(cx, "the smallest", |window, _| window.try_find(named_as(229)).is_some());
    assert!(screen.update(cx, |window, _| window.find("page-back").disabled() == Some(true)));
    screen.choose(cx, "page-rows", "250");
    screen.wait(cx, "all on one page", |window, _| window.try_find("page-1").is_none() && window.try_find(named_as(229)).is_some());
    let search = screen.update(cx, |window, _| {
        let fields = [Role::SearchInput, Role::TextInput].into_iter().flat_map(|role| window.find_all_by_role(role));
        fields.last().expect("the search").bounds().center()
    });
    screen.update(cx, |window, cx| window.drag(search, search, cx));
    cx.simulate_input(screen.window, "_02");
    screen.wait(cx, "what was searched", |window, _| {
        window.try_find(named_as(29)).is_some() && window.try_find(named_as(229)).is_none() && window.try_find("page-rows").is_none()
    });
    screen.close(cx);
}

#[gpui_kit::test]
fn an_account_is_changed(cx: &mut TestAppContext) {
    let screen = english(cx, some_photos);
    let world = &screen.world;
    screen.go(cx, Destination::Accounts);
    screen.click(cx, named(format!("edit-{}", world.a.as_str())));
    screen.click(cx, "own-limits");
    screen.wait(cx, "own limits", |window, _| {
        world.hub.account_settings(&world.a).unwrap().limits.is_some() && window.try_find((named("lane-uploads"), "choice")).is_some()
    });
    screen.choose(cx, "storage-mode", "Storage saver");
    screen.wait(cx, "the mode", |_, _| world.hub.account_settings(&world.a).unwrap().storage_mode == domain::StorageMode::StorageSaver);
    screen.click(cx, "add-account");
    screen.settle(cx);
    screen.click(cx, "cancel-sign-in");
    screen.settle(cx);
    screen.update(cx, |window, _| assert!(window.try_find("sign-in").is_none()));
    screen.close(cx);
}

#[gpui_kit::test]
fn a_backup_rule_is_made(cx: &mut TestAppContext) {
    let screen = english(cx, |_| {});
    let world = &screen.world;
    let folder = world.file("Camera/one.jpg", &jpeg(1)).parent().unwrap().to_owned();
    screen.go(cx, Destination::Backup);
    screen.click(cx, "add-rule");
    screen.settle(cx);
    screen.click(cx, "rule-folder");
    cx.simulate_path_prompt_response(|_| Some(vec![folder.clone()]));
    screen.settle(cx);
    screen.choose(cx, "rule-when", "Only when asked");
    screen.choose(cx, "rule-kinds", "Photos");
    screen.choose(cx, "album-choice", "One for everything");
    screen.click(cx, "ok");
    screen.wait(cx, "the rule", |_, _| world.hub.db().backup_rules().unwrap().iter().any(|r| r.folder == folder));
    screen.close(cx);
}

#[gpui_kit::test]
fn albums_open_as_folders_inside_folders(cx: &mut TestAppContext) {
    let screen = english(cx, some_photos);
    let (hub, account) = (screen.world.hub.clone(), screen.world.a.clone());
    let photos = screen.world.server_a.active();
    for (index, title) in ["Course / 10 CSS", "Course / 2 HTML", "Course / 2 HTML / Forms", "Trip"].iter().enumerate() {
        screen.block(hub.add_to_album(&account, title, &photos[index..=index])).unwrap();
    }
    screen.go(cx, Destination::Library);
    screen.wait(cx, "the albums", |window, _| window.try_find("album").is_some());
    screen.settle(cx);
    screen.click(cx, "album");
    screen.pick(cx, "Course");
    let folder = |index: usize| ElementId::from(("folder", index));
    screen.wait(cx, "the course", |window, _| window.try_find(folder(1)).is_some());
    screen.update(cx, |window, _| assert!(window.try_find(folder(2)).is_none(), "only what is right inside"));
    // "2 HTML" comes before "10 CSS".
    screen.click(cx, folder(0));
    screen.settle(cx);
    screen.click(cx, folder(0));
    screen.wait(cx, "the lessons", |window, _| window.try_find(folder(0)).is_none());
    screen.click(cx, "folder-up");
    screen.click(cx, "folder-up");
    screen.wait(cx, "the course again", |window, _| window.try_find(folder(1)).is_some());
    screen.click(cx, "folder-up");
    screen.wait(cx, "the whole library", |window, _| window.try_find("folder-up").is_none());
    screen.close(cx);
}
