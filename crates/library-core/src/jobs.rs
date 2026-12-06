use crate::{
    domain::*,
    store::{dirty_catalog, enqueue},
    Library,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use image::{DynamicImage, GenericImage, ImageEncoder, RgbImage};
use notify::{RecursiveMode, Watcher};
use rusqlite::{named_params, params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

const WORKER: &str = include_str!("../../../blender/worker.py");
const LEASE: i64 = 60;
// Give foreground work a bounded head start so much older work still runs.
const QUEUE_ORDER: &str = "j.next_run_at - CASE
    WHEN j.preview_priority=1 THEN 1800
    WHEN :focused_asset IS NOT NULL AND j.kind='preview'
        AND json_extract(j.input_json,'$.asset_id')=:focused_asset
        AND json_extract(j.input_json,'$.source_rev')=:focused_revision THEN 120
    ELSE 0 END";
const JOB_COLUMNS: &str = "j.job_id,j.kind,j.state,j.attempt,j.error_json,a.display_name,
    CASE WHEN j.state='running' THEN j.progress_json END,j.preview_priority";

pub(crate) struct PreviewFocus {
    token: String,
    asset: String,
    revision: i64,
}

#[derive(Deserialize, Serialize)]
struct PreviewInput {
    asset_id: String,
    source_rev: i64,
    codec: String,
    blender: Option<PathBuf>,
    unit_scale_cm: Option<f64>,
    recipe_hash: String,
    #[serde(default)]
    engine: PreviewEngine,
}

struct Job {
    id: String,
    kind: String,
    token: String,
    input: Value,
    attempt: u32,
}

#[derive(Debug)]
struct Blocked(String);

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for Blocked {}

#[derive(Debug)]
struct GpuUnavailable;

impl std::fmt::Display for GpuUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EEVEEがGPUを初期化できませんでした。撮影方式を「自動」または「Cycles CPU」に切り替えられます。")
    }
}
impl std::error::Error for GpuUnavailable {}

