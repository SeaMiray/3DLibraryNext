use crate::domain::{id, relative_path, resolve_file, Placement, SourceFile};
use crate::ingest::hash_file;
use crate::store::source_files;
use crate::Library;
use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;

const CONVERTER: &str = include_str!("../../../blender/convert_fbx.py");
const WORKER: &str = include_str!("../../../blender/worker.py");
const CONVERSION_REVISION: &str = "blender-fbx-static-v1";
const JSON_LIMIT: u64 = 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetKey {
    pub project_id: String,
    pub profile_id: String,
    pub revision: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub project_id: String,
    pub project_name: String,
    pub profile_id: String,
    pub revision: i64,
    pub online: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    pub id: String,
    pub asset_id: String,
    pub project_id: String,
    pub profile_id: String,
    pub revision: i64,
    pub source_rev: i64,
    pub state: String,
    pub error: Option<String>,
    pub saved_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Profile {
    id: String,
    revision: i64,
}

#[derive(Debug, Deserialize)]
struct Announcement {
    project_id: String,
    project_name: String,
    profiles: Vec<Profile>,
}

#[derive(Debug, Deserialize)]
struct Live {
    #[serde(flatten)]
    announcement: Announcement,
    protocol_major: u32,
    instance_id: String,
    port: u16,
    token: String,
}

#[derive(Debug, Deserialize)]
struct Hello {
    project_id: String,
    protocol_major: u32,
    instance_id: String,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
struct Conversion {
    entrypoint: String,
    material_bindings: Vec<Binding>,
}

#[derive(Deserialize, Serialize)]
struct Binding {
    slot: String,
    base_color: Option<String>,
    normal: Option<String>,
    orm: Option<String>,
}

struct Pending {
    id: String,
    project: String,
    profile: String,
    revision: i64,
    sequence: i64,
    desired: String,
    payload: String,
    state: String,
}

#[derive(Deserialize)]
struct Receipt {
    delivery_id: String,
    project_id: String,
    profile: Profile,
    sequence: i64,
    desired_hash: String,
    state: String,
    saved_at: Option<String>,
}

impl Library {
    pub fn list_targets(&self) -> Result<Vec<Target>> {
        let db = self.db()?;
        discover(&db)?;
        let mut stmt = db.prepare(
            "SELECT project_id,profile_id,profile_rev,json_extract(profile_json,'$.project_name')
             FROM ue_target ORDER BY json_extract(profile_json,'$.project_name'),profile_id,profile_rev DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Target {
                project_id: row.get(0)?,
                profile_id: row.get(1)?,
                revision: row.get(2)?,
                project_name: row.get(3)?,
                online: false,
            })
        })?;
        let mut targets = Vec::new();
        let mut online = BTreeMap::new();
        for row in rows {
            let mut target = row?;
            let live = online
                .entry(target.project_id.clone())
                .or_insert_with(|| connection(&target.project_id));
            target.online = live
                .as_ref()
                .is_some_and(|info| info.has(&target.profile_id, target.revision));
            targets.push(target);
        }
        Ok(targets)
    }

    pub fn send_to_ue(&self, ids: &[String], target: &TargetKey) -> Result<Vec<Delivery>> {
        let mut db = self.db()?;
        discover(&db)?;
        canonical_uuid(&target.project_id)?;
        let target_exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM ue_target WHERE project_id=? AND profile_id=? AND profile_rev=?)",
            params![target.project_id, target.profile_id, target.revision],
            |row| row.get(0),
        )?;
        ensure!(target_exists, "UE5送信先を再登録してください");
        let mut results = Vec::new();
        let mut added = HashSet::new();
        let sender = self.sender_lock.lock().expect("UE delivery lock");
        for asset in ids.iter().filter(|asset| added.insert(asset.as_str())) {
            let snapshot = self.delivery_input(&db, asset);
            let result = match snapshot {
                Ok((source_rev, edit_rev, entrypoint, placement, scale_cm)) => {
                    let payload = self.payload(
                        asset,
                        source_rev,
                        edit_rev,
                        &entrypoint,
                        placement,
                        scale_cm,
                        target,
                    );
                    insert_delivery(&mut db, asset, source_rev, target, payload)?
                }
                Err(error) => Delivery {
                    id: id(),
                    asset_id: asset.clone(),
                    project_id: target.project_id.clone(),
                    profile_id: target.profile_id.clone(),
                    revision: target.revision,
                    source_rev: 0,
                    state: "failed".into(),
                    error: Some(format!("{error:#}")),
                    saved_at: None,
                },
            };
            results.push(result);
        }
        drop(sender);
        (self.notify_changed)();
        Ok(results)
    }

    pub fn deliveries(&self) -> Result<Vec<Delivery>> {
        let db = self.db()?;
        let mut stmt = db.prepare(
            "SELECT delivery_id,asset_id,project_id,profile_id,profile_rev,source_rev,state,receipt_json
             FROM ue_delivery ORDER BY rowid DESC LIMIT 1000",
        )?;
        let rows = stmt.query_map([], read_delivery)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn source_entrypoints(&self, ids: &[String]) -> Result<Vec<PathBuf>> {
        let db = self.db()?;
        let mut seen = HashSet::new();
        ids.iter()
            .filter(|asset| seen.insert(asset.as_str()))
            .map(|asset| {
                let (rev, entrypoint): (i64, String) = db.query_row(
                    "SELECT a.current_source_rev,r.entrypoint FROM asset a JOIN source_revision r
                 ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev
                 WHERE a.asset_id=? AND a.archived_at IS NULL",
                    [asset],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                let path = resolve_file(&self.source_dir(asset, rev).canonicalize()?, &entrypoint)?;
                Ok(shell_path(&path))
            })
            .collect()
    }

    fn delivery_input(
        &self,
        db: &rusqlite::Connection,
        asset: &str,
    ) -> Result<(i64, i64, String, Placement, Option<f64>)> {
        let (source_rev, edit_rev, entrypoint, editorial, scale): (i64, i64, String, String, Option<f64>) = db
            .query_row(
                "SELECT a.current_source_rev,a.edit_rev,r.entrypoint,a.editorial_json,u.scale_cm
                 FROM asset a JOIN source_revision r ON r.asset_id=a.asset_id AND r.source_rev=a.current_source_rev
                 LEFT JOIN unit_override u ON u.asset_id=a.asset_id
                 WHERE a.asset_id=? AND a.archived_at IS NULL",
                [asset],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?
            .with_context(|| format!("アセットが見つかりません: {asset}"))?;
        let placement: Placement = serde_json::from_value(
            serde_json::from_str::<Value>(&editorial)?["placement"].clone(),
        )?;
        Ok((source_rev, edit_rev, entrypoint, placement, scale))
    }

    fn payload(
        &self,
        asset: &str,
        source_rev: i64,
        edit_rev: i64,
        entrypoint: &str,
        placement: Placement,
        scale_cm: Option<f64>,
        target: &TargetKey,
    ) -> Result<Value> {
        let (recipe, source, bindings) =
            self.prepare_fbx(asset, source_rev, entrypoint, scale_cm)?;
        // This object is exactly the seven fields specified in the wire contract.
        let mut payload = json!({
            "project_id": target.project_id,
            "profile": {"id":target.profile_id,"revision":target.revision},
            "asset_id": asset,
            "source": source,
            "placement": placement,
            "material_bindings": bindings,
            "conversion_recipe": recipe,
        });
        let desired = blake3::hash(&serde_json_canonicalizer::to_vec(&payload)?)
            .to_hex()
            .to_string();
        payload["desired_hash"] = json!(desired);
        payload["source_rev"] = json!(source_rev);
        payload["edit_rev"] = json!(edit_rev);
        payload["protocol_major"] = json!(1);
        ensure!(
            serde_json::to_vec(&payload)?.len() as u64 <= JSON_LIMIT - 256,
            "UE5送信データが1 MiBを超えています"
        );
        Ok(payload)
    }

    fn prepare_fbx(
        &self,
        asset: &str,
        rev: i64,
        entrypoint: &str,
        scale: Option<f64>,
    ) -> Result<(String, Value, Vec<Binding>)> {
        let source = self.source_dir(asset, rev).canonicalize()?;
        let entrypoint = resolve_file(&source, entrypoint)?;
        let blender = self
            .settings()
            .blender_path
            .filter(|path| path.is_file())
            .context("UE5向け変換には設定済みのBlenderが必要です")?
            .canonicalize()?;
        let metadata = fs::metadata(&blender)?;
        let key = format!(
            "{CONVERSION_REVISION}:{blender:?}:{}:{:?}:{scale:?}",
            metadata.len(),
            metadata.modified()?
        );
        let mut identity = blake3::Hasher::new();
        identity.update(key.as_bytes());
        identity.update(CONVERTER.as_bytes());
        identity.update(WORKER.as_bytes());
        let recipe = format!("{CONVERSION_REVISION}:{}", identity.finalize().to_hex());
        let hash = recipe.split_once(':').expect("versioned converter").1;
        let prefix = format!("send-packages/{asset}/{rev}/{hash}");
        let cached = self.root.join(&prefix);
        if !cached.is_dir() {
            for file in source_files(&self.db()?, asset, rev)? {
                let source_file = resolve_file(&source, &file.path)?;
                ensure!(
                    fs::metadata(&source_file)?.len() == file.byte_length
                        && hash_file(&source_file)? == file.blake3,
                    "送信元の入力版が変更されています: {}",
                    file.path
                );
            }
            let temp = tempfile::Builder::new()
                .prefix("ue-conversion-")
                .tempdir_in(self.root.join("staging"))?;
            let out = temp.path().join("package");
            let request = temp.path().join("request.json");
            let script = temp.path().join("convert_fbx.py");
            fs::write(&script, CONVERTER)?;
            fs::write(temp.path().join("worker.py"), WORKER)?;
            fs::write(
                &request,
                serde_json::to_vec(&json!({
                    "entrypoint":entrypoint,"source_dir":source,"output_dir":out,"unit_scale_cm":scale,
                }))?,
            )?;
            run_converter(&blender, &script, &request, temp.path(), &out)?;
            let (_, files, _) = read_conversion(&out, &prefix)?;
            for file in &files {
                let relative = file
                    .path
                    .strip_prefix(prefix.as_str())
                    .context("変換先は範囲外です")?;
                File::options()
                    .write(true)
                    .open(out.join(relative.trim_start_matches('/')))?
                    .sync_all()?;
            }
            File::options()
                .write(true)
                .open(out.join("conversion.json"))?
                .sync_all()?;
            crate::publish(
                &out.join("package.integrity.json"),
                &serde_json::to_vec(&files)?,
            )?;
            fs::create_dir_all(cached.parent().context("送信キャッシュの親がありません")?)?;
            fs::rename(&out, &cached)?;
        }
        let (model, files, bindings) = read_conversion(&cached, &prefix)?;
        let published: Vec<SourceFile> = read_small(&cached.join("package.integrity.json"))?;
        ensure!(
            serde_json::to_value(&files)? == serde_json::to_value(&published)?,
            "UE5送信用に保存したFBXまたは画像が変更されています"
        );
        Ok((
            recipe,
            json!({"root_id":self.library_id,"entrypoint":model,"files":files}),
            bindings,
        ))
    }

    pub(crate) fn service_deliveries(&self) -> Result<()> {
        let Ok(_sender) = self.sender_lock.try_lock() else {
            return Ok(());
        };
        let db = self.db()?;
        let pendings = pending(&db)?;
        let mut bridges = BTreeMap::new();
        let mut changed = false;
        for delivery in pendings {
            let spool = bridge_root()?.join(&delivery.project).join("spool");
            let receipt_path = spool.join("receipts").join(format!("{}.json", delivery.id));
            if let Some(receipt) = read_small::<Value>(&receipt_path)
                .ok()
                .filter(|r| matching_receipt(r, &delivery))
            {
                changed |= save_receipt(&db, &delivery, &receipt)?;
                continue;
            }

            if delivery.state == "queued" {
                let path = spool.join("incoming").join(format!("{}.json", delivery.id));
                if let Err(error) = crate::publish(&path, delivery.payload.as_bytes()) {
                    eprintln!("UE spool {}: {error:#}", delivery.id);
                } else {
                    changed |= db.execute(
                        "UPDATE ue_delivery SET state='dispatched' WHERE delivery_id=? AND state='queued'",
                        [&delivery.id],
                    )? > 0;
                }
            }

            let bridge = bridges
                .entry(delivery.project.clone())
                .or_insert_with(|| live_bridge(&delivery.project));
            if let Some(bridge) = bridge
                .as_ref()
                .filter(|bridge| bridge.1.has(&delivery.profile, delivery.revision))
            {
                if let Ok(Some(receipt)) = query_receiver(&bridge.0, &bridge.1, &delivery) {
                    if matching_receipt(&receipt, &delivery) {
                        changed |= save_receipt(&db, &delivery, &receipt)?;
                    }
                }
            }
        }
        if changed {
            (self.notify_changed)();
        }
        Ok(())
    }
}

fn insert_delivery(
    db: &mut rusqlite::Connection,
    asset: &str,
    source_rev: i64,
    target: &TargetKey,
    payload: Result<Value>,
) -> Result<Delivery> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let delivery_id = id();
    let (mut envelope, desired, state, error) = match payload {
        Ok(envelope) => {
            let desired = envelope["desired_hash"]
                .as_str()
                .expect("prepared desired hash")
                .to_owned();
            let latest = tx.query_row(
                "SELECT delivery_id,asset_id,project_id,profile_id,profile_rev,source_rev,state,receipt_json,desired_hash
                 FROM ue_delivery WHERE asset_id=? AND project_id=? AND profile_id=? ORDER BY sequence DESC LIMIT 1",
                params![asset, target.project_id, target.profile_id], |row| Ok((read_delivery(row)?,row.get::<_,String>(8)?)),
            ).optional()?;
            if let Some((delivery, last_hash)) = latest {
                if last_hash == desired
                    && !matches!(
                        delivery.state.as_str(),
                        "failed" | "conflict" | "superseded"
                    )
                {
                    return Ok(delivery);
                }
            }
            (envelope, desired, "queued", None)
        }
        Err(error) => {
            let error = format!("{error:#}");
            let hash = blake3::hash(delivery_id.as_bytes()).to_hex().to_string();
            (
                json!({"preparation_error":error}),
                hash,
                "failed",
                Some(error),
            )
        }
    };
    let sequence: i64 = tx.query_row(
        "SELECT coalesce(max(sequence),0)+1 FROM ue_delivery WHERE asset_id=? AND project_id=? AND profile_id=?",
        params![asset,target.project_id,target.profile_id], |row| row.get(0),
    )?;
    ensure!(sequence < (1 << 53), "UE5配信シーケンスが上限に達しました");
    envelope["delivery_id"] = json!(delivery_id);
    envelope["sequence"] = json!(sequence);
    let receipt = error
        .as_ref()
        .map(|message| json!({"errors":[{"message":message}]}).to_string());
    tx.execute(
        "INSERT INTO ue_delivery(delivery_id,asset_id,source_rev,project_id,profile_id,profile_rev,
         desired_hash,payload_json,sequence,state,receipt_json) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        params![
            delivery_id,
            asset,
            source_rev,
            target.project_id,
            target.profile_id,
            target.revision,
            desired,
            envelope.to_string(),
            sequence,
            state,
            receipt
        ],
    )?;
    tx.commit()?;
    Ok(Delivery {
        id: delivery_id,
        asset_id: asset.into(),
        project_id: target.project_id.clone(),
        profile_id: target.profile_id.clone(),
        revision: target.revision,
        source_rev,
        state: state.into(),
        error,
        saved_at: None,
    })
}

