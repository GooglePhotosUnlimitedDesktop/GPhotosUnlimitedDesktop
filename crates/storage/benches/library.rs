//! What a page of the interface asks of a library with 100,000 items.
//! `cargo bench -p storage`

use criterion::{Criterion, criterion_group, criterion_main};
use domain::{MediaItem, MediaKind, Origin, QuotaState};
use std::hint::black_box;
use storage::{Db, MediaFilter, SortBy, SyncState};

fn item(index: u64) -> MediaItem {
    MediaItem {
        media_key: format!("key-{index}"),
        dedup_key: format!("dedup-{index}"),
        is_canonical: true,
        file_name: format!("IMG_{index:06}.JPG"),
        kind: if index.is_multiple_of(9) { MediaKind::Video } else { MediaKind::Photo },
        origin: Origin::Own,
        size_bytes: 1_000_000 + index * 37 % 9_000_000,
        quota: if index.is_multiple_of(3) { QuotaState::Charged(2_000_000) } else { QuotaState::Free },
        taken_at_ms: 1_300_000_000_000 + (index * 7_919_993 % 480_000_000) as i64 * 1000,
        ..Default::default()
    }
}

fn library(c: &mut Criterion) {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("bench.db")).unwrap();
    let account = db.add_profile("bench@example.com").unwrap().id;
    let items: Vec<_> = (0..100_000).map(item).collect();
    for page in items.chunks(1000) {
        db.apply_page(&account, page, &[], &[], &SyncState::default()).unwrap();
    }
    let mut group = c.benchmark_group("library_100k");
    group.sample_size(10);
    group.bench_function("apply_1000_items", |b| {
        b.iter(|| db.apply_page(&account, &items[..1000], &[], &[], &SyncState::default()).unwrap())
    });
    let newest = MediaFilter::default();
    group.bench_function("first_200_newest", |b| b.iter(|| black_box(db.list_media(&account, &newest, 200, 0).unwrap())));
    group.bench_function("200_from_the_middle", |b| b.iter(|| black_box(db.list_media(&account, &newest, 200, 50_000).unwrap())));
    let charged = MediaFilter { charged: true, sort: SortBy::Largest, ..Default::default() };
    group.bench_function("200_largest_charged", |b| b.iter(|| black_box(db.list_media(&account, &charged, 200, 0).unwrap())));
    let search = MediaFilter { search: "0999".into(), ..Default::default() };
    group.bench_function("count_search", |b| b.iter(|| black_box(db.count_media(&account, &search).unwrap())));
    group.bench_function("storage_audit", |b| b.iter(|| black_box(db.quota_report(&account).unwrap())));
    group.finish();
}

criterion_group!(benches, library);
criterion_main!(benches);
