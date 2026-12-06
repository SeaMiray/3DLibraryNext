use library_core::{Filters, ImportOutcome, Library};
use rusqlite::{params, Connection};
use serde_json::json;
use std::{fs, path::Path, sync::Arc};

fn open(root: &Path) -> Arc<Library> {
    Library::open(root, Arc::new(|| {})).unwrap()
}

#[test]
fn restores_verified_dependencies_without_reingesting_the_unchanged_inbox() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = open(root);
    let inbox = root.join("inbox/Panel");
    fs::create_dir_all(inbox.join("maps")).unwrap();
    fs::write(inbox.join("Panel.obj"), b"mtllib Panel.mtl\nv 0 0 0\n").unwrap();
    fs::write(
        inbox.join("Panel.mtl"),
        b"newmtl panel\nmap_Kd maps/surface.png\n",
    )
    .unwrap();
    let texture = inbox.join("maps/surface.png");
    fs::write(&texture, b"one").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let item = library
        .search(Filters::default(), "name", None, 10)
        .unwrap()
        .items
        .remove(0);
    let id = item.asset_id;
    let category = library.save_category(None, None, "構造物").unwrap();
    let edited = library
        .patch_editorial(
            &id,
            item.edit_rev,
            json!({
                "display_name":"北面パネル", "category_id":category.id,
                "editorial":{"tags":["外装"],"note":"現行の注記"}
            }),
        )
        .unwrap();
    library
        .set_favorite(std::slice::from_ref(&id), true)
        .unwrap();
    fs::write(&texture, b"two").unwrap();
    assert_eq!(library.scan().unwrap(), 1);

    assert_eq!(library.restore_revision(&id, 1, 2).unwrap(), 3);
    let detail = library.detail(&id).unwrap();
    assert_eq!(detail.summary.source_rev, 3);
    assert_eq!(detail.summary.edit_rev, edited.summary.edit_rev);
    assert_eq!(detail.summary.display_name, "北面パネル");
    assert_eq!(detail.summary.tags, ["外装"]);
    assert!(detail.summary.favorite);
    assert_eq!(detail.meta["editorial"]["note"], "現行の注記");
    let history = library.revision_history(&id, None).unwrap();
    assert_eq!(
        history
            .items
            .iter()
            .map(|entry| entry.revision)
            .collect::<Vec<_>>(),
        [3, 2, 1]
    );
    assert_eq!(history.items[0].restored_from, Some(1));
    let versions = root.join("assets").join(&id).join("revisions");
    assert_eq!(
        fs::read(versions.join("3/source/maps/surface.png")).unwrap(),
        b"one"
    );
    assert_eq!(
        fs::read(versions.join("2/source/maps/surface.png")).unwrap(),
        b"two"
    );
    assert_eq!(library.scan().unwrap(), 0);
    assert!(library
        .restore_revision(&id, 1, 2)
        .unwrap_err()
        .to_string()
        .contains("現行版が更新"));
    assert!(library.restore_revision(&id, 1, 3).is_err());

    fs::write(versions.join("2/source/maps/surface.png"), b"bad").unwrap();
    assert!(library
        .restore_revision(&id, 2, 3)
        .unwrap_err()
        .to_string()
        .contains("ハッシュ"));
    assert!(!versions.join("4").exists());
    fs::write(versions.join("2/source/maps/surface.png"), b"two").unwrap();

    drop(library);
    let library = open(root);
    assert_eq!(library.scan().unwrap(), 0);
    assert_eq!(library.detail(&id).unwrap().summary.source_rev, 3);
    fs::write(&texture, b"one").unwrap();
    assert_eq!(library.scan().unwrap(), 0);
    fs::write(&texture, b"two").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert_eq!(library.detail(&id).unwrap().summary.source_rev, 4);
    library.verify().unwrap();
}

#[test]
fn recovers_a_restored_revision_after_rename_and_keeps_manual_import_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let model = temp.path().join("Panel.obj");
    let library = open(&root);
    fs::write(&model, b"v 0 0 0\n").unwrap();
    let results = library.import_paths(std::slice::from_ref(&model)).unwrap();
    let ImportOutcome::Added { asset_id: id, .. } = &results[0].outcome else {
        panic!("initial import did not create an asset")
    };
    fs::write(&model, b"v 0 1 0\n").unwrap();
    assert!(matches!(
        library.import_paths(std::slice::from_ref(&model)).unwrap()[0].outcome,
        ImportOutcome::Updated { source_rev: 2, .. }
    ));
    assert_eq!(library.restore_revision(id, 1, 2).unwrap(), 3);
    drop(library);

    // Keep the published source directory and recovery record while rolling back the database commit.
    let db = Connection::open(root.join("library.db")).unwrap();
    let sql = [
        "DELETE FROM job WHERE kind='preview' AND json_extract(input_json,'$.asset_id')=?1 AND json_extract(input_json,'$.source_rev')=3",
        "UPDATE asset SET current_source_rev=2 WHERE asset_id=?1",
        "DELETE FROM revision_restore WHERE asset_id=?1 AND source_rev=3",
        "DELETE FROM source_file WHERE asset_id=?1 AND source_rev=3",
        "DELETE FROM source_revision WHERE asset_id=?1 AND source_rev=3",
    ];
    for statement in sql {
        db.execute(statement, params![id]).unwrap();
    }
    drop(db);

    let library = open(&root);
    let history = library.revision_history(id, None).unwrap();
    assert_eq!(history.current_revision, 3);
    assert_eq!(history.items[0].restored_from, Some(1));
    let results = library.import_paths(&[model]).unwrap();
    assert!(
        matches!(&results[0].outcome, ImportOutcome::Updated { asset_id, source_rev: 4 } if asset_id == id)
    );
    assert_eq!(library.detail(id).unwrap().summary.source_rev, 4);
    library.verify().unwrap();
}
