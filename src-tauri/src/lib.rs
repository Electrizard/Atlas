use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;
use serde::Serialize;
use tauri::{Emitter, Manager, State};

mod ai;
mod duplicates;
#[cfg(windows)]
mod folder_picker;
mod migrations;
mod monitor;
mod operations;
pub mod repository;
mod scanner;
mod scope;
mod storage_history;

#[derive(Clone)]
struct AppDatabase {
    connection: Result<Arc<Mutex<Connection>>, String>,
    database_path: PathBuf,
    aggregate_rebuilds: Arc<Mutex<AggregateRebuildState>>,
    active_previews: Arc<AtomicUsize>,
}

struct ActivePreviewGuard(Arc<AtomicUsize>);

impl ActivePreviewGuard {
    fn enter(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(counter.clone())
    }
}

impl Drop for ActivePreviewGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
struct AggregateRebuildState {
    active_roots: HashSet<i64>,
    retry_after: HashMap<i64, Instant>,
}

#[derive(Default)]
struct ScanTasks(Arc<Mutex<HashMap<i64, ActiveScan>>>);

struct ActiveScan {
    root_id: i64,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct DuplicateTasks(Arc<Mutex<Option<ActiveDuplicateAnalysis>>>);

#[derive(Default)]
struct OperationPreviewTasks(Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>);

#[derive(Default)]
struct AiTasks(Arc<Mutex<Option<ActiveAiTask>>>);

struct ActiveAiTask {
    cancelled: Arc<AtomicBool>,
    duplicate_analysis_requested: bool,
}

struct ActiveDuplicateAnalysis {
    analysis_id: i64,
    root_ids: Vec<i64>,
    cancelled: Arc<AtomicBool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    app_name: &'static str,
    database: &'static str,
    schema_version: u32,
}

fn initialize_database(app_data_dir: PathBuf) -> Result<Connection, String> {
    let initialize_started = Instant::now();
    fs::create_dir_all(&app_data_dir)
        .map_err(|_| "Atlas could not prepare its local application data directory.".to_string())?;

    let database_path = app_data_dir.join("atlas.sqlite3");
    let open_started = Instant::now();
    let mut connection = Connection::open(database_path)
        .map_err(|_| "Atlas could not open its local database.".to_string())?;
    perf_trace("startup.database_open", open_started, serde_json::json!({}));
    let wal_started = Instant::now();
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;

    let migration_started = Instant::now();
    migrations::migrate(&mut connection)?;
    perf_trace(
        "startup.migrations",
        migration_started,
        serde_json::json!({}),
    );
    let recovery_started = Instant::now();
    migrations::recover_interrupted_scans(&connection)
        .map_err(|_| "Atlas could not reconcile an interrupted scan record.".to_string())?;
    migrations::recover_interrupted_duplicate_analyses(&connection)
        .map_err(|_| "Atlas could not reconcile an interrupted duplicate analysis.".to_string())?;
    operations::recover_interrupted_operations(&mut connection)?;
    perf_trace("startup.recovery", recovery_started, serde_json::json!({}));
    perf_trace("startup.database_ready", wal_started, serde_json::json!({}));
    perf_trace(
        "startup.database_initialize",
        initialize_started,
        serde_json::json!({}),
    );

    Ok(connection)
}

#[cfg(debug_assertions)]
fn perf_trace(stage: &str, started: Instant, details: serde_json::Value) {
    if std::env::var_os("ATLAS_PERF_LOG").is_some() {
        eprintln!(
            "ATLAS_PERF {}",
            serde_json::json!({
                "stage": stage,
                "timestampUnixMs": SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis(),
                "durationMs": started.elapsed().as_secs_f64() * 1000.0,
                "details": details
            })
        );
    }
}

#[cfg(not(debug_assertions))]
fn perf_trace(_: &str, _: Instant, _: serde_json::Value) {}

#[tauri::command]
fn get_app_status(database: State<'_, AppDatabase>) -> Result<AppStatus, String> {
    let connection = database
        .connection
        .as_ref()
        .map_err(Clone::clone)?
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
    let schema_version = connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get::<_, u32>(0),
        )
        .map_err(|_| "Atlas could not read its local database status.".to_string())?;

    Ok(AppStatus {
        app_name: "Atlas",
        database: "ready",
        schema_version,
    })
}

fn lock_database(database: &AppDatabase) -> Result<MutexGuard<'_, Connection>, String> {
    database
        .connection
        .as_ref()
        .map_err(Clone::clone)?
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())
}

fn schedule_directory_usage_rebuild(database: &AppDatabase, root_id: i64) -> Result<(), String> {
    if database.active_previews.load(Ordering::Acquire) > 0 {
        return Ok(());
    }
    let (ready, active): (bool, bool) = {
        let connection = lock_database(database)?;
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM directory_usage_state WHERE root_id=?1 AND (state='ready' OR baseline_valid=1)),
                        EXISTS(SELECT 1 FROM scan_runs WHERE root_id=?1 AND state='running')
                          OR EXISTS(SELECT 1 FROM operations o JOIN operation_items i ON i.operation_id=o.operation_id
                                    WHERE i.root_id=?1 AND o.state='running')",
                [root_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|_| "Atlas could not inspect folder aggregate status.".to_string())?
    };
    if ready || active {
        return Ok(());
    }
    {
        let mut tasks = database
            .aggregate_rebuilds
            .lock()
            .map_err(|_| "Atlas's folder aggregate worker is unavailable.".to_string())?;
        if tasks.active_roots.contains(&root_id)
            || tasks
                .retry_after
                .get(&root_id)
                .is_some_and(|retry_at| *retry_at > Instant::now())
        {
            return Ok(());
        }
        tasks.active_roots.insert(root_id);
    }
    let path = database.database_path.clone();
    let tasks = database.aggregate_rebuilds.clone();
    let active_previews = database.active_previews.clone();
    std::thread::spawn(move || {
        let result = (|| {
            if active_previews.load(Ordering::Acquire) > 0 {
                return Ok(false);
            }
            let mut connection = Connection::open(path)
                .map_err(|_| "Could not open the local database for aggregate repair.")?;
            connection
                .busy_timeout(Duration::from_secs(30))
                .map_err(|_| "Could not configure local aggregate repair.")?;
            connection
                .pragma_update(None, "foreign_keys", "ON")
                .map_err(|_| "Could not configure local aggregate repair.")?;
            repository::rebuild_directory_usage_for_root(&mut connection, root_id)
                .map_err(|_| "Could not rebuild the local folder aggregate.")
        })();
        if let Ok(mut state) = tasks.lock() {
            state.active_roots.remove(&root_id);
            match result {
                Ok(true) => {
                    state.retry_after.remove(&root_id);
                }
                Ok(false) => {
                    state
                        .retry_after
                        .insert(root_id, Instant::now() + Duration::from_secs(3));
                }
                Err(error) => {
                    eprintln!("Atlas aggregate repair failed: {error}");
                    state
                        .retry_after
                        .insert(root_id, Instant::now() + Duration::from_secs(30));
                }
            }
        }
    });
    Ok(())
}

