//! Local tools: duplicates and metadata corrections.

mod fake;

use application::{CorrectionPlan, Discard, Progress};
use fake::{World, jpeg};
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
async fn duplicates_are_found_and_the_last_copy_stays() {
    let world = World::new().await;
    let (one, two) = (world.file("one.jpg", &jpeg(1)), world.file("sub/two.jpg", &jpeg(1)));
    world.file("other.jpg", &jpeg(9));
    let folder = one.parent().unwrap().to_owned();
    let progress = Arc::new(Progress::default());
    let groups = world.hub.find_duplicates(folder, false, progress.clone()).await.unwrap();
    assert_eq!((groups.len(), groups[0].files.len()), (1, 2));
    assert_eq!(progress.read(), (3, 3));

    // Discarding each one in favor of the other would lose the picture.
    let both = vec![Discard { file: one.clone(), kept: two.clone() }, Discard { file: two.clone(), kept: one.clone() }];
    assert_eq!(world.hub.recycle_duplicates(both).await.unwrap(), (0, 2));
    // So would relying on a file that is gone.
    let gone = Discard { file: one.clone(), kept: world.dir.path().join("gone.jpg") };
    assert_eq!(world.hub.recycle_duplicates(vec![gone]).await.unwrap(), (0, 1));
    assert!(one.is_file() && two.is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_search_reports_nothing() {
    let world = World::new().await;
    let one = world.file("one.jpg", &jpeg(1));
    world.file("two.jpg", &jpeg(1));
    let progress = Arc::new(Progress::default());
    progress.stop();
    assert!(world.hub.find_duplicates(one.parent().unwrap().to_owned(), true, progress).await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn corrections_are_written_to_copies() {
    let world = World::new().await;
    let dated = world.file("IMG_20240305_101112.jpg", &jpeg(1));
    let undated = world.file("holiday.jpg", &jpeg(2));
    let sidecar = br#"{"title":"holiday.jpg","photoTakenTime":{"timestamp":"1700000000"},"geoData":{"latitude":10.5,"longitude":-20.25}}"#;
    world.file("holiday.jpg.json", sidecar);
    let out = world.dir.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let before = std::fs::read(&dated).unwrap();

    let files = vec![dated.clone(), undated.clone()];
    let outcome = world.hub.write_corrections(files, out.clone(), CorrectionPlan::DateFromName).await.unwrap();
    assert_eq!(outcome.refused, [(undated.clone(), "no_date")]);
    let copy = media_engine::read_metadata(&outcome.written[0]).unwrap();
    assert_eq!(copy.taken_at.unwrap().to_string(), "2024-03-05 10:11:12");
    assert_eq!(std::fs::read(&dated).unwrap(), before);

    let shifted = world.hub.write_corrections(outcome.written, out.clone(), CorrectionPlan::ShiftMinutes(-60)).await.unwrap();
    let copy = media_engine::read_metadata(&shifted.written[0]).unwrap();
    assert_eq!(copy.taken_at.unwrap().to_string(), "2024-03-05 09:11:12");

    let outcome = world.hub.write_corrections(vec![undated], out, CorrectionPlan::Takeout).await.unwrap();
    let copy = media_engine::read_metadata(&outcome.written[0]).unwrap();
    assert!(copy.taken_at.is_some());
    assert!((copy.latitude.unwrap() - 10.5).abs() < 1e-4 && (copy.longitude.unwrap() + 20.25).abs() < 1e-4);
}
