use crate::{
    domain::*,
    revisions::copy_revision_files,
    store::{dirty_catalog, refresh_search, source_files},
    Library,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(PartialEq, Eq, Debug)]
struct Stamp {
    size: u64,
    modified: SystemTime,
}

#[derive(PartialEq, Eq)]
struct Candidate {
    key: String,
    origin: ImportOrigin,
    folder: bool,
    directory: PathBuf,
    entrypoint: String,
    producer: Option<String>,
    stamps: BTreeMap<String, Stamp>,
    expected: BTreeMap<String, (u64, String)>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ImportOrigin {
    #[default]
    Inbox,
    Selected,
}

impl ImportOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Selected => "selected",
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: u32,
    producer_asset_id: String,
    entrypoint: String,
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct ManifestFile {
    path: String,
    byte_length: u64,
    blake3: String,
}

#[derive(Deserialize, Serialize)]
struct Record {
    asset_id: String,
    rev: i64,
    #[serde(flatten)]
    source: RevisionSource,
    entrypoint: String,
    bundle_hash: String,
    files: Vec<SourceFile>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum RevisionSource {
    Restored { restored_from: i64 },
    Imported {
        key: String,
        #[serde(default)]
        origin: ImportOrigin,
        producer: Option<String>,
    },
}

struct MatchedOrigin {
    origin_id: String,
    asset_id: String,
    current_rev: i64,
    last_imported_rev: i64,
    matches_current: bool,
    matches_last_import: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub path: PathBuf,
    pub outcome: ImportOutcome,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportIssue {
    pub source: &'static str,
    pub path: PathBuf,
    pub outcome: ImportOutcome,
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ImportOutcome {
    Added { asset_id: String, source_rev: i64 },
    Updated { asset_id: String, source_rev: i64 },
    Unchanged { asset_id: String, source_rev: i64 },
    Blocked { message: String, missing: Vec<String> },
    Failed { message: String },
}

impl ImportOutcome {
    fn changed(&self) -> bool {
        matches!(self, Self::Added { .. } | Self::Updated { .. })
    }

    fn problem(error: anyhow::Error) -> Self {
        let message = format!("{error:#}");
        if let Some(blocked) = error.downcast_ref::<MissingDependency>() {
            Self::Blocked { message, missing: blocked.0.clone() }
        } else {
            Self::Failed { message }
        }
    }

    fn problem_fields(&self) -> Option<(&'static str, &str, &[String])> {
        match self {
            Self::Blocked { message, missing } => Some(("blocked", message, missing)),
            Self::Failed { message } => Some(("failed", message, &[])),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct MissingDependency(Vec<String>);

impl std::fmt::Display for MissingDependency {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "依存ファイル待ち: {}", self.0.join("、"))
    }
}
impl std::error::Error for MissingDependency {}

impl Library {
    pub fn scan(&self) -> Result<usize> {
        let _guard = self.ingest_lock.lock().expect("ingest lock");
        let inbox = self.root.join("inbox").canonicalize()?;
        let initial = discover(&inbox)?;
        if !initial.is_empty() {
            std::thread::sleep(Duration::from_secs(1));
        }
        let mut observations = discover(&inbox)?;
        let db = self.db()?;
        let observed: BTreeSet<_> = initial.keys().chain(observations.keys()).cloned().collect();
        let mut imported = 0;
        let mut issues_changed = false;
        for (key, first) in initial {
            let Some(second) = observations.remove(&key) else {
                continue;
            };
            let result = match (first, second) {
                (Ok(first), Ok(second)) if first == second => self.import_candidate(&second),
                (Err(_), Err(error)) => Err(error),
                _ => continue,
            };
            match result {
                Ok(outcome) => {
                    imported += usize::from(outcome.changed());
                    issues_changed |= db.execute("DELETE FROM ingest_problem WHERE candidate=?", [&key])? != 0;
                }
                Err(error) => {
                    let outcome = ImportOutcome::problem(error);
                    let (state, message, missing) = outcome.problem_fields().expect("import issue");
                    issues_changed |= db.execute(
                        "INSERT INTO ingest_problem(candidate,state,message,updated_at,missing_json) VALUES (?,?,?,?,?)
                         ON CONFLICT(candidate) DO UPDATE SET state=excluded.state,message=excluded.message,
                           missing_json=excluded.missing_json,updated_at=excluded.updated_at
                         WHERE state<>excluded.state OR message<>excluded.message OR missing_json<>excluded.missing_json",
                        params![key,state,message,now(),serde_json::to_string(missing)?],
                    )? != 0;
                }
            }
        }
        let mut statement = db.prepare("SELECT candidate FROM ingest_problem")?;
        let current = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        for key in current {
            if !key.starts_with("recovery/") && !observed.contains(&key) {
                issues_changed |= db.execute("DELETE FROM ingest_problem WHERE candidate=?", [&key])? != 0;
            }
        }
        if imported > 0 || issues_changed {
            (self.notify_changed)();
        }
        Ok(imported)
    }

    pub fn import_paths(&self, paths: &[PathBuf]) -> Result<Vec<ImportResult>> {
        let _guard = self.ingest_lock.lock().expect("ingest lock");
        let initial: Vec<_> = paths
            .iter()
            .map(|path| self.selected_candidate(path))
            .collect();
        if initial.iter().any(Result::is_ok) {
            std::thread::sleep(Duration::from_secs(1));
        }
        let mut results = Vec::with_capacity(paths.len());
        let db = self.db()?;
        let mut issues_changed = false;
        for (path, first) in paths.iter().zip(initial) {
            let attempted = (|| {
                let first = first?;
                let candidate = self.selected_candidate(path)?;
                ensure!(
                    first == candidate,
                    "選択後にファイルが変化しました。書き出し完了後に再試行してください"
                );
                self.import_candidate(&candidate)
            })();
            let outcome = attempted.unwrap_or_else(ImportOutcome::problem);
            if path.is_absolute() {
                let key = selected_issue_key(path);
                if let Some((state, message, missing)) = outcome.problem_fields() {
                    issues_changed |= db.execute("DELETE FROM selected_import_problem WHERE path=? AND path_key<>?",
                        params![path.to_string_lossy(),key])? != 0;
                    issues_changed |= db.execute(
                        "INSERT INTO selected_import_problem(path_key,path,state,message,missing_json,updated_at) VALUES (?,?,?,?,?,?)
                         ON CONFLICT(path_key) DO UPDATE SET path=excluded.path,state=excluded.state,message=excluded.message,
                           missing_json=excluded.missing_json,updated_at=excluded.updated_at
                         WHERE path<>excluded.path OR state<>excluded.state OR message<>excluded.message OR missing_json<>excluded.missing_json",
                        params![key,path.to_string_lossy(),state,message,serde_json::to_string(missing)?,now()],
                    )? != 0;
                } else {
                    issues_changed |= db.execute("DELETE FROM selected_import_problem WHERE path_key=? OR path=?", params![key,path.to_string_lossy()])? != 0;
                }
            }
            results.push(ImportResult { path: path.clone(), outcome });
        }
        if issues_changed || results.iter().any(|result| result.outcome.changed()) {
            (self.notify_changed)();
        }
        Ok(results)
    }

    pub fn import_issues(&self) -> Result<Vec<ImportIssue>> {
        let db = self.db()?;
        let mut query = db.prepare(
            "SELECT 'inbox' AS source,candidate AS path,state,message,missing_json,updated_at
             FROM ingest_problem WHERE candidate NOT LIKE 'recovery/%'
             UNION ALL
             SELECT 'selected',path,state,message,missing_json,updated_at FROM selected_import_problem
             ORDER BY updated_at DESC,source,path",
        )?;
        let mut rows = query.query([])?;
        let mut issues = Vec::new();
        while let Some(row) = rows.next()? {
            let source: String = row.get(0)?;
            let path = PathBuf::from(row.get::<_, String>(1)?);
            let state: String = row.get(2)?;
            let message = row.get(3)?;
            let outcome = if state == "blocked" {
                ImportOutcome::Blocked { message, missing: serde_json::from_str(&row.get::<_, String>(4)?)? }
            } else {
                ImportOutcome::Failed { message }
            };
            if source == "inbox" {
                issues.push(ImportIssue { source: "inbox", path: self.root.join("inbox").join(path), outcome });
            } else {
                issues.push(ImportIssue { source: "selected", path, outcome });
            }
        }
        Ok(issues)
    }

    pub fn dismiss_selected_import(&self, path: &Path) -> Result<()> {
        let _guard = self.ingest_lock.lock().expect("ingest lock");
        if self.db()?.execute("DELETE FROM selected_import_problem WHERE path_key=? OR path=?",
            params![selected_issue_key(path),path.to_string_lossy()])? != 0 {
            (self.notify_changed)();
        }
        Ok(())
    }

    fn selected_candidate(&self, path: &Path) -> Result<Candidate> {
        ensure!(path.is_absolute(), "モデルまたはフォルダを選択してください");
        let path = path
            .canonicalize()
            .context("選択したパスが見つかりません")?;
        ensure!(
            !path.starts_with(&self.root) && !self.root.starts_with(&path),
            "ライブラリ外のモデルまたは素材フォルダを選択してください。インボックスには再走査を使用できます"
        );
        let key = path
            .to_str()
            .context("選択したパスを読み取れません")?
            .to_owned();
        if path.is_dir() {
            return folder_candidate(key, path, ImportOrigin::Selected);
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| is_model(name))
            .context("対応形式はGLB、glTF、FBX、OBJ、BLENDです")?;
        let parent = path.parent().context("モデルの親フォルダがありません")?;
        let flat = flat_files(parent)?;
        file_candidate(key, parent, name, &flat, ImportOrigin::Selected)
    }

    fn import_candidate(&self, candidate: &Candidate) -> Result<ImportOutcome> {
        let staged = tempfile::Builder::new()
            .prefix("ingest-")
            .tempdir_in(self.root.join("staging"))?;
        let staged_source = staged.path().join("source");
        fs::create_dir(&staged_source)?;
        let mut files = Vec::with_capacity(candidate.stamps.len());
        for (name, stamp) in &candidate.stamps {
            let original = resolve_file(&candidate.directory, name)?;
            let target = staged_source.join(relative_path(name)?);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut file = File::create(&target)?;
            std::io::copy(&mut File::open(&original)?, &mut file)?;
            file.sync_all()?;
            drop(file);
            let hash = hash_file(&target)?;
            ensure!(
                fs::metadata(&target)?.len() == stamp.size && read_stamp(&original)? == *stamp,
                "コピー中に変化しました: {name}"
            );
            if let Some((size, expected)) = candidate.expected.get(name) {
                ensure!(
                    size == &stamp.size && expected == &hash,
                    "書き出しマニフェストと一致しません: {name}"
                );
            }
            files.push(SourceFile {
                path: name.clone(),
                role: file_role(name, &candidate.entrypoint).into(),
                byte_length: stamp.size,
                blake3: hash,
            });
        }
        let current = if candidate.folder {
            folder_candidate(
                candidate.key.clone(),
                candidate.directory.clone(),
                candidate.origin,
            )?
        } else {
            let flat = flat_files(&candidate.directory)?;
            file_candidate(
                candidate.key.clone(),
                &candidate.directory,
                &candidate.entrypoint,
                &flat,
                candidate.origin,
            )?
        };
        ensure!(
            current == *candidate,
            "コピー中に構成ファイルが変化しました"
        );
        let bundle_hash = hash_bundle(&files)?;
        let db = self.db()?;
        let prior = lookup_origin(&db, candidate, &bundle_hash)?;
        let (asset_id, rev) = match prior {
            Some(origin)
                if origin.matches_current
                    || (candidate.origin == ImportOrigin::Inbox && origin.matches_last_import) =>
            {
                let imported_rev = if origin.matches_current {
                    origin.current_rev
                } else {
                    origin.last_imported_rev
                };
                db.execute("UPDATE origin SET relative_bundle_path=?,producer_key=coalesce(?,producer_key),last_imported_rev=? WHERE origin_id=?",
                    params![candidate.key,candidate.producer,imported_rev,origin.origin_id])?;
                return Ok(ImportOutcome::Unchanged {
                    asset_id: origin.asset_id,
                    source_rev: origin.current_rev,
                });
            }
            Some(origin) => (origin.asset_id, origin.current_rev + 1),
            None => (id(), 1),
        };
        drop(db);
        let record = Record {
            asset_id,
            rev,
            source: RevisionSource::Imported {
                key: candidate.key.clone(),
                origin: candidate.origin,
                producer: candidate.producer.clone(),
            },
            entrypoint: candidate.entrypoint.clone(),
            bundle_hash,
            files,
        };
        self.publish_revision(staged.path(), &record)?;
        Ok(if record.rev == 1 {
            ImportOutcome::Added {
                asset_id: record.asset_id,
                source_rev: record.rev,
            }
        } else {
            ImportOutcome::Updated {
                asset_id: record.asset_id,
                source_rev: record.rev,
            }
        })
    }

    pub fn restore_revision(&self, asset_id: &str, from: i64, expected: i64) -> Result<i64> {
        ensure!(from > 0 && from < expected, "現行版より前の入力版を選択してください");
        let _guard = self.ingest_lock.lock().expect("ingest lock");
        let mut db = self.db()?;
        let read = db.transaction()?;
        let (head, current_hash, current_model): (i64, String, String) = read.query_row(
            "SELECT r.source_rev,r.bundle_hash,r.entrypoint FROM asset a JOIN source_revision r
             ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev WHERE a.asset_id=?",
            [asset_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).context("アセットが見つかりません")?;
        ensure!(head == expected, "現行版が更新されました。履歴を更新してから復元してください");
        let (bundle_hash, entrypoint): (String, String) = read.query_row(
            "SELECT bundle_hash,entrypoint FROM source_revision WHERE asset_id=? AND source_rev=?",
            params![asset_id, from], |row| Ok((row.get(0)?, row.get(1)?)),
        ).context("復元する入力版が見つかりません")?;
        ensure!(bundle_hash != current_hash || entrypoint != current_model, "選んだ版は現行版と同じ内容です");
        let files = source_files(&read, asset_id, from)?;
        ensure!(hash_bundle(&files)? == bundle_hash, "復元する入力版の記録が一致しません");
        read.commit()?;
        drop(db);

        let revision = head.checked_add(1).context("入力版が上限に達しました")?;
        let original = self.verified_source_dir(asset_id, from)?;
        let staged = tempfile::Builder::new()
            .prefix("restore-")
            .tempdir_in(self.root.join("staging"))?;
        copy_revision_files(&original, &staged.path().join("source"), &entrypoint, &files, || {})?;
        self.publish_revision(staged.path(), &Record {
            asset_id: asset_id.into(),
            rev: revision,
            source: RevisionSource::Restored { restored_from: from },
            entrypoint,
            bundle_hash,
            files,
        })?;
        (self.notify_changed)();
        Ok(revision)
    }

    fn publish_revision(&self, staging: &Path, record: &Record) -> Result<()> {
        crate::publish(&staging.join("recovery.json"), &serde_json::to_vec(record)?)?;
        let target = self.source_dir(&record.asset_id, record.rev);
        let revision = target.parent().expect("revision");
        let parent = revision.parent().expect("revisions");
        fs::create_dir_all(parent)?;
        ensure!(parent.canonicalize()?.starts_with(&self.root), "入力版の保存先がライブラリの外を指しています");
        ensure!(
            revision.symlink_metadata().is_err(),
            "版の確定先がすでにあります。再起動して復旧してください"
        );
        fs::rename(staging, revision)?;
        self.commit_revision(record)
    }

    fn commit_revision(&self, record: &Record) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stamp = now();
        match &record.source {
            RevisionSource::Restored { restored_from } => {
                ensure!(
                    record.rev > 1 && *restored_from > 0 && *restored_from < record.rev - 1 &&
                    tx.execute("UPDATE asset SET current_source_rev=?2,updated_at=?3
                       WHERE asset_id=?1 AND current_source_rev=?2-1 AND EXISTS(
                           SELECT 1 FROM source_revision WHERE asset_id=?1 AND source_rev=?4
                               AND bundle_hash=?5 AND entrypoint=?6
                       )",
                       params![record.asset_id, record.rev, stamp, restored_from, record.bundle_hash, record.entrypoint])? == 1,
                    "現行版または復元元の入力版が変わりました"
                );
            }
            RevisionSource::Imported { .. } => {
                let name = Path::new(&record.entrypoint).file_stem().and_then(|s| s.to_str()).unwrap_or("アセット");
                tx.execute(
                    "INSERT INTO asset(asset_id,display_name,current_source_rev,editorial_json,created_at,updated_at)
                     VALUES (?,?,?,?,?,?) ON CONFLICT(asset_id) DO UPDATE SET current_source_rev=excluded.current_source_rev,updated_at=excluded.updated_at WHERE excluded.current_source_rev>asset.current_source_rev",
                    params![record.asset_id,name,record.rev,serde_json::to_string(&Editorial::default())?,stamp,stamp],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO source_revision VALUES (?,?,?,?,?)",
            params![
                record.asset_id,
                record.rev,
                record.bundle_hash,
                record.entrypoint,
                stamp
            ],
        )?;
        for file in &record.files {
            tx.execute(
                "INSERT INTO source_file VALUES (?,?,?,?,?,?)",
                params![
                    record.asset_id,
                    record.rev,
                    file.path,
                    file.role,
                    i64::try_from(file.byte_length)?,
                    file.blake3
                ],
            )?;
        }
        match &record.source {
            RevisionSource::Restored { restored_from } => {
                tx.execute("INSERT INTO revision_restore(asset_id,source_rev,from_rev) VALUES (?,?,?)",
                    params![record.asset_id, record.rev, restored_from])?;
            }
            RevisionSource::Imported { key, origin, producer } => {
                let changed = tx.execute(
                    "UPDATE origin SET relative_bundle_path=?,producer_key=coalesce(?,producer_key),last_imported_rev=? WHERE asset_id=? AND watch_root_id=?",
                    params![key,producer,record.rev,record.asset_id,origin.as_str()],
                )?;
                if changed == 0 {
                    tx.execute(
                        "INSERT INTO origin(origin_id,asset_id,watch_root_id,producer_key,relative_bundle_path,last_imported_rev) VALUES (?,?,?,?,?,?)",
                        params![id(),record.asset_id,origin.as_str(),producer,key,record.rev],
                    )?;
                }
            }
        }
        refresh_search(&tx, &record.asset_id)?;
        let active: bool = tx.query_row(
            "SELECT archived_at IS NULL FROM asset WHERE asset_id=?",
            [&record.asset_id],
            |row| row.get(0),
        )?;
        if active {
            self.enqueue_preview(&tx, &record.asset_id, record.rev)?;
        }
        dirty_catalog(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn recover_ingest(&self) -> Result<()> {
        let db = self.db()?;
        for asset in fs::read_dir(self.root.join("assets"))? {
            let asset = asset?;
            let asset_id = asset.file_name().to_string_lossy().into_owned();
            if uuid::Uuid::parse_str(&asset_id).is_err() || !asset.file_type()?.is_dir() {
                continue;
            }
            let revisions = asset.path().join("revisions");
            if !revisions.is_dir() {
                continue;
            }
            let mut candidates = Vec::new();
            for version in fs::read_dir(revisions)? {
                let version = version?;
                if let Ok(rev) = version.file_name().to_string_lossy().parse::<i64>() {
                    candidates.push((rev, version.path()));
                }
            }
            candidates.sort_unstable_by_key(|(rev, _)| *rev);
            for (rev, directory) in candidates {
                let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM source_revision WHERE asset_id=? AND source_rev=?)",
                    params![asset_id,rev], |r| r.get(0))?;
                if exists {
                    continue;
                }
                let recovery = (|| -> Result<()> {
                    let record: Record =
                        serde_json::from_slice(&fs::read(directory.join("recovery.json"))?)?;
                    ensure!(
                        record.asset_id == asset_id && record.rev == rev,
                        "復旧記録の版が一致しません"
                    );
                    let source = directory.join("source").canonicalize()?;
                    ensure!(
                        source.starts_with(&self.root),
                        "復旧元がライブラリの外を指しています"
                    );
                    ensure!(
                        hash_bundle(&record.files)? == record.bundle_hash,
                        "復旧記録のハッシュが一致しません"
                    );
                    for file in &record.files {
                        let path = resolve_file(&source, &file.path)?;
                        ensure!(
                            fs::metadata(&path)?.len() == file.byte_length
                                && hash_file(&path)? == file.blake3,
                            "復旧するファイルが一致しません"
                        );
                    }
                    self.commit_revision(&record)
                })();
                if let Err(error) = recovery {
                    let isolated = self
                        .root
                        .join("staging")
                        .join(format!("quarantine-{}", id()));
                    fs::rename(&directory, &isolated)?;
                    let key = format!("recovery/{asset_id}/{rev}");
                    db.execute(
                        "INSERT OR REPLACE INTO ingest_problem(candidate,state,message,updated_at) VALUES (?,'failed',?,?)",
                        params![key, format!("{error:#}"), now()],
                    )?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn source_dir(&self, asset_id: &str, rev: i64) -> PathBuf {
        self.root
            .join("assets")
            .join(asset_id)
            .join("revisions")
            .join(rev.to_string())
            .join("source")
    }
}

fn lookup_origin(
    db: &rusqlite::Connection,
    candidate: &Candidate,
    bundle_hash: &str,
) -> Result<Option<MatchedOrigin>> {
    Ok(db.query_row(
        "SELECT o.origin_id,a.asset_id,a.current_source_rev,imported.source_rev,
                head.bundle_hash=?4 AND head.entrypoint=?5,
                imported.bundle_hash=?4 AND imported.entrypoint=?5
         FROM origin o JOIN asset a ON a.asset_id=o.asset_id
         JOIN source_revision head ON head.asset_id=a.asset_id AND head.source_rev=a.current_source_rev
         JOIN source_revision imported ON imported.asset_id=a.asset_id AND imported.source_rev=coalesce(o.last_imported_rev,a.current_source_rev)
         WHERE o.watch_root_id=?3 AND ((?1 IS NOT NULL AND o.producer_key=?1) OR (o.relative_bundle_path=?2 AND (o.producer_key IS NULL OR ?1 IS NULL)))
         ORDER BY o.producer_key IS NOT NULL DESC LIMIT 1",
        params![candidate.producer,candidate.key,candidate.origin.as_str(),bundle_hash,candidate.entrypoint],
        |row| Ok(MatchedOrigin {
            origin_id: row.get(0)?,
            asset_id: row.get(1)?,
            current_rev: row.get(2)?,
            last_imported_rev: row.get(3)?,
            matches_current: row.get(4)?,
            matches_last_import: row.get(5)?,
        }),
    ).optional()?)
}

fn discover(inbox: &Path) -> Result<BTreeMap<String, Result<Candidate>>> {
    let mut candidates = BTreeMap::new();
    let mut flat = BTreeMap::new();
    for entry in fs::read_dir(inbox)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if relative_path(&name).is_err() || reparse(&entry)? {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let result = folder_candidate(
                name.clone(),
                entry.path().canonicalize()?,
                ImportOrigin::Inbox,
            );
            if !result
                .as_ref()
                .is_err_and(|error| error.downcast_ref::<NoModel>().is_some())
            {
                candidates.insert(name, result);
            }
        } else if kind.is_file() {
            flat.insert(name, read_stamp(&entry.path())?);
        }
    }
    for model in flat.keys().filter(|name| is_model(name)) {
        let result = file_candidate(model.clone(), inbox, model, &flat, ImportOrigin::Inbox);
        candidates.insert(model.clone(), result);
    }
    Ok(candidates)
}

fn selected_issue_key(path: &Path) -> String {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().into_owned()
}

fn dependency_exists(root: &Path, path: &str) -> Result<bool> {
    Ok(root.join(relative_path(path)?).try_exists()?)
}

fn folder_candidate(key: String, directory: PathBuf, origin: ImportOrigin) -> Result<Candidate> {
    let (stamps, entrypoint, producer, expected) = inspect_folder(&directory)?;
    Ok(Candidate {
        key,
        origin,
        folder: true,
        directory,
        entrypoint,
        producer,
        stamps,
        expected,
    })
}

fn flat_files(directory: &Path) -> Result<BTreeMap<String, Stamp>> {
    let mut flat = BTreeMap::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if relative_path(&name).is_ok() && !reparse(&entry)? && entry.file_type()?.is_file() {
            flat.insert(name, read_stamp(&entry.path())?);
        }
    }
    Ok(flat)
}

fn file_candidate(
    key: String,
    directory: &Path,
    model: &str,
    flat: &BTreeMap<String, Stamp>,
    origin: ImportOrigin,
) -> Result<Candidate> {
    ensure!(flat.contains_key(model), "モデルが見つかりません: {model}");
    let stem = normalized_stem(model);
    let mut names = referenced(directory, model)?;
    names.insert(model.to_owned());
    let siblings: Vec<_> = flat
        .keys()
        .filter(|name| is_model(name))
        .map(|name| normalized_stem(name))
        .collect();
    for name in flat.keys().filter(|name| !is_model(name)) {
        let lower = normalize(name);
        if !has_asset_prefix(&lower, &stem) || names.contains(name) {
            continue;
        }
        let owners = siblings
            .iter()
            .filter(|prefix| has_asset_prefix(&lower, prefix))
            .count();
        ensure!(owners == 1, "接頭辞からアセットを特定できません: {name}");
        names.insert(name.clone());
    }
    let mut stamps = BTreeMap::new();
    let mut missing = Vec::new();
    for name in names {
        if dependency_exists(directory, &name)? {
            let stamp = read_stamp(&resolve_file(directory, &name)?)?;
            stamps.insert(name, stamp);
        } else {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        return Err(MissingDependency(missing).into());
    }
    Ok(Candidate {
        key,
        origin,
        folder: false,
        directory: directory.to_owned(),
        entrypoint: model.into(),
        producer: None,
        stamps,
        expected: BTreeMap::new(),
    })
}

fn normalized_stem(name: &str) -> String {
    normalize(
        Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default(),
    )
}

fn has_asset_prefix(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|tail| tail.starts_with(['.', '_', '-']))
}

#[derive(Debug)]
struct NoModel;
impl std::fmt::Display for NoModel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("対象のモデルがありません")
    }
}
impl std::error::Error for NoModel {}

type Snapshot = (
    BTreeMap<String, Stamp>,
    String,
    Option<String>,
    BTreeMap<String, (u64, String)>,
);

fn inspect_folder(dir: &Path) -> Result<Snapshot> {
    if dir.join("bundle.pending.json").is_file() {
        return Err(MissingDependency(vec!["bundle.ready.json".into()]).into());
    }
    let mut stamps = BTreeMap::new();
    let mut expected = BTreeMap::new();
    let manifest = dir.join("bundle.ready.json");
    let (entrypoint, producer) = if manifest.is_file() {
        let manifest: Manifest =
            serde_json::from_slice(&fs::read(resolve_file(dir, "bundle.ready.json")?)?)?;
        ensure!(
            manifest.version == 1 && !manifest.producer_asset_id.trim().is_empty(),
            "書き出しマニフェストの形式が不正です"
        );
        let mut missing = BTreeSet::new();
        for file in manifest.files {
            ensure!(
                expected.insert(file.path.clone(), (file.byte_length, file.blake3)).is_none(),
                "マニフェストに重複したパスがあります"
            );
            if !dependency_exists(dir, &file.path)? {
                missing.insert(file.path);
                continue;
            }
            let path = resolve_file(dir, &file.path)?;
            let stamp = read_stamp(&path)?;
            ensure!(
                stamp.size == file.byte_length,
                "ファイル容量がマニフェストと一致しません: {}",
                file.path
            );
            stamps.insert(file.path, stamp);
        }
        if !missing.is_empty() {
            return Err(MissingDependency(missing.into_iter().collect()).into());
        }
        (manifest.entrypoint, Some(manifest.producer_asset_id))
    } else {
        collect(dir, dir, &mut stamps)?;
        let mut models = stamps.keys().filter(|name| is_model(name));
        let Some(first) = models.next() else {
            return Err(NoModel.into());
        };
        ensure!(
            models.next().is_none(),
            "複数のモデルがあります。書き出しマニフェストでentrypointを指定してください"
        );
        (first.clone(), None)
    };
    ensure!(
        is_model(&entrypoint) && stamps.contains_key(&entrypoint),
        "エントリーポイントがありません"
    );
    let mut normalized = BTreeSet::new();
    for name in stamps.keys() {
        ensure!(
            normalized.insert(normalize(name)),
            "Windows上でパスが衝突します: {name}"
        );
    }
    let missing: Vec<_> = referenced(dir, &entrypoint)?.into_iter()
        .filter(|reference| !stamps.contains_key(reference)).collect();
    if !missing.is_empty() {
        return Err(MissingDependency(missing).into());
    }
    Ok((stamps, entrypoint, producer, expected))
}

fn collect(root: &Path, directory: &Path, stamps: &mut BTreeMap<String, Stamp>) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        ensure!(
            !reparse(&entry)?,
            "リンクを取り込めません: {}",
            entry.path().display()
        );
        if entry.file_type()?.is_dir() {
            collect(root, &entry.path(), stamps)?;
        } else if entry.file_type()?.is_file()
            && entry.file_name() != "bundle.ready.json"
            && entry.file_name() != "bundle.pending.json"
        {
            let path = entry.path();
            let name = path
                .strip_prefix(root)?
                .to_str()
                .ok_or_else(|| anyhow!("ファイル名を読み取れません"))?
                .replace('\\', "/");
            relative_path(&name)?;
            stamps.insert(name, read_stamp(&path)?);
        }
    }
    Ok(())
}

fn reparse(entry: &fs::DirEntry) -> Result<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(entry.metadata()?.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    {
        Ok(entry.file_type()?.is_symlink())
    }
}

fn read_stamp(path: &Path) -> Result<Stamp> {
    let meta = fs::metadata(path)?;
    Ok(Stamp {
        size: meta.len(),
        modified: meta.modified()?,
    })
}

fn referenced(root: &Path, model: &str) -> Result<BTreeSet<String>> {
    let mut refs = BTreeSet::new();
    let path = resolve_file(root, model)?;
    match extension(model).as_str() {
        "gltf" | "glb" => {
            let raw = if extension(model) == "glb" {
                let mut file = File::open(&path)?;
                let mut header = [0; 20];
                file.read_exact(&mut header)?;
                ensure!(
                    &header[..4] == b"glTF" && &header[16..20] == b"JSON",
                    "GLBヘッダーの形式が不正です"
                );
                let length = u32::from_le_bytes(header[12..16].try_into()?);
                ensure!(
                    length <= 64 * 1024 * 1024,
                    "GLBのJSONチャンクが大きすぎます"
                );
                file.seek(SeekFrom::Start(20))?;
                let mut data = vec![0; length as usize];
                file.read_exact(&mut data)?;
                data
            } else {
                fs::read(&path)?
            };
            let value: Value = serde_json::from_slice(&raw)?;
            refs.extend(gltf_resource_paths(model, &value)?.into_values());
        }
        "obj" => {
            for line in obj_text(&path)?.lines() {
                if let Some(mtl) = directive(line, "mtllib") {
                    let relative = sibling(model, mtl.trim_matches('"'))?;
                    refs.insert(relative.clone());
                    if !dependency_exists(root, &relative)? {
                        continue;
                    }
                    let path = resolve_file(root, &relative)?;
                    for line in obj_text(&path)?.lines() {
                        let line = line.split('#').next().unwrap_or_default().trim();
                        let Some((setting, value)) = line.split_once(char::is_whitespace) else {
                            continue;
                        };
                        if setting.to_ascii_lowercase().starts_with("map_")
                            || matches!(
                                setting.to_ascii_lowercase().as_str(),
                                "bump" | "disp" | "decal" | "refl" | "norm"
                            )
                        {
                            let filename = mtl_filename(value.trim())?;
                            refs.insert(sibling(&relative, &filename)?);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(refs)
}

fn mtl_filename(value: &str) -> Result<String> {
    let mut remaining = value;
    while remaining.starts_with('-') {
        let (option, rest) = remaining
            .split_once(char::is_whitespace)
            .context("MTLテクスチャ指定が不正です")?;
        remaining = rest.trim_start();
        let count = match option {
            "-mm" => 2,
            "-o" | "-s" | "-t" => {
                let mut count = 0;
                for token in remaining.split_whitespace().take(3) {
                    if token.parse::<f64>().is_err() {
                        break;
                    }
                    count += 1;
                }
                ensure!(count >= 1, "MTL変換の指定が不正です");
                count
            }
            "-blendu" | "-blendv" | "-boost" | "-texres" | "-clamp" | "-bm" | "-imfchan"
            | "-type" | "-cc" | "-colorspace" => 1,
            _ => bail!("未対応のMTLテクスチャ指定: {option}"),
        };
        for _ in 0..count {
            remaining = remaining
                .split_once(char::is_whitespace)
                .context("MTLテクスチャがありません")?
                .1
                .trim_start();
        }
    }
    ensure!(!remaining.is_empty(), "MTLテクスチャがありません");
    Ok(remaining.trim_matches('"').to_owned())
}

fn obj_text(path: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(path)?).into_owned())
}

fn directive<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (name, value) = line
        .split('#')
        .next()?
        .trim()
        .split_once(char::is_whitespace)?;
    (name == key).then_some(value.trim())
}

pub(crate) fn gltf_resource_paths<'a>(
    model: &str,
    document: &'a Value,
) -> Result<BTreeMap<&'a str, String>> {
    let mut resources = BTreeMap::new();
    for collection in ["images", "buffers"] {
        for item in document[collection].as_array().into_iter().flatten() {
            if let Some(uri) = item["uri"].as_str().filter(|uri| !uri.starts_with("data:")) {
                let decoded = percent_encoding::percent_decode_str(uri).decode_utf8()?;
                resources.insert(uri, sibling(model, &decoded)?);
            }
        }
    }
    Ok(resources)
}

fn sibling(model: &str, reference: &str) -> Result<String> {
    let reference = reference.replace('\\', "/");
    relative_path(&reference)?;
    Ok(match model.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{reference}"),
        None => reference,
    })
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn is_model(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "glb" | "gltf" | "obj" | "fbx" | "blend"
    )
}

fn file_role<'a>(name: &str, entrypoint: &str) -> &'a str {
    if name == entrypoint || is_model(name) {
        "model"
    } else if matches!(
        extension(name).as_str(),
        "png" | "jpg" | "jpeg" | "tga" | "tif" | "tiff" | "exr" | "dds" | "webp" | "bmp" | "hdr"
    ) {
        "texture"
    } else if matches!(extension(name).as_str(), "mtl" | "bin") {
        "dependency"
    } else {
        "other"
    }
}

pub(crate) fn hash_file(path: &Path) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(File::open(path)?)?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn hash_bundle(files: &[SourceFile]) -> Result<String> {
    let mut ordered: Vec<_> = files.iter().collect();
    ordered.sort_unstable_by_key(|file| file.path.as_bytes());
    let mut hash = blake3::Hasher::new();
    for file in ordered {
        let bytes = file.path.as_bytes();
        let length = u32::try_from(bytes.len())?;
        hash.update(&length.to_le_bytes());
        hash.update(bytes);
        hash.update(&file.byte_length.to_le_bytes());
        hash.update(blake3::Hash::from_hex(&file.blake3)?.as_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub fn seal_inbox_bundle(
    library: &Path,
    folder: &str,
    entrypoint: &str,
    producer: &str,
) -> Result<PathBuf> {
    ensure!(
        !folder.contains('/') && !producer.trim().is_empty(),
        "inbox直下のフォルダ名と書き出し側IDを指定してください"
    );
    let inbox = library.join("inbox").canonicalize()?;
    let bundle = inbox.join(relative_path(folder)?).canonicalize()?;
    ensure!(
        bundle.parent() == Some(&inbox) && bundle.is_dir(),
        "inbox直下のフォルダが見つかりません"
    );
    ensure!(is_model(entrypoint), "エントリーポイントの形式が不正です");
    let mut stamps = BTreeMap::new();
    collect(&bundle, &bundle, &mut stamps)?;
    ensure!(
        stamps.contains_key(entrypoint),
        "エントリーポイントがありません"
    );
    for file in referenced(&bundle, entrypoint)? {
        ensure!(
            stamps.contains_key(&file),
            "依存ファイルがありません: {file}"
        );
    }
    let mut files = Vec::with_capacity(stamps.len());
    for (path, stamp) in &stamps {
        let file = resolve_file(&bundle, path)?;
        let hash = hash_file(&file)?;
        ensure!(
            read_stamp(&file)? == *stamp,
            "書き出し中のファイルがあります: {path}"
        );
        files.push(json!({"path":path,"byte_length":stamp.size,"blake3":hash}));
    }
    let mut after = BTreeMap::new();
    collect(&bundle, &bundle, &mut after)?;
    ensure!(
        stamps == after,
        "書き出し中にフォルダ内のファイルが変化しました"
    );
    let ready = bundle.join("bundle.ready.json");
    crate::publish(
        &ready,
        &serde_json::to_vec_pretty(&json!({
            "version":1,"producer_asset_id":producer,"entrypoint":entrypoint,"files":files
        }))?,
    )?;
    let pending = bundle.join("bundle.pending.json");
    match fs::remove_file(pending) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(ready)
}
