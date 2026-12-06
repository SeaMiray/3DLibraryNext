use crate::{
    domain::SourceFile,
    ingest::gltf_resource_paths,
    model_preview::{append_verified, glb_json, MAX_MODEL_BYTES},
    Library,
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    path::Path,
};

const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_777_216;
const MAX_SIDE: u32 = 8192;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum TextureSource {
    File { path: String },
    Embedded { index: usize },
}

#[derive(Serialize)]
pub struct EmbeddedTexture {
    index: usize,
    name: Option<String>,
    orm: bool,
}

impl Library {
    pub fn embedded_textures(&self, asset_id: &str, revision: i64) -> Result<Vec<EmbeddedTexture>> {
        let (entry, files) = self.current_source_files(asset_id, revision)?;
        let source = self.verified_source_dir(asset_id, revision)?;
        let (_, document) = read_gltf(&source, &files, &entry)?;
        let orm = orm_images(&document);
        Ok(document["images"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, image)| {
                image["bufferView"].is_u64()
                    || image["uri"]
                        .as_str()
                        .is_some_and(|uri| uri.starts_with("data:"))
            })
            .map(|(index, image)| EmbeddedTexture {
                index,
                name: image["name"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned),
                orm: orm.contains(&(index as u64)),
            })
            .collect())
    }

    /// Return RGBA8 pixels followed by little-endian width and height.
    pub fn texture_preview_bytes(
        &self,
        asset_id: &str,
        revision: i64,
        texture: TextureSource,
    ) -> Result<Vec<u8>> {
        let (entry, files) = self.current_source_files(asset_id, revision)?;
        let source = self.verified_source_dir(asset_id, revision)?;
        match texture {
            TextureSource::File { path } => {
                let format = ImageFormat::from_path(&path)?;
                let bytes = read_file(&source, &files, &path, MAX_IMAGE_BYTES)?;
                decode(&bytes, Some(format))
            }
            TextureSource::Embedded { index } => {
                let (model, document) = read_gltf(&source, &files, &entry)?;
                let image = document["images"]
                    .get(index)
                    .context("モデル内に画像がありません")?;
                if let Some(uri) = image["uri"].as_str() {
                    return decode(&data_uri(uri)?, None);
                }
                let view_index = json_index(&image["bufferView"])?;
                let view = document["bufferViews"]
                    .get(view_index)
                    .context("画像の参照先が不正です")?;
                let buffer_index = json_index(&view["buffer"])?;
                let buffer = document["buffers"]
                    .get(buffer_index)
                    .context("画像バッファがありません")?;
                let external;
                let data = match buffer["uri"].as_str() {
                    Some(uri) if uri.starts_with("data:") => {
                        external = data_uri(uri)?;
                        &external[..]
                    }
                    Some(uri) => {
                        let paths = gltf_resource_paths(&entry, &document)?;
                        let relative = paths
                            .get(uri)
                            .context("画像バッファが入力版に含まれていません")?;
                        external = read_file(&source, &files, relative, MAX_IMAGE_BYTES)?;
                        &external[..]
                    }
                    None if buffer_index == 0 => binary_chunk(&model)?,
                    None => anyhow::bail!("画像バッファの参照先がありません"),
                };
                let offset = view
                    .get("byteOffset")
                    .map(json_index)
                    .transpose()?
                    .unwrap_or(0);
                let length = json_index(&view["byteLength"])?;
                let buffer_length = json_index(&buffer["byteLength"])?;
                let end = offset
                    .checked_add(length)
                    .filter(|&end| end <= buffer_length)
                    .context("画像バッファの範囲が不正です")?;
                decode(
                    data.get(offset..end)
                        .context("画像バッファの範囲が不正です")?,
                    None,
                )
            }
        }
    }
}

