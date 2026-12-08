use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use rusqlite::Connection;
use serde::Serialize;
use tauri::{Emitter, Manager, State};

mod ai;
mod duplicates;
#[cfg(windows)]
mod folder_picker;
mod migrations;
pub mod repository;
mod scanner;
mod scope;

struct AppDatabase(Result<Arc<Mutex<Connection>>, String>);

#[derive(Default)]
struct ScanTasks(Arc<Mutex<HashMap<i64, ActiveScan>>>);

struct ActiveScan {
    root_id: i64,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct DuplicateTasks(Arc<Mutex<Option<ActiveDuplicateAnalysis>>>);

#[derive(Default)]
struct AiTasks(Arc<Mutex<Option<Arc<AtomicBool>>>>);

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
    fs::create_dir_all(&app_data_dir)
        .map_err(|_| "Atlas could not prepare its local application data directory.".to_string())?;

    let database_path = app_data_dir.join("atlas.sqlite3");
    let mut connection = Connection::open(database_path)
        .map_err(|_| "Atlas could not open its local database.".to_string())?;
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|_| "Atlas could not configure its local database.".to_string())?;

    migrations::migrate(&mut connection)?;
    migrations::recover_interrupted_scans(&connection)
        .map_err(|_| "Atlas could not reconcile an interrupted scan record.".to_string())?;
    migrations::recover_interrupted_duplicate_analyses(&connection)
        .map_err(|_| "Atlas could not reconcile an interrupted duplicate analysis.".to_string())?;

    Ok(connection)
}

#[tauri::command]
fn get_app_status(database: State<'_, AppDatabase>) -> Result<AppStatus, String> {
    let connection = database
        .0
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
        .0
        .as_ref()
        .map_err(Clone::clone)?
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())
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
    let database = database.0.as_ref().map_err(Clone::clone)?.clone();
    let cancelled = ai::cancel_flag();
    {
        let mut active = tasks
            .0
            .lock()
            .map_err(|_| "Assistant task state is unavailable.".to_string())?;
        if active.is_some() {
            return Err("Atlas is already answering a question.".into());
        }
        *active = Some(cancelled.clone());
    }
    let task_flag = cancelled.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        ai::respond(&database, &request.message, &task_flag)
    })
    .await
    .map_err(|_| "Atlas could not complete the assistant request.".to_string());
    if let Ok(mut active) = tasks.0.lock() {
        if active
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &cancelled))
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
    if let Some(cancelled) = active.as_ref() {
        cancelled.store(true, Ordering::Relaxed);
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
    state: String,
    directories_visited: u64,
    files_visited: u64,
    entries_skipped: u64,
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
fn get_search_coverage(
    database: State<'_, AppDatabase>,
) -> Result<Vec<repository::SearchCoverage>, String> {
    let connection = lock_database(&database)?;
    repository::get_search_coverage(&connection)
        .map_err(|_| "Atlas could not read search coverage.".to_string())
}

#[tauri::command]
fn get_dashboard_snapshot(
    database: State<'_, AppDatabase>,
) -> Result<repository::DashboardSnapshot, String> {
    let connection = lock_database(&database)?;
    repository::dashboard_snapshot(&connection)
        .map_err(|_| "Atlas could not load the indexed storage overview.".to_string())
}

fn normalized_path_key(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

#[tauri::command]
fn get_directory_page(
    root_id: i64,
    directory_path: String,
    after_name: Option<String>,
    after_entry_id: Option<i64>,
    limit: Option<u32>,
    extension: Option<String>,
    database: State<'_, AppDatabase>,
) -> Result<repository::DirectoryPage, String> {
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
    let parent_key = Some(path_key.as_str());
    repository::directory_page(
        &connection,
        root_id,
        parent_key,
        after_name.as_deref(),
        after_entry_id,
        limit.unwrap_or(50),
        extension.as_deref(),
    )
    .map_err(|_| "Atlas could not load this indexed folder.".to_string())
}

#[tauri::command]
fn get_treemap_summary(
    root_id: i64,
    directory_path: String,
    database: State<'_, AppDatabase>,
) -> Result<repository::TreemapSummary, String> {
    let connection = lock_database(&database)?;
    let roots = repository::list_selected_roots(&connection)
        .map_err(|_| "Atlas could not read selected locations.".to_string())?;
    let root = roots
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
    let relative = (path_key != root.path_key).then_some(path_key.as_str());
    repository::treemap_summary(&connection, root_id, relative, &directory_path)
        .map_err(|_| "Atlas could not build this storage map.".to_string())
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
    let mut connection = lock_database(&database)?;
    repository::ensure_directory_usage(&mut connection)
        .map_err(|_| "Atlas could not prepare the indexed folder-size summary.".to_string())?;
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
fn start_scan(
    root_id: i64,
    app: tauri::AppHandle,
    database: State<'_, AppDatabase>,
    tasks: State<'_, ScanTasks>,
) -> Result<i64, String> {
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
    tasks
        .0
        .lock()
        .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?
        .insert(
            scan_id,
            ActiveScan {
                root_id,
                cancelled: cancelled.clone(),
            },
        );

    let database = database.0.as_ref().map_err(Clone::clone)?.clone();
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
                    state: snapshot.state.to_string(),
                    directories_visited: snapshot.progress.directories_visited,
                    files_visited: snapshot.progress.files_visited,
                    entries_skipped: snapshot.progress.entries_skipped,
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
                state: summary.outcome.as_str().to_string(),
                directories_visited: summary.progress.directories_visited,
                files_visited: summary.progress.files_visited,
                entries_skipped: summary.progress.entries_skipped,
                entries_added: summary.changes.added,
                entries_modified: summary.changes.modified,
                entries_unchanged: summary.changes.unchanged,
                entries_moved: summary.changes.moved,
                entries_missing: summary.missing,
                error_summary: summary.error_summary,
            },
            Err(error) => {
                if let Ok(mut connection) = database.lock() {
                    let _ = repository::finish_scan(
                        &mut connection,
                        scan_id,
                        repository::ScanOutcome::Failed,
                        repository::ScanProgress::default(),
                        Some(&error),
                    );
                }
                ScanEvent {
                    scan_id,
                    root_id,
                    state: "failed".to_string(),
                    directories_visited: 0,
                    files_visited: 0,
                    entries_skipped: 0,
                    entries_added: 0,
                    entries_modified: 0,
                    entries_unchanged: 0,
                    entries_moved: 0,
                    entries_missing: 0,
                    error_summary: Some(error),
                }
            }
        };
        if let Ok(mut registry) = task_registry.lock() {
            registry.remove(&scan_id);
        }
        let _ = app.emit("atlas://scan-progress", final_event);
    });

    Ok(scan_id)
}

