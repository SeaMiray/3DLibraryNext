use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SourceFile {
    pub path: String,
    pub role: String,
    pub byte_length: u64,
    pub blake3: String,
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Editorial {
    pub era: Option<String>,
    pub style: Vec<String>,
    pub uses: Vec<String>,
    pub note: String,
    pub placement: Placement,
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub area_ids: Vec<String>,
    pub spawn_weight: Option<f64>,
    pub max_slope_deg: Option<f64>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagAction {
    Add,
    Remove,
}

#[derive(Default, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Filters {
    pub query: String,
    pub archived: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub favorites_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_source: Option<ExactSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_format: Option<ModelFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_width_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_width_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_depth_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_depth_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_height_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_triangles: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_triangles: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelFormat {
    Glb,
    Gltf,
    Fbx,
    Obj,
    Blend,
}

impl ModelFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Glb => "glb",
            Self::Gltf => "gltf",
            Self::Fbx => "fbx",
            Self::Obj => "obj",
            Self::Blend => "blend",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExactSource {
    pub bundle_hash: String,
    pub entrypoint: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetSummary {
    pub asset_id: String,
    pub display_name: String,
    pub favorite: bool,
    pub category_id: Option<String>,
    pub category_path: Vec<String>,
    pub tags: Vec<String>,
    pub size_cm: Option<[f64; 3]>,
    pub triangles: Option<u64>,
    pub source_rev: i64,
    pub edit_rev: i64,
    pub updated_at: String,
    pub poster_key: Option<String>,
    pub sheet_key: Option<String>,
    pub preview_status: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub items: Vec<AssetSummary>,
    pub next_cursor: Option<String>,
    pub total: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct AssetDetail {
    pub summary: AssetSummary,
    pub meta: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Category {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct JobSummary {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub attempt: u32,
    pub error: Option<String>,
    pub detail: Option<String>,
    pub progress: Option<JobProgress>,
    pub priority: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum JobProgress {
    Starting {
        engine: PreviewEngine,
    },
    Analysis {
        engine: PreviewEngine,
    },
    Frame {
        engine: PreviewEngine,
        current: u8,
        total: u8,
    },
    Encoding,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewEngine {
    #[default]
    Auto,
    Eevee,
    CyclesCpu,
}

pub(crate) fn now() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(crate) fn clock() -> i64 {
    Utc::now().timestamp()
}

pub(crate) fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(crate) fn normalize(s: &str) -> String {
    s.nfkc().flat_map(char::to_lowercase).collect()
}

pub(crate) fn relative_path(path: &str) -> anyhow::Result<PathBuf> {
    use anyhow::ensure;
    ensure!(
        !path.is_empty() && !path.contains([':', '\\']),
        "不正な相対パス: {path}"
    );
    for component in path.split('/') {
        let name = component
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let reserved = matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((name.starts_with("COM") || name.starts_with("LPT"))
                && matches!(name.chars().nth(3), Some('1'..='9' | '¹' | '²' | '³'))
                && name.chars().count() == 4);
        ensure!(
            !component.is_empty()
                && !component.ends_with(['.', ' '])
                && !component.starts_with('\0')
                && !component
                    .chars()
                    .any(|c| c.is_control() || "<>\"|?*".contains(c))
                && !reserved,
            "不正な相対パス: {path}"
        );
    }
    Ok(PathBuf::from(path))
}

pub(crate) fn resolve_file(base: &Path, relative: &str) -> anyhow::Result<PathBuf> {
    let resolved = base.join(relative_path(relative)?).canonicalize()?;
    anyhow::ensure!(
        resolved.starts_with(base) && resolved.is_file(),
        "管理範囲外の参照: {relative}"
    );
    Ok(resolved)
}

pub(crate) fn empty_analysis() -> serde_json::Value {
    serde_json::json!({
        "status":"pending", "analyzer_version":null, "unit_source":"unknown",
        "bounds_min_cm":null, "bounds_max_cm":null, "size_cm":null, "vertices":null,
        "triangles":null, "meshes":[], "textures":[], "diagnostics":[]
    })
}
