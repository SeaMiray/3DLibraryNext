use library_core::{Filters, Library, ModelFormat};
use rusqlite::{params, Connection};
use serde_json::json;
use std::{fs, sync::Arc};

#[test]
fn format_and_all_dimensional_bounds_filter_the_current_model() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = Library::open(root, Arc::new(|| {})).unwrap();
    let inbox = root.join("inbox");
    for name in ["Short.Wall.OBJ", "Tall.Wall.fbx", "Unmeasured.OBJ"] {
        fs::write(inbox.join(name), "v 0 0 0\n").unwrap();
    }
    assert_eq!(library.scan().unwrap(), 3);

    let db = Connection::open(root.join("library.db")).unwrap();
    for (name, size) in [
        ("Short.Wall", [120.0, 84.5, 75.0]),
        ("Tall.Wall", [120.0, 74.0, 180.0]),
    ] {
        db.execute(
            "INSERT INTO analysis(asset_id,source_rev,analyzer_version,status,metrics_json,diagnostics_json)
             SELECT asset_id,current_source_rev,'fixture','ready',?1,'[]' FROM asset WHERE display_name=?2",
            params![json!({"size_cm":size,"triangles":256}).to_string(), name],
        ).unwrap();
    }
    let search = |filters| library.search(filters, "name", None, 10).unwrap().items;
    assert_eq!(
        search(Filters {
            model_format: Some(ModelFormat::Obj),
            ..Filters::default()
        })
        .len(),
        2
    );
    assert_eq!(
        search(Filters {
            model_format: Some(ModelFormat::Fbx),
            ..Filters::default()
        })[0]
            .display_name,
        "Tall.Wall"
    );
    assert_eq!(
        search(Filters {
            min_width_cm: Some(120.0),
            max_width_cm: Some(120.0),
            ..Filters::default()
        })
        .len(),
        2
    );

    let matching = || Filters {
        model_format: Some(ModelFormat::Obj),
        min_width_cm: Some(100.0),
        max_width_cm: Some(120.0),
        min_depth_cm: Some(80.0),
        max_depth_cm: Some(84.5),
        min_height_cm: Some(75.0),
        max_height_cm: Some(80.0),
        ..Filters::default()
    };
    let result = search(matching());
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].display_name, "Short.Wall");
    let preset = library
        .save_search_preset(None, "幅と奥行で選ぶ", matching(), "name")
        .unwrap();
    let remembered = library.search_presets().unwrap().remove(0);
    assert_eq!(remembered.id, preset.id);
    assert_eq!(remembered.filters.model_format, Some(ModelFormat::Obj));
    assert_eq!(remembered.filters.max_depth_cm, Some(84.5));
    assert_eq!(search(remembered.filters).len(), 1);
    assert!(library
        .search(
            Filters {
                min_depth_cm: Some(9.0),
                max_depth_cm: Some(8.0),
                ..Filters::default()
            },
            "name",
            None,
            10
        )
        .is_err());

    fs::write(inbox.join("Short.Wall.OBJ"), "v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert!(search(matching()).is_empty());
}