fn aggregate_rebuild_is_active(database: &AppDatabase, root_id: i64) -> bool {
    database
        .aggregate_rebuilds
        .lock()
        .map(|state| state.active_roots.contains(&root_id))
        .unwrap_or(false)
}

#[tauri::command]
fn get_ai_settings(database: State<'_, AppDatabase>) -> Result<ai::AiSettings, String> {
    let connection = lock_database(&database)?;
    ai::read_settings(&connection)
        .map_err(|_| "Atlas could not read assistant settings.".to_string())
}

#[tauri::command]
fn save_ai_settings(
    settings: ai::AiSettings,
    database: State<'_, AppDatabase>,
) -> Result<ai::AiSettings, String> {
    settings.validate()?;
    let connection = lock_database(&database)?;
    ai::save_settings(&connection, &settings)
        .map_err(|_| "Atlas could not save assistant settings.".to_string())?;
    Ok(settings)
}

#[tauri::command]
async fn get_ai_status(database: State<'_, AppDatabase>) -> Result<ai::AiStatus, String> {
    let settings = {
        let connection = lock_database(&database)?;
        ai::read_settings(&connection)
            .map_err(|_| "Atlas could not read assistant settings.".to_string())?
    };
    tauri::async_runtime::spawn_blocking(move || ai::status_for(settings))
        .await
        .map_err(|_| "Atlas could not check local Ollama status.".to_string())
}

#[tauri::command]
async fn ask_atlas(
    request: ai::AssistantRequest,
    database: State<'_, AppDatabase>,
    tasks: State<'_, AiTasks>,
) -> Result<ai::AssistantResponse, String> {
    let database = database.connection.as_ref().map_err(Clone::clone)?.clone();
    let cancelled = ai::cancel_flag();
    {
        let mut active = tasks
            .0
            .lock()
            .map_err(|_| "Assistant task state is unavailable.".to_string())?;
        if active.is_some() {
            return Err("Atlas is already answering a question.".into());
        }
        *active = Some(ActiveAiTask {
            cancelled: cancelled.clone(),
            duplicate_analysis_requested: ai::requests_duplicate_analysis(&request.message),
        });
    }
    let task_flag = cancelled.clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || ai::respond(&database, &request, &task_flag))
            .await
            .map_err(|_| "Atlas could not complete the assistant request.".to_string());
    if let Ok(mut active) = tasks.0.lock() {
        if active
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(&current.cancelled, &cancelled))
        {
            *active = None;
        }
    }
    result?
}

#[tauri::command]
fn cancel_atlas_request(tasks: State<'_, AiTasks>) -> Result<bool, String> {
    let active = tasks
        .0
        .lock()
        .map_err(|_| "Assistant task state is unavailable.".to_string())?;
    if let Some(task) = active.as_ref() {
        task.cancelled.store(true, Ordering::Relaxed);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanEvent {
    scan_id: i64,
    root_id: i64,
    scan_kind: String,
    state: String,
    phase: String,
    started_at_unix: i64,
    elapsed_seconds: u64,
    progress_updated_at_unix: i64,
    directories_discovered: u64,
    directories_visited: u64,
    files_visited: u64,
    entries_skipped: u64,
    access_errors: u64,
    entries_added: u64,
    entries_modified: u64,
    entries_unchanged: u64,
    entries_moved: u64,
    entries_missing: u64,
    error_summary: Option<String>,
}

#[tauri::command]
fn get_root_scan_status(
    root_id: i64,
    database: State<'_, AppDatabase>,
) -> Result<Option<repository::RootScanStatus>, String> {
    let connection = lock_database(&database)?;
    repository::latest_scan_status(&connection, root_id)
        .map_err(|_| "Atlas could not read scan status.".to_string())
}

#[tauri::command]
async fn get_search_coverage(
    database: State<'_, AppDatabase>,
) -> Result<Vec<repository::SearchCoverage>, String> {
    let database = database.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let connection = lock_database(&database)?;
        repository::get_search_coverage(&connection)
            .map_err(|_| "Atlas could not read search coverage.".to_string())
    })
    .await
    .map_err(|_| "Atlas could not read search coverage.".to_string())?
}

#[tauri::command]
async fn get_dashboard_snapshot(
    database: State<'_, AppDatabase>,
) -> Result<repository::DashboardSnapshot, String> {
    let roots = {
        let connection = lock_database(&database)?;
        repository::list_selected_roots(&connection)
            .map_err(|_| "Atlas could not read selected locations.".to_string())?
    };
    for root in roots.iter().filter(|root| root.is_active) {
        schedule_directory_usage_rebuild(&database, root.root_id)?;
    }
    let connection = database.connection.as_ref().map_err(Clone::clone)?.clone();
    let started = Instant::now();
    let snapshot = tauri::async_runtime::spawn_blocking(move || {
        let query_started = Instant::now();
        let connection = connection
            .lock()
            .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
        let result = repository::dashboard_snapshot(&connection)
            .map_err(|_| "Atlas could not load the indexed storage overview.".to_string());
        if let Ok(value) = &result {
            perf_trace(
                "dashboard.query",
                query_started,
                serde_json::json!({
                    "aggregateState": value.aggregate_state,
                    "rootCount": value.roots.len()
                }),
            );
        }
        result
    })
    .await
    .map_err(|_| "Atlas could not load the indexed storage overview.".to_string())??;
    perf_trace(
        "dashboard.ipc",
        started,
        serde_json::json!({ "aggregateState": snapshot.aggregate_state }),
    );
    Ok(snapshot)
}

fn normalized_path_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

