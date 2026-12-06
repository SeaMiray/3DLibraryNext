use crate::domain::*;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use fs2::FileExt;
use rusqlite::{params, params_from_iter, types::Value as Sql, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

const INITIAL_DDL: &str = include_str!("../../../docs/design/library.sql");
const MIGRATION_2: &str = "
BEGIN IMMEDIATE;
ALTER TABLE artifact ADD COLUMN published_at INTEGER NOT NULL DEFAULT 0;
CREATE INDEX job_preview_asset ON job(json_extract(input_json,'$.asset_id'), json_extract(input_json,'$.source_rev')) WHERE kind='preview';
CREATE INDEX artifact_latest ON artifact(asset_id,kind,source_rev);
CREATE TABLE ingest_problem (
    candidate TEXT PRIMARY KEY, state TEXT NOT NULL, message TEXT NOT NULL, updated_at TEXT NOT NULL
) STRICT;
CREATE TABLE unit_override (
    asset_id TEXT PRIMARY KEY REFERENCES asset, scale_cm REAL NOT NULL CHECK(scale_cm>0)
) STRICT;
PRAGMA user_version=2;
COMMIT;";
const MIGRATION_3: &str = "
BEGIN IMMEDIATE;
ALTER TABLE job ADD COLUMN progress_json TEXT CHECK(progress_json IS NULL OR json_valid(progress_json));
PRAGMA user_version=3;
COMMIT;";
const MIGRATION_4: &str = "
BEGIN IMMEDIATE;
CREATE TABLE search_preset (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE,
    filter_json TEXT NOT NULL CHECK(json_valid(filter_json) AND json_type(filter_json)='object'),
    sort TEXT NOT NULL CHECK(sort IN ('name','updated'))
) STRICT;
PRAGMA user_version=4;
COMMIT;";
const MIGRATION_5: &str = "
BEGIN IMMEDIATE;
CREATE INDEX source_revision_exact ON source_revision(bundle_hash,entrypoint,asset_id,source_rev);
PRAGMA user_version=5;
COMMIT;";
const MIGRATION_6: &str = "
BEGIN IMMEDIATE;
CREATE TABLE asset_favorite (asset_id TEXT PRIMARY KEY REFERENCES asset(asset_id) ON DELETE CASCADE) STRICT;
PRAGMA user_version=6;
COMMIT;";
const MIGRATION_7: &str = "
BEGIN IMMEDIATE;
ALTER TABLE job ADD COLUMN preview_priority INTEGER NOT NULL DEFAULT 0 CHECK(preview_priority IN (0,1));
PRAGMA user_version=7;
COMMIT;";
const MIGRATION_8: &str = "
BEGIN IMMEDIATE;
ALTER TABLE origin ADD COLUMN last_imported_rev INTEGER CHECK(last_imported_rev>0);
UPDATE origin SET last_imported_rev=(SELECT current_source_rev FROM asset WHERE asset_id=origin.asset_id);
CREATE TABLE revision_restore (
    asset_id TEXT NOT NULL,
    source_rev INTEGER NOT NULL,
    from_rev INTEGER NOT NULL CHECK(from_rev<source_rev),
    PRIMARY KEY(asset_id,source_rev),
    FOREIGN KEY(asset_id,source_rev) REFERENCES source_revision(asset_id,source_rev),
    FOREIGN KEY(asset_id,from_rev) REFERENCES source_revision(asset_id,source_rev)
) STRICT;
PRAGMA user_version=8;
COMMIT;";
const MIGRATION_9: &str = "
BEGIN IMMEDIATE;
ALTER TABLE ingest_problem ADD COLUMN missing_json TEXT NOT NULL DEFAULT '[]' CHECK(json_type(missing_json)='array');
CREATE TABLE selected_import_problem (
    path_key TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('blocked','failed')),
    message TEXT NOT NULL,
    missing_json TEXT NOT NULL CHECK(json_type(missing_json)='array'),
    updated_at TEXT NOT NULL
) STRICT;
PRAGMA user_version=9;
COMMIT;";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub blender_path: Option<PathBuf>,
    pub codec: Option<String>,
    pub preview_engine: PreviewEngine,
}

