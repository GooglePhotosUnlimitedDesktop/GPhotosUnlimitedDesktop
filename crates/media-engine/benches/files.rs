//! Reading and copying local files.
//! `cargo bench -p media-engine`

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use media_engine::{hash_file, sniff};
use std::hint::black_box;

fn files(c: &mut Criterion) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("photo.jpg");
    let size = 32 << 20;
    let content: Vec<u8> = (0..size).map(|n: u32| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    std::fs::write(&path, &content).unwrap();
    let mut group = c.benchmark_group("files");
    group.sample_size(10).throughput(Throughput::Bytes(u64::from(size)));
    group.bench_function("sha1_and_sha256_32mb", |b| b.iter(|| hash_file(black_box(&path), |_| true).unwrap()));
    group.finish();
    c.bench_function("sniff", |b| b.iter(|| sniff(black_box(&content[..64]))));
}

criterion_group!(benches, files);
criterion_main!(benches);
