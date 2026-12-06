use crate::{
    domain::{normalize, relative_path, resolve_file, SourceFile},
    ingest::hash_file,
    store::source_files,
    Library,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const HISTORY_PAGE_SIZE: usize = 20;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRevision {
    pub revision: i64,
    pub entrypoint: String,
    pub created_at: String,
    pub file_count: i64,
    pub byte_length: i64,
    pub restored_from: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionHistory {
    pub current_revision: i64,
    pub items: Vec<InputRevision>,
    pub next_before: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Removed,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub kind: ChangeKind,
    pub previous_bytes: Option<u64>,
    pub current_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionDiff {
    pub from_entrypoint: String,
    pub to_entrypoint: String,
    pub changes: Vec<FileChange>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedRevision {
    pub directory: PathBuf,
    pub file_count: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedAssets {
    pub directory: PathBuf,
    pub asset_count: usize,
    pub file_count: usize,
}

#[derive(Clone, Copy, Serialize)]
#[serde(
    tag = "phase",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AssetExportProgress {
    Preparing,
    Copying { completed: usize, total: usize },
    Publishing,
}

impl Library {
    pub fn revision_history(&self, asset_id: &str, before: Option<i64>) -> Result<RevisionHistory> {
        let mut db = self.db()?;
        let read = db.transaction()?;
        let current_revision = read
            .query_row(
                "SELECT current_source_rev FROM asset WHERE asset_id=?",
                [asset_id],
                |row| row.get(0),
            )
            .context("アセットが見つかりません")?;
        let mut statement = read.prepare(
            "SELECT r.source_rev,r.entrypoint,r.created_at,
                (SELECT count(*) FROM source_file f WHERE f.asset_id=r.asset_id AND f.source_rev=r.source_rev),
                (SELECT coalesce(sum(f.byte_length),0) FROM source_file f WHERE f.asset_id=r.asset_id AND f.source_rev=r.source_rev),
                restored.from_rev
             FROM source_revision r LEFT JOIN revision_restore restored
                 ON restored.asset_id=r.asset_id AND restored.source_rev=r.source_rev
             WHERE r.asset_id=?1 AND (?2 IS NULL OR r.source_rev<?2)
             ORDER BY r.source_rev DESC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![asset_id, before, HISTORY_PAGE_SIZE as i64 + 1],
            |row| {
                Ok(InputRevision {
                    revision: row.get(0)?,
                    entrypoint: row.get(1)?,
                    created_at: row.get(2)?,
                    file_count: row.get(3)?,
                    byte_length: row.get(4)?,
                    restored_from: row.get(5)?,
                })
            },
        )?;
        let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let next_before = if items.len() > HISTORY_PAGE_SIZE {
            items.pop();
            items.last().map(|item| item.revision)
        } else {
            None
        };
        Ok(RevisionHistory {
            current_revision,
            items,
            next_before,
        })
    }

    pub fn compare_revisions(&self, asset_id: &str, from: i64, to: i64) -> Result<RevisionDiff> {
        let db = self.db()?;
        let from_entrypoint = entrypoint(&db, asset_id, from)?;
        let to_entrypoint = entrypoint(&db, asset_id, to)?;
        let previous = source_files(&db, asset_id, from)?;
        let current = source_files(&db, asset_id, to)?;
        let mut by_path = BTreeMap::<&str, (_, _)>::new();
        for file in &previous {
            by_path.entry(file.path.as_str()).or_default().0 = Some(file);
        }
        for file in &current {
            by_path.entry(file.path.as_str()).or_default().1 = Some(file);
        }
        let mut changes = Vec::new();
        for (path, (previous, current)) in by_path {
            let kind = match (previous, current) {
                (None, Some(_)) => ChangeKind::Added,
                (Some(_), None) => ChangeKind::Removed,
                (Some(a), Some(b)) if a.blake3 != b.blake3 || a.role != b.role => {
                    ChangeKind::Modified
                }
                _ => continue,
            };
            changes.push(FileChange {
                path: path.to_owned(),
                kind,
                previous_bytes: previous.map(|file| file.byte_length),
                current_bytes: current.map(|file| file.byte_length),
            });
        }
        Ok(RevisionDiff {
            from_entrypoint,
            to_entrypoint,
            changes,
        })
    }

    pub fn export_revision(
        &self,
        asset_id: &str,
        revision: i64,
        parent: &Path,
    ) -> Result<ExportedRevision> {
        let parent = self.export_parent(parent)?;
        let db = self.db()?;
        let model = entrypoint(&db, asset_id, revision)?;
        let files = source_files(&db, asset_id, revision)?;
        drop(db);
        let staging = tempfile::Builder::new()
            .prefix(".3dlib-export-")
            .tempdir_in(&parent)?;
        let source = self.verified_source_dir(asset_id, revision)?;
        copy_revision_files(&source, staging.path(), &model, &files, || {})?;
        let directory =
            publish_export(staging.path(), &parent, &revision_folder(&model, revision))?;
        Ok(ExportedRevision {
            directory,
            file_count: files.len(),
        })
    }

    pub fn export_assets(
        &self,
        asset_ids: &[String],
        parent: &Path,
        mut progress: impl FnMut(AssetExportProgress),
    ) -> Result<ExportedAssets> {
        ensure!(
            (1..=1000).contains(&asset_ids.len()),
            "1〜1000件のモデルを選択してください"
        );
        let parent = self.export_parent(parent)?;
        progress(AssetExportProgress::Preparing);

        // Take one snapshot, then release the database before copying immutable input revisions.
        let mut db = self.db()?;
        let read = db.transaction()?;
        let mut seen = BTreeSet::new();
        let mut bundles = Vec::with_capacity(asset_ids.len());
        for asset in asset_ids.iter().filter(|id| seen.insert(id.as_str())) {
            let (revision, model): (i64, String) = read.query_row(
                "SELECT r.source_rev,r.entrypoint FROM asset a JOIN source_revision r
                   ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev WHERE a.asset_id=?",
                [asset], |row| Ok((row.get(0)?, row.get(1)?)),
            ).context("選択したモデルの入力版が見つかりません")?;
            bundles.push((
                asset,
                revision,
                model,
                source_files(&read, asset, revision)?,
            ));
        }
        read.commit()?;

        let total = bundles.iter().map(|(_, _, _, files)| files.len()).sum();
        let staging = tempfile::Builder::new()
            .prefix(".3dlib-export-")
            .tempdir_in(&parent)?;
        let mut used = BTreeSet::new();
        let mut completed = 0;
        let mut last = Instant::now();
        progress(AssetExportProgress::Copying { completed, total });
        for (asset, revision, model, files) in &bundles {
            let base = revision_folder(model, *revision);
            let folder = (1..)
                .map(|suffix| numbered_name(&base, suffix))
                .find(|name| used.insert(normalize(name)))
                .expect("unbounded folder suffix");
            let source = self.verified_source_dir(asset, *revision)?;
            copy_revision_files(&source, &staging.path().join(folder), model, files, || {
                completed += 1;
                if completed == total || last.elapsed() >= Duration::from_millis(120) {
                    progress(AssetExportProgress::Copying { completed, total });
                    last = Instant::now();
                }
            })
            .with_context(|| format!("モデルを書き出せませんでした: {model}"))?;
        }
        progress(AssetExportProgress::Publishing);
        let name = format!(
            "3DModels-{}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            &crate::domain::id()[..8],
        );
        let directory = publish_export(staging.path(), &parent, &name)?;
        Ok(ExportedAssets {
            directory,
            asset_count: bundles.len(),
            file_count: total,
        })
    }

    fn export_parent(&self, parent: &Path) -> Result<PathBuf> {
        let parent = parent
            .canonicalize()
            .context("書き出し先フォルダを開けません")?;
        ensure!(
            parent.is_dir() && !parent.starts_with(&self.root),
            "ライブラリ外のフォルダを選択してください"
        );
        Ok(parent)
    }
}

pub(crate) fn copy_revision_files(
    source: &Path,
    destination: &Path,
    model: &str,
    files: &[SourceFile],
    mut on_file: impl FnMut(),
) -> Result<()> {
    ensure!(
        files.iter().any(|file| file.path == model),
        "入力版にモデルが含まれていません"
    );
    let mut output_names = BTreeSet::new();
    for file in files {
        ensure!(
            output_names.insert(normalize(&file.path)),
            "書き出し先でファイル名が重複します: {}",
            file.path
        );
        let input = resolve_file(source, &file.path)
            .with_context(|| format!("元ファイルを読み込めません: {}", file.path))?;
        let output = destination.join(relative_path(&file.path)?);
        fs::create_dir_all(output.parent().context("出力先フォルダを作成できません")?)?;
        let mut staged_file = File::create_new(&output)?;
        std::io::copy(
            &mut File::open(input)?.take(file.byte_length.saturating_add(1)),
            &mut staged_file,
        )?;
        staged_file.sync_all()?;
        drop(staged_file);
        ensure!(
            fs::metadata(&output)?.len() == file.byte_length && hash_file(&output)? == file.blake3,
            "入力版のハッシュが一致しません: {}",
            file.path,
        );
        on_file();
    }
    Ok(())
}

fn revision_folder(model: &str, revision: i64) -> String {
    let stem: String = Path::new(model)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Asset")
        .chars()
        .take(60)
        .collect();
    format!("{stem}-v{revision}")
}

fn numbered_name(base: &str, suffix: usize) -> String {
    if suffix == 1 {
        base.to_owned()
    } else {
        format!("{base}-{suffix}")
    }
}

fn publish_export(staging: &Path, parent: &Path, base: &str) -> Result<PathBuf> {
    for suffix in 1.. {
        let directory = parent.join(numbered_name(base, suffix));
        if directory.symlink_metadata().is_ok() {
            continue;
        }
        match fs::rename(staging, &directory) {
            Ok(()) => return Ok(directory),
            Err(error)
                if directory.symlink_metadata().is_ok()
                    && matches!(
                        error.kind(),
                        std::io::ErrorKind::AlreadyExists
                            | std::io::ErrorKind::PermissionDenied
                            | std::io::ErrorKind::DirectoryNotEmpty
                    ) =>
            {
                continue
            }
            Err(error) => return Err(error).context("書き出し先を公開できませんでした"),
        }
    }
    unreachable!()
}

fn entrypoint(db: &Connection, asset_id: &str, revision: i64) -> Result<String> {
    db.query_row(
        "SELECT entrypoint FROM source_revision WHERE asset_id=? AND source_rev=?",
        params![asset_id, revision],
        |row| row.get(0),
    )
    .context("指定された入力版が見つかりません")
}