impl Library {
    pub fn start_workers(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let inbox = self.root.join("inbox");
        std::thread::spawn(move || {
            let (send, receive) = mpsc::sync_channel(1);
            let mut watcher =
                notify::recommended_watcher(move |_: notify::Result<notify::Event>| {
                    let _ = send.try_send(());
                })
                .ok();
            if let Some(watcher) = watcher.as_mut() {
                if let Err(error) = watcher.watch(&inbox, RecursiveMode::Recursive) {
                    eprintln!("inbox watcher: {error}");
                }
            }
            let mut stamps = None;
            while let Some(library) = weak.upgrade() {
                if let Err(error) = library.scan_if_changed(&mut stamps) {
                    eprintln!("inbox: {error:#}");
                }
                drop(library);
                match receive.recv_timeout(Duration::from_secs(3)) {
                    Ok(()) => {
                        std::thread::sleep(Duration::from_secs(1));
                        while receive.try_recv().is_ok() {}
                        stamps = None;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        std::thread::sleep(Duration::from_secs(3))
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        });
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(library) = weak.upgrade() {
                if let Err(error) = library.run_one() {
                    eprintln!("worker: {error:#}");
                }
                drop(library);
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            while let Some(library) = weak.upgrade() {
                if let Err(error) = library.service_deliveries() {
                    eprintln!("UE delivery: {error:#}");
                }
                drop(library);
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    fn scan_if_changed(&self, previous: &mut Option<blake3::Hash>) -> Result<()> {
        let stamp = inbox_stamp(&self.root.join("inbox"))?;
        if previous.as_ref() != Some(&stamp) {
            self.scan()?;
            *previous = Some(stamp);
        }
        Ok(())
    }

    pub(crate) fn enqueue_preview(&self, db: &Connection, asset: &str, rev: i64) -> Result<()> {
        let settings = self.settings();
        let blender = settings
            .blender_path
            .or_else(|| std::env::var_os("THREEDLIBRARY_BLENDER").map(PathBuf::from));
        let unit_scale_cm: Option<f64> = db
            .query_row(
                "SELECT scale_cm FROM unit_override WHERE asset_id=?",
                [asset],
                |r| r.get(0),
            )
            .optional()?;
        let codec = settings.codec.unwrap_or_else(|| "webp".into());
        let engine = settings.preview_engine;
        let executable_identity = blender
            .as_ref()
            .and_then(|path| fs::metadata(path).ok())
            .map(|meta| {
                (
                    meta.len(),
                    meta.modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs()),
                )
            });
        let mut recipe = json!({"script":blake3::hash(WORKER.as_bytes()).to_hex().to_string(),
            "encoder":"webp-q78-avif-q65-v1", "codec":codec, "blender":blender,
            "executable_identity":executable_identity, "unit_scale_cm":unit_scale_cm,"cpu_probe":false});
        let legacy_key = format!(
            "preview:{asset}:{rev}:{}",
            blake3::hash(recipe.to_string().as_bytes()).to_hex()
        );
        recipe
            .as_object_mut()
            .expect("recipe object")
            .remove("cpu_probe");
        recipe["engine"] = json!(engine);
        let recipe_hash = blake3::hash(recipe.to_string().as_bytes())
            .to_hex()
            .to_string();
        let key = format!("preview:{asset}:{rev}:{recipe_hash}");
        let last: Option<(String,String)> = db.query_row(
            "SELECT dedupe_key,state FROM job WHERE kind='preview' AND json_extract(input_json,'$.asset_id')=? AND json_extract(input_json,'$.source_rev')=? ORDER BY rowid DESC LIMIT 1",
            params![asset,rev], |r| Ok((r.get(0)?,r.get(1)?)),
        ).optional()?;
        if last.as_ref().is_some_and(|(previous, state)| {
            previous == &key
                || (engine == PreviewEngine::Auto
                    && previous == &legacy_key
                    && state == "succeeded")
        }) {
            return Ok(());
        }
        db.execute("UPDATE job SET state='cancelled',lease_token=NULL,lease_until=NULL,preview_priority=0 WHERE kind='preview'
            AND json_extract(input_json,'$.asset_id')=? AND state IN ('queued','retry_wait','running','blocked')", [asset])?;
        // A previous recipe may have completed, then been superseded by a different choice.
        // Reinsert with a new row so the actively requested job sorts last.
        db.execute("DELETE FROM job WHERE dedupe_key=?", [&key])?;
        let input = PreviewInput {
            asset_id: asset.into(),
            source_rev: rev,
            codec,
            blender,
            unit_scale_cm,
            recipe_hash,
            engine,
        };
        enqueue(db, "preview", &key, &serde_json::to_value(input)?)
    }

    pub(crate) fn refresh_previews(&self) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut statement =
            tx.prepare("SELECT asset_id,current_source_rev FROM asset WHERE archived_at IS NULL")?;
        let items = statement
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        for (id, rev) in items {
            self.enqueue_preview(&tx, &id, rev)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_preview_focus(&self, token: String, target: Option<(String, i64)>) {
        let mut focus = self.preview_focus.lock().expect("preview focus");
        if let Some((asset, revision)) = target {
            *focus = Some(PreviewFocus { token, asset, revision });
        } else if focus.as_ref().is_some_and(|current| current.token == token) {
            *focus = None;
        }
    }

    fn focused_preview(&self) -> (Option<String>, Option<i64>) {
        self.preview_focus.lock().expect("preview focus").as_ref()
            .map_or((None, None), |focus| (Some(focus.asset.clone()), Some(focus.revision)))
    }

    pub fn preview_job(&self, asset: &str, revision: i64) -> Result<Option<JobSummary>> {
        let db = self.db()?;
        db.query_row(&format!(
            "SELECT {JOB_COLUMNS} FROM job j
             JOIN asset a ON a.asset_id=json_extract(j.input_json,'$.asset_id')
             WHERE j.kind='preview' AND a.asset_id=?1 AND a.current_source_rev=?2 AND a.archived_at IS NULL
               AND json_extract(j.input_json,'$.source_rev')=?2
             ORDER BY j.rowid DESC LIMIT 1"),
            params![asset, revision], read_job_summary,
        ).optional().map_err(Into::into)
    }

    pub fn set_preview_priority(&self, job: &str, priority: bool) -> Result<bool> {
        let changed = self.db()?.execute(
            "UPDATE job AS j SET preview_priority=?2
             WHERE j.job_id=?1 AND j.kind='preview' AND j.state IN ('queued','retry_wait')
               AND j.preview_priority<>?2 AND j.rowid=(
                 SELECT max(current.rowid) FROM asset a JOIN job current
                   ON json_extract(current.input_json,'$.asset_id')=a.asset_id
                  AND json_extract(current.input_json,'$.source_rev')=a.current_source_rev
                 WHERE current.kind='preview' AND a.archived_at IS NULL
                   AND a.asset_id=json_extract(j.input_json,'$.asset_id'))",
            params![job, priority],
        )? != 0;
        if changed {
            (self.notify_changed)();
        }
        Ok(changed)
    }

    pub fn list_jobs(&self) -> Result<Vec<JobSummary>> {
        let db = self.db()?;
        let (focused_asset, focused_revision) = self.focused_preview();
        let mut statement = db.prepare(&format!(
            "SELECT {JOB_COLUMNS}
             FROM job j LEFT JOIN asset a ON a.asset_id=json_extract(j.input_json,'$.asset_id')
             WHERE j.state<>'succeeded'
               AND (j.kind<>'preview' OR (a.archived_at IS NULL AND j.rowid=(
                 SELECT max(current.rowid) FROM job current WHERE current.kind='preview'
                   AND json_extract(current.input_json,'$.asset_id')=a.asset_id
                   AND json_extract(current.input_json,'$.source_rev')=a.current_source_rev)))
             ORDER BY CASE WHEN j.state='running' THEN 0
                  WHEN j.state IN ('queued','retry_wait') AND j.next_run_at<=:now THEN 1
                  WHEN j.state IN ('queued','retry_wait') THEN 2 ELSE 3 END,
               CASE WHEN j.state IN ('queued','retry_wait') AND j.kind='export' THEN 0 ELSE 1 END,
               CASE WHEN j.state IN ('queued','retry_wait') THEN {QUEUE_ORDER} ELSE -j.rowid END,
               j.rowid LIMIT 200",
        ))?;
        let mut jobs = statement
            .query_map(named_params! {":now":clock(), ":focused_asset":focused_asset, ":focused_revision":focused_revision}, read_job_summary)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut statement = db.prepare(
            "SELECT candidate,state,message FROM ingest_problem ORDER BY updated_at DESC LIMIT 100",
        )?;
        jobs.extend(
            statement
                .query_map([], |r| {
                    let candidate: String = r.get(0)?;
                    Ok(JobSummary {
                        id: format!("inbox:{candidate}"),
                        kind: "ingest".into(),
                        state: r.get(1)?,
                        attempt: 0,
                        error: r.get(2)?,
                        detail: Some(candidate),
                        progress: None,
                        priority: false,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?,
        );
        Ok(jobs)
    }

    pub fn retry_job(&self, id: &str) -> Result<()> {
        if id.starts_with("inbox:") {
            self.scan()?;
        } else {
            let db = self.db()?;
            ensure!(db.execute("UPDATE job AS j SET state='queued',attempt=0,next_run_at=?,lease_token=NULL,lease_until=NULL,error_json=NULL,progress_json=NULL,preview_priority=0
                WHERE job_id=? AND state IN ('failed','blocked','retry_wait','cancelled')
                  AND (j.kind<>'preview' OR j.rowid=(
                    SELECT max(current.rowid) FROM asset a JOIN job current
                      ON json_extract(current.input_json,'$.asset_id')=a.asset_id
                      AND json_extract(current.input_json,'$.source_rev')=a.current_source_rev
                    WHERE current.kind='preview' AND a.archived_at IS NULL
                      AND a.asset_id=json_extract(j.input_json,'$.asset_id')))", params![clock(),id])? == 1, "このジョブは再試行できません");
        }
        (self.notify_changed)();
        Ok(())
    }

    pub fn cancel_job(&self, id: &str) -> Result<()> {
        self.db()?.execute("UPDATE job SET state='cancelled',lease_token=NULL,lease_until=NULL,preview_priority=0 WHERE job_id=? AND kind='preview' AND state IN ('queued','running','retry_wait','blocked')", [id])?;
        (self.notify_changed)();
        Ok(())
    }

    pub fn run_one(&self) -> Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = clock();
        tx.execute("UPDATE job SET state='queued',lease_until=NULL,lease_token=NULL WHERE state='running' AND lease_until<=?", [now])?;
        let (focused_asset, focused_revision) = self.focused_preview();
        let candidate: Option<(String,String,String,u32)> = tx.query_row(&format!(
            "SELECT j.job_id,j.kind,j.input_json,j.attempt FROM job j
             WHERE j.state IN ('queued','retry_wait') AND j.next_run_at<=:now
             ORDER BY CASE WHEN j.kind='export' THEN 0 ELSE 1 END,{QUEUE_ORDER},j.rowid LIMIT 1"),
            named_params! {":now":now, ":focused_asset":focused_asset, ":focused_revision":focused_revision},
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
        ).optional()?;
        let Some((job_id, kind, input, attempt)) = candidate else {
            return Ok(false);
        };
        let job = Job {
            id: job_id,
            kind,
            token: id(),
            input: serde_json::from_str(&input)?,
            attempt: attempt + 1,
        };
        tx.execute(
            "UPDATE job SET state='running',attempt=?,lease_until=?,lease_token=?,progress_json=NULL,preview_priority=0 WHERE job_id=?",
            params![job.attempt, now + LEASE, job.token, job.id],
        )?;
        tx.commit()?;
        let outcome = match job.kind.as_str() {
            "preview" => self.preview(&job),
            "export" => self.export_catalog(),
            _ => Err(anyhow!("未知のジョブ")),
        };
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (state, delay, error) = match &outcome {
            Ok(()) => ("succeeded", 0, None),
            Err(error) if error.downcast_ref::<Blocked>().is_some() => ("blocked", 0, Some(error)),
            Err(error) if error.downcast_ref::<GpuUnavailable>().is_some() => {
                ("blocked", 0, Some(error))
            }
            Err(error) if job.kind == "export" && job.attempt <= 3 => (
                "retry_wait",
                [2, 8, 30][(job.attempt - 1) as usize],
                Some(error),
            ),
            Err(error) if job.kind == "preview" && job.attempt == 1 => {
                ("retry_wait", 2, Some(error))
            }
            Err(error) => ("failed", 0, Some(error)),
        };
        let error = error.map(|error| json!({"message": format!("{error:#}")}).to_string());
        let updated = tx.execute("UPDATE job SET state=?,next_run_at=?,lease_until=NULL,lease_token=NULL,error_json=? WHERE job_id=? AND lease_token=?",
            params![state,clock()+delay,error,job.id,job.token])?;
        if updated > 0 && job.kind == "preview" {
            dirty_catalog(&tx)?;
        }
        tx.commit()?;
        if job.kind != "export" || outcome.is_err() {
            (self.notify_changed)();
        }
        Ok(true)
    }

    fn preview(&self, job: &Job) -> Result<()> {
        let input: PreviewInput = serde_json::from_value(job.input.clone())?;
        let blender = input
            .blender
            .as_ref()
            .filter(|path| path.is_file())
            .ok_or_else(|| Blocked("設定でBlenderの実行ファイルを指定してください".into()))?;
        let source = self
            .source_dir(&input.asset_id, input.source_rev)
            .canonicalize()?;
        let entrypoint: String = self.db()?.query_row(
            "SELECT entrypoint FROM source_revision WHERE asset_id=? AND source_rev=?",
            params![input.asset_id, input.source_rev],
            |r| r.get(0),
        )?;
        let entrypoint = resolve_file(&source, &entrypoint)?;
        let temporary = tempfile::Builder::new()
            .prefix("render-")
            .tempdir_in(self.root.join("staging"))?;
        let request = temporary.path().join("request.json");
        let script = temporary.path().join("worker.py");
        fs::write(&script, WORKER)?;
        let render = |engine, out: &Path| -> Result<()> {
            fs::write(
                &request,
                serde_json::to_vec(&json!({
                    "entrypoint":entrypoint,"source_dir":source,"output_dir":out,
                    "unit_scale_cm":input.unit_scale_cm,"render":true,"engine":engine
                }))?,
            )?;
            self.record_progress(job, JobProgress::Starting { engine })?;
            self.run_blender(job, blender, &script, &request, temporary.path(), engine)
        };
        let engine = match input.engine {
            PreviewEngine::Auto
                if self
                    .incompatible_gpu
                    .lock()
                    .expect("gpu compatibility")
                    .as_deref()
                    == Some(blender) =>
            {
                PreviewEngine::CyclesCpu
            }
            PreviewEngine::Auto => PreviewEngine::Eevee,
            explicit => explicit,
        };
        let primary = temporary.path().join("frames");
        let mut out = primary.clone();
        let mut launch = render(engine, &out);
        if matches!(&launch, Err(error) if error.downcast_ref::<GpuUnavailable>().is_some()) {
            *self.incompatible_gpu.lock().expect("gpu compatibility") = Some(blender.clone());
            if input.engine == PreviewEngine::Auto {
                out = temporary.path().join("frames-cpu");
                launch = render(PreviewEngine::CyclesCpu, &out);
            }
        } else if engine == PreviewEngine::Eevee && launch.is_ok() {
            *self.incompatible_gpu.lock().expect("gpu compatibility") = None;
        }
        let mut analysis_file = out.join("analysis.json");
        if !analysis_file.is_file() && launch.is_err() {
            analysis_file = primary.join("analysis.json");
        }
        if analysis_file.is_file() {
            let analysis: Value = serde_json::from_slice(&fs::read(analysis_file)?)?;
            self.save_analysis(job, &input, analysis)?;
        }
        if let Err(error) = launch {
            if error.downcast_ref::<GpuUnavailable>().is_some() {
                return Err(error);
            }
            if let Ok(bytes) = fs::read(out.join("render-error.json")) {
                let diagnostic: Value = serde_json::from_slice(&bytes)?;
                bail!(
                    "{}: {}",
                    diagnostic["code"].as_str().unwrap_or("render_failed"),
                    diagnostic["message"]
                        .as_str()
                        .unwrap_or("Blender撮影エラー")
                );
            }
            return Err(error);
        }
        ensure!(
            out.join("analysis.json").is_file(),
            "Blenderから解析結果が返りませんでした"
        );
        self.lease(job)?;
        self.record_progress(job, JobProgress::Encoding)?;
        let image = build_sheet(&out)?;
        let poster = image::imageops::crop_imm(&image, 3 * 256, 0, 256, 256).to_image();
        let poster = encode_webp(&poster)?;
        let sheet = if input.codec == "avif" {
            let mut bytes = Vec::new();
            image::codecs::avif::AvifEncoder::new_with_speed_quality(&mut bytes, 8, 65)
                .write_image(image.as_raw(), 1536, 1024, image::ExtendedColorType::Rgb8)?;
            ensure!(
                bytes.windows(4).any(|v| v == b"avif")
                    && bytes.windows(16).any(|v| {
                        &v[..4] == b"ispe"
                            && v[8..12] == 1536u32.to_be_bytes()
                            && v[12..16] == 1024u32.to_be_bytes()
                    }),
                "AVIFの形式または寸法が不正です"
            );
            bytes
        } else {
            encode_webp(&image)?
        };
        verify_webp(&poster, (256, 256))?;
        if input.codec == "webp" {
            verify_webp(&sheet, (1536, 1024))?;
        }
        self.publish_preview(job, &input, &poster, &sheet)
    }

    fn save_analysis(&self, job: &Job, input: &PreviewInput, analysis: Value) -> Result<()> {
        let status = analysis["status"]
            .as_str()
            .ok_or_else(|| anyhow!("解析ステータスがありません"))?;
        ensure!(
            matches!(status, "ready" | "partial" | "failed"),
            "解析ステータスが不正です"
        );
        if let (Some(min), Some(max)) = (
            analysis["bounds_min_cm"].as_array(),
            analysis["bounds_max_cm"].as_array(),
        ) {
            ensure!(
                min.len() == 3
                    && max.len() == 3
                    && min
                        .iter()
                        .zip(max)
                        .all(|(a, b)| a.as_f64().zip(b.as_f64()).is_some_and(|(a, b)| a <= b)),
                "メッシュの境界値が不正です"
            );
        }
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            permitted(&tx, job, input)?,
            "解析中に現行版または実行権が変更されました"
        );
        tx.execute(
            "DELETE FROM analysis WHERE asset_id=? AND source_rev=? AND analyzer_version=?",
            params![input.asset_id, input.source_rev, input.recipe_hash],
        )?;
        tx.execute("INSERT INTO analysis(asset_id,source_rev,analyzer_version,status,metrics_json,diagnostics_json) VALUES (?,?,?,?,?,?)",
            params![input.asset_id,input.source_rev,input.recipe_hash,status,analysis.to_string(),analysis["diagnostics"].to_string()])?;
        dirty_catalog(&tx)?;
        tx.commit()?;
        (self.notify_changed)();
        Ok(())
    }

    fn publish_preview(
        &self,
        job: &Job,
        input: &PreviewInput,
        poster: &[u8],
        sheet: &[u8],
    ) -> Result<()> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            permitted(&tx, job, input)?,
            "現行版または実行権が変更されました"
        );
        let directory = format!(
            "assets/{}/previews/{}-{}-{}",
            input.asset_id, input.source_rev, input.recipe_hash, job.token
        );
        for (kind, extens, bytes) in [
            ("poster", "webp", poster),
            ("sheet", input.codec.as_str(), sheet),
        ] {
            let path = format!("{directory}/{kind}.{extens}");
            crate::publish(&self.root.join(&path), bytes)?;
            let hash = blake3::hash(bytes).to_hex().to_string();
            let key = format!(
                "{}:{}:{}:{kind}:{hash}",
                input.asset_id, input.source_rev, input.recipe_hash
            );
            tx.execute("DELETE FROM artifact WHERE asset_id=? AND source_rev=? AND kind=? AND recipe_hash=?",
                params![input.asset_id,input.source_rev,kind,input.recipe_hash])?;
            tx.execute(
                "INSERT INTO artifact VALUES (?,?,?,?,?,?,?,?,?)",
                params![
                    key,
                    input.asset_id,
                    input.source_rev,
                    kind,
                    input.recipe_hash,
                    path,
                    i64::try_from(bytes.len())?,
                    hash,
                    clock()
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn lease(&self, job: &Job) -> Result<()> {
        let until = clock() + LEASE;
        let updated = self.db()?.execute(
            "UPDATE job SET lease_until=? WHERE job_id=? AND lease_token=? AND lease_until>?",
            params![until, job.id, job.token, clock()],
        )?;
        ensure!(updated == 1, "ジョブが取り消されたか実行権が失効しました");
        Ok(())
    }

    fn record_progress(&self, job: &Job, progress: JobProgress) -> Result<()> {
        let updated = self.db()?.execute(
            "UPDATE job SET progress_json=? WHERE job_id=? AND lease_token=? AND lease_until>?",
            params![
                serde_json::to_string(&progress)?,
                job.id,
                job.token,
                clock()
            ],
        )?;
        ensure!(updated == 1, "ジョブが取り消されたか実行権が失効しました");
        Ok(())
    }

    fn run_blender(
        &self,
        job: &Job,
        blender: &Path,
        script: &Path,
        request: &Path,
        temporary: &Path,
        engine: PreviewEngine,
    ) -> Result<()> {
        let logs = temporary.join("stderr.log");
        let mut command = Command::new(blender);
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
            .stdout(Stdio::piped())
            .stderr(File::create(&logs)?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = ChildProcess::spawn(command)?;
        let stdout = child
            .process
            .stdout
            .take()
            .context("Blenderの出力を開けません")?;
        let (send, receive) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(|line| line.ok()) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut stdout_tail = std::collections::VecDeque::with_capacity(20);
        let remember = |tail: &mut std::collections::VecDeque<String>, line: String| {
            if tail.len() == 20 {
                tail.pop_front();
            }
            tail.push_back(line);
        };
        let mut last_progress = Instant::now();
        let mut renew = Instant::now();
        loop {
            let mut progress = None;
            while let Ok(line) = receive.try_recv() {
                if line.starts_with("progress ") {
                    last_progress = Instant::now();
                }
                progress = job_progress(&line, engine).or(progress);
                remember(&mut stdout_tail, line);
            }
            if let Some(progress) = progress {
                self.record_progress(job, progress)?;
            }
            if let Some(status) = child.process.try_wait()? {
                if reader.is_finished() {
                    let _ = reader.join();
                }
                if !status.success() {
                    for line in receive.try_iter() {
                        remember(&mut stdout_tail, line);
                    }
                    let stderr = fs::read_to_string(&logs).unwrap_or_default();
                    let logs = format!(
                        "{}\n{stderr}",
                        stdout_tail.into_iter().collect::<Vec<_>>().join("\n")
                    );
                    let tail = logs
                        .lines()
                        .rev()
                        .take(12)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n");
                    if engine == PreviewEngine::Eevee && gpu_initialization_failed(&logs) {
                        return Err(GpuUnavailable.into());
                    }
                    bail!("Blender終了 {status}: {tail}");
                }
                return Ok(());
            }
            if last_progress.elapsed() >= Duration::from_secs(180) {
                bail!("Blenderの進捗が180秒間ありませんでした");
            }
            if renew.elapsed() >= Duration::from_secs(2) {
                self.lease(job)?;
                renew = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn gpu_initialization_failed(logs: &str) -> bool {
    [
        "No OpenGL vendor",
        "Unable to create OpenGL context",
        "Failed to create OpenGL context",
        "WGL_ARB_create_context",
    ]
    .iter()
    .any(|message| logs.contains(message))
}

fn job_progress(line: &str, engine: PreviewEngine) -> Option<JobProgress> {
    if line == "progress analysis" {
        return Some(JobProgress::Analysis { engine });
    }
    let (current, total) = line.strip_prefix("progress frame ")?.split_once('/')?;
    let (current, total) = (current.parse().ok()?, total.parse().ok()?);
    (total == 24 && (1..=total).contains(&current)).then_some(JobProgress::Frame {
        engine,
        current,
        total,
    })
}

fn read_job_summary(row: &Row<'_>) -> rusqlite::Result<JobSummary> {
    let error: Option<String> = row.get(4)?;
    let progress: Option<String> = row.get(6)?;
    Ok(JobSummary {
        id: row.get(0)?,
        kind: row.get(1)?,
        state: row.get(2)?,
        attempt: row.get(3)?,
        error: error.and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value["message"].as_str().map(str::to_owned)),
        detail: row.get(5)?,
        progress: progress.and_then(|raw| serde_json::from_str(&raw).ok()),
        priority: row.get(7)?,
    })
}

fn permitted(db: &Connection, job: &Job, input: &PreviewInput) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM job j JOIN asset a ON a.asset_id=? AND a.current_source_rev=?
        WHERE j.job_id=? AND j.lease_token=? AND j.lease_until>?)",
        params![input.asset_id, input.source_rev, job.id, job.token, clock()],
        |r| r.get(0),
    )?)
}

fn build_sheet(dir: &Path) -> Result<RgbImage> {
    let mut sheet = RgbImage::new(1536, 1024);
    for frame in 0..24 {
        let input = image::open(dir.join(format!("frame-{frame:02}.png")))?.into_rgba8();
        ensure!(input.dimensions() == (256, 256), "フレーム寸法が不正です");
        let mut rgb = RgbImage::new(256, 256);
        for (target, source) in rgb.pixels_mut().zip(input.pixels()) {
            let alpha = source[3] as u16;
            for (channel, background) in [24u16, 24, 27].into_iter().enumerate() {
                target[channel] =
                    ((source[channel] as u16 * alpha + background * (255 - alpha) + 127) / 255)
                        as u8;
            }
        }
        sheet.copy_from(&rgb, (frame % 6) * 256, (frame / 6) * 256)?;
    }
    Ok(sheet)
}

fn encode_webp(image: &RgbImage) -> Result<Vec<u8>> {
    webp::Encoder::from_rgb(image.as_raw(), image.width(), image.height())
        .encode_simple(false, 78.0)
        .map(|bytes| bytes.to_vec())
        .map_err(|error| anyhow!("WebP変換に失敗しました: {error:?}"))
}

fn verify_webp(data: &[u8], dimensions: (u32, u32)) -> Result<()> {
    use image::GenericImageView;
    let decoded: DynamicImage =
        image::load_from_memory_with_format(data, image::ImageFormat::WebP)?;
    ensure!(decoded.dimensions() == dimensions, "WebPの寸法が不正です");
    Ok(())
}

fn inbox_stamp(root: &Path) -> Result<blake3::Hash> {
    fn visit(
        path: &Path,
        entries: &mut Vec<(PathBuf, u64, Option<std::time::SystemTime>)>,
    ) -> Result<()> {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if entry.file_type()?.is_dir() {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if meta.file_attributes() & 0x400 != 0 {
                        continue;
                    }
                }
                visit(&entry.path(), entries)?;
            } else if entry.file_type()?.is_file() {
                entries.push((entry.path(), meta.len(), meta.modified().ok()));
            }
        }
        Ok(())
    }
    let mut entries = Vec::new();
    visit(root, &mut entries)?;
    entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut hash = blake3::Hasher::new();
    for (path, size, modified) in entries {
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update(&[0]);
        hash.update(&size.to_le_bytes());
        let time = modified
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_nanos());
        hash.update(&time.to_le_bytes());
    }
    Ok(hash.finalize())
}

struct ChildProcess {
    process: Child,
    #[cfg(windows)]
    job: windows_sys::Win32::Foundation::HANDLE,
}

impl ChildProcess {
    fn spawn(mut command: Command) -> Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::{Foundation::CloseHandle, System::JobObjects::*};
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32,
                )
            } == 0
            {
                unsafe { CloseHandle(job) };
                return Err(std::io::Error::last_os_error().into());
            }
            let mut process = match command.spawn() {
                Ok(process) => process,
                Err(error) => {
                    unsafe { CloseHandle(job) };
                    return Err(error.into());
                }
            };
            if unsafe { AssignProcessToJobObject(job, process.as_raw_handle().cast()) } == 0 {
                let error = std::io::Error::last_os_error();
                unsafe { CloseHandle(job) };
                let _ = process.kill();
                let _ = process.wait();
                return Err(error.into());
            }
            Ok(Self { process, job })
        }
        #[cfg(not(windows))]
        Ok(Self {
            process: command.spawn()?,
        })
    }
}

impl Drop for ChildProcess {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.job);
        }
        if self.process.try_wait().ok().flatten().is_none() {
            let _ = self.process.kill();
        }
        let _ = self.process.wait();
    }
}
