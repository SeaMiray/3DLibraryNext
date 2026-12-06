#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use library_core::{
    ue::{Delivery, Target, TargetKey},
    AssetDetail, BackupProgress, BackupReport, Category, EmbeddedTexture, Filters, JobSummary,
    Library, SearchPage, Settings, TextureSource,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
};
use tauri::{AppHandle, Emitter, Manager, State};

type IpcResult<T> = Result<T, String>;

#[derive(Default)]
struct Workspace {
    active: RwLock<Option<Arc<Library>>>,
}

fn display(error: anyhow::Error) -> String {
    format!("{error:#}")
}

impl Workspace {
    fn library(&self) -> IpcResult<Arc<Library>> {
        self.active
            .read()
            .map_err(|e| e.to_string())?
            .clone()
            .ok_or_else(|| "ライブラリを開いてください".into())
    }
}

#[derive(Serialize)]
struct Status {
    root: Option<PathBuf>,
    inbox: Option<PathBuf>,
}

fn status(workspace: &Workspace) -> IpcResult<Status> {
    let root = workspace
        .active
        .read()
        .map_err(|e| e.to_string())?
        .as_ref()
        .map(|library| user_path(library.root()));
    let inbox = root.as_ref().map(|root| root.join("inbox"));
    Ok(Status { root, inbox })
}

fn user_path(path: &std::path::Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(drive_path) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(drive_path);
        }
    }
    path.to_owned()
}

