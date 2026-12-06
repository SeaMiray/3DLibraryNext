use crate::{
    domain::{resolve_file, SourceFile},
    ingest::gltf_resource_paths,
    store::source_files,
    Library,
};
use anyhow::{ensure, Context, Result};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

pub(crate) const MAX_MODEL_BYTES: u64 = 64 * 1024 * 1024;
const BUNDLE_MAGIC: &[u8; 4] = b"3DP1";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewManifest<'a> {
    model_size: u64,
    resources: Vec<PreviewResource<'a>>,
}

#[derive(Serialize)]
struct PreviewResource<'a> {
    uris: Vec<&'a str>,
    size: u64,
    mime: &'static str,
}

impl Library {
    pub(crate) fn current_source_files(
        &self,
        asset_id: &str,
        revision: i64,
    ) -> Result<(String, BTreeMap<String, SourceFile>)> {
        let mut connection = self.db()?;
        let transaction = connection.transaction()?;
        let entry: String = transaction
            .query_row(
                "SELECT r.entrypoint FROM asset a
                 JOIN source_revision r ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev
                 WHERE a.asset_id=? AND r.source_rev=?",
                params![asset_id, revision],
                |row| row.get(0),
            )
            .context("モデルの入力版が更新されたか、ファイルが見つかりません")?;
        let files: BTreeMap<_, _> = source_files(&transaction, asset_id, revision)?
            .into_iter()
            .map(|file| (file.path.clone(), file))
            .collect();
        transaction.commit()?;
        Ok((entry, files))
    }

    pub(crate) fn verified_source_dir(
        &self,
        asset_id: &str,
        revision: i64,
    ) -> Result<std::path::PathBuf> {
        let source = self.source_dir(asset_id, revision).canonicalize()?;
        ensure!(
            source.starts_with(&self.root),
            "入力版の保存先がライブラリの外を指しています"
        );
        Ok(source)
    }

    /// Read the current glTF entrypoint and its referenced files from the same source revision.
    pub fn model_preview_bytes(&self, asset_id: &str, revision: i64) -> Result<Vec<u8>> {
        let (entry, files) = self.current_source_files(asset_id, revision)?;
        let extension = Path::new(&entry)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        let binary = extension.eq_ignore_ascii_case("glb");
        ensure!(
            binary || extension.eq_ignore_ascii_case("gltf"),
            "3D表示に対応している入力形式はGLBとglTFです"
        );
        let source = self.verified_source_dir(asset_id, revision)?;
        let model = files
            .get(&entry)
            .context("モデルが入力版に含まれていません")?;
        ensure!(
            model.byte_length <= MAX_MODEL_BYTES,
            "3D表示の上限は同梱ファイルを含めて64 MiBです"
        );
        let mut bytes = Vec::with_capacity(model.byte_length as usize);
        append_verified(&mut bytes, &source, model)?;
        let json: Value = serde_json::from_slice(if binary { glb_json(&bytes)? } else { &bytes })
            .context("モデルのglTFデータが不正です")?;

        let mut by_path: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (uri, path) in gltf_resource_paths(&entry, &json)? {
            by_path.entry(path).or_default().push(uri);
        }
        if by_path.is_empty() {
            return Ok(bytes);
        }
        let mut dependencies = Vec::new();
        let mut manifest = PreviewManifest {
            model_size: model.byte_length,
            resources: Vec::new(),
        };
        let mut total_size = model.byte_length;
        for (path, uris) in by_path {
            let file = files
                .get(&path)
                .with_context(|| format!("参照先が入力版に含まれていません: {path}"))?;
            total_size = total_size.saturating_add(file.byte_length);
            ensure!(
                total_size <= MAX_MODEL_BYTES,
                "3D表示の上限は同梱ファイルを含めて64 MiBです"
            );
            manifest.resources.push(PreviewResource {
                uris,
                size: file.byte_length,
                mime: resource_mime(&path),
            });
            dependencies.push(file);
        }
        let header = serde_json::to_vec(&manifest)?;
        let mut bundle = Vec::with_capacity(8 + header.len() + total_size as usize);
        bundle.extend(BUNDLE_MAGIC);
        bundle.extend(u32::try_from(header.len())?.to_le_bytes());
        bundle.extend(header);
        bundle.append(&mut bytes);
        for file in dependencies {
            append_verified(&mut bundle, &source, file)?;
        }
        Ok(bundle)
    }
}

// The bundle reuses ingestion's decoded, bundle-relative paths. The browser sees only the original URI keys.
pub(crate) fn append_verified(out: &mut Vec<u8>, source: &Path, recorded: &SourceFile) -> Result<()> {
    let start = out.len();
    let file = File::open(resolve_file(source, &recorded.path)?)?;
    file.take(recorded.byte_length + 1).read_to_end(out)?;
    let bytes = &out[start..];
    ensure!(
        bytes.len() as u64 == recorded.byte_length
            && blake3::hash(bytes).to_hex().as_str() == recorded.blake3,
        "管理済みファイルと入力版のハッシュが一致しません: {}",
        recorded.path
    );
    Ok(())
}

pub(crate) fn glb_json(bytes: &[u8]) -> Result<&[u8]> {
    let header = bytes.get(..20).context("GLBのヘッダーが不正です")?;
    let stated_size = u32::from_le_bytes(header[8..12].try_into()?) as usize;
    let json_size = u32::from_le_bytes(header[12..16].try_into()?) as usize;
    ensure!(
        &header[..4] == b"glTF"
            && header[4..8] == [2, 0, 0, 0]
            && stated_size == bytes.len()
            && &header[16..20] == b"JSON",
        "GLB 2.0のヘッダーが不正です"
    );
    bytes
        .get(20..)
        .and_then(|tail| tail.get(..json_size))
        .context("GLBのJSONチャンクが不正です")
}

fn resource_mime(path: &str) -> &'static str {
    let extension = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
}
