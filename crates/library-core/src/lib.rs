mod backup;
mod domain;
mod duplicates;
mod export;
mod ingest;
mod jobs;
mod model_preview;
mod revisions;
mod search_presets;
mod store;
mod texture_preview;
pub mod ue;

pub use backup::{BackupProgress, BackupReport};
pub use domain::{
    AssetDetail, AssetSummary, Category, ExactSource, Filters, JobSummary, ModelFormat, PreviewEngine,
    SearchPage, TagAction,
};
pub use duplicates::{DuplicateCursor, DuplicateGroup, DuplicatePage};
pub use ingest::{seal_inbox_bundle, ImportIssue, ImportOutcome, ImportResult};
pub use revisions::{
    AssetExportProgress, ChangeKind, ExportedAssets, ExportedRevision, FileChange, InputRevision,
    RevisionDiff, RevisionHistory,
};
pub use search_presets::SearchPreset;
pub use store::{Library, Settings};
pub use texture_preview::{EmbeddedTexture, TextureSource};

use anyhow::Result;
use std::{io::Write, path::Path};

pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("出力先がありません"))?;
    std::fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist(path)?;
    Ok(())
}
