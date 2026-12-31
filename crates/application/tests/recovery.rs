mod fake;

use domain::{QuotaState, RecoveryOptions, RecoveryState, TransferState as T, Verdict};
use fake::{World, authorized, jpeg, movie, mp4, states};
use std::time::Duration;

fn temporary_files(world: &World) -> usize {
    let folder = world.hub.cache_dir().join(world.a.as_str());
    std::fs::read_dir(folder).into_iter().flatten().count()
}

#[tokio::test(flavor = "multi_thread")]
async fn charged_items_are_replaced_and_keep_their_metadata() {
    let world = World::new().await;
    let photo = world.server_a.add("photo.jpg", jpeg(1));
    let video = world.server_a.add("video.mp4", mp4(2, 5000));
    world.server_a.edit(&photo.media_key, |item| {
        item.is_favorite = true;
        item.is_archived = true;
        item.caption = Some("Lisbon".into());
    });
    world.hub.add_to_album(&world.a, "Trip", std::slice::from_ref(&photo)).await.unwrap();

    assert_eq!(world.recover(&world.a, &authorized()).await, 2);
    let transfers = world.settled(&world.a).await;
    assert_eq!(states(&transfers), [(T::Completed, None); 2]);

    let active = world.server_a.active();
    assert_eq!(active.len(), 2);
    assert!(active.iter().all(|item| item.quota == QuotaState::Free));
    let new = active.iter().find(|item| item.file_name == "photo.jpg").unwrap();
    assert!(new.is_favorite && new.is_archived);
    assert_eq!((new.caption.as_deref(), new.taken_at_ms), (Some("Lisbon"), photo.taken_at_ms));
    assert!(world.server_a.state().entries.iter().any(|entry| entry.dedup_key == new.dedup_key));
    assert!(world.server_a.item(&video.media_key).is_trashed());
    assert_eq!(temporary_files(&world), 0);

    let done = world.hub.db().recovery_items(&world.a, 10).unwrap();
    for item in &done {
        let (first, second) = (item.item.first_check.unwrap(), item.item.second_check.unwrap());
        assert_eq!((first.verdict, second.verdict), (Verdict::ConfirmedFree, Verdict::ConfirmedFree));
        assert!(second.at_ms > first.at_ms);
    }
    assert!(world.hub.recovery_status(&world.a).unwrap().validation.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn three_charges_in_a_row_stop_the_batch_and_only_that_account() {
    let world = World::new().await;
    for seed in 0..5 {
        world.server_a.add("photo.jpg", jpeg(seed));
    }
    world.server_b.add("photo.jpg", jpeg(9));
    world.server_a.state().new_quota = Some(700);
    world.recover(&world.a, &authorized()).await;
    world.recover(&world.b, &authorized()).await;

    let transfers = world.settled(&world.a).await;
    assert_eq!(transfers.iter().filter(|t| t.error.as_deref() == Some("quota_charged")).count(), 3);
    assert_eq!(transfers.iter().filter(|t| t.state == T::Paused).count(), 2);
    assert_eq!(world.server_a.state().commits, 3, "one after the other, never side by side");
    assert!(world.server_a.state().trash_requests.is_empty());
    let status = world.hub.recovery_status(&world.a).unwrap();
    assert_eq!((status.suspended.as_deref(), status.validation), (Some("quota_charged"), None));
    assert_eq!(temporary_files(&world), 0);
    let plan = world.hub.scan_recovery(&world.a).await.unwrap();
    // Three old items and their charged copies; the two paused ones are under way.
    assert_eq!(plan.eligible.len(), 6);
    // Without asking the server again, the same is known at once.
    let known = world.hub.plan_recovery(&world.a).unwrap();
    assert_eq!((&known.eligible, &known.excluded), (&plan.eligible, &plan.excluded));
    assert!(world.hub.start_recovery(&world.a, &plan.eligible, &authorized()).is_err());

    assert_eq!(states(&world.settled(&world.b).await), [(T::Completed, None)]);
    assert!(world.hub.recovery_status(&world.b).unwrap().suspended.is_none());

    // After the user lifts it, a new trial decides.
    world.server_a.state().new_quota = Some(0);
    world.hub.lift_suspensions(&world.a).unwrap();
    world.hub.resume_all(Some(&world.a)).unwrap();
    let transfers = world.settled(&world.a).await;
    assert_eq!(transfers.iter().filter(|t| t.state == T::Completed).count(), 2);
}

/// The recoveries around it end normally, in whatever order they come.
#[tokio::test(flavor = "multi_thread")]
async fn a_charged_item_is_skipped_and_the_others_go_on() {
    let world = World::new().await;
    for seed in 0..6 {
        world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
    }
    world.hub.refresh(&world.a).await.unwrap();
    let items = world.hub.plan_recovery(&world.a).unwrap().eligible;
    world.server_a.state().charge_names = vec!["1.jpg".into(), "4.jpg".into()];
    world.hub.start_recovery(&world.a, &items, &authorized()).unwrap();
    let transfers = world.settled(&world.a).await;
    assert_eq!(transfers.iter().filter(|t| t.state == T::Completed).count(), 4);
    assert_eq!(transfers.iter().filter(|t| t.error.as_deref() == Some("quota_charged")).count(), 2);
    for item in &items {
        let charged = ["1.jpg", "4.jpg"].contains(&item.file_name.as_str());
        assert_eq!(world.server_a.item(&item.media_key).is_trashed(), !charged, "{}", item.file_name);
    }
    assert!(world.hub.recovery_status(&world.a).unwrap().suspended.is_none());
    assert!(world.hub.account_settings(&world.a).unwrap().unmetered_suspended.is_none());
    assert_eq!(temporary_files(&world), 0, "nothing piles up on the disk");
}

/// Going well in between does not hide that Google charges afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn copies_charged_later_add_up() {
    let world = World::new().await;
    for round in 1..=3 {
        let old = world.server_a.add(&format!("{round}.jpg"), jpeg(round));
        world.hub.refresh(&world.a).await.unwrap();
        let items = [world.hub.db().media_by_key(&world.a, &old.media_key).unwrap().unwrap()];
        world.hub.start_recovery(&world.a, &items, &authorized()).unwrap();
        assert!(world.settled(&world.a).await.iter().all(|t| t.state == T::Completed));
        let name = format!("{round}.jpg");
        let copy = world.server_a.active().into_iter().find(|item| item.file_name == name).unwrap();
        world.server_a.edit(&copy.media_key, |item| item.quota = QuotaState::Charged(900));
        world.hub.refresh(&world.a).await.unwrap();
        assert!(!world.server_a.item(&old.media_key).is_trashed(), "the old one is back");
        assert_eq!(world.hub.recovery_status(&world.a).unwrap().suspended.is_some(), round == 3);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_accounting_is_not_zero() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().new_quota = None;
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("quota_unknown"))]);
    let status = world.hub.recovery_status(&world.a).unwrap();
    assert!(status.validation.is_none() && status.suspended.is_none(), "the next one is a trial again");
    assert!(world.server_a.state().trash_requests.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_charge_between_the_checks_keeps_the_original() {
    let world = World::new().await;
    let original = world.server_a.add("photo.jpg", jpeg(1));
    world.hub.update_settings(|settings| settings.settle_seconds = 1).unwrap();
    world.recover(&world.a, &authorized()).await;
    let first_done = || world.hub.db().recovery_items(&world.a, 1).unwrap()[0].state == RecoveryState::Stabilizing;
    world.until(first_done).await;
    world.server_a.state().charge_after_reads = Some((0, 900));
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("quota_changed"))]);
    assert!(world.server_a.state().trash_requests.is_empty());
    assert!(!world.server_a.item(&original.media_key).is_trashed());
    assert!(world.hub.recovery_status(&world.a).unwrap().validation.is_none(), "the next one is a trial again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_charged_later_brings_the_original_back() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    world.server_a.state().charge_after_reads = Some((0, 900));
    world.hub.refresh(&world.a).await.unwrap();
    let late_charges = || world.hub.account_settings(&world.a).unwrap().late_charges;
    assert_eq!(late_charges(), 1);
    let old = world.server_a.active().into_iter().find(|item| item.quota != QuotaState::Charged(900)).expect("the original is back");
    world.hub.refresh(&world.a).await.unwrap();
    // Brought back once: what the user does with it later is respected.
    world.server_a.edit(&old.media_key, |item| item.trashed_at_ms = 7);
    world.hub.refresh(&world.a).await.unwrap();
    assert!(world.server_a.item(&old.media_key).is_trashed());
    // Counted once.
    assert_eq!(late_charges(), 1);
    assert!(world.hub.recovery_status(&world.a).unwrap().suspended.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_or_other_options_need_a_new_trial() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &authorized()).await;
    world.settled(&world.a).await;
    let valid = || world.hub.recovery_status(&world.a).unwrap().validation;
    assert!(valid().is_some());
    assert!(world.hub.recovery_status(&world.b).unwrap().validation.is_none(), "never shared between accounts");
    world.hub.sign_in("a@example.com").await.unwrap();
    assert!(valid().is_none());

    world.server_a.add("photo2.jpg", jpeg(2));
    world.recover(&world.a, &authorized()).await;
    world.settled(&world.a).await;
    assert!(valid().is_some());
    world.hub.update_settings(|settings| settings.validation_minutes = 0).unwrap();
    assert!(valid().is_none(), "expired");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_marked_copy_the_server_returns_the_same_item() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &RecoveryOptions { mark_copies: false, ..authorized() }).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("server_deduplicates"))]);
    assert_eq!(world.server_a.state().commits, 0);
    assert!(world.server_a.state().trash_requests.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unmarkable_format_does_not_condemn_the_batch() {
    let world = World::new().await;
    world.server_a.add("odd.webp", b"RIFF\0\0\0\0WEBPVP8 ".to_vec());
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &authorized()).await;
    let transfers = world.settled(&world.a).await;
    let state = |name: &str| states(&transfers)[transfers.iter().position(|t| t.name == name).unwrap()];
    assert_eq!(state("odd.webp"), (T::NeedsAttention, Some("marker_unsupported")));
    assert_eq!(state("photo.jpg"), (T::Completed, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn originals_wait_for_approval() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..authorized() }).await;
    let transfers = world.settled(&world.a).await;
    assert_eq!(states(&transfers), [(T::AwaitingReview, None)]);
    assert!(world.server_a.state().trash_requests.is_empty());
    world.hub.approve_recoveries(&[transfers[0].id]).unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().trash_requests.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_trash_request_is_never_repeated_alone() {
    let mut world = World::new().await;
    let original = world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().ignore_trash_of = vec![original.dedup_key.clone()];
    world.recover(&world.a, &authorized()).await;
    let transfers = world.settled(&world.a).await;
    assert_eq!(states(&transfers), [(T::NeedsAttention, Some("trash_unconfirmed"))]);
    world.restart().await;
    world.server_a.state().ignore_trash_of.clear();
    world.hub.lift_suspensions(&world.a).unwrap();
    world.hub.retry(transfers[0].id).unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::AwaitingReview, None)]);
    assert_eq!(world.server_a.state().trash_requests.len(), 1, "asks before sending it again");
    assert_eq!(world.server_a.state().commits, 1, "the replacement is not uploaded twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_after_the_trash_request_is_reconciled() {
    let mut world = World::new().await;
    let original = world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..authorized() }).await;
    let id = world.settled(&world.a).await[0].id;
    world.hub.shutdown().await;
    // What the database holds when the process dies right after the request.
    let db = world.hub.db();
    let mut item = db.recovery_items(&world.a, 1).unwrap().remove(0);
    item.item.trash_requested = true;
    db.advance_recovery(&mut item, RecoveryState::TrashRequested, None).unwrap();
    db.set_transfer_state(id, T::Running, None).unwrap();
    world.server_a.edit(&original.media_key, |item| item.trashed_at_ms = 5);
    world.restart().await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert!(world.server_a.state().trash_requests.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_between_the_checks_continues() {
    let mut world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.hub.update_settings(|settings| settings.settle_seconds = 1).unwrap();
    world.recover(&world.a, &authorized()).await;
    world.until(|| world.hub.db().recovery_items(&world.a, 1).unwrap()[0].state == RecoveryState::Stabilizing).await;
    world.restart().await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().commits, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_commit_answer_does_not_create_a_second_copy() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().lose_commit_answers = 1;
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().commits, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_bytes_and_garbled_answers_stop_before_any_change() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().corrupt_downloads = true;
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("hash_mismatch"))]);
    assert_eq!(world.server_a.state().commits, 0);

    world.server_a.state().garbled = true;
    assert!(world.hub.refresh(&world.a).await.is_err());
    assert_eq!(world.hub.recovery_status(&world.a).unwrap().suspended.as_deref(), Some("incompatible_answer"));
    assert!(world.hub.recovery_status(&world.b).unwrap().suspended.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_larger_than_the_cache_flows_through_it() {
    let world = World::new().await;
    let size = 40_000;
    for seed in 0..12 {
        world.server_a.add(&format!("{seed}.mp4"), mp4(seed, size));
    }
    // Room for about two items at a time.
    world.hub.update_settings(|settings| settings.cache_limit_bytes = Some(2 * (size as u64 + 5000))).unwrap();
    world.recover(&world.a, &authorized()).await;
    let peak = std::sync::atomic::AtomicU64::new(0);
    world
        .until(|| {
            peak.fetch_max(world.hub.live().cache_in_use, std::sync::atomic::Ordering::Relaxed);
            world.transfers(&world.a).iter().all(|t| t.state == T::Completed)
        })
        .await;
    assert!(peak.into_inner() <= 2 * (size as u64 + 5000));
    assert_eq!(world.server_a.active().iter().filter(|item| item.quota == QuotaState::Free).count(), 12);
    assert_eq!((world.hub.live().cache_in_use, temporary_files(&world)), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn more_than_fifty_items_run_without_a_limit() {
    let world = World::new().await;
    world
        .hub
        .update_settings(|settings| {
            settings.limits.uploads = domain::Concurrency::Unlimited;
            settings.limits.downloads = domain::Concurrency::Unlimited;
            settings.cache_limit_bytes = None;
        })
        .unwrap();
    for seed in 0..120 {
        world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
    }
    world.server_a.state().gather = 80;
    world.recover(&world.a, &authorized()).await;
    let transfers = world.settled(&world.a).await;
    assert!(transfers.iter().all(|t| t.state == T::Completed), "{:?}", states(&transfers));
    assert!(world.server_a.state().most_uploads >= 80, "{}", world.server_a.state().most_uploads);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_leaves_the_library_alone() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().upload_delay = Duration::from_secs(60);
    world.recover(&world.a, &authorized()).await;
    world.until(|| world.server_a.state().uploading == 1).await;
    let id = world.transfers(&world.a)[0].id;
    world.hub.cancel(id).unwrap();
    world.server_a.state().upload_delay = Duration::ZERO;
    assert!(world.server_a.state().trash_requests.is_empty());
    assert_eq!(world.server_a.state().commits, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_queue_is_cancelled_at_once() {
    let world = World::new().await;
    for seed in 0..60 {
        world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
    }
    world.server_a.state().upload_delay = Duration::from_secs(60);
    world.recover(&world.a, &authorized()).await;
    world.until(|| world.server_a.state().uploading == 1).await;
    world.hub.cancel_all(Some(&world.a), None).unwrap();
    let transfers = world.settled(&world.a).await;
    assert_eq!(transfers.len(), 60);
    assert!(transfers.iter().all(|t| (t.state, &t.error) == (T::Cancelled, &None)), "{:?}", states(&transfers));
    let items = world.hub.db().recovery_items(&world.a, 100).unwrap();
    assert!(items.iter().all(|item| item.state == RecoveryState::Cancelled));
    // All of them can be asked for again.
    world.server_a.state().upload_delay = Duration::ZERO;
    for transfer in transfers {
        world.hub.retry(transfer.id).unwrap();
    }
    assert!(world.settled(&world.a).await.iter().all(|t| t.state == T::AwaitingReview));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_is_not_accepted_is_sent_once_more() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().refuse_commits = 1;
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().commits, 2);

    let kept = world.server_a.add("other.jpg", jpeg(2));
    world.server_a.state().refuse_commits = 9;
    world.recover(&world.a, &authorized()).await;
    assert!(states(&world.settled(&world.a).await).contains(&(T::Failed, Some("request_refused"))));
    assert_eq!(world.server_a.state().commits, 4, "no more than that");
    assert!(!world.server_a.item(&kept.media_key).is_trashed());
}

/// The server lists the place of a video long after the video itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_place_that_is_listed_late_is_waited_for() {
    let world = World::waiting(Duration::from_secs(60)).await;
    let old = world.server_a.add("photo.jpg", jpeg(1));
    let place = |item: &mut domain::MediaItem| (item.latitude, item.longitude) = (Some(-10.0), Some(-20.0));
    world.server_a.edit(&old.media_key, place);
    world.recover(&world.a, &authorized()).await;
    world.until(|| world.server_a.active().len() == 2).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!world.server_a.item(&old.media_key).is_trashed(), "not before the place is there");
    let copy = world.server_a.active().into_iter().find(|item| item.media_key != old.media_key).unwrap();
    world.server_a.edit(&copy.media_key, place);
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert!(world.server_a.item(&old.media_key).is_trashed());
}

fn forever() -> RecoveryOptions {
    RecoveryOptions { delete_forever: true, ..authorized() }
}

#[tokio::test(flavor = "multi_thread")]
async fn originals_are_deleted_forever_only_when_asked() {
    let world = World::new().await;
    let kept = world.server_a.add("kept.jpg", jpeg(1));
    world.recover(&world.a, &authorized()).await;
    world.settled(&world.a).await;
    assert!(world.server_a.state().delete_requests.is_empty());

    let original = world.server_a.add("photo.jpg", jpeg(2));
    // The comparison is made even if it was turned off.
    world.recover(&world.a, &RecoveryOptions { deep_verify: false, ..forever() }).await;
    assert!(world.settled(&world.a).await.iter().all(|t| t.state == T::Completed));
    let state = world.server_a.state();
    assert_eq!(state.delete_requests, [[original.dedup_key.clone()]]);
    assert_eq!(state.trash_requests.len(), 2, "it goes through the trash first");
    assert!(state.items.iter().all(|item| item.media_key != original.media_key));
    assert!(state.items.iter().any(|item| item.media_key == kept.media_key && item.is_trashed()), "the trash is not emptied");
    assert_eq!(state.items.iter().filter(|item| !item.is_trashed() && item.quota == QuotaState::Free).count(), 2);
    drop(state);
    assert_eq!(temporary_files(&world), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_forever_needs_the_authorization_to_trash() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..forever() }).await;
    let transfers = world.settled(&world.a).await;
    assert_eq!(states(&transfers), [(T::AwaitingReview, None)]);
    world.hub.approve_recoveries(&[transfers[0].id]).unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert!(world.server_a.state().delete_requests.is_empty(), "the review only covers the trash");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ignored_delete_request_is_never_repeated() {
    let mut world = World::new().await;
    let original = world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().ignore_deletes = true;
    world.recover(&world.a, &forever()).await;
    let transfers = world.settled(&world.a).await;
    assert_eq!(states(&transfers), [(T::NeedsAttention, Some("delete_unconfirmed"))]);
    assert!(world.hub.recovery_status(&world.a).unwrap().validation.is_none());
    world.restart().await;
    world.hub.lift_suspensions(&world.a).unwrap();
    world.hub.retry(transfers[0].id).unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().delete_requests.len(), 1);
    assert!(world.server_a.item(&original.media_key).is_trashed(), "it stays in the trash");
}

/// Stops right after the original was trashed, changes something and goes on.
async fn interrupted_before_deleting(change: impl FnOnce(&World, &mut storage::StoredRecovery)) -> World {
    let mut world = World::new().await;
    let original = world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..authorized() }).await;
    let id = world.settled(&world.a).await[0].id;
    world.hub.shutdown().await;
    let db = world.hub.db();
    let mut item = db.recovery_items(&world.a, 1).unwrap().remove(0);
    (item.item.options.trash_authorized, item.item.options.delete_forever) = (true, true);
    item.item.trash_requested = true;
    world.server_a.edit(&original.media_key, |item| item.trashed_at_ms = 5);
    change(&world, &mut item);
    for state in [RecoveryState::TrashRequested, RecoveryState::OriginalTrashed, RecoveryState::RemoteRemovalVerified] {
        db.advance_recovery(&mut item, state, None).unwrap();
    }
    db.set_transfer_state(id, T::Running, None).unwrap();
    world.restart().await;
    world
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_finishes_the_deletion_without_asking_twice() {
    let world = interrupted_before_deleting(|_, _| {}).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().delete_requests.len(), 1);

    let world = interrupted_before_deleting(|_, item| item.item.delete_requested = true).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("delete_unconfirmed"))]);
    assert!(world.server_a.state().delete_requests.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_charged_before_the_deletion_brings_the_original_back() {
    let world = interrupted_before_deleting(|world, item| {
        world.server_a.edit(item.item.new_media_key.as_deref().unwrap(), |copy| copy.quota = QuotaState::Charged(5));
    })
    .await;
    let transfers = world.settled(&world.a).await;
    assert_eq!(states(&transfers), [(T::NeedsAttention, Some("quota_charged"))]);
    assert!(world.server_a.state().delete_requests.is_empty());
    assert_eq!(world.server_a.active().len(), 2, "out of the trash");
}

/// The library still lists the copy, the server itself no longer has it.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_that_vanishes_at_the_last_moment_saves_the_original() {
    for (finds, trashed) in [(3, 0), (4, 1), (5, 1)] {
        let world = World::new().await;
        let original = world.server_a.add("photo.jpg", jpeg(1));
        // The upload and both checks find it, then the question before the trash, after it, or
        // before the deletion, does not.
        world.server_a.state().forget_after_finds = Some(finds);
        world.recover(&world.a, &forever()).await;
        assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("copy_vanished"))]);
        assert!(!world.server_a.item(&original.media_key).is_trashed(), "it is in the library");
        assert_eq!(world.server_a.state().trash_requests.len(), trashed);
        assert!(world.server_a.state().delete_requests.is_empty());
        assert!(world.hub.recovery_status(&world.a).unwrap().validation.is_none(), "the next one goes alone");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_proof_of_a_copy_follows_the_server() {
    let world = World::new().await;
    let photo = world.server_a.add("photo.jpg", jpeg(1));
    world.hub.add_to_album(&world.a, "Trip", std::slice::from_ref(&photo)).await.unwrap();
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..authorized() }).await;
    let transfers = world.settled(&world.a).await;
    let id = world.hub.db().recovery_items(&world.a, 1).unwrap()[0].id;

    let proof = world.hub.recovery_proof(id).await.unwrap();
    assert!(proof.holds(), "{proof:?}");
    assert!(proof.original.is_some_and(|item| !item.is_trashed()), "the old one is still there");
    world.hub.approve_recoveries(&[transfers[0].id]).unwrap();
    world.settled(&world.a).await;
    let proof = world.hub.recovery_proof(id).await.unwrap();
    assert!(proof.holds() && proof.original.is_some_and(|item| item.is_trashed()), "still true after the trash");

    // Whatever changes at the server later is seen, never assumed.
    let copy = proof.copy.unwrap().media_key;
    world.server_a.edit(&copy, |item| item.quota = QuotaState::Charged(5));
    let proof = world.hub.recovery_proof(id).await.unwrap();
    assert_eq!((proof.holds(), proof.now.unwrap().verdict), (false, Verdict::ConfirmedCharged(5)));
    world.server_a.edit(&copy, |item| (item.quota, item.trashed_at_ms) = (QuotaState::Free, 5));
    assert_eq!(world.hub.recovery_proof(id).await.unwrap().now.unwrap().verdict, Verdict::Unavailable);
    world.server_a.edit(&copy, |item| item.trashed_at_ms = 0);
    world.server_a.state().forget_after_finds = Some(0);
    assert_eq!(world.hub.recovery_proof(id).await.unwrap().now.unwrap().verdict, Verdict::NotIndexed);
    // The proof only reads.
    assert_eq!(world.server_a.state().trash_requests.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn clearing_the_list_forgets_nothing_that_matters() {
    use application::Cleared;
    let world = World::new().await;
    // One completed, whose copy costs storage only after the list was cleared.
    world.server_a.add("done.jpg", jpeg(1));
    world.recover(&world.a, &authorized()).await;
    world.settled(&world.a).await;
    let copy = world.server_a.active()[0].media_key.clone();
    let done = [RecoveryState::Completed];
    assert_eq!(world.hub.clear_recoveries(&world.a, &done).unwrap(), Cleared { removed: 1, kept: 0 });
    assert!(world.hub.db().recovery_items(&world.a, 10).unwrap().is_empty() && world.transfers(&world.a).is_empty());
    assert_eq!(world.server_a.active().len(), 1, "nothing changes in the library");
    world.server_a.edit(&copy, |item| item.quota = QuotaState::Charged(5));
    world.hub.refresh(&world.a).await.unwrap();
    assert_eq!(world.hub.account_settings(&world.a).unwrap().late_charges, 1, "the copy is still watched");
    let old = world.server_a.active().into_iter().find(|item| item.media_key != copy).expect("the original is back");
    world.hub.refresh(&world.a).await.unwrap();
    world.server_a.edit(&old.media_key, |item| item.trashed_at_ms = 7);
    world.server_a.edit(&copy, |item| item.quota = QuotaState::Free);
    world.hub.refresh(&world.a).await.unwrap();
    world.hub.lift_suspensions(&world.a).unwrap();

    // One whose original may or may not be in the trash stays on both lists.
    let unclear = world.server_a.add("unclear.jpg", jpeg(2));
    world.server_a.state().ignore_trash_of = vec![unclear.dedup_key.clone()];
    world.recover(&world.a, &authorized()).await;
    world.settled(&world.a).await;
    let stopped = [RecoveryState::NeedsAttention, RecoveryState::Failed];
    assert_eq!(world.hub.clear_recoveries(&world.a, &stopped).unwrap(), Cleared { removed: 0, kept: 1 });
    assert_eq!(world.hub.clear_transfers_in(None, &[T::NeedsAttention]).unwrap(), Cleared { removed: 0, kept: 1 });
    assert_eq!(world.transfers(&world.a).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_for_the_review_is_not_cleared() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..authorized() }).await;
    let id = world.settled(&world.a).await[0].id;
    world.hub.clear_transfers(&[id]).unwrap();
    world.hub.clear_recoveries(&world.a, &RecoveryState::ALL).unwrap();
    assert_eq!(states(&world.transfers(&world.a)), [(T::AwaitingReview, None)]);
    assert_eq!(world.hub.db().recovery_items(&world.a, 10).unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn details_the_server_reads_late_are_waited_for() {
    let world = World::waiting(Duration::from_secs(60)).await;
    world.server_a.add("video.mp4", mp4(1, 5000));
    world.server_a.state().late_details = 6;
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    assert_eq!(world.server_a.state().late_details, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_item_with_a_copy_goes_on_from_it() {
    use application::Cleared;
    let world = World::new().await;
    world.server_a.add("video.mp4", mp4(1, 5000));
    world.server_a.state().late_details = 1000;
    world.recover(&world.a, &authorized()).await;
    let stopped = world.settled(&world.a).await;
    assert_eq!(states(&stopped), [(T::NeedsAttention, Some("metadata_not_kept"))]);
    assert_eq!(world.server_a.active().len(), 2, "the old one stays");
    let states_of = [RecoveryState::NeedsAttention];
    assert_eq!(world.hub.clear_recoveries(&world.a, &states_of).unwrap(), Cleared { removed: 0, kept: 1 });
    world.server_a.state().late_details = 0;
    world.hub.retry(stopped[0].id).unwrap();
    // The approval to trash does not outlive the stop.
    assert_eq!(states(&world.settled(&world.a).await), [(T::AwaitingReview, None)]);
    assert_eq!(world.server_a.state().commits, 1, "nothing is uploaded twice");
}

/// A new scan offers the item again. Its copy is used, not made twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_recovery_goes_on_from_an_earlier_copy() {
    let world = World::new().await;
    let old = world.server_a.add("video.mp4", mp4(1, 5000));
    world.server_a.state().late_details = 1000;
    world.recover(&world.a, &authorized()).await;
    let stopped = world.settled(&world.a).await[0].id;
    world.server_a.state().late_details = 0;
    world.server_a.state().upload_delay = Duration::from_secs(60);
    assert_eq!(world.recover(&world.a, &authorized()).await, 1);
    // The first one is no longer a problem, and trying it again does nothing.
    world.hub.retry(stopped).unwrap();
    let transfers = world.settled(&world.a).await;
    let state = |id| transfers.iter().find(|t| t.id == id).map(|t| (t.state, t.error.as_deref())).unwrap();
    assert_eq!(state(stopped), (T::Cancelled, None));
    assert_eq!(transfers.iter().filter(|t| t.state == T::Completed).count(), 1, "{:?}", states(&transfers));
    assert_eq!(world.server_a.state().commits, 1, "nothing is uploaded twice");
    assert_eq!(world.server_a.active().len(), 1);
    assert!(world.server_a.item(&old.media_key).is_trashed());
    assert_eq!(world.hub.clear_transfers(&[stopped]).unwrap(), application::Cleared { removed: 1, kept: 0 });
}

/// A copy that is gone, or of another kind, is no reason to skip the work.
#[tokio::test(flavor = "multi_thread")]
async fn an_earlier_copy_that_does_not_fit_is_not_used() {
    let world = World::new().await;
    for change in ["trashed", "kept too"] {
        let old = world.server_a.add(&format!("{change}.mp4"), mp4(change.len() as _, 5000));
        world.server_a.state().late_details = 1000;
        world.recover(&world.a, &authorized()).await;
        world.settled(&world.a).await;
        world.server_a.state().late_details = 0;
        let folder = tempfile::tempdir().unwrap();
        let mut options = authorized();
        if change == "trashed" {
            let copy = world.server_a.active().into_iter().find(|i| i.file_name == old.file_name && i.media_key != old.media_key).unwrap();
            world.server_a.edit(&copy.media_key, |item| item.trashed_at_ms = 5);
        } else {
            options.keep_in = Some(folder.path().to_owned());
        }
        let before = world.server_a.state().commits;
        world.recover(&world.a, &options).await;
        world.settled(&world.a).await;
        assert_eq!(world.server_a.state().commits, before + 1, "{change}");
        assert!(world.server_a.item(&old.media_key).is_trashed(), "{change}");
    }
}

/// One thing goes wrong in a batch that runs without review. Whatever it is,
/// every original is in the library afterwards, unless its copy is free.
#[tokio::test(flavor = "multi_thread")]
async fn no_failure_costs_an_original() {
    type Fault = fn(&mut fake::State);
    let faults: &[(&str, Fault)] = &[
        ("copies are charged", |s| s.new_quota = Some(9)),
        ("copies have no accounting", |s| s.new_quota = None),
        ("charged at the first check", |s| s.charge_after_reads = Some((2, 9))),
        ("charged at the second check", |s| s.charge_after_reads = Some((5, 9))),
        ("charged a little later", |s| s.charge_after_reads = Some((8, 9))),
        ("charged once something is trashed", |s| s.charge_after_trash = Some(9)),
        ("wrong bytes", |s| s.corrupt_downloads = true),
        ("details never arrive", |s| s.late_details = 100_000),
        ("the upload is not found", |s| s.forget_after_finds = Some(0)),
        ("the copy vanishes at the first check", |s| s.forget_after_finds = Some(1)),
        ("the copy vanishes at the second check", |s| s.forget_after_finds = Some(2)),
        ("the copy vanishes before the trash", |s| s.forget_after_finds = Some(3)),
        ("the copy vanishes after the trash", |s| s.forget_after_finds = Some(4)),
        ("the answers make no sense", |s| s.garbled = true),
        ("the session ends", |s| s.expired = true),
    ];
    // Also when what is trashed is deleted forever right after.
    for (name, fault, delete_forever) in faults.iter().flat_map(|(name, fault)| [(name, fault, false), (name, fault, true)]) {
        if delete_forever && *name == "charged a little later" {
            continue; // Nothing can undo a deletion that was right at the time.
        }
        let world = World::new().await;
        for seed in 0..4 {
            world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
        }
        // The byte by byte check cannot be left out.
        let options = RecoveryOptions { deep_verify: false, delete_forever, ..authorized() };
        world.hub.refresh(&world.a).await.unwrap();
        let items = world.hub.plan_recovery(&world.a).unwrap().eligible;
        fault(&mut world.server_a.state());
        world.hub.start_recovery(&world.a, &items, &options).unwrap();
        world.settled(&world.a).await;
        // The watchdog reads the library now and then.
        let _ = world.hub.refresh(&world.a).await;
        world.hub.shutdown().await;
        let state = world.server_a.state();
        let there = |old: &&domain::MediaItem| state.items.iter().any(|now| now.media_key == old.media_key && !now.is_trashed());
        assert_eq!(items.iter().filter(there).count(), 4, "{name}, forever {delete_forever}");
        assert!(state.delete_requests.is_empty(), "{name}, forever {delete_forever}");
    }
}

fn level(level: u8) -> RecoveryOptions {
    let mut options = RecoveryOptions::default();
    options.set_level(level);
    options
}

#[tokio::test(flavor = "multi_thread")]
async fn every_level_makes_its_checks_and_ends_as_it_says() {
    for (number, checks, forever) in [(1, 0, true), (2, 0, false), (3, 1, true), (4, 1, false), (5, 2, true), (6, 2, false)] {
        let world = World::new().await;
        let old: Vec<_> = (0..4).map(|seed| world.server_a.add(&format!("{seed}.jpg"), jpeg(seed)).media_key).collect();
        world.recover(&world.a, &level(number)).await;
        let transfers = world.settled(&world.a).await;
        assert!(transfers.iter().all(|t| t.state == T::Completed), "level {number}: {:?}", states(&transfers));
        let done = world.hub.db().recovery_items(&world.a, 10).unwrap();
        // The first one is always proven in full.
        let twice = done.iter().filter(|r| r.item.second_check.is_some()).count();
        let compared = done.iter().filter(|r| r.item.deep_verified).count();
        assert_eq!((twice, compared), (if checks == 2 { 4 } else { 1 }, if checks > 0 { 4 } else { 1 }), "level {number}");
        {
            let state = world.server_a.state();
            assert_eq!((state.trash_requests.len(), state.delete_requests.len()), (4, if forever { 4 } else { 0 }), "level {number}");
            let left = state.items.iter().filter(|item| old.contains(&item.media_key));
            assert_eq!(left.filter(|item| item.is_trashed()).count(), if forever { 0 } else { 4 }, "level {number}");
            assert_eq!(state.items.iter().filter(|item| !item.is_trashed() && item.quota == QuotaState::Free).count(), 4);
        }
        assert_eq!(temporary_files(&world), 0, "level {number}");
        for id in done.iter().map(|r| r.id) {
            assert!(world.hub.recovery_proof(id).await.unwrap().holds(), "level {number}");
        }
    }
}

/// Once the account is proven, only the levels without a check accept a copy
/// whose cost is not known. None accepts a charged one.
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_cost_is_enough_only_without_checks() {
    for number in 1..=6 {
        let world = World::new().await;
        world.server_a.add("first.jpg", jpeg(1));
        world.recover(&world.a, &level(number)).await;
        assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
        let left = |name: &str, seed| {
            let old = world.server_a.add(name, jpeg(seed));
            let world = &world;
            async move {
                world.hub.refresh(&world.a).await.unwrap();
                let item = world.hub.db().media_by_key(&world.a, &old.media_key).unwrap().unwrap();
                world.hub.start_recovery(&world.a, &[item], &level(number)).unwrap();
                world.settled(&world.a).await;
                world.server_a.active().iter().any(|item| item.media_key == old.media_key)
            }
        };
        world.server_a.state().new_quota = None;
        assert_eq!(left("unknown.jpg", 2).await, number > 2, "level {number}");
        world.server_a.state().new_quota = Some(9);
        assert!(left("charged.jpg", 3).await, "level {number}");
    }
}

/// Whatever goes wrong at whatever level: an original only leaves the library
/// when its copy is there.
#[tokio::test(flavor = "multi_thread")]
async fn no_level_leaves_a_photo_without_a_copy() {
    type Fault = fn(&mut fake::State);
    // With `true`, the fault begins with the first copy, so nothing may leave.
    let faults: &[(&str, bool, Fault)] = &[
        ("copies are charged", true, |s| s.new_quota = Some(9)),
        ("copies have no accounting", true, |s| s.new_quota = None),
        ("charged after some time", false, |s| s.charge_after_reads = Some((8, 9))),
        ("charged once something is trashed", true, |s| s.charge_after_trash = Some(9)),
        ("wrong bytes", true, |s| s.corrupt_downloads = true),
        ("details never arrive", true, |s| s.late_details = 100_000),
        ("the copy vanishes before the trash", true, |s| s.forget_after_finds = Some(3)),
        ("the copy vanishes after the trash", true, |s| s.forget_after_finds = Some(4)),
        ("the copies vanish later", false, |s| s.forget_after_finds = Some(9)),
        ("the answers make no sense", true, |s| s.garbled = true),
    ];
    for (name, at_once, fault) in faults {
        for number in 1..=6 {
            let world = World::new().await;
            for seed in 0..4 {
                world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
            }
            world.hub.refresh(&world.a).await.unwrap();
            let items = world.hub.plan_recovery(&world.a).unwrap().eligible;
            fault(&mut world.server_a.state());
            world.hub.start_recovery(&world.a, &items, &level(number)).unwrap();
            world.settled(&world.a).await;
            let _ = world.hub.refresh(&world.a).await;
            world.hub.shutdown().await;
            let done = world.hub.db().recovery_items(&world.a, 10).unwrap();
            let state = world.server_a.state();
            let there = |key: &str| state.items.iter().any(|item| item.media_key == key && !item.is_trashed());
            for item in &items {
                let copy = done.iter().find(|r| r.item.original.media_key == item.media_key).and_then(|r| r.item.new_media_key.clone());
                let safe = there(&item.media_key) || (!at_once && copy.is_some_and(|key| there(&key)));
                assert!(safe, "{name}, level {number}, {}", item.file_name);
            }
        }
    }
}

/// Every combination of the options does what it says, and nothing more.
#[tokio::test(flavor = "multi_thread")]
async fn every_combination_of_options_keeps_its_word() {
    for bits in 0..16 {
        let on = |bit: i32| bits & bit != 0;
        let options =
            RecoveryOptions { mark_copies: on(1), deep_verify: on(2), trash_authorized: on(4), delete_forever: on(8), ..authorized() };
        let world = World::new().await;
        let old = world.server_a.add("photo.jpg", jpeg(1));
        world.recover(&world.a, &options).await;
        let transfers = world.settled(&world.a).await;
        let state = world.server_a.state();
        let original = state.items.iter().find(|item| item.media_key == old.media_key);
        // Without a changed copy the server would return the same item.
        let (expected, place) = match (on(1), on(4), on(8)) {
            (false, ..) => (T::NeedsAttention, Some(false)),
            (true, false, _) => (T::AwaitingReview, Some(false)),
            (true, true, false) => (T::Completed, Some(true)),
            (true, true, true) => (T::Completed, None),
        };
        assert_eq!(transfers[0].state, expected, "{options:?}");
        assert_eq!(original.map(|item| item.is_trashed()), place, "{options:?}");
        assert_eq!(state.trash_requests.len(), usize::from(on(1) && on(4)), "{options:?}");
        assert_eq!(state.delete_requests.len(), usize::from(place.is_none()), "{options:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_original_that_does_not_come_back_is_reported() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.server_a.state().charge_after_trash = Some(9);
    world.server_a.state().ignore_restores = true;
    world.recover(&world.a, &authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("restore_unconfirmed"))]);
    assert!(world.hub.recovery_status(&world.a).unwrap().suspended.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_outlasts_a_long_outage() {
    let world = World::new().await;
    for seed in 0..5 {
        world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
    }
    world.hub.refresh(&world.a).await.unwrap();
    let items = world.hub.plan_recovery(&world.a).unwrap().eligible;
    world.server_a.state().offline = true;
    world.hub.start_recovery(&world.a, &items, &authorized()).unwrap();
    world.until(|| world.transfers(&world.a).iter().any(|t| t.attempts > 7)).await;
    assert!(world.transfers(&world.a).iter().all(|t| t.state != T::Failed));
    world.server_a.state().offline = false;
    assert!(world.settled(&world.a).await.iter().all(|t| t.state == T::Completed));
    assert!(world.server_a.active().iter().all(|item| item.quota == QuotaState::Free));
}

#[tokio::test(flavor = "multi_thread")]
async fn many_copies_are_checked_at_once() {
    let world = World::new().await;
    for seed in 0..12 {
        world.server_a.add(&format!("{seed}.jpg"), jpeg(seed));
    }
    world.recover(&world.a, &RecoveryOptions { trash_authorized: false, ..authorized() }).await;
    world.settled(&world.a).await;
    let items = world.hub.db().recovery_items(&world.a, 20).unwrap();
    let ids: Vec<_> = items.iter().map(|item| item.id).collect();
    assert!(world.hub.recovery_doubts(&world.a, &ids).await.unwrap().is_empty());
    let key = items[3].item.new_media_key.clone().unwrap();
    world.server_a.edit(&key, |copy| copy.trashed_at_ms = 5);
    assert_eq!(world.hub.recovery_doubts(&world.a, &ids).await.unwrap(), [items[3].id]);
    assert!(world.server_a.state().trash_requests.is_empty(), "it only reads");
}

/// Everything below a folder, by name.
fn kept(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.path().is_dir() { found.extend(kept(&entry.path())) } else { found.push(entry.path()) }
    }
    found.sort();
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn originals_are_kept_where_the_user_wants_them() {
    let world = World::new().await;
    let drive = tempfile::tempdir().unwrap();
    // Equal names, and a file of the user's that is in the way.
    for seed in 0..3 {
        world.server_a.add("photo.jpg", jpeg(seed));
    }
    let options = RecoveryOptions { keep_in: Some(drive.path().into()), delete_forever: true, ..authorized() };
    world.recover(&world.a, &options).await;
    assert!(world.settled(&world.a).await.iter().all(|t| t.state == T::Completed));
    let files = kept(drive.path());
    assert_eq!(files.len(), 3, "{files:?}");
    for seed in 0..3 {
        assert!(files.iter().any(|file| std::fs::read(file).unwrap() == jpeg(seed)), "the original itself, not the changed copy");
    }
    let known = world.hub.db().recovery_items(&world.a, 5).unwrap();
    assert!(known.iter().all(|item| item.item.kept_file.as_ref().is_some_and(|file| files.contains(file))));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_kept_original_the_old_item_stays() {
    // Lost, changed at the same size, or the whole drive gone.
    for (case, state, code) in
        [(0, T::NeedsAttention, "keep_lost"), (1, T::NeedsAttention, "keep_lost"), (2, T::Paused, "keep_folder_missing")]
    {
        let world = World::new().await;
        let place = tempfile::tempdir().unwrap();
        let drive = place.path().join("drive");
        std::fs::create_dir(&drive).unwrap();
        let old = world.server_a.add("photo.jpg", jpeg(1));
        world.recover(&world.a, &RecoveryOptions { keep_in: Some(drive.clone()), trash_authorized: false, ..authorized() }).await;
        let id = world.settled(&world.a).await[0].id;
        let file = kept(&drive).remove(0);
        match case {
            0 => std::fs::remove_file(&file).unwrap(),
            1 => std::fs::write(&file, vec![0; jpeg(1).len()]).unwrap(),
            _ => std::fs::rename(&drive, place.path().join("elsewhere")).unwrap(),
        }
        world.hub.approve_recoveries(&[id]).unwrap();
        assert_eq!(states(&world.settled(&world.a).await), [(state, Some(code))]);
        assert!(world.server_a.state().trash_requests.is_empty() && !world.server_a.item(&old.media_key).is_trashed());
        if case == 2 {
            assert!(!drive.exists(), "no folder is made in its place");
            std::fs::rename(place.path().join("elsewhere"), &drive).unwrap();
            world.hub.resume(id).unwrap();
            assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)], "the drive is back");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn originals_are_never_kept_in_a_watched_folder() {
    let world = World::new().await;
    let place = tempfile::tempdir().unwrap();
    let (watched, inside) = (place.path().join("photos"), place.path().join("photos/kept"));
    std::fs::create_dir_all(&inside).unwrap();
    let rule = domain::BackupRule {
        id: 0,
        account: world.a.clone(),
        folder: watched.clone(),
        recursive: true,
        album: Default::default(),
        order: None,
        filter: Default::default(),
        schedule: domain::Schedule::Manual,
        enabled: true,
        last_run_ms: None,
    };
    world.hub.save_backup_rule(&rule).unwrap();
    assert_eq!(world.hub.may_keep_in(&inside).unwrap_err().code(), "keep_folder_watched");
    assert_eq!(world.hub.may_keep_in(&place.path().join("none")).unwrap_err().code(), "keep_folder_missing");
    std::fs::create_dir_all(world.hub.cache_dir()).unwrap();
    assert_eq!(world.hub.may_keep_in(&world.hub.cache_dir()).unwrap_err().code(), "keep_folder_watched");
    // Nor the other way round.
    let other = tempfile::tempdir().unwrap();
    world.hub.may_keep_in(other.path()).unwrap();
    world.hub.update_account_settings(&world.a, |settings| settings.keep_originals_in = Some(other.path().into())).unwrap();
    let error = world.hub.save_backup_rule(&domain::BackupRule { folder: other.path().into(), ..rule }).unwrap_err();
    assert_eq!(error.code(), "backup_folder_keeps");
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_items_are_recovered_from_what_the_server_serves() {
    let world = World::new().await;
    let kept = world.dir.path().join("kept");
    std::fs::create_dir_all(&kept).unwrap();
    let video = movie(3, (1072, 1920), 60_120, 5_000);
    world.server_a.add_compressed("clip.mp4", video.clone(), (1072, 1920), Some(60_000));
    // The picture comes back in another format under its old name.
    world.server_a.add_compressed("picture.heic", jpeg(1), (24, 24), None);
    let options = RecoveryOptions { keep_in: Some(kept.clone()), ..authorized() };
    assert_eq!(world.recover(&world.a, &options).await, 2);
    let ended = world.settled(&world.a).await;
    assert_eq!(states(&ended), [(T::Completed, None); 2], "{ended:?}");
    let active = world.server_a.active();
    assert!(active.len() == 2 && active.iter().all(|item| item.quota == QuotaState::Free && item.is_original_quality));
    let copy = active.iter().find(|item| item.file_name == "clip.mp4").unwrap();
    assert!(world.server_a.state().content[&copy.media_key].starts_with(&video), "the copy holds all that was served");
    let mut names = Vec::new();
    let mut folders = vec![kept];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
            if entry.is_dir() { folders.push(entry) } else { names.push(entry.file_name().unwrap().to_str().unwrap().to_owned()) }
        }
    }
    names.sort();
    assert_eq!(names, ["clip.mp4", "picture.jpg"]);
    assert_eq!(temporary_files(&world), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_compressed_item_that_cannot_be_proven_stays() {
    let world = World::new().await;
    let whole = movie(3, (1072, 1920), 60_000, 5_000);
    world.server_a.add_compressed("smaller.mp4", movie(4, (720, 1280), 60_000, 5_000), (1072, 1920), Some(60_000));
    world.server_a.add_compressed("shorter.mp4", movie(5, (1072, 1920), 30_000, 5_000), (1072, 1920), Some(60_000));
    world.server_a.add_compressed("cut.mp4", whole[..whole.len() - 9].to_vec(), (1072, 1920), Some(60_000));
    world.server_a.add_compressed("page.jpg", b"<html>try later</html>".to_vec(), (24, 24), None);
    world.server_a.add_compressed("unlisted.jpg", jpeg(2), (24, 24), None);
    let key = world.server_a.active().last().unwrap().media_key.clone();
    world.server_a.edit(&key, |item| item.width = None);
    assert_eq!(world.recover(&world.a, &authorized()).await, 5);
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("served_unproven")); 5]);
    assert_eq!(world.server_a.state().commits, 0);
    assert_eq!(world.server_a.active().len(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_compressed_download_starts_again() {
    let world = World::new().await;
    let video = movie(3, (1072, 1920), 60_000, 9_000);
    world.server_a.add_compressed("clip.mp4", video.clone(), (1072, 1920), Some(60_000));
    world.server_a.state().cut_downloads = (4_000, 1);
    let options = RecoveryOptions { deep_verify: false, ..RecoveryOptions::default() };
    world.recover(&world.a, &options).await;
    assert_eq!(world.settled(&world.a).await[0].state, T::AwaitingReview);
    assert!(world.server_a.state().downloaded >= 4_000 + video.len(), "two answers are never put together");
}

#[tokio::test(flavor = "multi_thread")]
async fn storage_saver_copies_are_compared_by_what_they_show() {
    for (made, size, ends) in [
        (movie(8, (1072, 1920), 60_050, 900), (1072, 1920), (T::Completed, None)),
        (movie(8, (1072, 1920), 20_000, 900), (1072, 1920), (T::NeedsAttention, Some("served_unproven"))),
    ] {
        let world = World::new().await;
        world.server_a.add("clip.mp4", mp4(2, 5_000));
        world.server_a.state().compressed_into = Some((made, size, 60_000));
        let options = RecoveryOptions { mode: domain::StorageMode::StorageSaver, ..authorized() };
        world.recover(&world.a, &options).await;
        assert_eq!(states(&world.settled(&world.a).await), [ends]);
        assert_eq!(world.server_a.active().len(), if ends.0 == T::Completed { 1 } else { 2 });
    }
}
