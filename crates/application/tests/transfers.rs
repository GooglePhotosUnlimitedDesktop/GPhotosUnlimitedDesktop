mod fake;

use application::{DownloadRequest, Severity, UploadOptions};
use domain::{
    AlbumChoice, BackupFilter, BackupRule, Concurrency, OutputLayout, QuotaState, Schedule, StorageMode, TransferState as T, UploadOrder,
};
use fake::{World, jpeg, mp4, sha1, states};
use std::time::Duration;

fn request(world: &World) -> DownloadRequest {
    DownloadRequest { destination: world.dir.path().join("out"), layout: OutputLayout::Flat, sidecar: true }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_go_to_several_accounts_and_only_once() {
    let world = World::new().await;
    let files = vec![world.file("a.jpg", &jpeg(1)), world.file("b.jpg", &jpeg(2))];
    let accounts = [world.a.clone(), world.b.clone()];
    let options = UploadOptions { album: AlbumChoice::Named("Trip".into()), ..Default::default() };
    let upload = async || world.hub.upload(files.clone(), &accounts, &options).await.unwrap();
    assert_eq!(upload().await, 4);
    for account in &accounts {
        assert_eq!(states(&world.settled(account).await), [(T::Completed, None); 2]);
    }
    upload().await;
    let transfers = world.settled(&world.a).await;
    assert_eq!(transfers.iter().filter(|t| t.state == T::Skipped).count(), 2);
    assert_eq!((world.server_a.active().len(), world.server_b.active().len()), (2, 2));
    assert_eq!(world.server_a.state().albums.len(), 1, "one album, not one per file");
    assert!(files.iter().all(|file| file.exists()));
}

#[tokio::test(flavor = "multi_thread")]
async fn charged_unmetered_uploads_suspend_the_mode_on_that_account() {
    let world = World::new().await;
    world.server_a.state().new_quota = Some(500);
    let files = vec![world.file("a.jpg", &jpeg(1))];
    let unmetered = UploadOptions { mode: StorageMode::OriginalUnmetered, ..Default::default() };
    world.hub.upload(files.clone(), &[world.a.clone(), world.b.clone()], &unmetered).await.unwrap();
    world.settled(&world.a).await;
    world.settled(&world.b).await;
    world.hub.refresh(&world.a).await.unwrap();
    world.hub.refresh(&world.b).await.unwrap();
    assert!(world.hub.account_settings(&world.a).unwrap().unmetered_suspended.is_some());
    assert!(world.hub.account_settings(&world.b).unwrap().unmetered_suspended.is_none());
    let again = world.hub.upload(files, std::slice::from_ref(&world.a), &unmetered).await;
    assert_eq!(again.unwrap_err().code(), "unmetered_suspended");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_download_resumes_and_is_proven() {
    let world = World::new().await;
    let content = mp4(3, 50_000);
    let item = world.server_a.add("../evil:clip.mp4", content.clone());
    world.server_a.state().cut_downloads = (20_000, 1);
    world.hub.refresh(&world.a).await.unwrap();
    world.hub.download(&world.a, &[item], &request(&world)).unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::Completed, None)]);
    let out = world.dir.path().join("out");
    let files: Vec<_> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 2, "the file and its description: {files:?}");
    let video = files.iter().find(|path| path.extension().is_some_and(|e| e == "mp4")).unwrap();
    assert_eq!(sha1(&std::fs::read(video).unwrap()), sha1(&content));
    assert_eq!(world.server_a.state().downloaded, content.len(), "nothing was fetched twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_corrupt_download_never_gets_its_final_name() {
    let world = World::new().await;
    let item = world.server_a.add("clip.mp4", mp4(3, 5_000));
    world.server_a.state().corrupt_downloads = true;
    world.hub.refresh(&world.a).await.unwrap();
    world.hub.download(&world.a, &[item], &request(&world)).unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::NeedsAttention, Some("hash_mismatch"))]);
    let out = world.dir.path().join("out");
    assert!(!out.join("clip.mp4").exists());
    // A virus scanner may hold what was deleted under a name of its own for a
    // moment, so the folder is given time to become empty.
    world.until(|| std::fs::read_dir(&out).unwrap().count() == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_and_downloads_run_side_by_side_within_their_limits() {
    let world = World::new().await;
    world.hub.update_settings(|settings| settings.limits.uploads = Concurrency::Custom(3)).unwrap();
    world.server_a.state().upload_delay = Duration::from_millis(20);
    let items: Vec<_> = (0..20).map(|n| world.server_a.add(&format!("{n}.mp4"), mp4(n, 3000))).collect();
    let files = (100..120).map(|n| world.file(&format!("{n}.jpg"), &jpeg(n))).collect();
    world.hub.refresh(&world.a).await.unwrap();
    world.hub.download(&world.a, &items, &request(&world)).unwrap();
    world.hub.upload(files, std::slice::from_ref(&world.a), &UploadOptions::default()).await.unwrap();
    let transfers = world.settled(&world.a).await;
    assert_eq!(transfers.iter().filter(|t| t.state == T::Completed).count(), 40);
    assert_eq!(world.server_a.state().most_uploads, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_session_pauses_only_its_account() {
    let world = World::new().await;
    world.server_a.state().expired = true;
    let files = vec![world.file("a.jpg", &jpeg(1))];
    world.hub.upload(files, &[world.a.clone(), world.b.clone()], &UploadOptions::default()).await.unwrap();
    assert_eq!(states(&world.settled(&world.a).await), [(T::Paused, Some("sign_in_required"))]);
    assert_eq!(states(&world.settled(&world.b).await), [(T::Completed, None)]);
    let needs = |id| world.hub.profiles().unwrap().into_iter().find(|p| p.id == id).unwrap().needs_sign_in;
    assert!(needs(world.a.clone()) && !needs(world.b.clone()));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_upload_continues_after_a_restart() {
    let mut world = World::new().await;
    world.server_a.state().upload_delay = Duration::from_millis(300);
    let files = vec![world.file("a.jpg", &jpeg(1))];
    world.hub.upload(files, std::slice::from_ref(&world.a), &UploadOptions::default()).await.unwrap();
    world.until(|| world.server_a.state().uploading == 1).await;
    world.restart().await;
    assert!(matches!(world.settled(&world.a).await[0].state, T::Completed | T::Skipped));
    assert_eq!(world.server_a.active().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_partly_accepted_trash_is_reported_item_by_item() {
    let world = World::new().await;
    let items: Vec<_> = (0..4).map(|n| world.server_a.add("p.jpg", jpeg(n))).collect();
    world.server_b.add("p.jpg", jpeg(0));
    world.server_a.state().ignore_trash_of = vec![items[2].dedup_key.clone()];
    let outcome = world.hub.trash(&world.a, &items).await.unwrap();
    assert_eq!(outcome.done, 3);
    assert_eq!(outcome.unconfirmed.iter().map(|item| &item.media_key).collect::<Vec<_>>(), [&items[2].media_key]);
    assert_eq!(world.server_b.active().len(), 1, "the same photo on another account stays");
    assert_eq!(world.hub.restore(&world.a, &items).await.unwrap().done, 4);
    assert_eq!(world.hub.set_favorite(&world.a, &items, true).await.unwrap().done, 4);
    assert_eq!(world.hub.set_archived(&world.a, &items, true).await.unwrap().done, 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn replication_copies_what_is_missing_and_deletes_nothing() {
    let world = World::new().await;
    let item = world.server_a.add("only-in-a.jpg", jpeg(1));
    world.server_a.add("both.jpg", jpeg(2));
    world.server_b.add("both.jpg", jpeg(2));
    world.server_a.edit(&item.media_key, |item| item.is_favorite = true);
    let plan = world.hub.compare_accounts(&world.a, &world.b).await.unwrap();
    assert_eq!(plan.missing.len(), 1);
    world.hub.replicate(&world.a, &world.b, &plan.missing, StorageMode::Original, true).unwrap();
    assert_eq!(states(&world.settled(&world.b).await), [(T::Completed, None)]);
    let copy = world.server_b.active().into_iter().find(|i| i.file_name == "only-in-a.jpg").unwrap();
    assert!(copy.is_favorite && copy.dedup_key == item.dedup_key);
    assert_eq!(world.server_a.active().len(), 2);
}

fn rule(world: &World) -> BackupRule {
    BackupRule {
        id: 0,
        account: world.a.clone(),
        folder: world.dir.path().join("files"),
        recursive: true,
        album: AlbumChoice::None,
        order: None,
        filter: BackupFilter::default(),
        schedule: Schedule::Manual,
        enabled: true,
        last_run_ms: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_doctor_groups_problems_and_retries_a_cause() {
    let world = World::new().await;
    world.file("ok.jpg", &jpeg(1));
    world.file("notes.txt", b"text");
    let mut rule = rule(&world);
    rule.id = world.hub.save_backup_rule(&rule).unwrap();
    assert_eq!(world.hub.run_backup(&rule).await.unwrap().queued, 1);
    world.settled(&world.a).await;
    let gone = world.file("gone.jpg", &jpeg(2));
    world.hub.pause_all(None).unwrap();
    world.hub.upload(vec![gone.clone()], std::slice::from_ref(&world.a), &UploadOptions::default()).await.unwrap();
    std::fs::remove_file(&gone).unwrap();
    world.until(|| world.transfers(&world.a).iter().any(|t| t.state == T::Failed)).await;

    let report = world.hub.diagnose(&world.a).await.unwrap();
    assert_eq!(report.failures.iter().map(|group| (group.code.as_str(), group.items)).collect::<Vec<_>>(), [("file_missing", 1)]);
    let folder = &report.folders[0];
    assert_eq!((folder.files, folder.backed_up, folder.unsupported), (1, 1, 1));
    assert!(report.findings.iter().any(|finding| finding.code == "transfers_failed" && finding.severity == Severity::Problem));

    std::fs::write(&gone, jpeg(2)).unwrap();
    assert_eq!(world.hub.retry_cause(&world.a, "file_missing").unwrap(), 1);
    let transfers = world.settled(&world.a).await;
    assert!(transfers.iter().all(|t| t.state == T::Completed), "{:?}", states(&transfers));
    let retried = transfers.iter().find(|t| t.name == "gone.jpg").unwrap();
    assert_eq!(world.hub.db().transfer_errors(retried.id).unwrap().len(), 1, "the history is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn local_files_are_recycled_only_with_proof() {
    let world = World::new().await;
    let file = world.file("a.jpg", &jpeg(1));
    let kept = world.hub.recycle_backed_up(&world.a, vec![file.clone()]).await.unwrap();
    assert_eq!((kept.recycled, kept.kept), (0, 1));
    // Also when the server only has it in the trash, or on another account.
    let item = world.server_a.add("a.jpg", jpeg(1));
    world.server_a.edit(&item.media_key, |item| item.trashed_at_ms = 1);
    world.server_b.add("a.jpg", jpeg(1));
    assert_eq!(world.hub.recycle_backed_up(&world.a, vec![file.clone()]).await.unwrap().kept, 1);
    assert!(file.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_disk_without_room_starts_nothing() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.hub.update_settings(|settings| settings.free_space_reserve = domain::SpaceReserve::Custom(u64::MAX)).unwrap();
    world.recover(&world.a, &fake::authorized()).await;
    assert_eq!(states(&world.settled(&world.a).await), [(T::Paused, Some("disk_full"))]);
    let state = world.server_a.state();
    assert_eq!((state.downloaded, state.commits), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_an_account_leaves_the_other_and_the_server_alone() {
    let world = World::new().await;
    world.server_a.add("photo.jpg", jpeg(1));
    world.hub.refresh(&world.a).await.unwrap();
    world.hub.remove_account(&world.a).await.unwrap();
    assert_eq!(world.hub.profiles().unwrap().len(), 1);
    assert!(world.hub.refresh(&world.a).await.is_err());
    assert_eq!(world.server_a.active()[0].quota, QuotaState::Charged(jpeg(1).len() as u64));
}

fn names(world: &World) -> Vec<String> {
    world.server_a.active().into_iter().map(|item| item.file_name).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ordered_backup_uploads_one_by_one_into_folder_albums() {
    let world = World::new().await;
    // Numbered files written in another order, with a second folder.
    for (seed, name) in ["Course/10.mp4", "Course/02.mp4", "Course/Extra/1.mp4", "Course/01.mp4"].into_iter().enumerate() {
        world.file(name, &mp4(seed as u8 + 1, 500));
    }
    world.server_a.state().upload_delay = Duration::from_millis(20);
    let folder = world.dir.path().join("files/Course");
    let mut rule = BackupRule { folder, album: AlbumChoice::Path, order: Some(UploadOrder::Name), ..rule(&world) };
    rule.id = world.hub.save_backup_rule(&rule).unwrap();
    assert_eq!(world.hub.run_backup(&rule).await.unwrap().queued, 4);
    world.settled(&world.a).await;
    assert_eq!(names(&world), ["01.mp4", "02.mp4", "10.mp4", "1.mp4"]);
    assert_eq!(world.server_a.state().most_uploads, 1);
    let mut albums: Vec<_> = world.server_a.state().albums.iter().map(|album| album.title.clone()).collect();
    albums.sort();
    assert_eq!(albums, ["Course", "Course / Extra"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_file_holds_the_ones_after_it() {
    let world = World::new().await;
    let files: Vec<_> = (1..=3).map(|n| world.file(&format!("{n}.mp4"), &mp4(n, 500))).collect();
    let options = UploadOptions { order: Some(UploadOrder::Name), ..Default::default() };
    let removed = files[1].clone();
    world.server_a.state().upload_delay = Duration::from_millis(100);
    world.hub.upload(vec![files[2].clone(), files[0].clone(), removed.clone()], std::slice::from_ref(&world.a), &options).await.unwrap();
    std::fs::remove_file(&removed).unwrap();
    world.until(|| world.transfers(&world.a).iter().any(|t| t.state == T::Failed)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(names(&world), ["1.mp4"], "the third waits for the second");
    std::fs::write(&removed, mp4(2, 500)).unwrap();
    world.hub.retry_cause(&world.a, "file_missing").unwrap();
    world.settled(&world.a).await;
    assert_eq!(names(&world), ["1.mp4", "2.mp4", "3.mp4"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_items_are_downloaded_and_replicated() {
    let world = World::new().await;
    let video = fake::movie(3, (640, 480), 5_100, 3_000);
    let clip = world.server_a.add_compressed("clip.avi", video.clone(), (640, 480), Some(5_000));
    let odd = world.server_a.add_compressed("odd.mp4", fake::movie(4, (320, 240), 5_000, 3_000), (640, 480), Some(5_000));
    world.server_a.edit(&clip.media_key, |item| item.is_favorite = true);
    world.hub.refresh(&world.a).await.unwrap();
    let clip = world.server_a.item(&clip.media_key);
    world.hub.download(&world.a, &[clip.clone(), odd], &request(&world)).unwrap();
    let settled = world.settled(&world.a).await;
    let mut ended = states(&settled);
    ended.sort_by_key(|(_, error)| error.is_some());
    assert_eq!(ended, [(T::Completed, None), (T::NeedsAttention, Some("served_unproven"))]);
    let out = world.dir.path().join("out");
    assert_eq!(std::fs::read(out.join("clip.mp4")).unwrap(), video, "named after what it is");
    world.hub.download(&world.a, std::slice::from_ref(&clip), &request(&world)).unwrap();
    assert!(world.settled(&world.a).await.iter().any(|t| t.state == T::Skipped), "it is already there");

    world.hub.replicate(&world.a, &world.b, &[clip], domain::StorageMode::Original, false).unwrap();
    assert_eq!(states(&world.settled(&world.b).await), [(T::Completed, None)]);
    let copy = world.server_b.active().remove(0);
    assert!(copy.is_favorite, "marked under the fingerprint it has there");
    assert_eq!(world.server_b.state().content[&copy.media_key], video);
}
