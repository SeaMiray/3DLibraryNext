use library_core::{Filters, Library};
use serde_json::{json, Value};
use std::{fs, sync::Arc};

fn glb(document: Value) -> Vec<u8> {
    let mut chunk = serde_json::to_vec(&document).unwrap();
    chunk.resize(chunk.len().next_multiple_of(4), b' ');
    let mut bytes = b"glTF".to_vec();
    bytes.extend(2u32.to_le_bytes());
    bytes.extend((20 + chunk.len() as u32).to_le_bytes());
    bytes.extend((chunk.len() as u32).to_le_bytes());
    bytes.extend(b"JSON");
    bytes.extend(chunk);
    bytes
}

fn preview_bundle(bytes: &[u8]) -> (Value, &[u8]) {
    assert_eq!(&bytes[..4], b"3DP1");
    let header_end = 8 + u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    (
        serde_json::from_slice(&bytes[8..header_end]).unwrap(),
        &bytes[header_end..],
    )
}

#[test]
fn viewport_reads_only_intact_gltf_models_from_the_current_revision() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = Library::open(root, Arc::new(|| {})).unwrap();
    let inbox = root.join("inbox");
    let embedded = glb(json!({"asset":{"version":"2.0"}}));
    let external = glb(json!({"asset":{"version":"2.0"}, "images":[{"uri":"material.png"}]}));
    fs::write(inbox.join("Embedded.GLB"), &embedded).unwrap();
    fs::write(inbox.join("External.glb"), &external).unwrap();
    fs::write(inbox.join("material.png"), b"external texture fixture").unwrap();
    fs::write(inbox.join("Legacy.obj"), "v 0 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 3);
    let page = library
        .search(Filters::default(), "name", None, 10)
        .unwrap();
    let lookup = |name: &str| {
        page.items
            .iter()
            .find(|asset| asset.display_name == name)
            .unwrap()
    };
    let asset = lookup("Embedded");
    let id = &asset.asset_id;
    assert_eq!(library.model_preview_bytes(id, 1).unwrap(), embedded);
    assert!(library.model_preview_bytes(id, 2).is_err());
    let linked = library
        .model_preview_bytes(&lookup("External").asset_id, 1)
        .unwrap();
    let (manifest, payload) = preview_bundle(&linked);
    assert_eq!(manifest["resources"][0]["uris"], json!(["material.png"]));
    assert_eq!(
        payload,
        [external.as_slice(), b"external texture fixture"].concat()
    );
    assert!(library
        .model_preview_bytes(&lookup("Legacy").asset_id, 1)
        .unwrap_err()
        .to_string()
        .contains("入力形式はGLBとglTF"));

    let second_revision = glb(json!({"asset":{"version":"2.0", "generator":"new"}}));
    fs::write(inbox.join("Embedded.GLB"), &second_revision).unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert!(library.model_preview_bytes(id, 1).is_err());
    assert_eq!(library.model_preview_bytes(id, 2).unwrap(), second_revision);

    let managed = root
        .join("assets")
        .join(id)
        .join("revisions/2/source/Embedded.GLB");
    let mut tampered = second_revision;
    tampered[0] = b'!';
    fs::write(managed, tampered).unwrap();
    assert!(library
        .model_preview_bytes(id, 2)
        .unwrap_err()
        .to_string()
        .contains("ハッシュ"));
}

#[test]
fn viewport_packages_only_referenced_gltf_files_and_deduplicates_uri_aliases() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let library = Library::open(root, Arc::new(|| {})).unwrap();
    let bundle = root.join("inbox/group");
    let scene = bundle.join("scene");
    fs::create_dir_all(scene.join("mesh")).unwrap();
    fs::create_dir_all(scene.join("textures")).unwrap();
    let model = serde_json::to_vec(&json!({
        "asset":{"version":"2.0"},
        "buffers":[{"uri":"mesh/model.bin","byteLength":4}],
        "images":[{"uri":"textures/albedo%20gray.png"},{"uri":"textures/albedo gray.png"}],
    }))
    .unwrap();
    fs::write(scene.join("Linked.gltf"), &model).unwrap();
    fs::write(scene.join("mesh/model.bin"), b"mesh").unwrap();
    fs::write(scene.join("textures/albedo gray.png"), b"tex").unwrap();
    fs::write(bundle.join("notes.txt"), "unreferenced").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let page = library
        .search(Filters::default(), "name", None, 10)
        .unwrap();
    let asset = &page.items[0];
    let bytes = library
        .model_preview_bytes(&asset.asset_id, asset.source_rev)
        .unwrap();
    let (manifest, payload) = preview_bundle(&bytes);
    assert_eq!(
        manifest,
        json!({
            "modelSize": model.len(),
            "resources": [
                {"uris":["mesh/model.bin"],"size":4,"mime":"application/octet-stream"},
                {"uris":["textures/albedo gray.png", "textures/albedo%20gray.png"],"size":3,"mime":"image/png"},
            ],
        })
    );
    assert_eq!(payload, [model.as_slice(), b"mesh", b"tex"].concat());

    let managed_dependency = root
        .join("assets")
        .join(&asset.asset_id)
        .join("revisions/1/source/scene/mesh/model.bin");
    fs::write(managed_dependency, b"fake").unwrap();
    let error = library
        .model_preview_bytes(&asset.asset_id, asset.source_rev)
        .unwrap_err()
        .to_string();
    assert!(error.contains("ハッシュ") && error.contains("mesh/model.bin"));
}
