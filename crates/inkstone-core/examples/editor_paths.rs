//! Reproducible backend measurements. Excludes layout, rendering and native input.
use inkstone_core::{
    file_order::SortBy,
    index::{self, Index},
    markdown,
    search::Query,
    syntax::Snapshot,
};
use std::{hint::black_box, time::Instant};

fn edit(name: &str, paragraph: &str) {
    let source = paragraph.repeat(1500);
    let original = Snapshot::new(&source);
    let mut changed = source;
    changed.insert("中文".len(), 'a');
    let mut timings = [0u128; 32];
    for elapsed in &mut timings {
        let start = Instant::now();
        let snapshot = original
            .update_block(&changed)
            .expect("fixture must exercise incremental editing");
        black_box(markdown::spans_snapshot(&snapshot));
        black_box(index::parse_snapshot(&snapshot));
        *elapsed = start.elapsed().as_micros();
    }
    timings.sort_unstable();
    println!(
        "edit={name} paragraphs=1500 samples=32 p50_us={} p95_us={}",
        timings[16], timings[30]
    );
}

fn main() {
    println!(
        "debug_assertions={} backend_only=true",
        cfg!(debug_assertions)
    );
    edit("plain", "中文 plain paragraph example.\n\n");
    edit("wiki", "中文 [[target|label]] **bold**.\n\n");
    let mut index = Index::default();
    index.update("a.md".into(), "abc xyz\n".repeat(20_000));
    for size in [20_000, 2_000, 200, 100] {
        let mut cursor = index
            .search_cursor(
                Query::parse("xyz").unwrap(),
                SortBy::Name,
                false,
                size,
                || false,
            )
            .unwrap();
        let start = Instant::now();
        let mut total = 0;
        loop {
            let hits = cursor.next_hits(size, || false).unwrap();
            total += hits.len();
            if hits.len() < size {
                break;
            }
        }
        let elapsed = start.elapsed();
        assert_eq!(total, 20_000);
        println!(
            "page_size={size} hits={total} elapsed_us={}",
            elapsed.as_micros()
        );
    }
}