fn read_file(
    source: &Path,
    files: &BTreeMap<String, SourceFile>,
    path: &str,
    max_bytes: u64,
) -> Result<Vec<u8>> {
    let file = files
        .get(path)
        .context("ファイルが入力版に含まれていません")?;
    ensure!(
        file.byte_length <= max_bytes,
        "画像またはモデルの読み込み上限は64 MiBです"
    );
    let mut bytes = Vec::with_capacity(file.byte_length as usize);
    append_verified(&mut bytes, source, file)?;
    Ok(bytes)
}

fn read_gltf(
    source: &Path,
    files: &BTreeMap<String, SourceFile>,
    entry: &str,
) -> Result<(Vec<u8>, Value)> {
    let extension = Path::new(entry)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    let binary = extension.eq_ignore_ascii_case("glb");
    ensure!(
        binary || extension.eq_ignore_ascii_case("gltf"),
        "モデル内の画像表示はGLBとglTFに対応しています"
    );
    let bytes = read_file(source, files, entry, MAX_MODEL_BYTES)?;
    let document = serde_json::from_slice(if binary { glb_json(&bytes)? } else { &bytes })?;
    Ok((bytes, document))
}

fn orm_images(document: &Value) -> BTreeSet<u64> {
    let source = |binding: &Value| {
        let texture = document["textures"].get(json_index(&binding["index"]).ok()?)?;
        texture["source"].as_u64()
    };
    document["materials"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|material| {
            let occlusion = source(&material["occlusionTexture"])?;
            let metal_rough =
                source(&material["pbrMetallicRoughness"]["metallicRoughnessTexture"])?;
            (occlusion == metal_rough).then_some(occlusion)
        })
        .collect()
}

fn json_index(value: &Value) -> Result<usize> {
    let number = value
        .as_u64()
        .context("画像の参照番号またはサイズが不正です")?;
    Ok(usize::try_from(number)?)
}

fn data_uri(uri: &str) -> Result<Vec<u8>> {
    let (header, encoded) = uri
        .strip_prefix("data:")
        .and_then(|data| data.split_once(','))
        .context("モデル内の画像データが不正です")?;
    ensure!(
        header.ends_with(";base64"),
        "この埋め込みデータ形式はプレビューに対応していません"
    );
    Ok(STANDARD.decode(encoded)?)
}

fn binary_chunk(bytes: &[u8]) -> Result<&[u8]> {
    let json = glb_json(bytes)?;
    let tail = &bytes[20 + json.len()..];
    let header = tail.get(..8).context("GLBバイナリチャンクがありません")?;
    ensure!(
        &header[4..] == b"BIN\0",
        "GLBバイナリチャンクの形式が不正です"
    );
    let size = u32::from_le_bytes(header[..4].try_into()?) as usize;
    tail[8..]
        .get(..size)
        .context("GLBバイナリチャンクのサイズが不正です")
}

fn decode(bytes: &[u8], format: Option<ImageFormat>) -> Result<Vec<u8>> {
    let format = match format {
        Some(format) => format,
        None => image::guess_format(bytes).context("モデル内の画像形式を判別できません")?,
    };
    ensure!(
        matches!(
            format,
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::WebP
                | ImageFormat::Bmp
                | ImageFormat::Tga
                | ImageFormat::Tiff
        ),
        "この画像形式はプレビューに対応していません"
    );
    let reader = || ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader()
        .into_dimensions()
        .context("画像の寸法を取得できません")?;
    ensure!(
        width <= MAX_SIDE
            && height <= MAX_SIDE
            && u64::from(width) * u64::from(height) <= MAX_PIXELS,
        "プレビューの上限は長辺8192ピクセル、総画素数16,777,216です"
    );
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    let mut reader = reader();
    reader.limits(limits);
    let mut pixels = reader
        .decode()
        .context("画像を読み込めません")?
        .into_rgba8()
        .into_raw();
    pixels.extend(width.to_le_bytes());
    pixels.extend(height.to_le_bytes());
    Ok(pixels)
}