fn read_delivery(row: &rusqlite::Row<'_>) -> rusqlite::Result<Delivery> {
    let meta = row
        .get::<_, Option<String>>(7)?
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let error = meta.as_ref().and_then(|value| {
        value["errors"]
            .as_array()
            .and_then(|errors| {
                let messages = errors
                    .iter()
                    .filter_map(|error| error["message"].as_str())
                    .collect::<Vec<_>>();
                (!messages.is_empty()).then(|| messages.join(" / "))
            })
            .or_else(|| {
                value["conflicts"].as_array().and_then(|conflicts| {
                    let fields = conflicts
                        .iter()
                        .filter_map(|conflict| conflict["field"].as_str())
                        .collect::<Vec<_>>();
                    (!fields.is_empty())
                        .then(|| format!("UE5の手編集と競合: {}", fields.join(", ")))
                })
            })
    });
    Ok(Delivery {
        id: row.get(0)?,
        asset_id: row.get(1)?,
        project_id: row.get(2)?,
        profile_id: row.get(3)?,
        revision: row.get(4)?,
        source_rev: row.get(5)?,
        state: row.get(6)?,
        error,
        saved_at: meta
            .as_ref()
            .and_then(|value| value["saved_at"].as_str().map(str::to_owned)),
    })
}

fn pending(db: &rusqlite::Connection) -> Result<Vec<Pending>> {
    let mut stmt = db.prepare(
        "SELECT delivery_id,project_id,profile_id,profile_rev,sequence,desired_hash,payload_json,state
         FROM ue_delivery WHERE state IN ('queued','dispatched','accepted','applying') ORDER BY rowid",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(Pending {
            id: row.get(0)?,
            project: row.get(1)?,
            profile: row.get(2)?,
            revision: row.get(3)?,
            sequence: row.get(4)?,
            desired: row.get(5)?,
            payload: row.get(6)?,
            state: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn save_receipt(db: &rusqlite::Connection, delivery: &Pending, receipt: &Value) -> Result<bool> {
    let text = receipt.to_string();
    let state = receipt["state"]
        .as_str()
        .context("UE受領書の状態がありません")?;
    Ok(db.execute(
        "UPDATE ue_delivery SET state=?,receipt_json=? WHERE delivery_id=?
         AND (state<>? OR receipt_json IS NULL OR receipt_json<>?)",
        params![state, text, delivery.id, state, text],
    )? > 0)
}

fn matching_receipt(value: &Value, delivery: &Pending) -> bool {
    let Ok(receipt) = serde_json::from_value::<Receipt>(value.clone()) else {
        return false;
    };
    receipt.delivery_id == delivery.id
        && receipt.project_id == delivery.project
        && receipt.profile.id == delivery.profile
        && receipt.profile.revision == delivery.revision
        && receipt.sequence == delivery.sequence
        && receipt.desired_hash == delivery.desired
        && matches!(
            receipt.state.as_str(),
            "accepted" | "applying" | "saved" | "failed" | "conflict" | "superseded"
        )
        && (receipt.state != "saved"
            || receipt
                .saved_at
                .is_some_and(|time| chrono::DateTime::parse_from_rfc3339(&time).is_ok()))
}

fn bridge_root() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Windowsユーザーデータのフォルダが見つかりません")?
        .join("3DLibraryNext")
        .join("ue"))
}

