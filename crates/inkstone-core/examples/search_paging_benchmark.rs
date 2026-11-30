//! Compare five successive queries and five pages on an in-memory vault.
use inkstone_core::{index::Index, search::Query};
use std::{hint::black_box, time::Instant};

fn measure(mut run: impl FnMut()) -> f64 {
    run();
    let mut times = [0.; 5];
    for ms in &mut times {
        let start = Instant::now();
        run();
        *ms = start.elapsed().as_secs_f64() * 1000.;
    }
    times.sort_by(f64::total_cmp);
    times[2]
}

fn main() {
    let mut disk = Index::default();
    disk.update_many((0..10_000).map(|i| (format!("{i:05}.md").into(), "项目进度记录".into())));
    let draft = "未保存的长文段落。\n".repeat(20_000);
    for with_draft in [false, true] {
        let prepare = || {
            with_draft.then(|| {
                let mut index = disk.clone();
                index.update("09999.md".into(), draft.clone());
                index
            })
        };
        for reuse in [false, true] {
            let typing = measure(|| {
                let cached = reuse.then(prepare).flatten();
                let mut order: Option<inkstone_core::index::SearchOrder> = None;
                for term in ["项", "项目", "项目进", "项目进度", "项目进度记"] {
                    let fresh = (!reuse).then(prepare).flatten();
                    let index = cached.as_ref().or(fresh.as_ref()).unwrap_or(&disk);
                    let query = Query::parse(term).unwrap();
                    if reuse {
                        let mut cursor = if let Some(order) = &order {
                            order.cursor(query)
                        } else {
                            let cursor = index
                                .search_cursor(query, Default::default(), false, 200, || false)
                                .unwrap();
                            order = cursor.complete_order();
                            cursor
                        };
                        black_box(cursor.next_hits(201, || false).unwrap());
                    } else {
                        black_box(
                            index
                                .search_parsed_cancellable(
                                    &query,
                                    Default::default(),
                                    false,
                                    201,
                                    || false,
                                )
                                .unwrap(),
                        );
                    }
                }
            });
            let pages = measure(|| {
                if reuse {
                    let cached = prepare();
                    let mut cursor = cached
                        .as_ref()
                        .unwrap_or(&disk)
                        .search_cursor(
                            Query::parse("项目").unwrap(),
                            Default::default(),
                            false,
                            200,
                            || false,
                        )
                        .unwrap();
                    for n in [201, 200, 200, 200, 200] {
                        assert_eq!(black_box(cursor.next_hits(n, || false).unwrap()).len(), n);
                    }
                } else {
                    for n in [201, 401, 601, 801, 1001] {
                        assert_eq!(
                            black_box(
                                prepare()
                                    .as_ref()
                                    .unwrap_or(&disk)
                                    .search_limited("项目", false, Default::default(), false, n)
                                    .unwrap()
                            )
                            .len(),
                            n
                        );
                    }
                }
            });
            println!(
                "draft={with_draft} reuse={reuse} typing_p50_ms={typing:.2} pages_p50_ms={pages:.2}"
            );
        }
    }
}
