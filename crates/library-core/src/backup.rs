use crate::{
    domain::{relative_path, resolve_file, SourceFile},
    ingest::hash_file,
    store::source_files,
    Library,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Serialize)]
#[serde(
    tag = "phase",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum BackupProgress {
    Database,
    Files {
        completed: usize,
        total: usize,
        bytes_done: u64,
        bytes_total: u64,
    },
    Finalizing,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupReport {
    pub directory: PathBuf,
    pub assets: i64,
    pub revisions: usize,
    pub files: usize,
    pub bytes: u64,
}

impl Library {
    pub fn backup(&self, destination: &Path) -> Result<()> {
        self.backup_to(destination, |_| {}).map(|_| ())
    }

    pub fn create_backup(
        &self,
        parent: &Path,
        progress: impl FnMut(BackupProgress),
    ) -> Result<BackupReport> {
        let name = format!(
            "3DLibrary-Backup-{}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M%S"),
            &crate::domain::id()[..8]
        );
        self.backup_to(&parent.join(name), progress)
    }

    fn backup_to(
        &self,
        destination: &Path,
        mut progress: impl FnMut(BackupProgress),
    ) -> Result<BackupReport> {
        let parent = destination
            .parent()
            .context("バックアップ先の親フォルダを指定してください")?
            .canonicalize()
            .context("保存先フォルダを開けません")?;
        let destination = parent.join(
            destination
                .file_name()
                .context("バックアップ名を指定してください")?,
        );
        ensure!(
            parent.is_dir() && !parent.starts_with(&self.root) && !destination.try_exists()?,
            "ライブラリ外の新しいフォルダを指定してください"
        );
        let staging = tempfile::Builder::new()
            .prefix(".3dlib-backup-")
            .tempdir_in(&parent)?;
        progress(BackupProgress::Database);
        let source = self.db()?;
        let mut copy = Connection::open(staging.path().join("library.db"))?;
        {
            let backup = rusqlite::backup::Backup::new(&source, &mut copy)?;
            backup.run_to_completion(64, Duration::from_millis(25), None)?;
        }
        drop(source);
        let (report, files) = inventory(&copy, destination.clone())?;
        check_files(
            &self.root,
            &files,
            report.bytes,
            Some(staging.path()),
            &mut progress,
        )?;
        progress(BackupProgress::Finalizing);
        // Previews and catalogs can be rebuilt while input revisions and UE packages are kept.
        copy.execute("DELETE FROM artifact", [])?;
        copy.execute("DELETE FROM job WHERE kind='preview'", [])?;
        copy.execute(
            "UPDATE job SET state='queued',lease_token=NULL,lease_until=NULL WHERE kind='export'",
            [],
        )?;
        let mode: String = copy.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
        ensure!(
            mode == "delete",
            "バックアップを単独のデータベースとして保存できません"
        );
        verify_database(&copy)?;
        drop(copy);
        for directory in ["inbox", "staging", "catalogs", "assets"] {
            fs::create_dir_all(staging.path().join(directory))?;
        }
        ensure!(
            !destination.try_exists()?,
            "保存先に同名のフォルダがあります"
        );
        fs::rename(staging.path(), &destination)?;
        Ok(report)
    }

    pub fn verify_backup(
        directory: &Path,
        mut progress: impl FnMut(BackupProgress),
    ) -> Result<BackupReport> {
        let root = directory
            .canonicalize()
            .context("検証するフォルダを開けません")?;
        ensure!(
            root.join("library.db").is_file(),
            "選んだフォルダに library.db がありません"
        );
        let path = resolve_file(&root, "library.db")?;
        progress(BackupProgress::Database);
        let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(5))?;
        let tx = db.transaction()?;
        let (report, files) = inventory(&tx, root.clone())?;
        tx.commit()?;
        check_files(&root, &files, report.bytes, None, &mut progress)?;
        Ok(report)
    }

    pub fn verify(&self) -> Result<()> {
        Self::verify_backup(&self.root, |_| {}).map(|_| ())
    }
}