fn discover(db: &rusqlite::Connection) -> Result<()> {
    let folder = bridge_root()?;
    if !folder.is_dir() {
        return Ok(());
    }
    for child in fs::read_dir(folder)? {
        let child = child?;
        let Some(project_id) = child.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if canonical_uuid(&project_id).is_err() || !child.file_type()?.is_dir() {
            continue;
        }
        let announcement =
            read_small::<Announcement>(&child.path().join("target.json")).or_else(|_| {
                read_small::<Live>(&child.path().join("connection.json"))
                    .map(|live| live.announcement)
            });
        let Ok(announcement) = announcement else {
            continue;
        };
        if announcement.project_id != project_id {
            continue;
        }
        let project = json!({"project_name":announcement.project_name}).to_string();
        for profile in announcement.profiles {
            if profile.id.is_empty() || profile.revision == 0 {
                continue;
            }
            db.execute(
                "INSERT INTO ue_target(project_id,profile_id,profile_rev,profile_json) VALUES (?,?,?,?)
                 ON CONFLICT(project_id,profile_id,profile_rev) DO UPDATE SET profile_json=excluded.profile_json
                 WHERE profile_json<>excluded.profile_json",
                params![project_id,profile.id,profile.revision,project],
            )?;
        }
    }
    Ok(())
}

