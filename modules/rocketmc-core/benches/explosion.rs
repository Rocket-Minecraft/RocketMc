//! Criterion benchmarks for the explosion deduplication cache.
//!
//! These benchmarks exercise the O(1) cache operations that gate whether a
//! full 1352-ray terrain sweep is skipped.  They are intentionally narrow:
//! the full `Explosion::explode` path requires a live `World`, which is too
//! expensive to construct in a micro-benchmark.  Profile `Explosion::explode`
//! and `Explosion::calculate_exposure` through a full server boot with bots.
//!
//! Run with:
//!   cargo bench -p rocketmc-core --bench explosion

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use criterion::{BatchSize, Criterion, black_box, criterion_group, criterion_main};
use rocketmc_core::world::ExplosionDeduplicationCache;

// ── helpers ──────────────────────────────────────────────────────────────────

fn make_cluster(size: usize) -> Vec<(i32, i32, i32, u32)> {
    // A realistic TNT-cannon cluster: all TNTs stacked at the same quantized
    // block position (the dedup short-circuit case) or spread across a 1D row.
    (0..size as i32)
        .map(|i| (i, 64, 0, 4.0_f32.to_bits()))
        .collect()
}

// ── benchmarks ───────────────────────────────────────────────────────────────

/// Measures the cost of the per-tick cache `clear()` that resets dedup state
/// between ticks.  Should be O(capacity) but effectively free for typical
/// cluster sizes.
fn bench_cache_clear(c: &mut Criterion) {
    let mut group = c.benchmark_group("explosion_dedup");

    for size in [1_usize, 16, 64, 256] {
        group.bench_with_input(format!("clear/{size}_entries"), &size, |b, &size| {
            b.iter_batched(
                || {
                    let mut cache = ExplosionDeduplicationCache::default();
                    for i in 0..size as i32 {
                        cache.insert((i, 64, 0, 0), i % 2 == 0);
                    }
                    cache
                },
                |mut cache| {
                    cache.clear();
                    black_box(cache)
                },
                BatchSize::SmallInput,
            );
        });
    }

    group.finish();
}

/// Measures the lookup path: `cache.get(key) == Some(&false)` — the check
/// that decides whether to skip a terrain sweep.
fn bench_cache_lookup_skip(c: &mut Criterion) {
    let mut group = c.benchmark_group("explosion_dedup");

    // Pre-fill a cache with 64 zero-block entries (all skip-eligible).
    let mut cache = ExplosionDeduplicationCache::default();
    let keys = make_cluster(64);
    for &k in &keys {
        cache.insert(k, false);
    }

    group.bench_function("lookup_skip/64_entries", |b| {
        b.iter(|| {
            for key in &keys {
                let should_skip = cache.get(black_box(key)) == Some(&false);
                black_box(should_skip);
            }
        });
    });

    group.finish();
}

/// Measures the write path: recording whether an explosion destroyed blocks.
fn bench_cache_insert(c: &mut Criterion) {
    let mut group = c.benchmark_group("explosion_dedup");

    for size in [1_usize, 16, 64, 256] {
        let keys = make_cluster(size);
        group.bench_with_input(format!("insert/{size}_entries"), &keys, |b, keys| {
            b.iter_batched(
                ExplosionDeduplicationCache::default,
                |mut cache| {
                    for (i, &k) in keys.iter().enumerate() {
                        // Alternate destroyed / zero to exercise both branches.
                        cache.insert(k, i % 2 == 0);
                    }
                    black_box(cache)
                },
                BatchSize::SmallInput,
            );
        });
    }

    group.finish();
}

/// Simulates one complete tick cycle for a cluster of N TNT entities:
///   1. Clear the cache (tick boundary).
///   2. First explosion inserts a zero-block result.
///   3. All subsequent explosions at the same position hit the skip path.
///
/// This is the hot path for a TNT cannon where many TNTs share one quantized
/// position (e.g. stacked TNT detonating in the same block column).
fn bench_same_position_cluster(c: &mut Criterion) {
    let mut group = c.benchmark_group("explosion_dedup");

    for n in [4_usize, 16, 64, 256] {
        group.bench_with_input(format!("same_pos_cluster/{n}_tnt"), &n, |b, &n| {
            b.iter_batched(
                || {
                    let mut cache = ExplosionDeduplicationCache::default();
                    // The first TNT ran terrain raycasting and found 0 blocks.
                    cache.insert((0, 64, 0, 0), false);
                    cache
                },
                |mut cache| {
                    // Tick boundary: clear.
                    cache.clear();
                    // First explosion: insert zero result.
                    cache.insert(black_box((0, 64, 0, 0)), false);
                    // Remaining n-1 explosions: each does a lookup and skips.
                    for _ in 1..n {
                        let skip = cache.get(&(0, 64, 0, 0)) == Some(&false);
                        black_box(skip);
                    }
                    black_box(cache)
                },
                BatchSize::SmallInput,
            );
        });
    }

    group.finish();
}

criterion_group!(
    benches,
    bench_cache_clear,
    bench_cache_lookup_skip,
    bench_cache_insert,
    bench_same_position_cluster,
);
criterion_main!(benches);
