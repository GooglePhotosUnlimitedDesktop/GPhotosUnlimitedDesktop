//! The questions the pages ask, on a library of 100 000 photos in 2 000
//! albums. A plan that compares everything with everything takes minutes
//! here, so the generous limit still finds it on a slow computer.
//!
//! A fifth of that without optimization.
//!
//! `cargo test --release -p storage --test large -- --nocapture` shows times.

use domain::{Album, AlbumSharing, MediaItem, MediaKind, Origin, QuotaState};
use std::time::{Duration, Instant};
use storage::{Db, MediaFilter, SortBy, SyncState};

const PHOTOS: usize = if cfg!(debug_assertions) { 20_000 } else { 100_000 };
const ALBUMS: usize = PHOTOS / 50;
const LIMIT: Duration = Duration::from_secs(5);

fn photo(n: usize) -> MediaItem {
    MediaItem {
        media_key: format!("AF1Qip{:038}", n * 7919 % PHOTOS),
        dedup_key: format!("{n:027}"),
        is_canonical: true,
        file_name: format!("IMG_{n:06}.jpg"),
        kind: if n.is_multiple_of(9) { MediaKind::Video } else { MediaKind::Photo },
        origin: Origin::Own,
        size_bytes: (n * 7919 % 9_000_000) as u64,
        quota: if n.is_multiple_of(2) { QuotaState::Charged(1 + n as u64) } else { QuotaState::Free },
        taken_at_ms: 1_200_000_000_000 + n as i64 * 4_000_000,
        uploaded_at_ms: 1_700_000_000_000 + (n * 31 % PHOTOS) as i64,
        is_favorite: n.is_multiple_of(50),
        caption: n.is_multiple_of(20).then(|| "a day at the beach".into()),
        ..Default::default()
    }
}

#[test]
fn a_large_library_answers_quickly() {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("library.db")).unwrap();
    let account = db.add_profile("a@example.com").unwrap().id;
    let album = |n: usize| format!("ALBUM{n:05}");
    let albums: Vec<_> = (0..ALBUMS)
        .map(|n| Album {
            album_key: album(n),
            collection_id: album(n),
            title: format!("Album {n}"),
            total_items: 25,
            sharing: AlbumSharing::Private,
        })
        .collect();

    let mut slowest = (Duration::ZERO, "");
    let mut time = |name: &'static str, ask: &mut dyn FnMut()| {
        let start = Instant::now();
        ask();
        let took = start.elapsed();
        println!("{name:32} {took:>12.1?}");
        slowest = slowest.max((took, name));
    };
    let state = SyncState { initialized: true, ..Default::default() };
    let start = Instant::now();
    for page in (0..PHOTOS).collect::<Vec<_>>().chunks(1_000) {
        let mut items: Vec<_> = page.iter().map(|n| photo(*n)).collect();
        // Half of them are also in an album.
        let entries: Vec<_> = page
            .iter()
            .filter(|n| **n % 4 < 2)
            .map(|n| {
                let key = format!("ENTRY{n}");
                MediaItem { media_key: key, is_canonical: false, collection_id: album(n % ALBUMS), quota: QuotaState::Unknown, ..photo(*n) }
            })
            .collect();
        items.extend(entries);
        db.apply_page(&account, &items, if page[0] == 0 { &albums } else { &[] }, &[], &state).unwrap();
    }
    println!("stored in {:.1?}", start.elapsed());

    let all = MediaFilter::default();
    time("count", &mut || assert_eq!(db.count_media(&account, &all).unwrap().0, PHOTOS as u64));
    let sorts = [("newest", SortBy::Newest), ("last uploads", SortBy::Uploaded), ("largest", SortBy::Largest), ("by name", SortBy::Name)];
    for (name, sort) in sorts {
        let filter = MediaFilter { sort, ..Default::default() };
        time(name, &mut || assert_eq!(db.list_media(&account, &filter, 200, 0).unwrap().len(), 200));
        time("  its last page", &mut || assert_eq!(db.list_media(&account, &filter, 200, PHOTOS - 200).unwrap().len(), 200));
    }
    let search = MediaFilter { search: "beach".into(), ..Default::default() };
    time("search", &mut || assert_eq!(db.count_media(&account, &search).unwrap().0, PHOTOS as u64 / 20));
    time("search, first page", &mut || assert_eq!(db.list_media(&account, &search, 200, 0).unwrap().len(), 200));
    let one = MediaFilter { collection_id: Some(album(4)), ..Default::default() };
    time("one album", &mut || assert_eq!(db.list_media(&account, &one, 200, 0).unwrap().len(), 50));
    time("years", &mut || assert!(!db.years(&account).unwrap().is_empty()));
    time("albums", &mut || assert_eq!(db.albums(&account).unwrap().len(), ALBUMS));
    let charged = MediaFilter { charged: true, sort: SortBy::Largest, ..Default::default() };
    time("largest charged", &mut || assert_eq!(db.list_media(&account, &charged, 50, 0).unwrap().len(), 50));
    time("every charged item", &mut || assert_eq!(db.list_media(&account, &charged, usize::MAX >> 1, 0).unwrap().len(), PHOTOS / 2));
    time("storage report", &mut || {
        let report = db.quota_report(&account).unwrap();
        assert_eq!((report.items, report.charged_items), (PHOTOS as u64, PHOTOS as u64 / 2));
        assert_eq!(report.by_album.iter().map(|album| album.items).sum::<u64>(), PHOTOS as u64 / 4);
    });
    time("albums of charged content", &mut || {
        let known = db.charged_collections(&account).unwrap();
        assert_eq!(known.len(), PHOTOS / 4);
        let (content, collections) = known.iter().next().unwrap();
        assert_eq!(*collections, db.collections_of(&account, content).unwrap());
    });
    time("content shared by accounts", &mut || assert!(db.shared_content().unwrap().is_empty()));
    time("charged replacements", &mut || assert!(db.charged_replacements(&account).unwrap().is_empty()));
    time("one page of changes", &mut || {
        let items: Vec<_> = (0..500).map(photo).collect();
        db.apply_page(&account, &items, &[], &[], &state).unwrap();
    });
    assert!(slowest.0 < LIMIT, "{} took {:?}", slowest.1, slowest.0);
}