impl Live {
    fn url(&self, resource: &str) -> String {
        format!("http://127.0.0.1:{}/v1/{resource}", self.port)
    }

    fn authorization(&self) -> String {
        format!("Bearer {}", self.token)
    }

    fn has(&self, id: &str, revision: i64) -> bool {
        self.announcement
            .profiles
            .iter()
            .any(|profile| profile.id == id && profile.revision == revision)
    }
}

fn connection(project: &str) -> Option<Live> {
    canonical_uuid(project).ok()?;
    let live: Live = read_small(&bridge_root().ok()?.join(project).join("connection.json")).ok()?;
    (live.protocol_major == 1
        && live.announcement.project_id == project
        && live.port > 0
        && canonical_uuid(&live.instance_id).is_ok()
        && live.token.len() >= 32
        && live
            .token
            .bytes()
            .all(|value| value.is_ascii_alphanumeric() || value == b'-' || value == b'_'))
    .then_some(live)
}

fn live_bridge(project: &str) -> Option<(ureq::Agent, Live)> {
    let mut live = connection(project)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_millis(1_500)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(live.url("hello"))
        .header("Authorization", live.authorization())
        .call()
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    let hello: Hello = response
        .body_mut()
        .with_config()
        .limit(JSON_LIMIT)
        .read_json()
        .ok()?;
    if hello.project_id != project
        || hello.instance_id != live.instance_id
        || hello.protocol_major != 1
    {
        return None;
    }
    live.announcement.profiles = hello.profiles;
    Some((agent, live))
}

