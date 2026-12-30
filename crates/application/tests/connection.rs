mod fake;

use fake::{World, jpeg};

#[tokio::test(flavor = "multi_thread")]
async fn the_connection_is_measured_and_nothing_is_left_behind() {
    let world = World::new().await;
    assert_eq!(world.hub.measure_connection(&world.a).await.unwrap_err().code(), "measure_empty");
    world.server_a.add("photo.jpg", jpeg(1));
    world.hub.refresh(&world.a).await.unwrap();
    assert_eq!(world.hub.connection(&world.a).unwrap(), None);
    let measured = world.hub.measure_connection(&world.a).await.unwrap();
    assert!(measured.download > 0 && measured.upload > 0);
    assert_eq!(world.hub.connection(&world.a).unwrap(), Some(measured));

    // The test data was cut short and never became an item.
    let state = world.server_a.state();
    assert_eq!((state.items.len(), state.commits), (1, 0));
    drop(state);
    let left = std::fs::read_dir(world.hub.cache_dir()).unwrap().flatten().filter(|e| e.path().is_file()).count();
    assert_eq!(left, 0);

    // A limit of the user is the speed that counts.
    world.hub.update_settings(|settings| settings.limits.upload_bytes_per_s = Some(1)).unwrap();
    assert_eq!(world.hub.connection(&world.a).unwrap().unwrap().upload, 1);
}
