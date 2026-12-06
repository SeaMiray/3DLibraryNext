use library_core::{BackupProgress, Filters, Library};
use rusqlite::{params, Connection};
use serde_json::json;
use std::{fs, sync::Arc};

#[test]
fn backup_preserves_revisions_and_delivery_files_and_detects_damage_without_publishing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let parent = temp.path().join("copies");
    fs::create_dir(&parent).unwrap();
    let library = Library::open(&root, Arc::new(|| {})).unwrap();
    let input = root.join("inbox/Panel.obj");
    fs::write(&input, "v 0 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    fs::write(&input, "v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let asset = library
        .search(Filters::default(), "name", None, 10)
        .unwrap()
        .items
        .remove(0);
    library
        .set_favorite(std::slice::from_ref(&asset.asset_id), true)
        .unwrap();

    let package = "send-packages/panel/Panel.fbx";
    fs::create_dir_all(root.join(package).parent().unwrap()).unwrap();
    fs::write(root.join(package), b"fbx").unwrap();
    let payload = json!({"source":{"files":[{
        "path":package,"role":"model","byte_length":3,"blake3":blake3::hash(b"fbx").to_hex().to_string()
    }]}});
    let db = Connection::open(root.join("library.db")).unwrap();
    db.execute(
        "INSERT INTO ue_target VALUES ('project','profile',1,'{}')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO ue_delivery VALUES ('delivery',?1,2,'project','profile',1,'hash',?2,1,'saved',NULL)",
        params![asset.asset_id, payload.to_string()],
    ).unwrap();
    drop(db);

    let mut events = Vec::new();
    let report = library
        .create_backup(&parent, |event| events.push(event))
        .unwrap();
    assert_eq!(
        (report.assets, report.revisions, report.files, report.bytes),
        (1, 2, 3, 19)
    );
    assert_eq!(
        report.directory.parent(),
        Some(parent.canonicalize().unwrap().as_path())
    );
    assert!(matches!(events.first(), Some(BackupProgress::Database)));
    assert!(events.iter().any(|event| matches!(
        event,
        BackupProgress::Files {
            completed: 3,
            total: 3,
            ..
        }
    )));
    assert!(matches!(events.last(), Some(BackupProgress::Finalizing)));
    assert!(!report.directory.join("library.db-wal").exists());

    let database = fs::read(report.directory.join("library.db")).unwrap();
    let verified = Library::verify_backup(&report.directory, |_| {}).unwrap();
    assert_eq!(verified.files, report.files);
    assert_eq!(
        fs::read(report.directory.join("library.db")).unwrap(),
        database
    );
    assert!(!report.directory.join(".library.lock").exists());
    assert!(Library::verify_backup(&parent, |_| {}).is_err());
    assert!(!parent.join("library.db").exists());

    let copy = Library::open(&report.directory, Arc::new(|| {})).unwrap();
    assert!(copy.detail(&asset.asset_id).unwrap().summary.favorite);
    assert_eq!(copy.detail(&asset.asset_id).unwrap().summary.source_rev, 2);
    assert!(report.directory.join("library.db-wal").is_file());
    drop(copy);
    fs::write(report.directory.join(package), b"bad").unwrap();
    let error = Library::verify_backup(&report.directory, |_| {})
        .err()
        .expect("damaged package");
    assert!(error.to_string().contains("send-packages/panel/Panel.fbx"));
    fs::remove_file(root.join(package)).unwrap();
    assert!(library.create_backup(&parent, |_| {}).is_err());
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
    assert!(library.create_backup(&root.join("inbox"), |_| {}).is_err());
}
