use library_core::{Filters, Library};
use rusqlite::{params, Connection};
use std::{fs, sync::Arc};

#[test]
fn preview_queue_orders_focus_and_explicit_priority_without_starving_older_jobs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = Library::open(root, Arc::new(|| {})).unwrap();
    let blender = root.join("unavailable-blender");
    fs::write(&blender, []).unwrap();
    let mut settings = library.settings();
    settings.blender_path = Some(blender.clone());
    library.set_settings(settings).unwrap();

    for name in ["A-Older", "B-Normal", "C-Focused", "D-Priority"] {
        fs::write(root.join("inbox").join(format!("{name}.obj")), b"v 0 0 0\n").unwrap();
    }
    assert_eq!(library.scan().unwrap(), 4);
    fs::remove_file(blender).unwrap();
    let items = library
        .search(Filters::default(), "name", None, 10)
        .unwrap()
        .items;
    let preview = |index: usize| {
        library
            .preview_job(&items[index].asset_id, 1)
            .unwrap()
            .unwrap()
    };
    let ordered = || {
        library
            .list_jobs()
            .unwrap()
            .into_iter()
            .filter(|job| job.kind == "preview" && job.state == "queued")
            .map(|job| job.detail.unwrap())
            .collect::<Vec<_>>()
    };
    let db = Connection::open(root.join("library.db")).unwrap();
    let old = preview(0).id;
    db.execute(
        "UPDATE job SET next_run_at=next_run_at-3600 WHERE job_id=?1",
        [&old],
    )
    .unwrap();
    let requested = preview(3).id;
    assert!(library.set_preview_priority(&requested, true).unwrap());
    assert!(!library.set_preview_priority(&requested, true).unwrap());
    assert!(preview(3).priority);
    library.set_preview_focus(
        "previous-panel".into(),
        Some((items[1].asset_id.clone(), 1)),
    );
    library.set_preview_focus("open-panel".into(), Some((items[2].asset_id.clone(), 1)));
    library.set_preview_focus("previous-panel".into(), None);
    assert_eq!(
        ordered(),
        ["A-Older", "D-Priority", "C-Focused", "B-Normal"]
    );

    library.run_one().unwrap(); // Catalog export keeps its existing precedence.
    library.run_one().unwrap();
    assert_eq!(preview(0).state, "blocked");
    library.run_one().unwrap();
    library.run_one().unwrap();
    assert_eq!(preview(3).state, "blocked");
    assert!(!preview(3).priority);
    assert!(!library.set_preview_priority(&requested, true).unwrap());
    assert_eq!(ordered(), ["C-Focused", "B-Normal"]);

    let focused = preview(2).id;
    library.set_preview_focus("open-panel".into(), None);
    assert!(library.set_preview_priority(&focused, true).unwrap());
    assert!(library.set_preview_priority(&focused, false).unwrap());
    db.execute(
        "UPDATE job SET state='retry_wait',next_run_at=next_run_at+300 WHERE job_id=?1",
        params![focused],
    )
    .unwrap();
    assert!(library.set_preview_priority(&focused, true).unwrap());
    library.run_one().unwrap();
    library.run_one().unwrap();
    assert_eq!(preview(1).state, "blocked");
    assert_eq!(preview(2).state, "retry_wait");
    assert!(preview(2).priority);

    fs::write(root.join("inbox/C-Focused.obj"), b"v 0 1 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert!(library
        .preview_job(&items[2].asset_id, 1)
        .unwrap()
        .is_none());
    assert!(!library.set_preview_priority(&focused, true).unwrap());
    assert!(
        !library
            .preview_job(&items[2].asset_id, 2)
            .unwrap()
            .unwrap()
            .priority
    );
}
