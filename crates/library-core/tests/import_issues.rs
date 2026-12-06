use library_core::{ImportOutcome, Library};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

fn write_obj(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(
        path.join("Panel.obj"),
        b"mtllib Panel.mtl\nmtllib Extra.mtl\nv 0 0 0\n",
    )
    .unwrap();
    fs::write(
        path.join("Panel.mtl"),
        b"newmtl panel\nmap_Kd maps/albedo.png\nmap_Bump maps/normal.png\n",
    )
    .unwrap();
    fs::create_dir(path.join("maps")).unwrap();
}

#[test]
fn selected_import_lists_known_missing_files_and_can_be_retried_after_reopening() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let source = temp.path().join("Selected");
    let model = source.join("Panel.obj");
    write_obj(&source);
    let library = Library::open(&root, Arc::new(|| {})).unwrap();
    let outcome = library
        .import_paths(std::slice::from_ref(&model))
        .unwrap()
        .remove(0)
        .outcome;
    assert!(matches!(outcome, ImportOutcome::Blocked { missing, .. }
        if missing == ["Extra.mtl", "maps/albedo.png", "maps/normal.png"]));
    let first = library.import_issues().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].source, "selected");
    assert_eq!(first[0].path, model);
    drop(library);

    let library = Library::open(&root, Arc::new(|| {})).unwrap();
    let issues = library.import_issues().unwrap();
    assert_eq!(issues.len(), 1);
    fs::write(
        source.join("Extra.mtl"),
        b"newmtl extra\nmap_Kd maps/roughness.png\n",
    )
    .unwrap();
    fs::write(source.join("maps/albedo.png"), b"albedo").unwrap();
    let outcome = library
        .import_paths(&[issues[0].path.clone()])
        .unwrap()
        .remove(0)
        .outcome;
    assert!(matches!(outcome, ImportOutcome::Blocked { missing, .. }
        if missing == ["maps/normal.png", "maps/roughness.png"]));
    fs::write(source.join("maps/normal.png"), b"normal").unwrap();
    fs::write(source.join("maps/roughness.png"), b"roughness").unwrap();
    let outcome = library
        .import_paths(std::slice::from_ref(&model))
        .unwrap()
        .remove(0)
        .outcome;
    assert!(matches!(
        outcome,
        ImportOutcome::Added { source_rev: 1, .. }
    ));
    assert!(library.import_issues().unwrap().is_empty());
    library.verify().unwrap();
}

#[test]
fn scan_reports_changes_to_inbox_issues_without_touching_selected_attempts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let changed = Arc::new(AtomicUsize::new(0));
    let count = changed.clone();
    let library = Library::open(
        &root,
        Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        }),
    )
    .unwrap();
    let inbox = root.join("inbox/Waiting");
    write_obj(&inbox);
    assert_eq!(library.scan().unwrap(), 0);
    assert_eq!(changed.load(Ordering::Relaxed), 1);
    assert_eq!(library.scan().unwrap(), 0);
    assert_eq!(changed.load(Ordering::Relaxed), 1);
    let issue = library.import_issues().unwrap().remove(0);
    assert_eq!(issue.source, "inbox");
    assert_eq!(issue.path.file_name().unwrap(), "Waiting");
    assert!(
        matches!(issue.outcome, ImportOutcome::Blocked { missing, .. }
        if missing == ["Extra.mtl", "maps/albedo.png", "maps/normal.png"])
    );

    let external = temp.path().join("External");
    write_obj(&external);
    let model = external.join("Panel.obj");
    library.import_paths(std::slice::from_ref(&model)).unwrap();
    fs::remove_dir_all(&inbox).unwrap();
    assert_eq!(library.scan().unwrap(), 0);
    let issues = library.import_issues().unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].source, "selected");
    assert_eq!(changed.load(Ordering::Relaxed), 3);
    library.dismiss_selected_import(&model).unwrap();
    assert!(library.import_issues().unwrap().is_empty());
    assert!(model.is_file());
    assert_eq!(changed.load(Ordering::Relaxed), 4);
}