#[tauri::command]
fn cancel_scan(root_id: i64, tasks: State<'_, ScanTasks>) -> Result<bool, String> {
    let registry = tasks
        .0
        .lock()
        .map_err(|_| "Atlas's scan manager is temporarily unavailable.".to_string())?;
    if let Some(task) = registry.values().find(|task| task.root_id == root_id) {
        task.cancelled.store(true, Ordering::Release);
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
fn start_duplicate_analysis(
    app: tauri::AppHandle,
    database: State<'_, AppDatabase>,
    tasks: State<'_, DuplicateTasks>,
) -> Result<i64, String> {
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
    let database = database.0.as_ref().map_err(Clone::clone)?.clone();
    let task_registry = tasks.0.clone();
    *task_slot = Some(ActiveDuplicateAnalysis {
        analysis_id,
        root_ids: start.root_ids.clone(),
        cancelled: cancelled.clone(),
    });
    drop(task_slot);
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
    duplicates::latest_status(database.0.as_ref().map_err(Clone::clone)?)
        .map_err(|_| "Atlas could not read duplicate-analysis status.".to_string())
}

#[tauri::command]
fn get_duplicate_groups(
    after_group_id: Option<i64>,
    limit: Option<u32>,
    database: State<'_, AppDatabase>,
) -> Result<duplicates::DuplicateGroupPage, String> {
    duplicates::duplicate_groups_page(
        database.0.as_ref().map_err(Clone::clone)?,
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
fn get_selected_roots(
    database: State<'_, AppDatabase>,
) -> Result<Vec<repository::SelectedRoot>, String> {
    let connection = lock_database(&database)?;
    repository::list_selected_roots(&connection)
        .map_err(|_| "Atlas could not read selected locations.".to_string())
}

#[tauri::command]
fn add_selected_root(
    path: String,
    database: State<'_, AppDatabase>,
) -> Result<repository::SelectedRoot, String> {
    let selected = scope::validate_selected_directory(&path)?;
    let mut connection = lock_database(&database)?;
    let existing = repository::list_selected_roots(&connection)
        .map_err(|_| "Atlas could not read selected locations.".to_string())?;
    let existing_paths = existing
        .into_iter()
        .map(|root| root.canonical_path)
        .collect::<Vec<_>>();
    scope::ensure_no_overlapping_root(&selected.canonical_path, &existing_paths)?;
    repository::add_selected_root(
        &mut connection,
        &selected.canonical_path,
        &selected.path_key,
    )
    .map_err(|_| "Atlas could not save that selected location.".to_string())
}

#[tauri::command]
fn remove_selected_root(
    root_id: i64,
    database: State<'_, AppDatabase>,
    tasks: State<'_, ScanTasks>,
    duplicate_tasks: State<'_, DuplicateTasks>,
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
    let mut connection = lock_database(&database)?;
    repository::remove_selected_root(&mut connection, root_id)
        .map_err(|_| "Atlas could not remove that location from its index.".to_string())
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
            let app_data_dir = app.path().app_data_dir()?;
            let database = initialize_database(app_data_dir).map_err(|error| {
                eprintln!("Atlas database initialization failed: {error}");
                error
            });
            app.manage(AppDatabase(
                database.map(|connection| Arc::new(Mutex::new(connection))),
            ));
            app.manage(ScanTasks::default());
            app.manage(DuplicateTasks::default());
            app.manage(AiTasks::default());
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
            search_entries
        ])
        .run(tauri::generate_context!())
        .expect("Atlas failed to start");
}

#[cfg(test)]
mod startup_tests {
    use super::initialize_database;
    use std::{fs, path::PathBuf, time::SystemTime};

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

        assert_eq!(version, 5);
        assert_eq!(integrity, "ok");
        assert_eq!(roots, 0);
    }
}
