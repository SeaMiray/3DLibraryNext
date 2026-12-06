use library_core::{AssetExportProgress, Filters, Library};
use std::{collections::BTreeSet, fs, sync::Arc};

#[test]
fn batch_export_preserves_companions_in_distinct_folders_and_publishes_only_verified_snapshots() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let parent = temp.path().join("exports");
    fs::create_dir(&parent).unwrap();
    let library = Library::open(&root, Arc::new(|| {})).unwrap();
    for bundle in ["A", "B"] {
        let base = root.join("inbox").join(bundle);
        fs::create_dir_all(base.join("maps")).unwrap();
        fs::write(base.join("Panel.obj"), b"mtllib Panel.mtl\nv 0 0 0\n").unwrap();
        fs::write(
            base.join("Panel.mtl"),
            b"newmtl panel\nmap_Kd maps/surface.png\n",
        )
        .unwrap();
        fs::write(base.join("maps/surface.png"), format!("{bundle}-one")).unwrap();
    }
    assert_eq!(library.scan().unwrap(), 2);
    for bundle in ["A", "B"] {
        fs::write(
            root.join("inbox").join(bundle).join("maps/surface.png"),
            format!("{bundle}-two"),
        )
        .unwrap();
    }
    assert_eq!(library.scan().unwrap(), 2);
    let assets = library
        .search(Filters::default(), "name", None, 10)
        .unwrap()
        .items;
    let ids: Vec<_> = assets.into_iter().map(|asset| asset.asset_id).collect();
    library.set_archived(&ids[..1], true).unwrap();

    let mut events = Vec::new();
    let mut requested = ids.clone();
    requested.push(ids[0].clone());
    let result = library
        .export_assets(&requested, &parent, |event| {
            if matches!(event, AssetExportProgress::Copying { completed: 0, .. }) {
                fs::write(root.join("inbox/A/maps/surface.png"), "A-new").unwrap();
                assert_eq!(library.scan().unwrap(), 1);
            }
            events.push(event);
        })
        .unwrap();
    assert_eq!((result.asset_count, result.file_count), (2, 6));
    assert!(matches!(
        events.first(),
        Some(AssetExportProgress::Preparing)
    ));
    assert!(events.iter().any(|event| matches!(
        event,
        AssetExportProgress::Copying {
            completed: 6,
            total: 6
        }
    )));
    assert!(matches!(
        events.last(),
        Some(AssetExportProgress::Publishing)
    ));
    let mut textures = BTreeSet::new();
    for name in ["Panel-v2", "Panel-v2-2"] {
        let folder = result.directory.join(name);
        assert_eq!(
            fs::read(folder.join("Panel.obj")).unwrap(),
            b"mtllib Panel.mtl\nv 0 0 0\n"
        );
        assert_eq!(
            fs::read(folder.join("Panel.mtl")).unwrap(),
            b"newmtl panel\nmap_Kd maps/surface.png\n"
        );
        textures.insert(fs::read_to_string(folder.join("maps/surface.png")).unwrap());
    }
    assert_eq!(
        textures,
        BTreeSet::from(["A-two".to_owned(), "B-two".to_owned()])
    );

    let newer = library.export_assets(&ids, &parent, |_| {}).unwrap();
    assert_ne!(result.directory, newer.directory);
    assert_eq!(
        fs::read(newer.directory.join("Panel-v3/maps/surface.png")).unwrap(),
        b"A-new"
    );
    assert!(library.export_assets(&ids, &root, |_| {}).is_err());
    let corrupted = library.detail(&ids[1]).unwrap().summary.source_rev;
    let file = root
        .join("assets")
        .join(&ids[1])
        .join("revisions")
        .join(corrupted.to_string())
        .join("source/maps/surface.png");
    fs::write(file, b"wrong").unwrap();
    let error = library.export_assets(&ids, &parent, |_| {}).unwrap_err();
    assert!(format!("{error:#}").contains("ハッシュが一致しません"));
    assert_eq!(fs::read_dir(parent).unwrap().count(), 2);
}