#[tauri::command]
async fn get_directory_page(
    root_id: i64,
    directory_path: String,
    after_name: Option<String>,
    after_entry_id: Option<i64>,
    limit: Option<u32>,
    extension: Option<String>,
    database: State<'_, AppDatabase>,
) -> Result<repository::DirectoryPage, String> {
    let database = database.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let connection = lock_database(&database)?;
        let roots = repository::list_selected_roots(&connection)
            .map_err(|_| "Atlas could not read selected locations.".to_string())?;
        roots
            .iter()
            .find(|root| root.root_id == root_id && root.is_active)
            .ok_or_else(|| "Select an active indexed location.".to_string())?;
        let path_key = normalized_path_key(&directory_path);
        if !repository::validate_directory_path(&connection, root_id, &path_key)
            .map_err(|_| "Atlas could not validate this folder.".to_string())?
        {
            return Err(
                "This folder is not a present directory inside the selected indexed location."
                    .to_string(),
            );
        }
        drop(connection);
        schedule_directory_usage_rebuild(&database, root_id)?;
        let lock_started = Instant::now();
        let connection = lock_database(&database)?;
        let lock_wait_ms = lock_started.elapsed().as_secs_f64() * 1000.0;
        let query_started = Instant::now();
        let mut page = repository::directory_page(
            &connection,
            root_id,
            Some(path_key.as_str()),
            after_name.as_deref(),
            after_entry_id,
            limit.unwrap_or(50),
            extension.as_deref(),
        )
        .map_err(|_| "Atlas could not load this indexed folder.".to_string())?;
        let query_ms = query_started.elapsed().as_secs_f64() * 1000.0;
        if page.aggregate_state != "ready" && aggregate_rebuild_is_active(&database, root_id) {
            page.aggregate_state = "building".into();
        }
        perf_trace(
            "browse.directory_page",
            started,
            serde_json::json!({
                "rootId": root_id,
                "aggregateState": page.aggregate_state,
                "resultCount": page.results.len(),
                "dbLockWaitMs": lock_wait_ms,
                "pageQueryMs": query_ms
            }),
        );
        Ok(page)
    })
    .await
    .map_err(|_| "Atlas could not load this indexed folder.".to_string())?
}

#[tauri::command]
async fn get_treemap_summary(
    root_id: i64,
    directory_path: String,
    database: State<'_, AppDatabase>,
) -> Result<repository::TreemapSummary, String> {
    let database = database.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let connection = lock_database(&database)?;
        let roots = repository::list_selected_roots(&connection)
            .map_err(|_| "Atlas could not read selected locations.".to_string())?;
        if !roots
            .iter()
            .any(|root| root.root_id == root_id && root.is_active)
        {
            return Err("Select an active indexed location.".to_string());
        }
        let path_key = normalized_path_key(&directory_path);
        if !repository::validate_directory_path(&connection, root_id, &path_key)
            .map_err(|_| "Atlas could not validate this folder.".to_string())?
        {
            return Err(
                "This folder is not a present directory inside the selected indexed location."
                    .to_string(),
            );
        }
        drop(connection);
        schedule_directory_usage_rebuild(&database, root_id)?;
        let lock_started = Instant::now();
        let connection = lock_database(&database)?;
        let lock_wait_ms = lock_started.elapsed().as_secs_f64() * 1000.0;
        let query_started = Instant::now();
        let mut summary = repository::treemap_summary(
            &connection,
            root_id,
            Some(path_key.as_str()),
            &directory_path,
        )
        .map_err(|_| "Atlas could not build this storage map.".to_string())?;
        let query_ms = query_started.elapsed().as_secs_f64() * 1000.0;
        if summary.aggregate_state != "ready" && aggregate_rebuild_is_active(&database, root_id) {
            summary.aggregate_state = "building".into();
        }
        perf_trace(
            "browse.treemap",
            started,
            serde_json::json!({
                "rootId": root_id,
                "aggregateState": summary.aggregate_state,
                "resultCount": summary.items.len(),
                "dbLockWaitMs": lock_wait_ms,
                "queryMs": query_ms
            }),
        );
        Ok(summary)
    })
    .await
    .map_err(|_| "Atlas could not build this storage map.".to_string())?
}

