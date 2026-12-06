use library_core::{Filters, Library, TagAction};
use serde_json::json;
use std::{fs, path::Path, sync::Arc};

fn open(path: &Path) -> Arc<Library> {
    Library::open(path, Arc::new(|| {})).unwrap()
}

#[test]
fn wal_stays_open_between_operations_and_is_checkpointed_on_close() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = open(root);
    let wal = root.join("library.db-wal");
    let shared_memory = root.join("library.db-shm");

    assert!(wal.is_file() && shared_memory.is_file());
    let category = library.save_category(None, None, "設備").unwrap();
    assert_eq!(library.catalog_counts().unwrap()["categories"][category.id.as_str()], 0);
    assert!(wal.is_file() && shared_memory.is_file());

    drop(library);
    assert!(!wal.exists() && !shared_memory.exists());
    let reopened = open(root);
    assert_eq!(reopened.categories().unwrap()[0].id, category.id);
}

#[test]
fn catalog_counts_include_descendants_and_exclude_archived_assets() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = open(root);
    let parent = library.save_category(None, None, "設備").unwrap();
    let child = library.save_category(None, Some(&parent.id), "換気").unwrap();
    for filename in ["Vent.obj", "Post.obj"] {
        fs::write(root.join("inbox").join(filename), "v 0 0 0\n").unwrap();
    }
    assert_eq!(library.scan().unwrap(), 2);
    let rows = library.search(Filters::default(), "name", None, 10).unwrap().items;
    let vent = rows.iter().find(|asset| asset.display_name == "Vent").unwrap();
    library.patch_editorial(&vent.asset_id, vent.edit_rev, json!({"category_id":child.id})).unwrap();
    let ids = [vent.asset_id.clone()];
    library.set_favorite(&ids, true).unwrap();
    assert_eq!(library.catalog_counts().unwrap(), json!({
        "total": 2, "favorites": 1, "categories": { (parent.id.clone()): 1, (child.id.clone()): 1 }
    }));

    library.set_archived(&ids, true).unwrap();
    assert_eq!(library.catalog_counts().unwrap(), json!({
        "total": 1, "favorites": 0, "categories": { (parent.id): 0, (child.id): 0 }
    }));
}

#[test]
fn favorites_persist_across_archive_and_scope_search_cursors() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = open(root);
    for filename in ["Ramp.obj", "Rail.obj", "Post.obj"] {
        fs::write(root.join("inbox").join(filename), "v 0 0 0\n").unwrap();
    }
    assert_eq!(library.scan().unwrap(), 3);
    let rows = library.search(Filters::default(), "name", None, 10).unwrap().items;
    let rail = rows.iter().find(|asset| asset.display_name == "Rail").unwrap();
    let ramp = rows.iter().find(|asset| asset.display_name == "Ramp").unwrap();
    let ids = [rail.asset_id.clone(), ramp.asset_id.clone()];
    let scoped = |archived| Filters { favorites_only: true, archived, ..Filters::default() };

    assert_eq!(library.set_favorite(&ids, true).unwrap(), 2);
    assert_eq!(library.set_favorite(&ids, true).unwrap(), 0);
    assert!(library.set_favorite(&[ids[0].clone(), "missing".into()], false).is_err());
    let favorite = library.detail(&ids[0]).unwrap().summary;
    assert!(favorite.favorite);
    assert_eq!(favorite.updated_at, rail.updated_at);
    assert_eq!(favorite.edit_rev, rail.edit_rev);

    let first = library.search(scoped(false), "name", None, 1).unwrap();
    assert_eq!(first.items[0].asset_id, ids[0]);
    let next = first.next_cursor.as_deref().unwrap();
    assert_eq!(library.search(scoped(false), "name", Some(next), 1).unwrap().items[0].asset_id, ids[1]);
    assert!(library.search(Filters::default(), "name", Some(next), 1).is_err());
    assert!(library.search(Filters { query: "Post".into(), ..scoped(false) }, "name", None, 10).unwrap().items.is_empty());

    library.set_archived(&ids[..1], true).unwrap();
    assert_eq!(library.search(scoped(false), "name", None, 10).unwrap().items.len(), 1);
    assert_eq!(library.search(scoped(true), "name", None, 10).unwrap().items[0].asset_id, ids[0]);
    drop(library);
    let library = open(root);
    library.set_archived(&ids[..1], false).unwrap();
    assert_eq!(library.search(scoped(false), "name", None, 10).unwrap().items.len(), 2);
    assert_eq!(library.set_favorite(&ids, false).unwrap(), 2);
    assert!(library.search(scoped(false), "name", None, 10).unwrap().items.is_empty());
}

