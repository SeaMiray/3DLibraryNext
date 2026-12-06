use base64::{engine::general_purpose::STANDARD, Engine};
use library_core::{Filters, Library, TextureSource};
use serde_json::{json, Value};
use std::{fs, io::Cursor, path::Path, sync::Arc};

const RGBA: [u8; 8] = [0, 85, 170, 0, 255, 170, 85, 128];

fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_raw(2, 1, RGBA.to_vec()).unwrap();
    let mut buffer = Cursor::new(Vec::new());
    image
        .write_to(&mut buffer, image::ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn glb(document: &Value, bytes: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(document).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut bin = bytes.to_vec();
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut file = b"glTF".to_vec();
    file.extend(2u32.to_le_bytes());
    file.extend(((28 + json.len() + bin.len()) as u32).to_le_bytes());
    file.extend((json.len() as u32).to_le_bytes());
    file.extend(b"JSON");
    file.extend(json);
    file.extend((bin.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(bin);
    file
}

fn open(root: &Path) -> Arc<Library> {
    Library::open(root, Arc::new(|| {})).unwrap()
}

fn assert_pixels(bytes: &[u8]) {
    assert_eq!(&bytes[..8], &RGBA);
    assert_eq!(&bytes[8..], &[2, 0, 0, 0, 1, 0, 0, 0]);
}

#[test]
fn reads_verified_external_texture_pixels_and_rejects_other_paths_and_revisions() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let library = open(root);
    fs::write(root.join("inbox/Panel.obj"), b"v 0 0 0\n").unwrap();
    let name = "Panel_ORM.png";
    let input = root.join("inbox").join(name);
    let png = png();
    fs::write(&input, &png).unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    let asset = library
        .search(Filters::default(), "name", None, 10)
        .unwrap()
        .items
        .remove(0);
    let id = &asset.asset_id;
    let texture = |path: &str| TextureSource::File { path: path.into() };
    assert_pixels(&library.texture_preview_bytes(id, 1, texture(name)).unwrap());
    assert!(library
        .texture_preview_bytes(id, 1, texture("../Panel_ORM.png"))
        .is_err());

    fs::write(root.join("inbox/Panel.obj"), b"v 1 0 0\n").unwrap();
    assert_eq!(library.scan().unwrap(), 1);
    assert!(library.texture_preview_bytes(id, 1, texture(name)).is_err());
    assert_pixels(&library.texture_preview_bytes(id, 2, texture(name)).unwrap());
    let managed = root
        .join("assets")
        .join(id)
        .join("revisions/2/source")
        .join(name);
    fs::write(managed, vec![0; png.len()]).unwrap();
    let error = library
        .texture_preview_bytes(id, 2, texture(name))
        .unwrap_err();
    assert!(error.to_string().contains("ハッシュ"));
}

#[test]
fn decodes_embedded_images_from_glb_and_gltf_and_rejects_invalid_ranges() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let library = open(root);
    let png = png();
    let document = json!({
        "asset": {"version":"2.0"},
        "buffers":[{"byteLength":png.len()}],
        "bufferViews":[{"buffer":0,"byteLength":png.len()}, {"buffer":0,"byteLength":png.len()+4}],
        "images":[{"bufferView":0,"mimeType":"image/png","name":"Panel mask"}, {"bufferView":1,"mimeType":"image/png"}],
        "textures":[{"source":0}, {"source":0}],
        "materials":[{"occlusionTexture":{"index":0},"pbrMetallicRoughness":{"metallicRoughnessTexture":{"index":1}}}]
    });
    fs::write(root.join("inbox/Packed.glb"), glb(&document, &png)).unwrap();
    let text = json!({
        "asset":{"version":"2.0"},
        "images":[{"uri":format!("data:image/png;base64,{}", STANDARD.encode(&png))}],
    });
    fs::write(
        root.join("inbox/Inline.gltf"),
        serde_json::to_vec(&text).unwrap(),
    )
    .unwrap();
    let linked = root.join("inbox/linked");
    fs::create_dir_all(linked.join("maps")).unwrap();
    let text = json!({
        "asset":{"version":"2.0"},
        "buffers":[{"uri":"maps/panel%20maps.bin","byteLength":png.len()}],
        "bufferViews":[{"buffer":0,"byteLength":png.len()}],
        "images":[{"bufferView":0,"mimeType":"image/png"}],
    });
    fs::write(
        linked.join("Linked.gltf"),
        serde_json::to_vec(&text).unwrap(),
    )
    .unwrap();
    fs::write(linked.join("maps/panel maps.bin"), &png).unwrap();
    assert_eq!(library.scan().unwrap(), 3);
    let models = library
        .search(Filters::default(), "name", None, 10)
        .unwrap()
        .items;
    let id = &models
        .iter()
        .find(|asset| asset.display_name == "Packed")
        .unwrap()
        .asset_id;
    let entries = serde_json::to_value(library.embedded_textures(id, 1).unwrap()).unwrap();
    assert_eq!(
        entries[0],
        json!({"name":"Panel mask","index":0,"orm":true})
    );
    assert_pixels(
        &library
            .texture_preview_bytes(id, 1, TextureSource::Embedded { index: 0 })
            .unwrap(),
    );
    assert!(library
        .texture_preview_bytes(id, 1, TextureSource::Embedded { index: 1 })
        .is_err());
    for name in ["Inline", "Linked"] {
        let id = &models
            .iter()
            .find(|asset| asset.display_name == name)
            .unwrap()
            .asset_id;
        assert_pixels(
            &library
                .texture_preview_bytes(id, 1, TextureSource::Embedded { index: 0 })
                .unwrap(),
        );
    }
}