fn query_receiver(
    agent: &ureq::Agent,
    connection: &Live,
    delivery: &Pending,
) -> Result<Option<Value>> {
    let url = connection.url(&format!("jobs/{}", delivery.id));
    let authorization = connection.authorization();
    let lookup = agent
        .get(&url)
        .header("Authorization", &authorization)
        .call()?;
    if lookup.status() == 200 {
        let mut lookup = lookup;
        return Ok(Some(
            lookup
                .body_mut()
                .with_config()
                .limit(JSON_LIMIT)
                .read_json()?,
        ));
    }
    if lookup.status() != 404 {
        return Ok(None);
    }
    let mut reply = agent
        .put(url)
        .header("Authorization", authorization)
        .content_type("application/json")
        .send(delivery.payload.as_bytes())?;
    if !matches!(reply.status().as_u16(), 200 | 202) {
        return Ok(None);
    }
    Ok(Some(
        reply
            .body_mut()
            .with_config()
            .limit(JSON_LIMIT)
            .read_json()?,
    ))
}

fn canonical_uuid(value: &str) -> Result<()> {
    ensure!(
        Uuid::parse_str(value)?.to_string() == value,
        "UUIDが正規形式ではありません"
    );
    Ok(())
}

fn shell_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(drive) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(drive);
        }
    }
    path.to_owned()
}