#[test]
fn bulk_tags_preserve_unique_tags_and_update_search_atomically() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = open(root);
    for name in ["Wall.obj", "Roof.obj"] {
        fs::write(root.join("inbox").join(name), "v 0 0 0\n").unwrap();
    }
    assert_eq!(library.scan().unwrap(), 2);
    let items = library.search(Filters::default(), "name", None, 10).unwrap().items;
    let ids: Vec<_> = items.iter().map(|item| item.asset_id.clone()).collect();
    for (item, tag) in items.iter().zip(["屋根", "擁壁"]) {
        library.patch_editorial(&item.asset_id, item.edit_rev, json!({"editorial":{"tags":[tag,"LOD"]}})).unwrap();
    }
    let baseline = library.detail(&ids[0]).unwrap().summary.edit_rev;
    assert_eq!(library.update_tags(&ids, TagAction::Add, &["街並み".into(), "ｌｏｄ".into()]).unwrap(), 2);
    for (id, own) in ids.iter().zip(["屋根", "擁壁"]) {
        let tags = library.detail(id).unwrap().summary.tags;
        assert_eq!(tags.len(), 3);
        for label in [own, "街並み", "LOD"] {
            assert!(tags.iter().any(|tag| tag == label));
        }
    }
    assert!(library.patch_editorial(&ids[0], baseline, json!({"editorial":{"note":"古い版"}})).is_err());
    assert_eq!(library.update_tags(&ids, TagAction::Add, &["街並み".into()]).unwrap(), 0);
    assert_eq!(library.detail(&ids[0]).unwrap().summary.edit_rev, baseline + 1);

    let missing = [ids[0].clone(), "missing".to_string()];
    assert!(library.update_tags(&missing, TagAction::Remove, &["街並み".into()]).is_err());
    let find = |label: &str| library.search(Filters { query: label.into(), ..Filters::default() }, "name", None, 10).unwrap().items;
    assert_eq!(find("街並み").len(), 2);
    assert_eq!(library.update_tags(&ids, TagAction::Remove, &["Ｌｏｄ".into()]).unwrap(), 2);
    assert!(find("LOD").is_empty());
    assert_eq!(find("屋根").len(), 1);
    assert_eq!(find("擁壁").len(), 1);

    for _ in 0..10 {
        if !library.run_one().unwrap() { break; }
    }
    let meta: serde_json::Value = serde_json::from_slice(&fs::read(root.join("assets").join(&ids[0]).join("asset_meta.json")).unwrap()).unwrap();
    assert!(meta["editorial"]["tags"].as_array().unwrap().contains(&json!("街並み")));
    assert!(!meta["editorial"]["tags"].as_array().unwrap().contains(&json!("LOD")));
}