fn inventory(
    db: &Connection,
    directory: PathBuf,
) -> Result<(BackupReport, BTreeMap<String, SourceFile>)> {
    verify_database(db)?;
    let assets = db.query_row("SELECT count(*) FROM asset", [], |row| row.get(0))?;
    let mut revisions = db.prepare("SELECT asset_id,source_rev,entrypoint FROM source_revision")?;
    let mut revisions = revisions.query([])?;
    let mut revision_count = 0;
    let mut files = BTreeMap::new();
    while let Some(row) = revisions.next()? {
        let asset: String = row.get(0)?;
        ensure!(
            uuid::Uuid::parse_str(&asset).is_ok(),
            "バックアップ内のアセットIDが不正です"
        );
        let revision: i64 = row.get(1)?;
        let entry: String = row.get(2)?;
        let inputs = source_files(db, &asset, revision)?;
        ensure!(
            inputs.iter().any(|file| file.path == entry),
            "入力版にモデルがありません: {entry}"
        );
        for file in inputs {
            let path = format!("assets/{asset}/revisions/{revision}/source/{}", file.path);
            files.insert(path, file);
        }
        revision_count += 1;
    }
    let mut deliveries = db.prepare("SELECT payload_json FROM ue_delivery")?;
    let mut deliveries = deliveries.query([])?;
    while let Some(row) = deliveries.next()? {
        let raw: String = row.get(0)?;
        let payload: Value = serde_json::from_str(&raw)?;
        for item in payload["source"]["files"].as_array().into_iter().flatten() {
            let name = item["path"]
                .as_str()
                .context("配信ファイルのパスがありません")?;
            if name.starts_with("send-packages/") {
                let file: SourceFile = serde_json::from_value(item.clone())?;
                if let Some(existing) = files.get(name) {
                    ensure!(
                        existing.blake3 == file.blake3 && existing.byte_length == file.byte_length,
                        "同じ配信パスに異なる版が記録されています: {name}"
                    );
                } else {
                    files.insert(name.to_owned(), file);
                }
            }
        }
    }
    let bytes = files.values().try_fold(0u64, |total, file| {
        total
            .checked_add(file.byte_length)
            .context("ファイルの合計容量が上限を超えています")
    })?;
    Ok((
        BackupReport {
            directory,
            assets,
            revisions: revision_count,
            files: files.len(),
            bytes,
        },
        files,
    ))
}

fn check_files(
    root: &Path,
    files: &BTreeMap<String, SourceFile>,
    bytes_total: u64,
    destination: Option<&Path>,
    progress: &mut impl FnMut(BackupProgress),
) -> Result<()> {
    let total = files.len();
    let mut bytes_done = 0;
    let mut last = Instant::now();
    progress(BackupProgress::Files {
        completed: 0,
        total,
        bytes_done,
        bytes_total,
    });
    for (index, (name, record)) in files.iter().enumerate() {
        let original =
            resolve_file(root, name).with_context(|| format!("ファイルを開けません: {name}"))?;
        let checked = if let Some(staging) = destination {
            let output = staging.join(relative_path(name)?);
            fs::create_dir_all(output.parent().context("コピー先を作成できません")?)?;
            let mut file = File::create_new(&output)?;
            io::copy(
                &mut File::open(original)?.take(record.byte_length.saturating_add(1)),
                &mut file,
            )?;
            file.sync_all()?;
            output
        } else {
            original
        };
        ensure!(
            fs::metadata(&checked)?.len() == record.byte_length
                && hash_file(&checked)? == record.blake3,
            "ファイルのハッシュまたはサイズが一致しません: {name}"
        );
        bytes_done += record.byte_length;
        let completed = index + 1;
        if completed == total || last.elapsed() >= Duration::from_millis(120) {
            progress(BackupProgress::Files {
                completed,
                total,
                bytes_done,
                bytes_total,
            });
            last = Instant::now();
        }
    }
    Ok(())
}

fn verify_database(db: &Connection) -> Result<()> {
    let integrity: String = db.pragma_query_value(None, "integrity_check", |row| row.get(0))?;
    ensure!(
        integrity == "ok",
        "SQLiteの整合性検査に失敗しました: {integrity}"
    );
    let foreign_errors: i64 =
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })?;
    ensure!(foreign_errors == 0, "SQLiteの外部キー参照が壊れています");
    Ok(())
}