pub struct Library {
    pub(crate) root: PathBuf,
    pub(crate) library_id: String,
    pub(crate) settings: RwLock<Settings>,
    pub(crate) ingest_lock: Mutex<()>,
    pub(crate) export_lock: Mutex<()>,
    pub(crate) sender_lock: Mutex<()>,
    pub(crate) incompatible_gpu: Mutex<Option<PathBuf>>,
    pub(crate) preview_focus: Mutex<Option<crate::jobs::PreviewFocus>>,
    pub(crate) notify_changed: Arc<dyn Fn() + Send + Sync>,
    // Keep WAL open between operations. Checkpoint on close while the library lock is still held.
    _wal_connection: Mutex<Connection>,
    _lock: File,
}

impl Library {
    pub fn open(path: &Path, notify_changed: Arc<dyn Fn() + Send + Sync>) -> Result<Arc<Self>> {
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".library.lock"))?;
        lock.try_lock_exclusive()
            .context("ライブラリを別のプロセスが開いています")?;

        for directory in ["inbox", "assets", "staging", "catalogs"] {
            fs::create_dir_all(root.join(directory))?;
            ensure!(
                root.join(directory).canonicalize()?.starts_with(&root),
                "管理ディレクトリがライブラリの外を指しています"
            );
        }
        let db = connect(&root)?;
        let version: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        ensure!(
            version <= 9,
            "このライブラリは新しいバージョンで作成されています"
        );
        if version == 0 {
            db.execute_batch(INITIAL_DDL)?;
        }
        let journal: String = db.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        ensure!(journal == "wal", "ライブラリでSQLite WALを開始できません");
        if version < 2 {
            db.execute_batch(MIGRATION_2)?;
        }
        if version < 3 {
            db.execute_batch(MIGRATION_3)?;
        }
        if version < 4 {
            db.execute_batch(MIGRATION_4)?;
        }
        if version < 5 {
            db.execute_batch(MIGRATION_5)?;
        }
        if version < 6 {
            db.execute_batch(MIGRATION_6)?;
        }
        if version < 7 {
            db.execute_batch(MIGRATION_7)?;
        }
        if version < 8 {
            db.execute_batch(MIGRATION_8)?;
        }
        if version < 9 {
            db.execute_batch(MIGRATION_9)?;
        }
        let library_id = match db
            .query_row("SELECT library_id FROM library LIMIT 1", [], |row| {
                row.get(0)
            })
            .optional()?
        {
            Some(id) => id,
            None => {
                let new_id = id();
                db.execute("INSERT INTO library(library_id) VALUES (?)", [&new_id])?;
                new_id
            }
        };
        enqueue(&db, "export", "catalog", &Value::Null)?;
        let settings = match fs::read(root.join("settings.json")) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).context("ライブラリ設定の読み込みに失敗しました")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            matches!(settings.codec.as_deref(), None | Some("webp" | "avif")),
            "ライブラリ設定の画像形式が不正です"
        );
        let library = Arc::new(Self {
            root,
            library_id,
            settings: RwLock::new(settings),
            ingest_lock: Mutex::new(()),
            export_lock: Mutex::new(()),
            sender_lock: Mutex::new(()),
            incompatible_gpu: Mutex::new(None),
            preview_focus: Mutex::new(None),
            notify_changed,
            _wal_connection: Mutex::new(db),
            _lock: lock,
        });
        library.recover_ingest()?;
        library.refresh_previews()?;
        Ok(library)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().expect("settings").clone()
    }

    pub fn set_settings(&self, settings: Settings) -> Result<()> {
        if let Some(path) = &settings.blender_path {
            ensure!(
                path.is_absolute() && path.is_file(),
                "Blenderの実行ファイルを指定してください"
            );
        }
        ensure!(
            matches!(settings.codec.as_deref(), None | Some("webp" | "avif")),
            "画像形式はWebPかAVIFを指定してください"
        );
        let mut current = self.settings.write().expect("settings");
        crate::publish(
            &self.root.join("settings.json"),
            &serde_json::to_vec_pretty(&settings)?,
        )?;
        *current = settings;
        drop(current);
        self.refresh_previews()?;
        (self.notify_changed)();
        Ok(())
    }

    pub fn set_unit_scale(&self, asset_id: &str, scale_cm: f64) -> Result<()> {
        ensure!(
            scale_cm.is_finite() && scale_cm > 0.0,
            "正のcm換算値を指定してください"
        );
        let db = self.db()?;
        db.execute(
            "INSERT INTO unit_override(asset_id,scale_cm) VALUES (?,?) ON CONFLICT(asset_id) DO UPDATE SET scale_cm=excluded.scale_cm",
            params![asset_id, scale_cm],
        )?;
        self.refresh_previews()
    }

    pub(crate) fn db(&self) -> Result<Connection> {
        connect(&self.root)
    }

    pub fn set_archived(&self, ids: &[String], archived: bool) -> Result<usize> {
        ensure!(
            (1..=1000).contains(&ids.len()),
            "1〜1000件のアセットを指定してください"
        );
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let stamp = now();
        let mut changed = 0;
        for id in ids {
            let (rev, was_archived): (i64, bool) = tx
                .query_row(
                    "SELECT current_source_rev,archived_at IS NOT NULL FROM asset WHERE asset_id=?",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .context("アセットが見つかりません")?;
            if was_archived == archived {
                continue;
            }
            tx.execute(
                "UPDATE asset SET archived_at=?,updated_at=? WHERE asset_id=?",
                params![archived.then_some(&stamp), stamp, id],
            )?;
            if archived {
                tx.execute("UPDATE job SET state='cancelled',lease_token=NULL,lease_until=NULL,progress_json=NULL,preview_priority=0,
                    error_json=json_object('code','asset_archived')
                    WHERE kind='preview' AND state IN ('queued','running','retry_wait','blocked')
                    AND json_extract(input_json,'$.asset_id')=?", [id])?;
            } else {
                self.enqueue_preview(&tx, id, rev)?;
                tx.execute("UPDATE job SET state='queued',attempt=0,next_run_at=?,error_json=NULL
                    WHERE state='cancelled' AND json_extract(error_json,'$.code')='asset_archived'
                    AND rowid=(SELECT max(rowid) FROM job WHERE kind='preview' AND
                        json_extract(input_json,'$.asset_id')=? AND json_extract(input_json,'$.source_rev')=?)",
                    params![clock(), id, rev])?;
            }
            changed += 1;
        }
        if changed > 0 {
            dirty_catalog(&tx)?;
        }
        tx.commit()?;
        if changed > 0 {
            (self.notify_changed)();
        }
        Ok(changed)
    }

    pub fn catalog_counts(&self) -> Result<Value> {
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let (total, favorites): (i64, i64) = tx.query_row(
            "SELECT count(*), count(f.asset_id) FROM asset a LEFT JOIN asset_favorite f ON f.asset_id=a.asset_id
             WHERE a.archived_at IS NULL", [], |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut statement = tx.prepare(
            "WITH RECURSIVE hierarchy(root,id) AS (
                 SELECT id,id FROM category
                 UNION
                 SELECT h.root,c.id FROM hierarchy h JOIN category c ON c.parent_id=h.id
             ), active(category_id,n) AS (
                 SELECT category_id,count(*) FROM asset WHERE archived_at IS NULL GROUP BY category_id
             )
             SELECT h.root,coalesce(sum(a.n),0) FROM hierarchy h LEFT JOIN active a ON a.category_id=h.id GROUP BY h.root",
        )?;
        let categories = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<std::collections::BTreeMap<_, _>>>()?;
        Ok(json!({ "total": total, "favorites": favorites, "categories": categories }))
    }

    pub fn set_favorite(&self, ids: &[String], favorite: bool) -> Result<usize> {
        ensure!((1..=1000).contains(&ids.len()), "1〜1000件のアセットを指定してください");
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let change = if favorite {
            "INSERT INTO asset_favorite(asset_id) VALUES (?) ON CONFLICT(asset_id) DO NOTHING"
        } else {
            "DELETE FROM asset_favorite WHERE asset_id=?"
        };
        let mut changed = 0;
        for id in ids {
            let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM asset WHERE asset_id=?)", [id], |r| r.get(0))?;
            ensure!(exists, "アセットが見つかりません");
            changed += tx.execute(change, [id])?;
        }
        tx.commit()?;
        if changed > 0 {
            (self.notify_changed)();
        }
        Ok(changed)
    }

    pub(crate) fn analysis(&self, db: &Connection, asset: &str, rev: i64) -> Result<Value> {
        let metrics: Option<String> = db.query_row(
            "SELECT metrics_json FROM analysis WHERE asset_id=? AND source_rev=? ORDER BY rowid DESC LIMIT 1",
            params![asset, rev], |row| row.get(0),
        ).optional()?;
        Ok(metrics
            .map(|text| serde_json::from_str(&text))
            .transpose()?
            .unwrap_or_else(empty_analysis))
    }

    pub fn search(
        &self,
        filter: Filters,
        sort: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<SearchPage> {
        crate::search_presets::validate_ranges(&filter)?;
        let mut db = self.db()?;
        let tx = db.transaction()?;
        let order_col = match sort {
            "name" => "a.display_name COLLATE NOCASE",
            "updated" => "a.updated_at",
            _ => bail!("不明な並べ替え"),
        };
        let descending = sort == "updated";
        let mut values = Vec::new();
        let cursor_scope = blake3::hash(&serde_json::to_vec(&(sort, &filter))?).to_hex().to_string();
        let mut sql = String::from(" FROM asset a LEFT JOIN analysis m ON m.rowid=(SELECT rowid FROM analysis ar WHERE ar.asset_id=a.asset_id AND ar.source_rev=a.current_source_rev ORDER BY rowid DESC LIMIT 1) WHERE a.archived_at IS ");
        sql.push_str(if filter.archived { "NOT NULL" } else { "NULL" });
        if filter.favorites_only {
            sql.push_str(" AND a.asset_id IN (SELECT asset_id FROM asset_favorite)");
        }
        if let Some(source) = filter.exact_source {
            sql.push_str(" AND EXISTS (SELECT 1 FROM source_revision r WHERE r.asset_id=a.asset_id
                AND r.source_rev=a.current_source_rev AND r.bundle_hash=? AND r.entrypoint=?)");
            values.extend([Sql::Text(source.bundle_hash), Sql::Text(source.entrypoint)]);
        }
        if let Some(format) = filter.model_format {
            sql.push_str(" AND EXISTS (SELECT 1 FROM source_revision r WHERE r.asset_id=a.asset_id
                AND r.source_rev=a.current_source_rev AND lower(r.entrypoint) LIKE ?)");
            values.push(Sql::Text(format!("%.{}", format.extension())));
        }
        let query = normalize(filter.query.trim());
        if query.chars().count() >= 3 {
            sql.push_str(
                " AND a.asset_id IN (SELECT asset_id FROM asset_search WHERE asset_search MATCH ?)",
            );
            values.push(Sql::Text(format!("\"{}\"", query.replace('"', "\"\""))));
        } else if !query.is_empty() {
            sql.push_str(" AND a.asset_id IN (SELECT asset_id FROM asset_search WHERE instr(name,?)>0 OR instr(category,?)>0 OR instr(tags,?)>0 OR instr(uses,?)>0 OR instr(note,?)>0)");
            values.extend((0..5).map(|_| Sql::Text(query.clone())));
        }
        if let Some(id) = filter.category_id {
            sql.push_str(" AND a.category_id IN (WITH RECURSIVE descendants(id) AS (SELECT ? UNION SELECT c.id FROM category c JOIN descendants d ON c.parent_id=d.id) SELECT id FROM descendants)");
            values.push(Sql::Text(id));
        }
        for tag in filter.tags {
            sql.push_str(" AND EXISTS (SELECT 1 FROM asset_tag at JOIN tag t ON at.tag_id=t.id WHERE at.asset_id=a.asset_id AND t.normalized=?)");
            values.push(Sql::Text(normalize(&tag)));
        }
        for (predicate, value) in [
            (" AND json_extract(m.metrics_json,'$.size_cm[0]')>=?", filter.min_width_cm),
            (" AND json_extract(m.metrics_json,'$.size_cm[0]')<=?", filter.max_width_cm),
            (" AND json_extract(m.metrics_json,'$.size_cm[1]')>=?", filter.min_depth_cm),
            (" AND json_extract(m.metrics_json,'$.size_cm[1]')<=?", filter.max_depth_cm),
            (" AND m.height_cm>=?", filter.min_height_cm),
            (" AND m.height_cm<=?", filter.max_height_cm),
        ] {
            if let Some(value) = value {
                sql.push_str(predicate);
                values.push(Sql::Real(value));
            }
        }
        for (predicate, value) in [
            (" AND m.triangles>=?", filter.min_triangles),
            (" AND m.triangles<=?", filter.max_triangles),
        ] {
            if let Some(value) = value {
                sql.push_str(predicate);
                values.push(Sql::Integer(value.try_into()?));
            }
        }
        let total = if cursor.is_none() {
            Some(tx.query_row(
                &format!("SELECT count(*){sql}"),
                params_from_iter(&values),
                |r| r.get(0),
            )?)
        } else {
            None
        };
        if let Some(cursor) = cursor {
            let (mode, key, asset_id): (String, String, String) =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(cursor)?)?;
            ensure!(
                mode == cursor_scope,
                "検索条件または並べ替えが変わりました"
            );
            let comparison = if descending { "<" } else { ">" };
            sql.push_str(&format!(
                " AND ({order_col}{comparison}? OR ({order_col}=? AND a.asset_id>?))"
            ));
            values.extend([Sql::Text(key.clone()), Sql::Text(key), Sql::Text(asset_id)]);
        }
        let direction = if descending { "DESC" } else { "ASC" };
        let limit = limit.clamp(1, 200);
        sql.push_str(&format!(
            " ORDER BY {order_col} {direction}, a.asset_id LIMIT ?"
        ));
        values.push(Sql::Integer((limit + 1) as i64));
        let mut statement = tx.prepare(&format!(
            "SELECT a.asset_id,a.display_name,a.updated_at{sql}"
        ))?;
        let keys = statement
            .query_map(params_from_iter(values), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next_cursor = if keys.len() > limit {
            let (id, name, updated) = &keys[limit - 1];
            Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&(
                cursor_scope,
                if descending { updated } else { name },
                id,
            ))?))
        } else {
            None
        };
        let items = keys
            .iter()
            .take(limit)
            .map(|(key, _, _)| self.summary(&tx, key))
            .collect::<Result<_>>()?;
        Ok(SearchPage {
            items,
            next_cursor,
            total,
        })
    }

    pub(crate) fn summary(&self, db: &Connection, asset_id: &str) -> Result<AssetSummary> {
        let (name, category, rev, edit_rev, updated_at, favorite): (String, Option<String>, i64, i64, String, bool) = db.query_row(
            "SELECT display_name,category_id,current_source_rev,edit_rev,updated_at,
              EXISTS(SELECT 1 FROM asset_favorite WHERE asset_id=a.asset_id) FROM asset a WHERE a.asset_id=?", [asset_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        ).context("アセットが見つかりません")?;
        let tags = tags(db, asset_id)?;
        let category_path = category_path(db, category.as_deref())?;
        let analysis = self.analysis(db, asset_id, rev)?;
        let preview: Option<(String, String, i64)> = db.query_row(
            "SELECT poster.artifact_key,sheet.artifact_key,poster.source_rev FROM artifact poster JOIN artifact sheet
             ON sheet.asset_id=poster.asset_id AND sheet.source_rev=poster.source_rev AND sheet.recipe_hash=poster.recipe_hash AND sheet.kind='sheet'
             WHERE poster.asset_id=? AND poster.source_rev<=? AND poster.kind='poster' ORDER BY poster.source_rev DESC, poster.rowid DESC LIMIT 1",
            params![asset_id, rev], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?;
        let current_job: Option<String> = db.query_row(
            "SELECT state FROM job WHERE kind='preview' AND json_extract(input_json,'$.asset_id')=? AND json_extract(input_json,'$.source_rev')=? ORDER BY rowid DESC LIMIT 1",
            params![asset_id,rev], |r| r.get(0),
        ).optional()?;
        let preview_status = match current_job.as_deref() {
            Some("failed" | "blocked") => "failed",
            Some("queued" | "running" | "retry_wait") if preview.is_some() => "updating",
            Some("queued" | "running" | "retry_wait") => "pending",
            _ if preview
                .as_ref()
                .is_some_and(|(_, _, preview_rev)| *preview_rev == rev) =>
            {
                "ready"
            }
            _ => "pending",
        };
        let (poster_key, sheet_key) = preview
            .map(|(p, s, _)| (Some(p), Some(s)))
            .unwrap_or_default();
        Ok(AssetSummary {
            asset_id: asset_id.into(),
            display_name: name,
            favorite,
            category_id: category,
            category_path,
            tags,
            size_cm: serde_json::from_value(analysis["size_cm"].clone())?,
            triangles: analysis["triangles"].as_u64(),
            source_rev: rev,
            edit_rev,
            updated_at,
            poster_key,
            sheet_key,
            preview_status: preview_status.into(),
        })
    }

    pub fn detail(&self, asset_id: &str) -> Result<AssetDetail> {
        self.detail_in(&self.db()?, asset_id)
    }

    pub(crate) fn detail_in(&self, db: &Connection, asset_id: &str) -> Result<AssetDetail> {
        let summary = self.summary(db, asset_id)?;
        let (entrypoint, hash, editorial): (String,String,String) = db.query_row(
            "SELECT r.entrypoint,r.bundle_hash,a.editorial_json FROM asset a JOIN source_revision r ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev WHERE a.asset_id=?",
            [asset_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
        )?;
        let mut editorial: Value = serde_json::from_str(&editorial)?;
        editorial["category_path"] = json!(summary.category_path);
        editorial["tags"] = json!(summary.tags);
        let (poster, sheet, hash_recipe) = match (&summary.poster_key, &summary.sheet_key) {
            (Some(p), Some(s)) => {
                let load = |key: &str| {
                    db.query_row(
                        "SELECT relative_path,recipe_hash FROM artifact WHERE artifact_key=?",
                        [key],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )
                };
                let (poster, _) = load(p)?;
                let (sheet, recipe) = load(s)?;
                let prefix = format!("assets/{asset_id}/");
                (
                    poster.strip_prefix(&prefix).map(str::to_owned),
                    sheet.strip_prefix(&prefix).map(str::to_owned),
                    Some(recipe),
                )
            }
            _ => (None, None, None),
        };
        let codec = sheet
            .as_ref()
            .map(|s| if s.ends_with(".avif") { "avif" } else { "webp" });
        let preview_status = if summary.preview_status == "updating" {
            "pending"
        } else {
            &summary.preview_status
        };
        let files = source_files(db, asset_id, summary.source_rev)?;
        let meta = json!({
            "schema_version": 1, "library_id": self.library_id, "asset_id": asset_id,
            "display_name": summary.display_name, "source_rev": summary.source_rev, "edit_rev": summary.edit_rev,
            "updated_at": summary.updated_at,
            "source": {"entrypoint":entrypoint,"bundle_hash":hash,"files":files},
            "analysis":self.analysis(db, asset_id, summary.source_rev)?,
            "editorial":editorial,
            "preview":{"status":preview_status,"poster":poster,"sheet":sheet,"codec":codec,
                       "frame_px":256,"columns":6,"rows":4,"frames":24,"representative_frame":3,"recipe_hash":hash_recipe}
        });
        Ok(AssetDetail { summary, meta })
    }

    pub fn categories(&self) -> Result<Vec<Category>> {
        let db = self.db()?;
        let mut statement =
            db.prepare("SELECT id,parent_id,name FROM category ORDER BY name,id")?;
        let rows = statement.query_map([], |r| {
            Ok(Category {
                id: r.get(0)?,
                parent_id: r.get(1)?,
                name: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save_category(
        &self,
        key: Option<&str>,
        parent: Option<&str>,
        name: &str,
    ) -> Result<Category> {
        let name = clean_label(name)?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let key = if let Some(key) = key {
            let mut ancestor = parent.map(str::to_owned);
            while let Some(current) = ancestor {
                ensure!(current != key, "カテゴリを自身の配下に移動できません");
                ancestor = tx.query_row(
                    "SELECT parent_id FROM category WHERE id=?",
                    [&current],
                    |r| r.get(0),
                )?;
            }
            ensure!(
                tx.execute(
                    "UPDATE category SET parent_id=?,name=? WHERE id=?",
                    params![parent, name, key]
                )? == 1,
                "カテゴリが見つかりません"
            );
            key.to_owned()
        } else {
            let key = id();
            tx.execute(
                "INSERT INTO category(id,parent_id,name) VALUES (?,?,?)",
                params![key, parent, name],
            )?;
            key
        };
        let mut statement = tx.prepare("SELECT asset_id FROM asset")?;
        let ids = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        for asset_id in ids {
            refresh_search(&tx, &asset_id)?;
        }
        dirty_catalog(&tx)?;
        tx.commit()?;
        (self.notify_changed)();
        Ok(Category {
            id: key,
            parent_id: parent.map(str::to_owned),
            name,
        })
    }

    pub fn update_tags(&self, ids: &[String], action: TagAction, labels: &[String]) -> Result<usize> {
        ensure!(
            (1..=1000).contains(&ids.len()),
            "1〜1000件のアセットを指定してください"
        );
        ensure!(!labels.is_empty(), "タグを入力してください");
        let labels = labels
            .iter()
            .map(|label| clean_label(label))
            .collect::<Result<Vec<_>>>()?;
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut tag_ids = Vec::new();
        for label in labels {
            let normalized = normalize(&label);
            if matches!(action, TagAction::Add) {
                intern_tag(&tx, &label, &normalized)?;
            }
            let tag_id: Option<String> = tx
                .query_row("SELECT id FROM tag WHERE normalized=?", [&normalized], |row| row.get(0))
                .optional()?;
            if let Some(tag_id) = tag_id {
                tag_ids.push(tag_id);
            }
        }
        tag_ids.sort_unstable();
        tag_ids.dedup();
        let edit = match action {
            TagAction::Add => "INSERT INTO asset_tag(asset_id,tag_id) VALUES (?,?) ON CONFLICT(asset_id,tag_id) DO NOTHING",
            TagAction::Remove => "DELETE FROM asset_tag WHERE asset_id=? AND tag_id=?",
        };
        let stamp = now();
        let mut count = 0;
        for id in ids {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM asset WHERE asset_id=?)",
                [id],
                |row| row.get(0),
            )?;
            ensure!(exists, "アセットが見つかりません");
            let mut changed = false;
            for tag_id in &tag_ids {
                changed |= tx.execute(edit, params![id, tag_id])? > 0;
            }
            if changed {
                tx.execute(
                    "UPDATE asset SET edit_rev=edit_rev+1,updated_at=? WHERE asset_id=?",
                    params![stamp, id],
                )?;
                refresh_search(&tx, id)?;
                count += 1;
            }
        }
        if count > 0 {
            dirty_catalog(&tx)?;
        }
        tx.commit()?;
        if count > 0 {
            (self.notify_changed)();
        }
        Ok(count)
    }

    pub fn patch_editorial(
        &self,
        asset_id: &str,
        expected: i64,
        changes: Value,
    ) -> Result<AssetDetail> {
        let changes = changes
            .as_object()
            .ok_or_else(|| anyhow!("編集データの形式が不正です"))?;
        ensure!(
            changes
                .keys()
                .all(|k| matches!(k.as_str(), "display_name" | "category_id" | "editorial")),
            "未知の編集項目があります"
        );
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current = self.summary(&tx, asset_id)?;
        if current.edit_rev != expected {
            bail!("EDIT_CONFLICT: 編集版が更新されています");
        }
        let name = match changes.get("display_name") {
            Some(value) => clean_label(
                value
                    .as_str()
                    .ok_or_else(|| anyhow!("名前を入力してください"))?,
            )?,
            None => current.display_name,
        };
        let mut category = current.category_id;
        if let Some(value) = changes.get("category_id") {
            category = serde_json::from_value(value.clone())?;
        }
        let mut tags = current.tags;
        let raw: String = tx.query_row(
            "SELECT editorial_json FROM asset WHERE asset_id=?",
            [asset_id],
            |r| r.get(0),
        )?;
        let mut editorial: Value = serde_json::from_str(&raw)?;
        if let Some(patch) = changes.get("editorial") {
            let fields = patch
                .as_object()
                .ok_or_else(|| anyhow!("編集データの形式が不正です"))?;
            for (key, value) in fields {
                if key == "tags" {
                    tags = serde_json::from_value(value.clone())?;
                } else if key == "placement" {
                    let fields = value
                        .as_object()
                        .ok_or_else(|| anyhow!("配置データの形式が不正です"))?;
                    for (field, value) in fields {
                        editorial[key][field] = value.clone();
                    }
                } else {
                    editorial[key] = value.clone();
                }
            }
        }
        let editor: Editorial = serde_json::from_value(editorial)?;
        ensure!(
            editor
                .placement
                .spawn_weight
                .is_none_or(|weight| weight.is_finite() && weight >= 0.0),
            "出現重みは0以上です"
        );
        ensure!(
            editor
                .placement
                .max_slope_deg
                .is_none_or(|slope| (0.0..=90.0).contains(&slope)),
            "傾斜は0〜90°です"
        );
        tx.execute("UPDATE asset SET display_name=?,category_id=?,edit_rev=edit_rev+1,editorial_json=?,updated_at=? WHERE asset_id=?",
            params![name,category,serde_json::to_string(&editor)?,now(),asset_id])?;
        tx.execute("DELETE FROM asset_tag WHERE asset_id=?", [asset_id])?;
        for label in tags {
            let label = clean_label(&label)?;
            let key = normalize(&label);
            intern_tag(&tx, &label, &key)?;
            tx.execute("INSERT OR IGNORE INTO asset_tag(asset_id,tag_id) SELECT ?,id FROM tag WHERE normalized=?", params![asset_id,key])?;
        }
        refresh_search(&tx, asset_id)?;
        dirty_catalog(&tx)?;
        tx.commit()?;
        (self.notify_changed)();
        self.detail(asset_id)
    }

    pub fn preview_bytes(&self, key: &str) -> Result<(&'static str, Vec<u8>)> {
        let path: String = self.db()?.query_row(
            "SELECT relative_path FROM artifact WHERE artifact_key=?",
            [key],
            |r| r.get(0),
        )?;
        let mime = if path.ends_with(".avif") {
            "image/avif"
        } else {
            "image/webp"
        };
        let path = resolve_file(&self.root, &path)?;
        ensure!(
            fs::metadata(&path)?.len() <= 16 * 1024 * 1024,
            "プレビューの容量上限を超えています"
        );
        Ok((mime, fs::read(path)?))
    }
}

fn connect(root: &Path) -> Result<Connection> {
    let db = Connection::open(root.join("library.db"))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "foreign_keys", true)?;
    Ok(db)
}

pub(crate) fn source_files(db: &Connection, asset_id: &str, rev: i64) -> Result<Vec<SourceFile>> {
    let mut statement = db.prepare("SELECT relative_path,role,byte_length,blake3 FROM source_file WHERE asset_id=? AND source_rev=? ORDER BY relative_path")?;
    let rows = statement.query_map(params![asset_id, rev], |r| {
        Ok(SourceFile {
            path: r.get(0)?,
            role: r.get(1)?,
            byte_length: {
                let value: i64 = r.get(2)?;
                u64::try_from(value)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(2, value))?
            },
            blake3: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn enqueue(db: &Connection, kind: &str, dedupe: &str, input: &Value) -> Result<()> {
    db.execute("INSERT INTO job(job_id,kind,dedupe_key,input_json,state,next_run_at) VALUES (?,?,?,?,'queued',?) ON CONFLICT(dedupe_key) DO NOTHING",
        params![id(),kind,dedupe,input.to_string(),clock()])?;
    Ok(())
}

pub(crate) fn dirty_catalog(db: &Connection) -> Result<()> {
    db.execute(
        "UPDATE library SET catalog_generation=catalog_generation+1",
        [],
    )?;
    enqueue(db, "export", "catalog", &Value::Null)?;
    db.execute("UPDATE job SET state='queued',attempt=0,next_run_at=?,lease_token=NULL,lease_until=NULL,error_json=NULL WHERE dedupe_key='catalog'", [clock()])?;
    Ok(())
}

pub(crate) fn refresh_search(db: &Connection, asset_id: &str) -> Result<()> {
    let (name, category, editorial): (String, Option<String>, String) = db.query_row(
        "SELECT display_name,category_id,editorial_json FROM asset WHERE asset_id=?",
        [asset_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let editorial: Editorial = serde_json::from_str(&editorial)?;
    let category = category_path(db, category.as_deref())?.join(" ");
    let tags = tags(db, asset_id)?.join(" ");
    db.execute("DELETE FROM asset_search WHERE asset_id=?", [asset_id])?;
    db.execute(
        "INSERT INTO asset_search(asset_id,name,category,tags,uses,note) VALUES (?,?,?,?,?,?)",
        params![
            asset_id,
            normalize(&name),
            normalize(&category),
            normalize(&tags),
            normalize(&editorial.uses.join(" ")),
            normalize(&editorial.note)
        ],
    )?;
    Ok(())
}

fn intern_tag(db: &Connection, label: &str, normalized: &str) -> Result<()> {
    db.execute(
        "INSERT INTO tag(id,name,normalized) VALUES (?,?,?) ON CONFLICT(normalized) DO NOTHING",
        params![id(), label, normalized],
    )?;
    Ok(())
}

fn tags(db: &Connection, asset_id: &str) -> Result<Vec<String>> {
    let mut statement = db.prepare("SELECT tag.name FROM tag JOIN asset_tag at ON tag.id=at.tag_id WHERE at.asset_id=? ORDER BY tag.normalized")?;
    let rows = statement.query_map([asset_id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn category_path(db: &Connection, category: Option<&str>) -> Result<Vec<String>> {
    let mut parts = Vec::new();
    let mut ancestor = category.map(str::to_owned);
    while let Some(key) = ancestor {
        let (name, parent) = db.query_row(
            "SELECT name,parent_id FROM category WHERE id=?",
            [key],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?)),
        )?;
        parts.push(name);
        ancestor = parent;
    }
    parts.reverse();
    Ok(parts)
}

pub(crate) fn clean_label(label: &str) -> Result<String> {
    let label = label.trim();
    ensure!(
        !label.is_empty() && label.chars().count() <= 255 && !label.chars().any(char::is_control),
        "名前は1〜255文字です"
    );
    Ok(label.to_owned())
}