#[test]
fn duplicate_search_uses_current_bundles_and_entrypoints() {
    let temp = tempfile::tempdir().unwrap();
    let library = open(temp.path());
    let inbox = temp.path().join("inbox");
    for (folder, texture) in [("a", "one"), ("b", "one"), ("variant", "two")] {
        let bundle = inbox.join(folder);
        fs::create_dir(&bundle).unwrap();
        fs::write(bundle.join("Wall.obj"), "mtllib Wall.mtl\nv 0 0 0\n").unwrap();
        fs::write(bundle.join("Wall.mtl"), "newmtl wall\nmap_Kd wall.png\n").unwrap();
        fs::write(bundle.join("wall.png"), texture).unwrap();
    }
    for (folder, entrypoint) in [("multi-a", "A.obj"), ("multi-b", "B.obj")] {
        let bundle = inbox.join(folder);
        fs::create_dir(&bundle).unwrap();
        fs::write(bundle.join("A.obj"), "v 0 0 0\n").unwrap();
        fs::write(bundle.join("B.obj"), "v 1 0 0\n").unwrap();
        library_core::seal_inbox_bundle(temp.path(), folder, entrypoint, folder).unwrap();
    }
    assert_eq!(library.scan().unwrap(), 5);

    let groups = library.duplicate_groups(false, None).unwrap().groups;
    assert_eq!(groups.len(), 1);
    assert_eq!((groups[0].active_count, groups[0].archived_count), (2, 0));
    let filters = || Filters { exact_source: Some(groups[0].source.clone()), ..Filters::default() };
    let page = library.search(filters(), "name", None, 1).unwrap();
    assert_eq!(page.items.len(), 1);
    let cursor = page.next_cursor.as_deref().unwrap();
    let remaining = library.search(filters(), "name", Some(cursor), 1).unwrap();
    assert_eq!(remaining.items.len(), 1);
    assert!(library.search(Filters::default(), "name", Some(cursor), 1).is_err());

    library.set_archived(std::slice::from_ref(&remaining.items[0].asset_id), true).unwrap();
    assert!(library.duplicate_groups(false, None).unwrap().groups.is_empty());
    let groups = library.duplicate_groups(true, None).unwrap().groups;
    assert_eq!((groups[0].active_count, groups[0].archived_count), (1, 1));
    fs::write(inbox.join("b/wall.png"), "three").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert!(library.duplicate_groups(true, None).unwrap().groups.is_empty());
}

#[test]
fn dependencies_edits_backup_and_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let library = open(&root);
    assert!(Library::open(&root, Arc::new(|| {})).is_err());

    let inbox = root.join("inbox/旧市街擁壁");
    fs::create_dir(&inbox).unwrap();
    fs::write(inbox.join("旧市街擁壁.obj"), "mtllib Wall.mtl\nv 0 0 0\n").unwrap();
    fs::write(inbox.join("Wall.mtl"), "newmtl wall\nmap_Kd texture.png\n").unwrap();
    assert_eq!(library.scan().unwrap(), 0);
    assert!(library
        .list_jobs()
        .unwrap()
        .iter()
        .any(|job| job.kind == "ingest" && job.state == "blocked"));

    fs::write(inbox.join("texture.png"), "one").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert_eq!(library.scan().unwrap(), 0);

    for query in ["擁壁", "市街擁"] {
        let result = library
            .search(
                Filters {
                    query: query.into(),
                    ..Filters::default()
                },
                "name",
                None,
                10,
            )
            .unwrap();
        assert_eq!(result.items.len(), 1);
    }
    let results = library
        .search(Filters::default(), "updated", None, 10)
        .unwrap();
    let item = &results.items[0];
    let key = &item.asset_id;
    assert_eq!(item.source_rev, 1);
    assert!(item.size_cm.is_none());

    let category = library.save_category(None, None, "建築").unwrap();
    let detail = library.patch_editorial(key,item.edit_rev,json!({"category_id":category.id,"editorial":{"tags":["擁壁"],"placement":{"spawn_weight":1.5}}})).unwrap();
    assert_eq!(detail.meta["editorial"]["placement"]["spawn_weight"], 1.5);
    assert!(library
        .patch_editorial(key, item.edit_rev, json!({"display_name":"古い編集"}))
        .is_err());
    fs::write(inbox.join("texture.png"), "two").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert_eq!(library.detail(key).unwrap().summary.source_rev, 2);

    for _ in 0..10 {
        if !library.run_one().unwrap() {
            break;
        }
    }
    let catalog: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("catalog.json")).unwrap()).unwrap();
    assert_eq!(catalog["assets"][0]["tags"][0], "擁壁");
    assert_eq!(catalog["assets"][0]["source_rev"], 2);
    let copy = temp.path().join("backup");
    library.backup(&copy).unwrap();
    drop(library);

    let reopened = open(&root);
    reopened.verify().unwrap();
    assert_eq!(reopened.detail(key).unwrap().summary.edit_rev, 2);
    let backed_up = open(&copy);
    backed_up.verify().unwrap();
    assert_eq!(backed_up.detail(key).unwrap().summary.source_rev, 2);
}