fn set_active(
    app: &AppHandle,
    workspace: &Workspace,
    path: PathBuf,
    remember: bool,
) -> IpcResult<Status> {
    let mut guard = workspace.active.write().map_err(|e| e.to_string())?;
    if let Some(library) = guard.as_ref() {
        if path.canonicalize().ok().as_deref() == Some(library.root()) {
            drop(guard);
            return status(workspace);
        }
    }
    let handle = app.clone();
    let library = Library::open(
        &path,
        Arc::new(move || {
            let _ = handle.emit("library-changed", ());
        }),
    )
    .map_err(display)?;
    if remember {
        let config = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&config).map_err(|e| e.to_string())?;
        std::fs::write(
            config.join("current-library.json"),
            serde_json::to_vec(&user_path(library.root())).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    library.start_workers();
    *guard = Some(library);
    drop(guard);
    let _ = app.emit("library-changed", ());
    status(workspace)
}

#[tauri::command]
async fn open_library(app: AppHandle, path: PathBuf) -> IpcResult<Status> {
    tauri::async_runtime::spawn_blocking(move || {
        set_active(&app, &app.state::<Workspace>(), path, true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn create_library_backup(
    app: AppHandle,
    parent: PathBuf,
    on_progress: tauri::ipc::Channel<BackupProgress>,
) -> IpcResult<BackupReport> {
    if !parent.is_absolute() {
        return Err("保存先フォルダの絶対パスを入力してください".into());
    }
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut report = library.create_backup(&parent, |event| {
            let _ = on_progress.send(event);
        }).map_err(display)?;
        report.directory = user_path(&report.directory);
        Ok(report)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn verify_library_backup(
    directory: PathBuf,
    on_progress: tauri::ipc::Channel<BackupProgress>,
) -> IpcResult<BackupReport> {
    if !directory.is_absolute() {
        return Err("確認するフォルダの絶対パスを入力してください".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut report = Library::verify_backup(&directory, |event| {
            let _ = on_progress.send(event);
        }).map_err(display)?;
        report.directory = user_path(&report.directory);
        Ok(report)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn library_status(workspace: State<'_, Workspace>) -> IpcResult<Status> {
    status(&workspace)
}

#[tauri::command]
fn get_settings(workspace: State<'_, Workspace>) -> IpcResult<Settings> {
    Ok(workspace.library()?.settings())
}

#[tauri::command]
async fn set_preview_settings(app: AppHandle, settings: Settings) -> IpcResult<()> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.set_settings(settings).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn set_blender(workspace: State<'_, Workspace>, path: Option<PathBuf>) -> IpcResult<()> {
    let library = workspace.library()?;
    let mut settings = library.settings();
    settings.blender_path = path.filter(|path| !path.as_os_str().is_empty());
    library.set_settings(settings).map_err(display)
}

#[tauri::command]
fn set_preview_codec(workspace: State<'_, Workspace>, codec: String) -> IpcResult<()> {
    let library = workspace.library()?;
    let mut settings = library.settings();
    settings.codec = Some(codec);
    library.set_settings(settings).map_err(display)
}

#[tauri::command]
fn set_unit_scale(workspace: State<'_, Workspace>, id: String, scale_cm: f64) -> IpcResult<()> {
    workspace
        .library()?
        .set_unit_scale(&id, scale_cm)
        .map_err(display)
}

#[tauri::command]
async fn search_assets(
    app: AppHandle,
    filters: Filters,
    sort: String,
    cursor: Option<String>,
    limit: usize,
) -> IpcResult<SearchPage> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        library
            .search(filters, &sort, cursor.as_deref(), limit)
            .map_err(display)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_search_presets(
    workspace: State<'_, Workspace>,
) -> IpcResult<Vec<library_core::SearchPreset>> {
    workspace.library()?.search_presets().map_err(display)
}

#[tauri::command]
async fn list_duplicate_groups(
    app: AppHandle, include_archived: bool, after: Option<library_core::DuplicateCursor>,
) -> IpcResult<library_core::DuplicatePage> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.duplicate_groups(include_archived, after.as_ref()).map_err(display))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
fn save_search_preset(
    workspace: State<'_, Workspace>,
    id: Option<String>,
    name: String,
    filters: Filters,
    sort: String,
) -> IpcResult<library_core::SearchPreset> {
    workspace
        .library()?
        .save_search_preset(id.as_deref(), &name, filters, &sort)
        .map_err(display)
}

#[tauri::command]
fn delete_search_preset(workspace: State<'_, Workspace>, id: String) -> IpcResult<()> {
    workspace
        .library()?
        .delete_search_preset(&id)
        .map_err(display)
}

#[tauri::command]
fn get_asset(workspace: State<'_, Workspace>, id: String) -> IpcResult<AssetDetail> {
    workspace.library()?.detail(&id).map_err(display)
}

#[tauri::command]
fn revision_history(
    workspace: State<'_, Workspace>,
    id: String,
    before: Option<i64>,
) -> IpcResult<library_core::RevisionHistory> {
    workspace
        .library()?
        .revision_history(&id, before)
        .map_err(display)
}

#[tauri::command]
async fn compare_revisions(
    app: AppHandle,
    id: String,
    from: i64,
    to: i64,
) -> IpcResult<library_core::RevisionDiff> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        library.compare_revisions(&id, from, to).map_err(display)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn export_revision(
    app: AppHandle,
    id: String,
    revision: i64,
    parent: PathBuf,
) -> IpcResult<library_core::ExportedRevision> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut exported = library
            .export_revision(&id, revision, &parent)
            .map_err(display)?;
        exported.directory = user_path(&exported.directory);
        Ok(exported)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn restore_revision(
    app: AppHandle,
    id: String,
    revision: i64,
    expected_revision: i64,
) -> IpcResult<i64> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        library.restore_revision(&id, revision, expected_revision).map_err(display)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn export_assets(
    app: AppHandle,
    ids: Vec<String>,
    parent: PathBuf,
    on_progress: tauri::ipc::Channel<library_core::AssetExportProgress>,
) -> IpcResult<library_core::ExportedAssets> {
    if !parent.is_absolute() {
        return Err("書き出し先フォルダの絶対パスを入力してください".into());
    }
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut exported = library.export_assets(&ids, &parent, |event| {
            let _ = on_progress.send(event);
        }).map_err(display)?;
        exported.directory = user_path(&exported.directory);
        Ok(exported)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_archived(app: AppHandle, ids: Vec<String>, archived: bool) -> IpcResult<usize> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        library.set_archived(&ids, archived).map_err(display)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn catalog_counts(app: AppHandle) -> IpcResult<Value> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.catalog_counts().map_err(display))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_favorite(app: AppHandle, ids: Vec<String>, favorite: bool) -> IpcResult<usize> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.set_favorite(&ids, favorite).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn update_tags(
    app: AppHandle,
    ids: Vec<String>,
    action: library_core::TagAction,
    tags: Vec<String>,
) -> IpcResult<usize> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.update_tags(&ids, action, &tags).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn patch_editorial(
    workspace: State<'_, Workspace>,
    id: String,
    expected_edit_rev: i64,
    changes: Value,
) -> IpcResult<AssetDetail> {
    workspace
        .library()?
        .patch_editorial(&id, expected_edit_rev, changes)
        .map_err(display)
}

#[tauri::command]
fn list_categories(workspace: State<'_, Workspace>) -> IpcResult<Vec<Category>> {
    workspace.library()?.categories().map_err(display)
}

#[tauri::command]
fn save_category(
    workspace: State<'_, Workspace>,
    id: Option<String>,
    parent_id: Option<String>,
    name: String,
) -> IpcResult<Category> {
    workspace
        .library()?
        .save_category(id.as_deref(), parent_id.as_deref(), &name)
        .map_err(display)
}

#[tauri::command]
async fn rescan_inbox(app: AppHandle) -> IpcResult<usize> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.scan().map_err(display))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn import_paths(
    app: AppHandle,
    paths: Vec<PathBuf>,
) -> IpcResult<Vec<library_core::ImportResult>> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.import_paths(&paths).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn list_import_issues(app: AppHandle) -> IpcResult<Vec<library_core::ImportIssue>> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut issues = library.import_issues().map_err(display)?;
        for issue in &mut issues {
            if issue.source == "inbox" {
                issue.path = user_path(&issue.path);
            }
        }
        Ok(issues)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn dismiss_selected_import(app: AppHandle, path: PathBuf) -> IpcResult<()> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.dismiss_selected_import(&path).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn list_jobs(workspace: State<'_, Workspace>) -> IpcResult<Vec<JobSummary>> {
    workspace.library()?.list_jobs().map_err(display)
}

#[tauri::command]
async fn retry_job(app: AppHandle, id: String) -> IpcResult<()> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.retry_job(&id).map_err(display))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_preview_job(app: AppHandle, id: String, revision: i64) -> IpcResult<Option<JobSummary>> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.preview_job(&id, revision).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_preview_priority(app: AppHandle, id: String, priority: bool) -> IpcResult<bool> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.set_preview_priority(&id, priority).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn set_preview_focus(
    workspace: State<'_, Workspace>,
    token: String,
    id: Option<String>,
    revision: Option<i64>,
) -> IpcResult<()> {
    workspace.library()?.set_preview_focus(token, id.zip(revision));
    Ok(())
}

#[tauri::command]
fn cancel_job(workspace: State<'_, Workspace>, id: String) -> IpcResult<()> {
    workspace.library()?.cancel_job(&id).map_err(display)
}

#[tauri::command]
async fn get_preview(app: AppHandle, key: String) -> IpcResult<tauri::ipc::Response> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (_, bytes) = library.preview_bytes(&key).map_err(display)?;
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn list_embedded_textures(app: AppHandle, id: String, revision: i64) -> IpcResult<Vec<EmbeddedTexture>> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.embedded_textures(&id, revision).map_err(display))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_texture_preview(
    app: AppHandle,
    id: String,
    revision: i64,
    texture: TextureSource,
) -> IpcResult<tauri::ipc::Response> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        library.texture_preview_bytes(&id, revision, texture)
            .map(tauri::ipc::Response::new)
            .map_err(display)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_model_preview(app: AppHandle, id: String, revision: i64) -> IpcResult<tauri::ipc::Response> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || {
        library.model_preview_bytes(&id, revision).map(tauri::ipc::Response::new).map_err(display)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_ue_targets(workspace: State<'_, Workspace>) -> IpcResult<Vec<Target>> {
    workspace.library()?.list_targets().map_err(display)
}

#[tauri::command]
async fn send_to_ue(
    app: AppHandle,
    ids: Vec<String>,
    target: TargetKey,
) -> IpcResult<Vec<Delivery>> {
    let library = app.state::<Workspace>().library()?;
    tauri::async_runtime::spawn_blocking(move || library.send_to_ue(&ids, &target).map_err(display))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn list_deliveries(workspace: State<'_, Workspace>) -> IpcResult<Vec<Delivery>> {
    workspace.library()?.deliveries().map_err(display)
}

#[tauri::command]
fn drag_to_os(
    app: AppHandle,
    window: tauri::WebviewWindow,
    workspace: State<'_, Workspace>,
    ids: Vec<String>,
) -> IpcResult<()> {
    let files = workspace
        .library()?
        .source_entrypoints(&ids)
        .map_err(display)?;
    #[cfg(windows)]
    {
        let name = app.package_info().name.clone();
        let handle = app.clone();
        app.run_on_main_thread(move || {
            if let Err(error) = drag::start_drag(
                &window,
                drag::DragItem::Files(files),
                drag::Image::Raw(include_bytes!("../icons/drag.png").to_vec()),
                |_, _| {},
                drag::Options::default(),
            ) {
                let _ = handle.emit("native-drag-error", format!("{name}: {error}"));
            }
        })
        .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, window, files);
        Err("ファイルドラッグはWindows向けです".into())
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Workspace::default())
        .setup(|app| {
            let mut args = std::env::args_os().skip(1);
            let requested = args
                .by_ref()
                .find(|arg| arg == "--library")
                .and_then(|_| args.next());
            let config = app
                .path()
                .app_local_data_dir()?
                .join("current-library.json");
            let last = || {
                std::fs::read(config)
                    .ok()
                    .and_then(|raw| serde_json::from_slice::<PathBuf>(&raw).ok())
            };
            if let Some(path) = requested.map(PathBuf::from).or_else(last) {
                if path.is_dir() {
                    if let Err(error) =
                        set_active(app.handle(), &app.state::<Workspace>(), path, false)
                    {
                        eprintln!("ライブラリを開けません: {error}");
                    }
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_library,
            create_library_backup,
            verify_library_backup,
            library_status,
            get_settings,
            set_preview_settings,
            set_blender,
            set_preview_codec,
            set_unit_scale,
            search_assets,
            list_search_presets,
            list_duplicate_groups,
            save_search_preset,
            delete_search_preset,
            get_asset,
            revision_history,
            compare_revisions,
            export_revision,
            restore_revision,
            export_assets,
            set_archived,
            set_favorite,
            catalog_counts,
            update_tags,
            patch_editorial,
            list_categories,
            save_category,
            rescan_inbox,
            import_paths,
            list_import_issues,
            dismiss_selected_import,
            list_jobs,
            retry_job,
            get_preview_job,
            set_preview_priority,
            set_preview_focus,
            cancel_job,
            get_preview,
            list_embedded_textures,
            get_texture_preview,
            get_model_preview,
            list_ue_targets,
            send_to_ue,
            list_deliveries,
            drag_to_os
        ])
        .run(tauri::generate_context!())
        .expect("3DLibraryNextを起動できません");
}