#[tauri::command]
fn get_largest_directories(
    root_id: Option<i64>,
    minimum_size: Option<i64>,
    after_size_bytes: Option<i64>,
    after_root_id: Option<i64>,
    after_entry_id: Option<i64>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<repository::IntelligenceDirectoryPage, String> {
    let connection = lock_database(&database)?;
    let roots = repository::list_selected_roots(&connection)
        .map_err(|_| "Atlas could not read selected locations.".to_string())?;
    drop(connection);
    for root in roots
        .iter()
        .filter(|root| root.is_active && root_id.is_none_or(|id| root.root_id == id))
    {
        schedule_directory_usage_rebuild(&database, root.root_id)?;
    }
    let connection = lock_database(&database)?;
    repository::largest_directories(
        &connection,
        root_id,
        minimum_size.unwrap_or(10 * 1024 * 1024 * 1024),
        after_size_bytes,
        after_root_id,
        after_entry_id,
        limit.unwrap_or(50),
    )
    .map_err(|_| "Atlas could not calculate indexed folder sizes.".to_string())
}

#[tauri::command]
fn get_empty_directories(
    root_id: Option<i64>,
    after_name: Option<String>,
    after_root_id: Option<i64>,
    after_entry_id: Option<i64>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<repository::EmptyDirectoryPage, String> {
    let connection = lock_database(&database)?;
    repository::empty_directories(
        &connection,
        root_id,
        after_name.as_deref(),
        after_root_id,
        after_entry_id,
        limit.unwrap_or(50),
    )
    .map_err(|_| "Atlas could not list indexed empty folders.".to_string())
}

#[tauri::command]
fn search_entries(
    query: Option<String>,
    root_id: Option<i64>,
    extension: Option<String>,
    kind: Option<repository::EntryKind>,
    minimum_size: Option<i64>,
    maximum_size: Option<i64>,
    modified_after_ns: Option<i64>,
    modified_before_ns: Option<i64>,
    sort: Option<repository::SearchSort>,
    cursor: Option<repository::SearchCursor>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<repository::SearchPage, String> {
    let connection = lock_database(&database)?;
    let request = repository::SearchRequest {
        query,
        root_id,
        extension,
        kind,
        minimum_size,
        maximum_size,
        modified_after_ns,
        modified_before_ns,
        sort: sort.unwrap_or(repository::SearchSort::Name),
        cursor,
        limit: limit.unwrap_or(25),
    };
    repository::search_entries(&connection, &request).map_err(|_| {
        "Atlas could not search the current index. Check the query and filters.".to_string()
    })
}

#[tauri::command]
async fn preview_file_operation(
    request_id: String,
    request: operations::OperationRequest,
    database: State<'_, AppDatabase>,
    tasks: State<'_, OperationPreviewTasks>,
) -> Result<operations::OperationPreview, String> {
    let request_started = Instant::now();
    if request_id.is_empty()
        || request_id.len() > 80
        || !request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("Atlas could not prepare this file operation because its request identifier is invalid.".into());
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let mut registry = tasks.0.lock().map_err(|_| {
            "Atlas's operation preview manager is temporarily unavailable.".to_string()
        })?;
        if registry.contains_key(&request_id) {
            return Err("This file-operation preview is already being prepared.".into());
        }
        registry.insert(request_id.clone(), cancelled.clone());
    }
    let database = database.inner().clone();
    let _preview_guard = ActivePreviewGuard::enter(&database.active_previews);
    let task_cancelled = cancelled.clone();
    let task_request_id = request_id.clone();
    let joined = tauri::async_runtime::spawn_blocking(move || {
        const RECONCILIATION_TIMEOUT: Duration = Duration::from_secs(25);
        let deadline = Instant::now() + RECONCILIATION_TIMEOUT;
        let connection = database.connection.as_ref().map_err(Clone::clone)?.clone();
        let dirty_lookup_started = Instant::now();
        let lock_started = Instant::now();
        let connection_guard = lock_preview_database(&connection, &task_cancelled, deadline)?;
        perf_trace("operation_preview.dirty_scope_database_lock", lock_started, serde_json::json!({
            "requestId": task_request_id,
            "entryIds": request.entry_ids
        }));
        let scopes = operations::required_reconciliation_scopes(&connection_guard, &request)?;
        drop(connection_guard);
        perf_trace("operation_preview.dirty_scope_lookup", dirty_lookup_started, serde_json::json!({
            "requestId": task_request_id,
            "scopes": scopes.iter().map(|(root_id, path)| serde_json::json!({"rootId": root_id, "path": path})).collect::<Vec<_>>()
        }));
        let mut proofs = Vec::with_capacity(scopes.len());
        for (root_id, scope_path) in scopes {
            if task_cancelled.load(Ordering::Acquire) {
                return Err(
                    "File-operation preview was cancelled. No operation was performed.".into(),
                );
            }
            let refresh = scanner::run_targeted_refresh_bounded(
                &connection,
                root_id,
                Path::new(&scope_path),
                &task_cancelled,
                deadline.saturating_duration_since(Instant::now()),
            )
            .map_err(|error| {
                format!("Atlas could not safely reconcile the affected folder. {error}")
            })?;
            if task_cancelled.load(Ordering::Acquire) {
                return Err(
                    "File-operation preview was cancelled. No operation was performed.".into(),
                );
            }
            let resolve_lock_started = Instant::now();
            let mut db = lock_preview_database(&connection, &task_cancelled, deadline)?;
            perf_trace("operation_preview.reconcile_completion_database_lock", resolve_lock_started, serde_json::json!({
                "rootId": root_id,
                "scope": refresh.scope_path_key.clone()
            }));
            let resolve_started = Instant::now();
            monitor::resolve_dirty_connection(
                &mut db,
                root_id,
                &refresh.scope_path_key,
                refresh.dirty_scope_watermark,
            )?;
            perf_trace("operation_preview.reconcile_completion_database_update", resolve_started, serde_json::json!({
                "rootId": root_id,
                "scope": refresh.scope_path_key.clone(),
                "scanId": refresh.scan_id,
                "entries": refresh.entries_seen
            }));
            drop(db);
            proofs.push(operations::OperationScopeProof {
                root_id,
                scope_path_key: refresh.scope_path_key,
                scan_id: refresh.scan_id,
                dirty_scope_watermark: refresh.dirty_scope_watermark,
            });
        }
        if task_cancelled.load(Ordering::Acquire) {
            return Err("File-operation preview was cancelled. No operation was performed.".into());
        }
        let preview_started = Instant::now();
        let result = operations::create_preview_with_reconciled_scopes_controlled(
            &connection,
            request,
            proofs,
            &task_cancelled,
            deadline,
        );
        perf_trace("operation_preview.generation", preview_started, serde_json::json!({
            "requestId": task_request_id,
            "success": result.is_ok()
        }));
        result
    })
    .await
    .map_err(|_| "Atlas could not prepare a safe file operation.".to_string());
    if let Ok(mut registry) = tasks.0.lock() {
        registry.remove(&request_id);
    }
    let result = joined.and_then(|inner| inner);
    perf_trace(
        "operation_preview.total",
        request_started,
        serde_json::json!({
            "requestId": request_id,
            "success": result.is_ok()
        }),
    );
    result
}

fn lock_preview_database<'a>(
    connection: &'a Mutex<Connection>,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<MutexGuard<'a, Connection>, String> {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err("File-operation preview was cancelled. No operation was performed.".into());
        }
        if Instant::now() >= deadline {
            return Err("Preparing the exact preview exceeded its time limit while waiting for the local index. The index was not changed and no operation was performed.".into());
        }
        match connection.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err("Atlas's local database is temporarily unavailable.".into());
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[tauri::command]
fn cancel_file_operation_preview(
    request_id: String,
    tasks: State<'_, OperationPreviewTasks>,
) -> Result<bool, String> {
    let registry = tasks
        .0
        .lock()
        .map_err(|_| "Atlas's operation preview manager is temporarily unavailable.".to_string())?;
    if let Some(cancelled) = registry.get(&request_id) {
        cancelled.store(true, Ordering::Release);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
fn preview_operation_undo(
    operation_id: i64,
    database: State<'_, AppDatabase>,
) -> Result<operations::OperationPreview, String> {
    let mut connection = lock_database(&database)?;
    operations::preview_undo(&mut connection, operation_id)
}

#[cfg(windows)]
#[tauri::command]
fn open_windows_recycle_bin() -> Result<(), String> {
    operations::windows::open_recycle_bin()
}

#[tauri::command]
fn execute_file_operation(
    plan_id: i64,
    preview_digest: String,
    database: State<'_, AppDatabase>,
    scan_tasks: State<'_, ScanTasks>,
    duplicate_tasks: State<'_, DuplicateTasks>,
) -> Result<operations::OperationResult, String> {
    let mut scan_registry = scan_tasks
        .0
        .lock()
        .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?;
    if !scan_registry.is_empty() {
        return Err("Wait for active scans to finish before changing indexed files.".into());
    }
    let duplicate_registry = duplicate_tasks.0.lock().map_err(|_| {
        "Atlas's duplicate-analysis manager is temporarily unavailable.".to_string()
    })?;
    if duplicate_registry.is_some() {
        return Err("Wait for duplicate analysis to finish before changing indexed files.".into());
    }
    scan_registry.insert(
        i64::MIN,
        ActiveScan {
            root_id: i64::MIN,
            cancelled: Arc::new(AtomicBool::new(false)),
        },
    );
    drop(duplicate_registry);
    let result = (|| {
        let (operation_id, items) = {
            let mut connection = lock_database(&database)?;
            operations::approve_preview(&mut connection, plan_id, &preview_digest)?
        };
        for top in items.iter().filter(|item| item.top_level) {
            #[cfg(windows)]
            let shell_error = operations::windows::perform(
                top.kind,
                &top.source_path,
                top.destination_path.as_deref(),
            )
            .err();
            #[cfg(not(windows))]
            let shell_error =
                Some("Filesystem operations are supported on Windows only.".to_string());
            for item in items.iter().filter(|item| {
                item.source_path == top.source_path
                    || item
                        .source_path
                        .strip_prefix(&top.source_path)
                        .is_some_and(|suffix| suffix.starts_with(['\\', '/']))
            }) {
                let outcome = {
                    let connection = lock_database(&database)?;
                    operations::observe_outcome(&connection, item, shell_error.as_deref())
                };
                let mut connection = lock_database(&database)?;
                operations::record_filesystem_outcome(
                    &mut connection,
                    item.operation_item_id,
                    &outcome,
                )?;
            }
        }
        let mut connection = lock_database(&database)?;
        operations::reconcile_operation(&mut connection, operation_id)
    })();
    scan_registry.remove(&i64::MIN);
    result
}

#[cfg(windows)]
#[tauri::command]
fn open_indexed_in_explorer(entry_id: i64, database: State<'_, AppDatabase>) -> Result<(), String> {
    let connection = lock_database(&database)?;
    let (_, path) = operations::validated_indexed_path(&connection, entry_id)?;
    drop(connection);
    operations::windows::open_in_explorer(&path)
}

#[cfg(windows)]
#[tauri::command]
fn open_indexed_file(entry_id: i64, database: State<'_, AppDatabase>) -> Result<(), String> {
    let connection = lock_database(&database)?;
    let (kind, path) = operations::validated_indexed_path(&connection, entry_id)?;
    if kind != repository::EntryKind::File {
        return Err("Choose an indexed file to open with its default application.".into());
    }
    drop(connection);
    operations::windows::open_with_default_app(&path)
}

#[tauri::command]
fn get_operation_history(
    after_operation_id: Option<i64>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<operations::OperationHistoryPage, String> {
    let connection = lock_database(&database)?;
    operations::list_history(&connection, after_operation_id, limit.unwrap_or(25))
}

#[tauri::command]
fn get_storage_history(
    root_id: Option<i64>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<Vec<storage_history::StorageSnapshot>, String> {
    let connection = lock_database(&database)?;
    storage_history::list_snapshots(&connection, root_id, limit.unwrap_or(100))
}

#[tauri::command]
fn get_storage_history_roots(
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<Vec<storage_history::StorageHistoryRoot>, String> {
    let connection = lock_database(&database)?;
    storage_history::list_history_roots(&connection, limit.unwrap_or(100))
}

#[tauri::command]
fn start_scan(
    root_id: i64,
    app: tauri::AppHandle,
    database: State<'_, AppDatabase>,
    tasks: State<'_, ScanTasks>,
) -> Result<i64, String> {
    let mut task_registry = tasks
        .0
        .lock()
        .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?;
    if task_registry.contains_key(&i64::MIN) {
        return Err("Wait for the approved file operation to finish before scanning.".into());
    }
    if task_registry.values().any(|task| task.root_id == root_id) {
        return Err("A scan is already active for this selected location.".into());
    }
    let (scan_id, root_path, exclusions) = {
        let mut connection = lock_database(&database)?;
        let roots = repository::list_selected_roots(&connection)
            .map_err(|_| "Atlas could not read selected locations.".to_string())?;
        let root = roots
            .into_iter()
            .find(|root| root.root_id == root_id && root.is_active)
            .ok_or_else(|| "Select an active folder before scanning it.".to_string())?;
        let exclusions = repository::list_exclusions(&connection, root_id)
            .map_err(|_| "Atlas could not read folder exclusions.".to_string())?
            .into_iter()
            .map(|exclusion| exclusion.canonical_path)
            .collect::<Vec<_>>();
        let scan_id = repository::begin_scan(&mut connection, root_id).map_err(|_| {
            "A scan is already running for this folder, or the location is unavailable.".to_string()
        })?;
        (scan_id, root.canonical_path, exclusions)
    };

    let cancelled = Arc::new(AtomicBool::new(false));
    let started_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    task_registry.insert(
        scan_id,
        ActiveScan {
            root_id,
            cancelled: cancelled.clone(),
        },
    );
    drop(task_registry);

    let database = database.connection.as_ref().map_err(Clone::clone)?.clone();
    let task_registry = tasks.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = scanner::run_scan(
            database.as_ref(),
            scan_id,
            Path::new(&root_path),
            &exclusions,
            &cancelled,
            |snapshot| {
                let event = ScanEvent {
                    scan_id,
                    root_id,
                    scan_kind: "full".to_string(),
                    state: snapshot.state.to_string(),
                    phase: snapshot.phase.to_string(),
                    started_at_unix,
                    elapsed_seconds: snapshot.elapsed_seconds,
                    progress_updated_at_unix: snapshot.progress_updated_at_unix,
                    directories_discovered: snapshot.progress.directories_discovered,
                    directories_visited: snapshot.progress.directories_visited,
                    files_visited: snapshot.progress.files_visited,
                    entries_skipped: snapshot.progress.entries_skipped,
                    access_errors: snapshot.progress.access_errors,
                    entries_added: snapshot.changes.added,
                    entries_modified: snapshot.changes.modified,
                    entries_unchanged: snapshot.changes.unchanged,
                    entries_moved: snapshot.changes.moved,
                    entries_missing: 0,
                    error_summary: None,
                };
                let _ = app.emit("atlas://scan-progress", event);
            },
        );

        let final_event = match result {
            Ok(summary) => ScanEvent {
                scan_id,
                root_id,
                scan_kind: "full".to_string(),
                state: summary.outcome.as_str().to_string(),
                phase: "complete".to_string(),
                started_at_unix,
                elapsed_seconds: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .saturating_sub(started_at_unix as u64),
                progress_updated_at_unix: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64,
                directories_discovered: summary.progress.directories_discovered,
                directories_visited: summary.progress.directories_visited,
                files_visited: summary.progress.files_visited,
                entries_skipped: summary.progress.entries_skipped,
                access_errors: summary.progress.access_errors,
                entries_added: summary.changes.added,
                entries_modified: summary.changes.modified,
                entries_unchanged: summary.changes.unchanged,
                entries_moved: summary.changes.moved,
                entries_missing: summary.missing,
                error_summary: summary.error_summary,
            },
            Err(error) => {
                let failed_progress = database
                    .lock()
                    .ok()
                    .and_then(|connection| {
                        repository::scan_progress_by_id(&connection, scan_id).ok()
                    })
                    .unwrap_or_default();
                if let Ok(mut connection) = database.lock() {
                    let _ = repository::finish_scan(
                        &mut connection,
                        scan_id,
                        repository::ScanOutcome::Failed,
                        failed_progress,
                        Some(&error),
                    );
                }
                let status = database.lock().ok().and_then(|connection| {
                    repository::scan_status_by_id(&connection, scan_id)
                        .ok()
                        .flatten()
                });
                ScanEvent {
                    scan_id,
                    root_id,
                    scan_kind: "full".to_string(),
                    state: "failed".to_string(),
                    phase: "failed".to_string(),
                    started_at_unix: status
                        .as_ref()
                        .map(|item| item.started_at_unix)
                        .unwrap_or(started_at_unix),
                    elapsed_seconds: status
                        .as_ref()
                        .map(|item| {
                            SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs()
                                .saturating_sub(item.started_at_unix as u64)
                        })
                        .unwrap_or(0),
                    progress_updated_at_unix: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64,
                    directories_discovered: failed_progress.directories_discovered,
                    directories_visited: failed_progress.directories_visited,
                    files_visited: failed_progress.files_visited,
                    entries_skipped: failed_progress.entries_skipped,
                    access_errors: failed_progress.access_errors,
                    entries_added: status.as_ref().map(|item| item.entries_added).unwrap_or(0),
                    entries_modified: status
                        .as_ref()
                        .map(|item| item.entries_modified)
                        .unwrap_or(0),
                    entries_unchanged: status
                        .as_ref()
                        .map(|item| item.entries_unchanged)
                        .unwrap_or(0),
                    entries_moved: 0,
                    entries_missing: 0,
                    error_summary: Some(error),
                }
            }
        };
        if matches!(
            final_event.state.as_str(),
            "completed" | "partial" | "cancelled" | "failed"
        ) {
            if let Ok(mut connection) = database.lock() {
                if final_event.state == "completed" {
                    if let Err(error) = monitor::complete_full_scan_and_record_snapshot(
                        &mut connection,
                        root_id,
                        scan_id,
                    ) {
                        eprintln!(
                            "Atlas could not finalize scan coverage and storage history: {error}"
                        );
                        let _ = monitor::mark_full_scan_incomplete(
                            &mut connection,
                            root_id,
                            scan_id,
                            &error,
                        );
                    }
                } else {
                    let reason = final_event.error_summary.as_deref().unwrap_or("The selected-root scan did not complete; run another explicit scan to reconcile coverage.");
                    if let Err(error) = monitor::mark_full_scan_incomplete(
                        &mut connection,
                        root_id,
                        scan_id,
                        reason,
                    ) {
                        eprintln!("Atlas could not persist incomplete scan coverage: {error}");
                    }
                }
            }
        }
        if let Ok(mut registry) = task_registry.lock() {
            registry.remove(&scan_id);
        }
        let _ = app.emit("atlas://scan-progress", final_event);
    });

    Ok(scan_id)
}

#[tauri::command]
async fn cancel_scan(scan_id: i64, tasks: State<'_, ScanTasks>) -> Result<bool, String> {
    let registry = tasks.0.clone();
    {
        let active = registry
            .lock()
            .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?;
        let Some(task) = active.get(&scan_id) else {
            return Ok(false);
        };
        task.cancelled.store(true, Ordering::Release);
    }
    let stopped = tauri::async_runtime::spawn_blocking(move || {
        for _ in 0..1_200 {
            let still_active = registry
                .lock()
                .map(|active| active.contains_key(&scan_id))
                .unwrap_or(true);
            if !still_active {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        false
    })
    .await
    .map_err(|_| "Atlas could not confirm that the scan stopped.".to_string())?;
    if stopped {
        Ok(true)
    } else {
        Err("Cancellation was requested, but the scan has not stopped yet.".into())
    }
}

#[tauri::command]
fn start_duplicate_analysis(
    app: tauri::AppHandle,
    database: State<'_, AppDatabase>,
    tasks: State<'_, DuplicateTasks>,
    scan_tasks: State<'_, ScanTasks>,
) -> Result<i64, String> {
    let scan_registry = scan_tasks
        .0
        .lock()
        .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?;
    if scan_registry.contains_key(&i64::MIN) {
        return Err(
            "Wait for the approved file operation to finish before starting duplicate analysis."
                .into(),
        );
    }
    let mut task_slot = tasks.0.lock().map_err(|_| {
        "Atlas's duplicate-analysis manager is temporarily unavailable.".to_string()
    })?;
    if task_slot.is_some() {
        return Err("Duplicate analysis is already running.".to_string());
    }
    let start = {
        let mut connection = lock_database(&database)?;
        duplicates::begin_analysis(&mut connection)
            .map_err(|_| "Atlas could not start duplicate analysis.".to_string())?
    };
    let analysis_id = start.analysis_id;
    let cancelled = Arc::new(AtomicBool::new(false));
    let database = database.connection.as_ref().map_err(Clone::clone)?.clone();
    let task_registry = tasks.0.clone();
    *task_slot = Some(ActiveDuplicateAnalysis {
        analysis_id,
        root_ids: start.root_ids.clone(),
        cancelled: cancelled.clone(),
    });
    drop(task_slot);
    drop(scan_registry);
    tauri::async_runtime::spawn_blocking(move || {
        let _ = duplicates::run_analysis(database.as_ref(), start, &cancelled, |status| {
            let _ = app.emit("atlas://duplicate-progress", status);
        });
        if let Ok(mut registry) = task_registry.lock() {
            if registry
                .as_ref()
                .is_some_and(|task| task.analysis_id == analysis_id)
            {
                *registry = None;
            }
        }
    });
    Ok(analysis_id)
}

#[tauri::command]
fn cancel_duplicate_analysis(tasks: State<'_, DuplicateTasks>) -> Result<bool, String> {
    let registry = tasks.0.lock().map_err(|_| {
        "Atlas's duplicate-analysis manager is temporarily unavailable.".to_string()
    })?;
    if let Some(task) = registry.as_ref() {
        task.cancelled.store(true, Ordering::Release);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
fn get_duplicate_analysis_status(
    database: State<'_, AppDatabase>,
) -> Result<Option<duplicates::AnalysisStatus>, String> {
    duplicates::latest_status(database.connection.as_ref().map_err(Clone::clone)?)
        .map_err(|_| "Atlas could not read duplicate-analysis status.".to_string())
}

#[tauri::command]
fn get_duplicate_groups(
    after_group_id: Option<i64>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<duplicates::DuplicateGroupPage, String> {
    duplicates::duplicate_groups_page(
        database.connection.as_ref().map_err(Clone::clone)?,
        after_group_id,
        limit.unwrap_or(25),
    )
    .map_err(|_| "Atlas could not load verified duplicate groups.".to_string())
}

#[tauri::command]
fn select_folder() -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        return folder_picker::select_folder();
    }
    #[cfg(not(windows))]
    {
        Err("Folder selection is currently supported on Windows only.".to_string())
    }
}

#[tauri::command]
async fn get_selected_roots(
    database: State<'_, AppDatabase>,
) -> Result<Vec<repository::SelectedRoot>, String> {
    let database = database.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let connection = lock_database(&database)?;
        repository::list_selected_roots(&connection)
            .map_err(|_| "Atlas could not read selected locations.".to_string())
    })
    .await
    .map_err(|_| "Atlas could not read selected locations.".to_string())?
}

#[tauri::command]
fn add_selected_root(
    path: String,
    app: tauri::AppHandle,
    database: State<'_, AppDatabase>,
    ai_tasks: State<'_, AiTasks>,
    monitors: State<'_, monitor::MonitorTasks>,
) -> Result<repository::SelectedRoot, String> {
    let selected = scope::validate_selected_directory(&path)?;
    let active_ai = ai_tasks
        .0
        .lock()
        .map_err(|_| "Assistant task state is unavailable.".to_string())?;
    if active_ai
        .as_ref()
        .is_some_and(|task| task.duplicate_analysis_requested)
    {
        return Err("Wait for or cancel the assistant's duplicate investigation before changing selected locations.".to_string());
    }
    let mut connection = lock_database(&database)?;
    let existing = repository::list_selected_roots(&connection)
        .map_err(|_| "Atlas could not read selected locations.".to_string())?;
    let existing_paths = existing
        .into_iter()
        .map(|root| root.canonical_path)
        .collect::<Vec<_>>();
    scope::ensure_no_overlapping_root(&selected.canonical_path, &existing_paths)?;
    let added = repository::add_selected_root(
        &mut connection,
        &selected.canonical_path,
        &selected.path_key,
    )
    .map_err(|_| "Atlas could not save that selected location.".to_string())?;
    drop(connection);
    if let Ok(database) = database.connection.as_ref() {
        let _ = monitors.start_root(
            added.root_id,
            added.canonical_path.clone(),
            database.clone(),
            browse_invalidation_handler(app),
        );
    }
    Ok(added)
}

#[tauri::command]
fn remove_selected_root(
    root_id: i64,
    database: State<'_, AppDatabase>,
    tasks: State<'_, ScanTasks>,
    duplicate_tasks: State<'_, DuplicateTasks>,
    ai_tasks: State<'_, AiTasks>,
    monitors: State<'_, monitor::MonitorTasks>,
) -> Result<bool, String> {
    if tasks
        .0
        .lock()
        .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?
        .values()
        .any(|task| task.root_id == root_id)
    {
        return Err(
            "Wait for this folder's scan to finish or cancel it before removing the location."
                .to_string(),
        );
    }
    if duplicate_tasks
        .0
        .lock()
        .map_err(|_| "Atlas's duplicate-analysis manager is temporarily unavailable.".to_string())?
        .as_ref()
        .is_some_and(|task| task.root_ids.contains(&root_id))
    {
        return Err("Wait for duplicate analysis to finish or cancel it before removing a selected location.".to_string());
    }
    let active_ai = ai_tasks
        .0
        .lock()
        .map_err(|_| "Assistant task state is unavailable.".to_string())?;
    if active_ai
        .as_ref()
        .is_some_and(|task| task.duplicate_analysis_requested)
    {
        return Err("Wait for or cancel the assistant's duplicate investigation before changing selected locations.".to_string());
    }
    let mut connection = lock_database(&database)?;
    let running:bool=connection.query_row("SELECT EXISTS(SELECT 1 FROM operations o JOIN operation_items i ON i.operation_id=o.operation_id WHERE i.root_id=?1 AND o.state='running')",[root_id],|r|r.get(0)).map_err(|_|"Atlas could not validate active file operations.".to_string())?;
    if running {
        return Err("Wait for this location's file operation to finish before removing it.".into());
    }
    let removed = repository::remove_selected_root(&mut connection, root_id)
        .map_err(|_| "Atlas could not remove that location from its index.".to_string())?;
    if removed {
        let _ = connection.execute("DELETE FROM monitor_roots WHERE root_id=?1", [root_id]);
        monitors.stop_root(root_id);
    }
    Ok(removed)
}

#[tauri::command]
fn get_monitor_status(
    database: State<'_, AppDatabase>,
) -> Result<Vec<monitor::MonitorStatus>, String> {
    let connection = lock_database(&database)?;
    monitor::list_status(&connection)
}

fn browse_invalidation_handler(app: tauri::AppHandle) -> monitor::InvalidationHandler {
    Arc::new(move |event| {
        let _ = app.emit("atlas://browse-invalidated", event);
    })
}

#[cfg(windows)]
#[tauri::command]
fn restart_root_monitor(
    root_id: i64,
    app: tauri::AppHandle,
    database: State<'_, AppDatabase>,
    monitors: State<'_, monitor::MonitorTasks>,
) -> Result<String, String> {
    monitors.restart_root(
        database.connection.as_ref().map_err(Clone::clone)?.clone(),
        root_id,
        browse_invalidation_handler(app),
    )
}

#[tauri::command]
fn set_content_index_enabled(
    root_id: i64,
    enabled: bool,
    database: State<'_, AppDatabase>,
) -> Result<bool, String> {
    let connection = lock_database(&database)?;
    repository::set_content_index_enabled(&connection, root_id, enabled)
        .map_err(|_| "Atlas could not save the content-index preference.".to_string())
}

#[tauri::command]
fn get_root_exclusions(
    root_id: i64,
    database: State<'_, AppDatabase>,
) -> Result<Vec<repository::RootExclusion>, String> {
    let connection = lock_database(&database)?;
    repository::list_exclusions(&connection, root_id)
        .map_err(|_| "Atlas could not read folder exclusions.".to_string())
}

#[tauri::command]
fn add_root_exclusion(
    root_id: i64,
    path: String,
    database: State<'_, AppDatabase>,
) -> Result<i64, String> {
    let connection = lock_database(&database)?;
    let roots = repository::list_selected_roots(&connection)
        .map_err(|_| "Atlas could not read selected locations.".to_string())?;
    let root = roots
        .into_iter()
        .find(|root| root.root_id == root_id)
        .ok_or_else(|| "That selected location no longer exists.".to_string())?;
    let excluded = scope::validate_excluded_directory(&root.canonical_path, &path)?;
    repository::add_exclusion(
        &connection,
        root_id,
        &excluded.canonical_path,
        &excluded.path_key,
    )
    .map_err(|_| "Atlas could not save that folder exclusion.".to_string())
}

#[tauri::command]
fn remove_root_exclusion(
    root_id: i64,
    exclusion_id: i64,
    database: State<'_, AppDatabase>,
) -> Result<bool, String> {
    let connection = lock_database(&database)?;
    repository::remove_exclusion(&connection, root_id, exclusion_id)
        .map_err(|_| "Atlas could not remove that folder exclusion.".to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let setup_started = Instant::now();
            let app_data_dir = app.path().app_data_dir()?;
            let database_path = app_data_dir.join("atlas.sqlite3");
            let database_started = Instant::now();
            let database = initialize_database(app_data_dir).map_err(|error| {
                eprintln!("Atlas database initialization failed: {error}");
                error
            });
            perf_trace(
                "startup.database_setup",
                database_started,
                serde_json::json!({}),
            );
            let database_state = database.map(|connection| Arc::new(Mutex::new(connection)));
            let monitors = monitor::MonitorTasks::default();
            if let Ok(database) = &database_state {
                let monitor_started = Instant::now();
                if let Err(error) = monitor::start_all(
                    &monitors,
                    database.clone(),
                    browse_invalidation_handler(app.handle().clone()),
                ) {
                    eprintln!("Atlas monitoring startup incomplete: {error}");
                }
                perf_trace(
                    "startup.monitor_setup",
                    monitor_started,
                    serde_json::json!({}),
                );
            }
            app.manage(AppDatabase {
                connection: database_state,
                database_path,
                aggregate_rebuilds: Arc::new(Mutex::new(AggregateRebuildState::default())),
                active_previews: Arc::new(AtomicUsize::new(0)),
            });
            app.manage(ScanTasks::default());
            app.manage(DuplicateTasks::default());
            app.manage(OperationPreviewTasks::default());
            app.manage(AiTasks::default());
            app.manage(monitors);
            perf_trace(
                "startup.setup_complete",
                setup_started,
                serde_json::json!({}),
            );
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_status,
            get_ai_settings,
            save_ai_settings,
            get_ai_status,
            ask_atlas,
            cancel_atlas_request,
            select_folder,
            get_selected_roots,
            add_selected_root,
            remove_selected_root,
            set_content_index_enabled,
            get_root_exclusions,
            add_root_exclusion,
            remove_root_exclusion,
            get_root_scan_status,
            start_scan,
            cancel_scan,
            start_duplicate_analysis,
            cancel_duplicate_analysis,
            get_duplicate_analysis_status,
            get_duplicate_groups,
            get_search_coverage,
            get_dashboard_snapshot,
            get_directory_page,
            get_treemap_summary,
            get_largest_directories,
            get_empty_directories,
            search_entries,
            preview_file_operation,
            cancel_file_operation_preview,
            preview_operation_undo,
            execute_file_operation,
            #[cfg(windows)]
            open_indexed_in_explorer,
            #[cfg(windows)]
            open_indexed_file,
            #[cfg(windows)]
            open_windows_recycle_bin,
            get_operation_history,
            get_storage_history,
            get_storage_history_roots,
            get_monitor_status,
            #[cfg(windows)]
            restart_root_monitor
        ])
        .run(tauri::generate_context!())
        .expect("Atlas failed to start");
}

#[cfg(test)]
mod startup_tests {
    use super::{initialize_database, lock_preview_database};
    use std::{
        fs,
        path::PathBuf,
        sync::{Mutex, atomic::AtomicBool},
        time::{Duration, Instant, SystemTime},
    };

    struct TemporaryDatabaseDirectory(PathBuf);

    impl Drop for TemporaryDatabaseDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn startup_initializes_migrated_database_in_temporary_directory() {
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock is after Unix epoch")
            .as_nanos();
        let directory = TemporaryDatabaseDirectory(
            std::env::temp_dir().join(format!("atlas-startup-test-{unique}")),
        );

        let connection = initialize_database(directory.0.clone())
            .expect("startup initializes a temporary SQLite database");
        let version = connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get::<_, u32>(0)
            })
            .expect("migration version is readable");
        let integrity = connection
            .query_row("PRAGMA quick_check", [], |row| row.get::<_, String>(0))
            .expect("SQLite integrity check is readable");
        let roots = connection
            .query_row("SELECT COUNT(*) FROM selected_roots", [], |row| {
                row.get::<_, u64>(0)
            })
            .expect("the migrated roots table is readable");

        assert_eq!(version, 12);
        assert_eq!(integrity, "ok");
        assert_eq!(roots, 0);
    }

    #[test]
    fn preview_database_lock_observes_cancellation_and_deadline() {
        let connection = Mutex::new(rusqlite::Connection::open_in_memory().unwrap());
        let _held = connection.lock().unwrap();

        let cancelled = AtomicBool::new(true);
        let cancellation = lock_preview_database(
            &connection,
            &cancelled,
            Instant::now() + Duration::from_secs(1),
        )
        .unwrap_err();
        assert!(cancellation.contains("cancelled"));

        let not_cancelled = AtomicBool::new(false);
        let deadline = lock_preview_database(
            &connection,
            &not_cancelled,
            Instant::now() - Duration::from_millis(1),
        )
        .unwrap_err();
        assert!(deadline.contains("time limit"));
    }
}