#[test]
fn recovery_adopts_files_left_between_rename_and_database_commit() {
    let temp = tempfile::tempdir().unwrap();
    let library = open(temp.path());
    let model = "House.obj";
    fs::write(temp.path().join("inbox").join(model), "v 0 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let id = library
        .search(Filters::default(), "name", None, 1)
        .unwrap()
        .items[0]
        .asset_id
        .clone();
    drop(library);

    // Simulate the pre-commit database state while keeping the renamed files.
    let db = rusqlite::Connection::open(temp.path().join("library.db")).unwrap();
    db.execute_batch("PRAGMA foreign_keys=OFF; DELETE FROM asset_search; DELETE FROM job; DELETE FROM origin; DELETE FROM source_file; DELETE FROM source_revision; DELETE FROM asset;").unwrap();
    drop(db);
    let recovered = open(temp.path());
    assert_eq!(
        recovered.detail(&id).unwrap().meta["source"]["entrypoint"],
        model
    );
    recovered.verify().unwrap();
    assert_eq!(recovered.scan().unwrap(), 0);
}

#[test]
fn sealed_exports_keep_identity_after_a_directory_rename() {
    let temp = tempfile::tempdir().unwrap();
    let library = open(temp.path());
    let inbox = temp.path().join("inbox");
    fs::create_dir(inbox.join("First")).unwrap();
    fs::write(inbox.join("First/bundle.pending.json"), b"{}").unwrap();
    fs::write(inbox.join("First/House.obj"), "v 0 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 0);
    library_core::seal_inbox_bundle(temp.path(), "First", "House.obj", "paintnext-42").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let items = library
        .search(Filters::default(), "name", None, 20)
        .unwrap()
        .items;
    let id = &items[0].asset_id;
    fs::rename(inbox.join("First"), inbox.join("Second")).unwrap();
    assert_eq!(library.scan().unwrap(), 0);
    fs::write(inbox.join("Second/House.obj"), "v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 0);
    library_core::seal_inbox_bundle(temp.path(), "Second", "House.obj", "paintnext-42").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert_eq!(library.detail(id).unwrap().summary.source_rev, 2);
}

#[test]
fn preview_settings_round_trip_and_latest_cancelled_job_can_retry() {
    use library_core::PreviewEngine;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("settings.json"), r#"{"codec":"webp"}"#).unwrap();
    let library = open(root);
    assert_eq!(library.settings().preview_engine, PreviewEngine::Auto);
    fs::write(root.join("inbox/House.obj"), "v 0 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let current_job = |library: &Library| {
        library
            .list_jobs()
            .unwrap()
            .into_iter()
            .find(|job| job.kind == "preview")
            .unwrap()
    };
    let old = current_job(&library);
    library.cancel_job(&old.id).unwrap();
    assert_eq!(current_job(&library).state, "cancelled");
    library.retry_job(&old.id).unwrap();
    assert_eq!(current_job(&library).state, "queued");
    let mut settings = library.settings();
    settings.preview_engine = PreviewEngine::CyclesCpu;
    library.set_settings(settings).unwrap();
    assert!(library.retry_job(&old.id).is_err());
    let new = current_job(&library);
    assert_ne!(new.id, old.id);
    assert_eq!(new.detail.as_deref(), Some("House"));
    drop(library);
    let reopened = open(root);
    assert_eq!(reopened.settings().preview_engine, PreviewEngine::CyclesCpu);
    assert_eq!(current_job(&reopened).id, new.id);
}

#[test]
fn bulk_archive_is_atomic_and_restores_latest_source_and_pending_preview() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = open(root);
    let input = root.join("inbox/House.obj");
    fs::write(&input, "v 0 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let query = |archived| {
        library
            .search(
                Filters {
                    archived,
                    ..Filters::default()
                },
                "name",
                None,
                10,
            )
            .unwrap()
    };
    let id = query(false).items[0].asset_id.clone();
    assert!(library
        .set_archived(&[id.clone(), "missing".into()], true)
        .is_err());
    assert_eq!(query(false).total, Some(1));
    assert_eq!(
        library
            .set_archived(std::slice::from_ref(&id), true)
            .unwrap(),
        1
    );
    assert_eq!(query(false).total, Some(0));
    assert_eq!(query(true).items[0].asset_id, id);
    assert!(library
        .list_jobs()
        .unwrap()
        .iter()
        .all(|job| job.kind != "preview"));
    fs::write(&input, "v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert_eq!(query(true).items[0].source_rev, 2);
    assert!(library.run_one().unwrap());
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("catalog.json")).unwrap()).unwrap();
    assert_eq!(json["assets"].as_array().unwrap().len(), 0);
    assert_eq!(
        library
            .set_archived(std::slice::from_ref(&id), false)
            .unwrap(),
        1
    );
    assert_eq!(query(false).items[0].source_rev, 2);
    assert!(library
        .list_jobs()
        .unwrap()
        .iter()
        .any(|job| job.kind == "preview" && job.state == "queued"));
    library.verify().unwrap();
}

#[test]
fn selected_import_retries_dependencies_and_versions_without_copying_into_inbox() {
    use library_core::ImportOutcome;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let exports = temp.path().join("exports");
    fs::create_dir(&exports).unwrap();
    let model = exports.join("Wall.obj");
    fs::write(&model, "mtllib Wall.mtl\nv 0 0 0\n").unwrap();
    fs::write(
        exports.join("Wall.mtl"),
        "newmtl masonry\nmap_Kd brick.png\n",
    )
    .unwrap();
    let library = open(&root);
    let attempt = || {
        library
            .import_paths(std::slice::from_ref(&model))
            .unwrap()
            .remove(0)
            .outcome
    };
    assert!(
        matches!(attempt(), ImportOutcome::Blocked { message, .. } if message.contains("brick.png"))
    );
    assert_eq!(
        library
            .search(Filters::default(), "name", None, 10)
            .unwrap()
            .total,
        Some(0)
    );
    fs::write(exports.join("brick.png"), "one").unwrap();
    let ImportOutcome::Added {
        asset_id,
        source_rev: 1,
    } = attempt()
    else {
        panic!("The complete selection should import");
    };
    assert_eq!(fs::read_dir(root.join("inbox")).unwrap().count(), 0);
    assert!(
        matches!(attempt(), ImportOutcome::Unchanged { asset_id: id, source_rev: 1 } if id == asset_id)
    );
    fs::write(exports.join("brick.png"), "two").unwrap();
    assert!(
        matches!(attempt(), ImportOutcome::Updated { asset_id: id, source_rev: 2 } if id == asset_id)
    );
    assert_eq!(
        fs::read_to_string(exports.join("brick.png")).unwrap(),
        "two"
    );
    let snapshot = root
        .join("assets")
        .join(&asset_id)
        .join("revisions/1/source/brick.png");
    assert_eq!(fs::read_to_string(&snapshot).unwrap(), "one");
    library.verify().unwrap();
}

#[test]
fn selected_folder_batches_keep_good_results_when_other_paths_are_invalid() {
    use library_core::ImportOutcome;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = temp.path().join("素材");
    fs::create_dir_all(folder.join("tex")).unwrap();
    let model = folder.join("Wall.obj");
    fs::write(&model, "v 0 0 0\n").unwrap();
    fs::write(folder.join("tex/masonry.png"), "texture").unwrap();
    let invalid = temp.path().join("readme.txt");
    fs::write(&invalid, "not an asset").unwrap();
    let library = open(&root);
    fs::write(root.join("inbox/Wall.obj"), "v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let results = library
        .import_paths(&[invalid, folder, root.join("inbox/Wall.obj")])
        .unwrap();
    assert!(matches!(results[0].outcome, ImportOutcome::Failed { .. }));
    let ImportOutcome::Added {
        asset_id,
        source_rev: 1,
    } = &results[1].outcome
    else {
        panic!("The valid folder should import alongside invalid selections");
    };
    assert!(matches!(results[2].outcome, ImportOutcome::Failed { .. }));
    let detail = library.detail(asset_id).unwrap();
    assert!(detail.meta["source"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["path"] == "tex/masonry.png"));
    assert_eq!(
        library
            .search(Filters::default(), "name", None, 10)
            .unwrap()
            .total,
        Some(2)
    );
}

#[test]
fn revision_history_compares_contents_and_exports_complete_verified_snapshots() {
    use library_core::{ChangeKind, ImportOutcome};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let input = temp.path().join("input");
    let output = temp.path().join("output");
    fs::create_dir_all(input.join("tex")).unwrap();
    fs::create_dir(&output).unwrap();
    fs::write(input.join("Wall.obj"), "v 1 0 0\n").unwrap();
    fs::write(input.join("tex/brick.png"), "one").unwrap();
    fs::write(input.join("notes.txt"), "same").unwrap();
    let library = open(&root);
    let import = || {
        library
            .import_paths(std::slice::from_ref(&input))
            .unwrap()
            .remove(0)
            .outcome
    };
    let ImportOutcome::Added {
        asset_id,
        source_rev: 1,
    } = import()
    else {
        panic!("first snapshot was not registered")
    };
    fs::rename(input.join("Wall.obj"), input.join("Facade.obj")).unwrap();
    fs::write(input.join("tex/brick.png"), "two").unwrap();
    assert!(
        matches!(import(), ImportOutcome::Updated { asset_id: id, source_rev: 2 } if id == asset_id)
    );

    let history = library.revision_history(&asset_id, None).unwrap();
    assert_eq!(history.current_revision, 2);
    assert_eq!(
        history
            .items
            .iter()
            .map(|item| item.revision)
            .collect::<Vec<_>>(),
        [2, 1]
    );
    assert_eq!(history.items[1].file_count, 3);
    let before = library.revision_history(&asset_id, Some(2)).unwrap();
    assert_eq!(before.items[0].revision, 1);
    let comparison = library.compare_revisions(&asset_id, 1, 2).unwrap();
    assert_eq!(comparison.from_entrypoint, "Wall.obj");
    assert_eq!(comparison.to_entrypoint, "Facade.obj");
    assert_eq!(comparison.changes.len(), 3);
    assert!(matches!(comparison.changes[0].kind, ChangeKind::Added));
    assert!(matches!(comparison.changes[1].kind, ChangeKind::Removed));
    let texture = &comparison.changes[2];
    assert_eq!(texture.path, "tex/brick.png");
    assert_eq!(texture.previous_bytes, texture.current_bytes);
    assert!(matches!(texture.kind, ChangeKind::Modified));
    assert!(library.compare_revisions(&asset_id, 0, 2).is_err());

    let first = library.export_revision(&asset_id, 1, &output).unwrap();
    assert_eq!(first.file_count, 3);
    assert_eq!(
        fs::read_to_string(first.directory.join("tex/brick.png")).unwrap(),
        "one"
    );
    assert!(first.directory.join("Wall.obj").is_file());
    let again = library.export_revision(&asset_id, 1, &output).unwrap();
    assert_ne!(first.directory, again.directory);
    assert!(first.directory.join("notes.txt").is_file());
    assert!(library.export_revision(&asset_id, 1, &root).is_err());
    let stored = root
        .join("assets")
        .join(&asset_id)
        .join("revisions/1/source/tex/brick.png");
    fs::write(stored, "bad").unwrap();
    assert!(library.export_revision(&asset_id, 1, &output).is_err());
    assert_eq!(fs::read_dir(output).unwrap().count(), 2);
    assert_eq!(
        fs::read_to_string(first.directory.join("tex/brick.png")).unwrap(),
        "one"
    );
    assert_eq!(library.detail(&asset_id).unwrap().summary.source_rev, 2);
}

#[test]
fn saved_search_presets_upgrade_and_round_trip_library_filters() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let library = open(&root);
    fs::write(root.join("inbox/Wall.obj"), "v 0 0 0\n").unwrap();
    fs::write(root.join("inbox/Bench.obj"), "v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 2);
    let wall = library
        .search(
            Filters {
                query: "Wall".into(),
                ..Filters::default()
            },
            "name",
            None,
            8,
        )
        .unwrap()
        .items
        .remove(0);
    let category = library.save_category(None, None, "環境").unwrap();
    library
        .patch_editorial(
            &wall.asset_id,
            wall.edit_rev,
            json!({
                "category_id":category.id, "editorial":{"tags":["建築"]}
            }),
        )
        .unwrap();
    library
        .set_archived(std::slice::from_ref(&wall.asset_id), true)
        .unwrap();
    drop(library);

    // Reopen an existing library at the version immediately preceding presets.
    let previous = rusqlite::Connection::open(root.join("library.db")).unwrap();
    previous
        .execute_batch("DROP TABLE search_preset; DROP INDEX source_revision_exact; DROP TABLE asset_favorite; ALTER TABLE job DROP COLUMN preview_priority; DROP TABLE revision_restore; ALTER TABLE origin DROP COLUMN last_imported_rev; DROP TABLE selected_import_problem; ALTER TABLE ingest_problem DROP COLUMN missing_json; PRAGMA user_version=3;")
        .unwrap();
    drop(previous);
    let library = open(&root);
    assert!(library.search_presets().unwrap().is_empty());
    let saved = library
        .save_search_preset(
            None,
            "Ｗａｌｌ",
            Filters {
                query: " Wall ".into(),
                archived: true,
                category_id: Some(category.id.clone()),
                tags: vec![" 建築 ".into()],
                ..Filters::default()
            },
            "updated",
        )
        .unwrap();
    assert!(library
        .save_search_preset(None, "wall", Filters::default(), "name")
        .is_err());
    assert!(library
        .save_search_preset(
            None,
            "invalid",
            Filters {
                min_height_cm: Some(2.0),
                max_height_cm: Some(1.0),
                ..Filters::default()
            },
            "name"
        )
        .is_err());
    assert!(library
        .save_search_preset(
            None,
            "missing",
            Filters {
                category_id: Some("removed".into()),
                ..Filters::default()
            },
            "name"
        )
        .is_err());
    assert!(open(&temp.path().join("other"))
        .search_presets()
        .unwrap()
        .is_empty());
    drop(library);

    let library = open(&root);
    let remembered = library.search_presets().unwrap().remove(0);
    assert_eq!(remembered.id, saved.id);
    assert_eq!(remembered.filters.query, "Wall");
    assert_eq!(remembered.filters.tags, ["建築"]);
    let matches = library
        .search(remembered.filters, &remembered.sort, None, 8)
        .unwrap();
    assert_eq!(matches.total, Some(1));
    assert_eq!(matches.items[0].asset_id, wall.asset_id);
    let renamed = library
        .save_search_preset(
            Some(&saved.id),
            "高さと三角形数",
            Filters {
                min_height_cm: Some(10.0),
                max_height_cm: Some(150.0),
                min_triangles: Some(100),
                max_triangles: Some(250_000),
                ..Filters::default()
            },
            "name",
        )
        .unwrap();
    assert_eq!(renamed.id, saved.id);
    let remembered = library.search_presets().unwrap().remove(0);
    assert_eq!(remembered.name, "高さと三角形数");
    assert_eq!(remembered.filters.max_height_cm, Some(150.0));
    assert_eq!(remembered.filters.max_triangles, Some(250_000));
    library.delete_search_preset(&saved.id).unwrap();
    assert!(library.search_presets().unwrap().is_empty());
    assert_eq!(
        library.detail(&wall.asset_id).unwrap().summary.source_rev,
        1
    );
}