fn read_small<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(JSON_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= JSON_LIMIT, "UE5のJSONが大きすぎます");
    Ok(serde_json::from_slice(&bytes)?)
}

fn read_conversion(
    directory: &Path,
    prefix: &str,
) -> Result<(String, Vec<SourceFile>, Vec<Binding>)> {
    let directory = directory.canonicalize()?;
    let mut manifest: Conversion = read_small(&directory.join("conversion.json"))?;
    ensure!(
        Path::new(&manifest.entrypoint)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("fbx")),
        "変換されたFBXがありません"
    );
    ensure!(
        manifest.material_bindings.len() <= 256,
        "UE5送信上限の256スロットを超えています"
    );
    let mut paths = BTreeMap::new();
    paths.insert(manifest.entrypoint.clone(), "model");
    let mut names = HashSet::new();
    for binding in &mut manifest.material_bindings {
        ensure!(
            !binding.slot.trim().is_empty()
                && names.insert(crate::domain::normalize(&binding.slot)),
            "変換でマテリアルスロット名が重複しました"
        );
        for map in [
            &mut binding.base_color,
            &mut binding.normal,
            &mut binding.orm,
        ] {
            if let Some(path) = map {
                relative_path(path)?;
                ensure!(
                    paths.get(path) != Some(&"model"),
                    "マテリアルがFBXを参照しています"
                );
                paths.insert(path.clone(), "texture");
                *path = format!("{prefix}/{path}");
            }
        }
    }
    let files = paths
        .into_iter()
        .map(|(path, role)| {
            let file = resolve_file(&directory, &path)?;
            Ok(SourceFile {
                path: format!("{prefix}/{path}"),
                role: role.into(),
                byte_length: fs::metadata(&file)?.len(),
                blake3: hash_file(&file)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok((
        format!("{prefix}/{}", manifest.entrypoint),
        files,
        manifest.material_bindings,
    ))
}

fn run_converter(
    blender: &Path,
    script: &Path,
    request: &Path,
    temp: &Path,
    out: &Path,
) -> Result<()> {
    let mut command = Command::new(blender);
    let log = temp.join("conversion.log");
    command
        .args([
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--offline-mode",
            "--python-exit-code",
            "11",
            "--python",
        ])
        .arg(script)
        .arg("--")
        .arg(request)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(&log)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().context("Blender変換を起動できません")?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < Duration::from_secs(180) => {
                std::thread::sleep(Duration::from_millis(150));
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result
                    .err()
                    .map(anyhow::Error::from)
                    .unwrap_or_else(|| anyhow!("UE5変換が180秒で終了しませんでした")));
            }
        }
    };
    if !status.success() {
        let detail = read_small::<Value>(&out.join("conversion-error.json"))
            .ok()
            .and_then(|error| error["message"].as_str().map(str::to_owned))
            .or_else(|| {
                fs::read_to_string(log)
                    .ok()
                    .map(|log| log.lines().last().unwrap_or("").to_owned())
            })
            .unwrap_or_default();
        bail!("UE5向けFBX変換に失敗しました: {status} {detail}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_content_reuses_only_the_most_recent_delivery() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(include_str!("../../../docs/design/library.sql"))?;
        db.execute_batch(
            "BEGIN;
             INSERT INTO asset VALUES ('asset','Fixture',1,1,NULL,'{}','2026','2026',NULL);
             INSERT INTO source_revision VALUES ('asset',1,'input-hash','test.fbx','2026');
             INSERT INTO ue_target VALUES ('project','environment',1,'{}');
             COMMIT;",
        )?;
        let target = TargetKey {
            project_id: "project".into(),
            profile_id: "environment".into(),
            revision: 1,
        };
        let mut send = |hash| {
            insert_delivery(
                &mut db,
                "asset",
                1,
                &target,
                Ok(json!({"desired_hash":hash})),
            )
        };
        let first = send("first")?;
        assert_eq!(send("first")?.id, first.id);
        assert_ne!(send("second")?.id, first.id);
        assert_ne!(send("first")?.id, first.id);
        let sequence: i64 = db.query_row("SELECT max(sequence) FROM ue_delivery", [], |row| {
            row.get(0)
        })?;
        assert_eq!(sequence, 3);
        Ok(())
    }

    #[test]
    fn receipt_must_match_project_profile_sequence_and_payload() {
        let pending = Pending {
            id: "delivery".into(),
            project: "project".into(),
            profile: "environment".into(),
            revision: 1,
            sequence: 2,
            desired: "expected".into(),
            payload: String::new(),
            state: "accepted".into(),
        };
        let mut receipt = json!({
            "delivery_id":"delivery","project_id":"project","profile":{"id":"environment","revision":1},
            "sequence":2,"desired_hash":"expected","state":"saved","saved_at":"2026-12-06T10:00:00Z",
        });
        assert!(matching_receipt(&receipt, &pending));
        receipt["sequence"] = json!(1);
        assert!(!matching_receipt(&receipt, &pending));
        receipt["sequence"] = json!(2);
        receipt["profile"]["revision"] = json!(2);
        assert!(!matching_receipt(&receipt, &pending));
        receipt["profile"]["revision"] = json!(1);
        receipt["saved_at"] = Value::Null;
        assert!(!matching_receipt(&receipt, &pending));
    }
}
