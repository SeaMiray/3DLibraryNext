use library_core::{Filters, Library};
use rusqlite::{params, Connection};
use std::{sync::Arc, time::Instant};

#[test]
fn ten_thousand_assets_support_japanese_filters_and_stable_paging() {
    let root = tempfile::tempdir().unwrap();
    let library = Library::open(root.path(), Arc::new(|| {})).unwrap();
    let mut db = Connection::open(root.path().join("library.db")).unwrap();
    let tx = db.transaction().unwrap();
    let stamp = "2026-12-06T00:00:00.000Z";
    {
        let mut asset = tx.prepare(
            "INSERT INTO asset(asset_id,display_name,current_source_rev,editorial_json,created_at,updated_at)
             VALUES (?1,?2,1,'{}',?3,?3)",
        ).unwrap();
        let mut version = tx
            .prepare("INSERT INTO source_revision VALUES (?,1,?,'sample.obj',?)")
            .unwrap();
        let mut search = tx
            .prepare("INSERT INTO asset_search(asset_id,name) VALUES (?,?)")
            .unwrap();
        for index in 0..10000 {
            let id = format!("{index:05}");
            let name = if index % 5 == 0 {
                "旧市街擁壁"
            } else {
                "道路標識"
            };
            asset.execute(params![id, name, stamp]).unwrap();
            version.execute(params![id, "hash", stamp]).unwrap();
            search.execute(params![id, name]).unwrap();
        }
    }
    tx.commit().unwrap();
    let query = || Filters {
        query: "擁壁".into(),
        ..Filters::default()
    };
    let warmup = library.search(query(), "name", None, 84).unwrap();
    assert_eq!(warmup.total, Some(2000));
    assert_eq!(warmup.items.len(), 84);
    let second = library
        .search(query(), "name", warmup.next_cursor.as_deref(), 84)
        .unwrap();
    assert_ne!(warmup.items[83].asset_id, second.items[0].asset_id);
    let mut timings = Vec::new();
    for _ in 0..30 {
        let start = Instant::now();
        assert_eq!(
            library.search(query(), "name", None, 84).unwrap().total,
            Some(2000)
        );
        timings.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    timings.sort_by(f64::total_cmp);
    println!(
        "SQLite + Rust search, 10,000 rows, p95 {:.1} ms",
        timings[28]
    );
}
