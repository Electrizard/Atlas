use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

const MAX_WATCHED_ROOTS: usize = 32;
const WORKER_STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Default)]
pub struct MonitorTasks(
    pub Arc<Mutex<HashMap<i64, Arc<AtomicBool>>>>,
    Arc<Mutex<()>>,
);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseInvalidation {
    pub root_id: i64,
    pub scope_path: Option<String>,
    pub state: String,
}

pub type InvalidationHandler = Arc<dyn Fn(BrowseInvalidation) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorStatus {
    pub root_id: i64,
    pub root_path: String,
    pub state: String,
    pub last_event_at_unix: Option<i64>,
    pub last_reconcile_at_unix: Option<i64>,
    pub error_summary: Option<String>,
}

impl MonitorTasks {
    pub fn start_root(
        &self,
        root_id: i64,
        path: String,
        database: Arc<Mutex<Connection>>,
        invalidation: InvalidationHandler,
    ) -> Result<(), String> {
        let stop = Arc::new(AtomicBool::new(false));
        {
            let mut tasks = self
                .0
                .lock()
                .map_err(|_| "Atlas's monitor manager is temporarily unavailable.".to_string())?;
            if tasks.contains_key(&root_id) {
                return Ok(());
            }
            if tasks.len() >= MAX_WATCHED_ROOTS {
                drop(tasks);
                let key = path_key(Path::new(&path));
                let _ = mark_dirty(
                    &database,
                    root_id,
                    &key,
                    "Atlas could not start a watcher within its bounded capacity; run a selected-location scan to reconcile missed changes.",
                );
                invalidation(BrowseInvalidation {
                    root_id,
                    scope_path: None,
                    state: "dirty".into(),
                });
                set_monitor_state(
                    &database,
                    root_id,
                    &path,
                    "unavailable",
                    Some(
                        "Atlas reached its bounded watcher limit. Run manual scans for this selected location.",
                    ),
                    false,
                );
                return Err("Atlas reached its 32 selected-location watcher limit. Remove or stop another monitored location before retrying.".into());
            }
            tasks.insert(root_id, stop.clone());
        }
        #[cfg(windows)]
        {
            let registry = self.0.clone();
            let failed_database = database.clone();
            let failed_path = path.clone();
            let failed_invalidation = invalidation.clone();
            let started = std::thread::Builder::new()
                .name(format!("atlas-root-monitor-{root_id}"))
                .spawn(move || {
                    let mut failures = 0u32;
                    loop {
                        if stop.load(Ordering::Acquire) || !root_is_active(&database, root_id) {
                            break;
                        }
                        if failures > 0 {
                            let key = path_key(Path::new(&path));
                            let _ = mark_dirty(&database, root_id, &key, "The watcher stopped unexpectedly; a full selected-location scan is required.");
                            invalidation(BrowseInvalidation { root_id, scope_path: None, state: "dirty".into() });
                            set_monitor_state(&database, root_id, &path, "dirty", Some("The watcher stopped unexpectedly; a bounded reconciliation attempt is running."), false);
                        }
                        run_root_monitor(root_id, path.clone(), database.clone(), stop.clone(), invalidation.clone());
                        if stop.load(Ordering::Acquire) || !root_is_active(&database, root_id) {
                            break;
                        }
                        failures += 1;
                        if failures >= 5 {
                            let key = path_key(Path::new(&path));
                            let _ = mark_dirty(&database, root_id, &key, "The watcher exhausted its restart attempts; a full selected-location scan is required.");
                            invalidation(BrowseInvalidation { root_id, scope_path: None, state: "dirty".into() });
                            set_monitor_state(&database, root_id, &path, "unavailable", Some("The watcher failed after five bounded restart attempts. The index remains marked for reconciliation; run a selected-location scan."), false);
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(250u64 << (failures - 1)));
                    }
                    if let Ok(mut tasks) = registry.lock() {
                        tasks.remove(&root_id);
                    }
                });
            if started.is_err() {
                if let Ok(mut tasks) = self.0.lock() {
                    tasks.remove(&root_id);
                }
                let key = path_key(Path::new(&failed_path));
                let _ = mark_dirty(
                    &failed_database,
                    root_id,
                    &key,
                    "The watcher worker could not start; a full selected-location scan is required.",
                );
                failed_invalidation(BrowseInvalidation {
                    root_id,
                    scope_path: None,
                    state: "dirty".into(),
                });
                set_monitor_state(
                    &failed_database,
                    root_id,
                    &failed_path,
                    "unavailable",
                    Some("Atlas could not start the selected-location watcher."),
                    false,
                );
                return Err("Atlas could not start selected-location monitoring.".to_string());
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (path, database, invalidation);
            if let Ok(mut tasks) = self.0.lock() {
                tasks.remove(&root_id);
            }
            return Err("Selected-location monitoring is supported on Windows only.".into());
        }
        Ok(())
    }

    pub fn restart_root(
        &self,
        database: Arc<Mutex<Connection>>,
        root_id: i64,
        invalidation: InvalidationHandler,
    ) -> Result<String, String> {
        let _restart = self.1.lock().map_err(|_| {
            "Atlas's monitor restart manager is temporarily unavailable.".to_string()
        })?;
        let root = {
            let connection = database
                .lock()
                .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
            crate::repository::list_selected_roots(&connection)
                .map_err(|_| "Atlas could not validate selected locations.".to_string())?
                .into_iter()
                .find(|root| root.root_id == root_id && root.is_active)
                .ok_or_else(|| {
                    "Restart monitoring only for an active selected location.".to_string()
                })?
        };
        let root_key = path_key(Path::new(&root.canonical_path));
        mark_dirty(
            &database,
            root_id,
            &root_key,
            "Monitoring is restarting; filesystem changes during downtime require a full selected-location scan.",
        )?;
        invalidation(BrowseInvalidation {
            root_id,
            scope_path: None,
            state: "dirty".into(),
        });

        let validated = match crate::scope::validate_selected_directory(&root.canonical_path) {
            Ok(validated) => validated,
            Err(error) => {
                set_monitor_state(
                    &database,
                    root_id,
                    &root.canonical_path,
                    "unavailable",
                    Some(&error),
                    false,
                );
                return Err(error);
            }
        };
        if !validated
            .canonical_path
            .eq_ignore_ascii_case(&root.canonical_path)
        {
            set_monitor_state(
                &database,
                root_id,
                &root.canonical_path,
                "unavailable",
                Some(
                    "The selected location changed on disk. Review it and run a full scan before restarting monitoring.",
                ),
                false,
            );
            return Err("The selected location changed on disk. Review the location and run a full scan before restarting monitoring.".into());
        }

        #[cfg(windows)]
        {
            let active_stop = self
                .0
                .lock()
                .map_err(|_| "Atlas's monitor manager is temporarily unavailable.".to_string())?
                .get(&root_id)
                .cloned();
            if let Some(stop) = active_stop {
                stop.store(true, Ordering::Release);
                let deadline = std::time::Instant::now() + WORKER_STOP_TIMEOUT;
                loop {
                    let still_registered = self
                        .0
                        .lock()
                        .map_err(|_| {
                            "Atlas's monitor manager is temporarily unavailable.".to_string()
                        })?
                        .contains_key(&root_id);
                    if !still_registered {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        set_monitor_state(
                            &database,
                            root_id,
                            &root.canonical_path,
                            "unavailable",
                            Some(
                                "The prior watcher did not stop in time. The index remains dirty; try again or run a full scan.",
                            ),
                            false,
                        );
                        return Err("Atlas could not stop the prior watcher safely. The index remains dirty; try again or run a full selected-location scan.".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            self.start_root(root_id, root.canonical_path, database.clone(), invalidation)?;
            return Ok("Watcher restart requested. Restarting does not reconcile the index; run a full selected-location scan to restore index confidence.".into());
        }
        #[cfg(not(windows))]
        {
            set_monitor_state(
                &database,
                root_id,
                &root.canonical_path,
                "unavailable",
                Some("Selected-location monitoring is supported on Windows only."),
                false,
            );
            Err("Selected-location monitoring is supported on Windows only.".into())
        }
    }
    pub fn stop_root(&self, root_id: i64) {
        if let Ok(tasks) = self.0.lock() {
            if let Some(stop) = tasks.get(&root_id) {
                stop.store(true, Ordering::Release);
            }
        }
    }
}

pub fn list_status(connection: &Connection) -> Result<Vec<MonitorStatus>, String> {
    let mut statement=connection.prepare("SELECT root_id,root_path,state,last_event_at_unix,last_reconcile_at_unix,error_summary FROM monitor_roots ORDER BY root_id").map_err(|_|"Atlas could not prepare monitoring status.".to_string())?;
    statement
        .query_map([], |r| {
            Ok(MonitorStatus {
                root_id: r.get(0)?,
                root_path: r.get(1)?,
                state: r.get(2)?,
                last_event_at_unix: r.get(3)?,
                last_reconcile_at_unix: r.get(4)?,
                error_summary: r.get(5)?,
            })
        })
        .map_err(|_| "Atlas could not read monitoring status.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not read monitoring status.".to_string())
}

#[cfg(windows)]
fn run_root_monitor(
    root_id: i64,
    root_path: String,
    database: Arc<Mutex<Connection>>,
    stop: Arc<AtomicBool>,
    invalidation: InvalidationHandler,
) {
    use std::{
        ffi::c_void,
        mem,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, GetLastError, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
            FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION,
            FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, WaitForSingleObject},
        },
    };
    unsafe {
        // Watcher startup never launches a root-wide refresh. Downtime remains visibly dirty
        // until the user explicitly starts a selected-root scan.
        set_monitor_state(&database, root_id, &root_path, "watching", None, false);
        let wide = root_path.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let handle = CreateFileW(
            wide.as_ptr(),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null::<SECURITY_ATTRIBUTES>(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            mark_notification_loss(
                &database,
                root_id,
                &root_path,
                None,
                "Windows could not watch this selected location; a full selected-location scan is required.",
                &invalidation,
            );
            set_monitor_state(
                &database,
                root_id,
                &root_path,
                "unavailable",
                Some("Windows could not watch this selected location."),
                false,
            );
            return;
        }
        let event = CreateEventW(
            std::ptr::null::<SECURITY_ATTRIBUTES>(),
            0,
            0,
            std::ptr::null(),
        );
        if event.is_null() {
            CloseHandle(handle);
            mark_notification_loss(
                &database,
                root_id,
                &root_path,
                None,
                "Windows could not prepare the watcher; a full selected-location scan is required.",
                &invalidation,
            );
            set_monitor_state(
                &database,
                root_id,
                &root_path,
                "unavailable",
                Some("Windows could not prepare the location watcher."),
                false,
            );
            return;
        }
        set_monitor_state(&database, root_id, &root_path, "watching", None, false);
        let mut buffer = vec![0u8; 64 * 1024];
        let mut last_refresh_at: Option<Instant> = None;
        let mut deferred_scope: Option<PathBuf> = None;
        while !stop.load(Ordering::Acquire) {
            if !root_is_active(&database, root_id) {
                break;
            }
            if let Some(scope) = deferred_scope.take() {
                if root_has_dirty_scopes(&database, root_id) {
                    if !root_has_no_active_scan(&database, root_id) {
                        deferred_scope = Some(scope);
                    } else if root_has_complete_full_scan(&database, root_id)
                        && !root_has_targeted_failure_since_full_scan(&database, root_id)
                        && !scope_key_is_root(&scope, Path::new(&root_path))
                    {
                        let due = last_refresh_at
                            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2));
                        if due {
                            last_refresh_at = Some(Instant::now());
                            let _ = reconcile_watcher_scope(
                                &database,
                                root_id,
                                &root_path,
                                &scope,
                                &invalidation,
                            );
                        } else {
                            deferred_scope = Some(scope);
                        }
                    }
                }
            }
            let mut overlapped: OVERLAPPED = mem::zeroed();
            overlapped.hEvent = event;
            let mut transferred = 0u32;
            let started = ReadDirectoryChangesW(
                handle,
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len() as u32,
                1,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_DIR_NAME
                    | FILE_NOTIFY_CHANGE_SIZE
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_CREATION
                    | FILE_NOTIFY_CHANGE_ATTRIBUTES,
                std::ptr::null_mut(),
                &mut overlapped,
                None,
            );
            if started == 0 && GetLastError() != 997 {
                mark_notification_loss(
                    &database,
                    root_id,
                    &root_path,
                    None,
                    "Windows stopped reporting changes; a full selected-location scan is required.",
                    &invalidation,
                );
                set_monitor_state(
                    &database,
                    root_id,
                    &root_path,
                    "unavailable",
                    Some("Windows stopped reporting changes for this selected location."),
                    false,
                );
                break;
            }
            let wait = WaitForSingleObject(event, 1000);
            if wait == WAIT_TIMEOUT {
                let _ = CancelIoEx(handle, &overlapped);
                let _ = WaitForSingleObject(event, 1000);
                let _ = GetOverlappedResult(handle, &overlapped, &mut transferred, 0);
                continue;
            }
            if wait != WAIT_OBJECT_0
                || GetOverlappedResult(handle, &overlapped, &mut transferred, 0) == 0
            {
                let scope = (transferred > 0)
                    .then(|| {
                        parse_changed_parents(
                            &buffer[..transferred as usize],
                            Path::new(&root_path),
                        )
                    })
                    .unwrap_or_default();
                let single_scope = if scope.len() == 1 {
                    scope[0].parent().map(path_key)
                } else {
                    None
                };
                mark_notification_loss(
                    &database,
                    root_id,
                    &root_path,
                    single_scope.as_deref(),
                    "A watcher notification was incomplete; the affected scope is dirty and may require a full selected-location scan.",
                    &invalidation,
                );
                set_monitor_state(
                    &database,
                    root_id,
                    &root_path,
                    "dirty",
                    Some("A watcher notification was incomplete; run a selected-location scan."),
                    false,
                );
                continue;
            }
            let mut changed_paths =
                parse_changed_parents(&buffer[..transferred as usize], Path::new(&root_path));
            if transferred == 0 {
                mark_notification_loss(
                    &database,
                    root_id,
                    &root_path,
                    None,
                    "The watcher buffer overflowed; a full selected-location scan is required.",
                    &invalidation,
                );
                set_monitor_state(
                    &database,
                    root_id,
                    &root_path,
                    "dirty",
                    Some(
                        "The watcher buffer overflowed; run a selected-location scan to reconcile the full root.",
                    ),
                    true,
                );
                continue;
            }
            if changed_paths.is_empty() {
                mark_notification_loss(
                    &database,
                    root_id,
                    &root_path,
                    None,
                    "A watcher event could not be narrowed safely; a full selected-location scan is required.",
                    &invalidation,
                );
                set_monitor_state(
                    &database,
                    root_id,
                    &root_path,
                    "dirty",
                    Some(
                        "A watcher event could not be narrowed to a safe subtree; run a selected-location scan.",
                    ),
                    true,
                );
                continue;
            }
            changed_paths.retain(|changed| !operation_echo(&database, &path_key(changed)));
            if changed_paths.is_empty() {
                continue;
            }
            let Some(scope) = coalesce_changed_scope(Path::new(&root_path), &changed_paths) else {
                mark_notification_loss(
                    &database,
                    root_id,
                    &root_path,
                    None,
                    "A watcher event burst affected multiple folders; a full selected-location scan is required.",
                    &invalidation,
                );
                set_monitor_state(
                    &database,
                    root_id,
                    &root_path,
                    "dirty",
                    Some(
                        "A burst affected multiple folders; Atlas coalesced it and requires a selected-location scan.",
                    ),
                    true,
                );
                continue;
            };
            let scope_key = path_key(&scope);
            let root_key = path_key(Path::new(&root_path));
            if let Err(error) = mark_dirty(
                &database,
                root_id,
                &scope_key,
                "Filesystem watcher observed a change; reconciliation is pending.",
            ) {
                set_monitor_state(&database, root_id, &root_path, "dirty", Some(&error), true);
                invalidation(BrowseInvalidation {
                    root_id,
                    scope_path: Some(scope_key.clone()),
                    state: "dirty".into(),
                });
                continue;
            }
            set_monitor_state(&database, root_id, &root_path, "dirty", None, true);
            // Never turn a root-level, cancelled, partial, or active scan into an automatic
            // retry. Only a small event under a completely scanned root can be refreshed.
            let scope_is_root = scope_key.eq_ignore_ascii_case(&root_key);
            let refresh_allowed = !scope_is_root
                && root_has_no_active_scan(&database, root_id)
                && root_has_complete_full_scan(&database, root_id)
                && !root_has_targeted_failure_since_full_scan(&database, root_id);
            let refresh_due =
                last_refresh_at.is_none_or(|last| last.elapsed() >= Duration::from_secs(2));
            if !refresh_allowed {
                invalidation(BrowseInvalidation {
                    root_id,
                    scope_path: Some(scope_key),
                    state: "dirty".into(),
                });
                continue;
            }
            if !refresh_due {
                let next_scope = deferred_scope
                    .as_ref()
                    .and_then(|pending| {
                        coalesce_scopes(
                            Path::new(&root_path),
                            &[pending.as_path(), scope.as_path()],
                        )
                    })
                    .unwrap_or_else(|| scope.clone());
                let next_key = path_key(&next_scope);
                let _ = mark_dirty(
                    &database,
                    root_id,
                    &next_key,
                    "Watcher changes are coalesced until the bounded refresh cooldown expires.",
                );
                deferred_scope = Some(next_scope.clone());
                invalidation(BrowseInvalidation {
                    root_id,
                    scope_path: Some(next_key),
                    state: "dirty".into(),
                });
                continue;
            }
            last_refresh_at = Some(Instant::now());
            match crate::scanner::run_targeted_refresh(&database, root_id, &scope) {
                Ok(refresh) => match resolve_dirty(
                    &database,
                    root_id,
                    &scope_key,
                    refresh.dirty_scope_watermark,
                ) {
                    Ok(()) => {
                        if root_has_dirty_scopes(&database, root_id) {
                            set_monitor_state(
                                &database,
                                root_id,
                                &root_path,
                                "dirty",
                                Some(
                                    "Other filesystem scopes remain unresolved; run a selected-location scan before Atlas records a clean history sample.",
                                ),
                                false,
                            );
                            invalidation(BrowseInvalidation {
                                root_id,
                                scope_path: Some(scope_key),
                                state: "dirty".into(),
                            });
                            continue;
                        }
                        let snapshot = database
                            .lock()
                            .map_err(|_| {
                                "Atlas's local database is temporarily unavailable.".to_string()
                            })
                            .and_then(|db| {
                                crate::storage_history::record_monitor_snapshot(
                                    &db,
                                    root_id,
                                    refresh.scan_id,
                                )
                            });
                        match snapshot {
                            Ok(_) => {
                                record_reconcile(&database, root_id);
                                set_monitor_state(
                                    &database, root_id, &root_path, "watching", None, false,
                                );
                                invalidation(BrowseInvalidation {
                                    root_id,
                                    scope_path: Some(scope_key),
                                    state: "refreshed".into(),
                                });
                            }
                            Err(error) => {
                                let _ = mark_dirty(
                                    &database,
                                    root_id,
                                    &scope_key,
                                    &format!(
                                        "Watcher history could not be recorded after reconciliation: {error}"
                                    ),
                                );
                                set_monitor_state(
                                    &database,
                                    root_id,
                                    &root_path,
                                    "dirty",
                                    Some(&error),
                                    false,
                                );
                                invalidation(BrowseInvalidation {
                                    root_id,
                                    scope_path: Some(scope_key),
                                    state: "dirty".into(),
                                });
                            }
                        }
                    }
                    Err(error) => {
                        let _ = mark_dirty(&database, root_id, &scope_key, &error);
                        set_monitor_state(
                            &database,
                            root_id,
                            &root_path,
                            "dirty",
                            Some(&error),
                            false,
                        );
                        invalidation(BrowseInvalidation {
                            root_id,
                            scope_path: Some(scope_key),
                            state: "dirty".into(),
                        });
                    }
                },
                Err(error) => {
                    let _ = mark_dirty(&database, root_id, &scope_key, &error);
                    set_monitor_state(&database, root_id, &root_path, "dirty", Some(&error), false);
                    invalidation(BrowseInvalidation {
                        root_id,
                        scope_path: Some(scope_key),
                        state: "dirty".into(),
                    });
                }
            }
        }
        let _ = CloseHandle(event);
        let _ = CloseHandle(handle);
        if root_is_active(&database, root_id) {
            set_monitor_state(&database, root_id, &root_path, "stopped", None, false);
        } else if let Ok(db) = database.lock() {
            let _ = db.execute("DELETE FROM monitor_roots WHERE root_id=?1", [root_id]);
        }
    }
}

#[cfg(windows)]
fn parse_changed_parents(buffer: &[u8], root: &Path) -> Vec<PathBuf> {
    use std::{mem::size_of, ptr};
    #[repr(C)]
    struct Info {
        next: u32,
        action: u32,
        name_len: u32,
        name: [u16; 1],
    }
    let mut result = Vec::new();
    let mut offset = 0usize;
    while offset + size_of::<Info>() <= buffer.len() {
        let info = unsafe { &*(buffer.as_ptr().add(offset) as *const Info) };
        let units = (info.name_len as usize) / 2;
        if units == 0 || offset + size_of::<u32>() * 3 + units * 2 > buffer.len() {
            break;
        }
        let name =
            unsafe { std::slice::from_raw_parts(ptr::addr_of!(info.name).cast::<u16>(), units) };
        let relative = PathBuf::from(String::from_utf16_lossy(name));
        if relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            let changed = root.join(relative);
            result.push(changed);
        }
        if info.next == 0 {
            break;
        }
        let next = info.next as usize;
        if next == 0 || offset + next <= offset {
            break;
        }
        offset += next;
    }
    result
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn coalesce_changed_scope(root: &Path, changed_paths: &[PathBuf]) -> Option<PathBuf> {
    let parents = changed_paths
        .iter()
        .map(|path| path.parent())
        .collect::<Option<Vec<_>>>()?;
    coalesce_scopes(root, &parents)
}

fn coalesce_scopes(root: &Path, scopes: &[&Path]) -> Option<PathBuf> {
    let root_key = path_key(root);
    let root_prefix = format!("{}\\", root_key.trim_end_matches('\\'));
    let first = *scopes.first()?;
    for candidate in first.ancestors() {
        let key = path_key(candidate);
        if key != root_key && !key.starts_with(&root_prefix) {
            continue;
        }
        if scopes.iter().all(|scope| {
            let scope_key = path_key(scope);
            scope_key == key || scope_key.starts_with(&format!("{key}\\"))
        }) {
            return Some(candidate.to_path_buf());
        }
        if key == root_key {
            break;
        }
    }
    None
}

fn scope_key_is_root(scope: &Path, root: &Path) -> bool {
    path_key(scope).eq_ignore_ascii_case(&path_key(root))
}

fn reconcile_watcher_scope(
    database: &Arc<Mutex<Connection>>,
    root_id: i64,
    root_path: &str,
    scope: &Path,
    invalidation: &InvalidationHandler,
) {
    let scope_key = path_key(scope);
    match crate::scanner::run_targeted_refresh(database, root_id, scope) {
        Ok(refresh) => {
            match resolve_dirty(database, root_id, &scope_key, refresh.dirty_scope_watermark) {
                Ok(()) if root_has_dirty_scopes(database, root_id) => {
                    set_monitor_state(
                        database,
                        root_id,
                        root_path,
                        "dirty",
                        Some(
                            "Other filesystem scopes remain unresolved; run a selected-location scan before Atlas records a clean history sample.",
                        ),
                        false,
                    );
                    invalidation(BrowseInvalidation {
                        root_id,
                        scope_path: Some(scope_key),
                        state: "dirty".into(),
                    });
                }
                Ok(()) => {
                    let snapshot = database
                        .lock()
                        .map_err(|_| {
                            "Atlas's local database is temporarily unavailable.".to_string()
                        })
                        .and_then(|db| {
                            crate::storage_history::record_monitor_snapshot(
                                &db,
                                root_id,
                                refresh.scan_id,
                            )
                        });
                    match snapshot {
                        Ok(_) => {
                            record_reconcile(database, root_id);
                            set_monitor_state(
                                database, root_id, root_path, "watching", None, false,
                            );
                            invalidation(BrowseInvalidation {
                                root_id,
                                scope_path: Some(scope_key),
                                state: "refreshed".into(),
                            });
                        }
                        Err(error) => {
                            let _ = mark_dirty(
                                database,
                                root_id,
                                &scope_key,
                                &format!(
                                    "Watcher history could not be recorded after reconciliation: {error}"
                                ),
                            );
                            set_monitor_state(
                                database,
                                root_id,
                                root_path,
                                "dirty",
                                Some(&error),
                                false,
                            );
                            invalidation(BrowseInvalidation {
                                root_id,
                                scope_path: Some(scope_key),
                                state: "dirty".into(),
                            });
                        }
                    }
                }
                Err(error) => {
                    let _ = mark_dirty(database, root_id, &scope_key, &error);
                    set_monitor_state(database, root_id, root_path, "dirty", Some(&error), false);
                    invalidation(BrowseInvalidation {
                        root_id,
                        scope_path: Some(scope_key),
                        state: "dirty".into(),
                    });
                }
            }
        }
        Err(error) => {
            let _ = mark_dirty(database, root_id, &scope_key, &error);
            set_monitor_state(database, root_id, root_path, "dirty", Some(&error), false);
            invalidation(BrowseInvalidation {
                root_id,
                scope_path: Some(scope_key),
                state: "dirty".into(),
            });
        }
    }
}
fn root_is_active(database: &Mutex<Connection>, root_id: i64) -> bool {
    database
        .lock()
        .ok()
        .and_then(|db| {
            db.query_row(
                "SELECT is_active FROM selected_roots WHERE root_id=?1",
                [root_id],
                |r| r.get::<_, bool>(0),
            )
            .ok()
        })
        .unwrap_or(false)
}
fn root_has_no_active_scan(database: &Mutex<Connection>, root_id: i64) -> bool {
    database
        .lock()
        .ok()
        .and_then(|db| {
            db.query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM scan_runs WHERE root_id=?1 AND state='running')",
                [root_id],
                |row| row.get::<_, bool>(0),
            )
            .ok()
        })
        .unwrap_or(false)
}
fn root_has_dirty_scopes(database: &Mutex<Connection>, root_id: i64) -> bool {
    database
        .lock()
        .ok()
        .and_then(|db| {
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty')",
                [root_id],
                |row| row.get::<_, bool>(0),
            )
            .ok()
        })
        .unwrap_or(true)
}
fn root_has_complete_full_scan(database: &Mutex<Connection>, root_id: i64) -> bool {
    database.lock().ok().and_then(|db| db.query_row(
        "SELECT EXISTS(SELECT 1 FROM scan_runs WHERE scan_id=(SELECT scan_id FROM scan_runs WHERE root_id=?1 AND scan_kind='full' ORDER BY scan_id DESC LIMIT 1) AND state='completed' AND coverage_complete=1)",
        [root_id], |row| row.get::<_, bool>(0),
    ).ok()).unwrap_or(false)
}
fn root_has_targeted_failure_since_full_scan(database: &Mutex<Connection>, root_id: i64) -> bool {
    database.lock().ok().and_then(|db| db.query_row(
        "SELECT EXISTS(SELECT 1 FROM scan_runs t WHERE t.root_id=?1 AND t.scan_kind='targeted' AND t.state='failed' AND t.scan_id>(SELECT COALESCE(MAX(f.scan_id),0) FROM scan_runs f WHERE f.root_id=?1 AND f.scan_kind='full'))",
        [root_id], |row| row.get::<_, bool>(0),
    ).ok()).unwrap_or(true)
}
fn operation_echo(database: &Mutex<Connection>, key: &str) -> bool {
    let entries = {
        let Ok(db) = database.lock() else {
            return false;
        };
        let Ok(mut s)=db.prepare("SELECT i.source_path,i.destination_path,i.before_json,i.filesystem_outcome_json,i.filesystem_state,o.operation_kind,o.state FROM operation_items i JOIN operations o ON o.operation_id=i.operation_id WHERE (i.source_path_key=?1 OR i.destination_path_key=?1) AND (o.state='running' OR (i.filesystem_state='succeeded' AND o.finished_at_unix>=unixepoch()-5))")else{return false};
        let Ok(rows) = s.query_map([key], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        }) else {
            return false;
        };
        let Ok(v) = rows.collect::<rusqlite::Result<Vec<_>>>() else {
            return false;
        };
        v
    };
    for (source, destination, before_json, outcome_json, fs_state, kind, op_state) in entries {
        if op_state != "running" && fs_state != "succeeded" {
            continue;
        }
        let Ok(before) =
            serde_json::from_str::<crate::operations::OperationPreviewItem>(&before_json)
        else {
            continue;
        };
        let target = if kind == "delete" {
            source.as_str()
        } else {
            let Some(path) = destination.as_deref() else {
                continue;
            };
            path
        };
        if key == path_key(Path::new(&source)) && !Path::new(&source).exists() {
            return true;
        }
        if key != path_key(Path::new(target)) || !Path::new(target).exists() {
            continue;
        }
        let expected = outcome_json
            .and_then(|text| serde_json::from_str::<crate::operations::VerifiedOutcome>(&text).ok())
            .and_then(|outcome| outcome.actual_metadata)
            .unwrap_or(before.metadata.clone());
        let root = {
            let Ok(db) = database.lock() else {
                continue;
            };
            db.query_row("SELECT canonical_path FROM selected_roots WHERE is_active=1 AND (?1=path_key OR substr(?1,1,length(path_key)+1)=path_key||'\\') ORDER BY length(path_key) DESC LIMIT 1",[key],|r|r.get::<_,String>(0)).ok()
        };
        let Some(root) = root else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(target) else {
            continue;
        };
        let Ok(actual) = crate::scanner::metadata_for_path(
            Path::new(target),
            &meta,
            Path::new(&root),
            meta.is_dir(),
        ) else {
            continue;
        };
        if fs_state == "pending" && op_state == "running" && !Path::new(&source).exists() {
            let identity = before
                .metadata
                .file_id
                .as_ref()
                .zip(actual.file_id.as_ref())
                .is_some_and(|(a, b)| a == b)
                && before
                    .metadata
                    .volume_id
                    .as_ref()
                    .zip(actual.volume_id.as_ref())
                    .is_some_and(|(a, b)| a == b);
            let stable = before.metadata.entry_kind == actual.entry_kind
                && before.metadata.size_bytes == actual.size_bytes
                && before.metadata.created_at_ns == actual.created_at_ns
                && before.metadata.modified_at_ns == actual.modified_at_ns;
            if identity || stable {
                return true;
            }
        }
        if same_metadata(&expected, &actual) {
            return true;
        }
    }
    false
}
fn same_metadata(
    a: &crate::repository::EntryMetadata,
    b: &crate::repository::EntryMetadata,
) -> bool {
    a.path_key == b.path_key
        && a.entry_kind == b.entry_kind
        && a.size_bytes == b.size_bytes
        && a.created_at_ns == b.created_at_ns
        && a.modified_at_ns == b.modified_at_ns
        && a.attributes == b.attributes
        && a.volume_id == b.volume_id
        && a.file_id == b.file_id
}
fn mark_dirty(
    database: &Mutex<Connection>,
    root_id: i64,
    key: &str,
    reason: &str,
) -> Result<(), String> {
    let mut db = database.lock().map_err(|_| {
        "Atlas could not persist the watcher dirty state: database is unavailable.".to_string()
    })?;
    let tx = db
        .transaction()
        .map_err(|_| "Atlas could not start a durable watcher dirty-state update.".to_string())?;
    tx.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason)
         SELECT ?1,?2,?3 WHERE NOT EXISTS(
           SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND path_key=?2 AND state='dirty'
         )",
        params![root_id, key, reason],
    )
    .map_err(|_| "Atlas could not save the watcher dirty scope.".to_string())?;
    tx.execute(
        "UPDATE directory_usage_state SET state='dirty',source_scan_id=NULL,updated_at_unix=unixepoch() WHERE root_id=?1",
        [root_id],
    )
    .map_err(|_| "Atlas could not invalidate cached folder totals after a watcher event.".to_string())?;
    tx.commit()
        .map_err(|_| "Atlas could not commit the watcher dirty scope.".to_string())
}

fn mark_notification_loss(
    database: &Mutex<Connection>,
    root_id: i64,
    root_path: &str,
    candidate_scope: Option<&str>,
    reason: &str,
    invalidation: &InvalidationHandler,
) {
    let root_key = path_key(Path::new(root_path));
    let safe_scope = candidate_scope.filter(|scope| {
        scope.eq_ignore_ascii_case(root_path)
            || crate::scope::is_strict_descendant(root_path, scope)
    });
    let key = safe_scope
        .map(|scope| path_key(Path::new(scope)))
        .unwrap_or(root_key);
    let scope_path = safe_scope.map(str::to_string);
    if let Err(error) = mark_dirty(database, root_id, &key, reason) {
        set_monitor_state(database, root_id, root_path, "dirty", Some(&error), true);
    } else {
        set_monitor_state(database, root_id, root_path, "dirty", Some(reason), true);
    }
    invalidation(BrowseInvalidation {
        root_id,
        scope_path,
        state: "dirty".into(),
    });
}
pub(crate) fn resolve_dirty(
    database: &Mutex<Connection>,
    root_id: i64,
    key: &str,
    watermark: i64,
) -> Result<(), String> {
    let mut db = database.lock().map_err(|_| {
        "Atlas could not resolve the watcher dirty scope: database is unavailable.".to_string()
    })?;
    resolve_dirty_connection(&mut db, root_id, key, watermark)
}

pub(crate) fn resolve_dirty_connection(
    db: &mut Connection,
    root_id: i64,
    key: &str,
    watermark: i64,
) -> Result<(), String> {
    let tx = db
        .transaction()
        .map_err(|_| "Atlas could not start watcher dirty-scope reconciliation.".to_string())?;
    tx.execute(
        "UPDATE index_dirty_scopes SET state='resolved',resolved_at_unix=unixepoch()
         WHERE root_id=?1 AND state='dirty' AND dirty_scope_id<=?3
           AND (path_key=?2 OR substr(path_key,1,length(?2)+1)=?2||'\\')",
        params![root_id, key, watermark],
    )
    .map_err(|_| "Atlas could not resolve the watcher dirty scope.".to_string())?;
    let still_dirty: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty')",
            [root_id],
            |row| row.get(0),
        )
        .map_err(|_| "Atlas could not verify watcher reconciliation status.".to_string())?;
    if !still_dirty {
        tx.execute(
            "UPDATE directory_usage_state SET state='ready',updated_at_unix=unixepoch() WHERE root_id=?1 AND baseline_valid=1",
            [root_id],
        )
        .map_err(|_| "Atlas could not publish reconciled folder totals.".to_string())?;
    } else {
        tx.execute(
            "UPDATE directory_usage_state SET state='dirty',source_scan_id=NULL,updated_at_unix=unixepoch() WHERE root_id=?1",
            [root_id],
        )
        .map_err(|_| "Atlas could not keep folder totals marked dirty.".to_string())?;
    }
    tx.commit()
        .map_err(|_| "Atlas could not commit watcher dirty-scope reconciliation.".to_string())
}
fn record_reconcile(database: &Mutex<Connection>, root_id: i64) {
    if let Ok(db) = database.lock() {
        let _ = db.execute(
            "UPDATE monitor_roots SET last_reconcile_at_unix=unixepoch() WHERE root_id=?1",
            [root_id],
        );
    }
}
pub fn complete_full_scan_and_record_snapshot(
    connection: &mut Connection,
    root_id: i64,
    scan_id: i64,
) -> Result<(), String> {
    let tx = connection
        .transaction()
        .map_err(|_| "Atlas could not begin full-scan reconciliation.".to_string())?;
    let (kind, state, coverage, watermark): (String, String, bool, i64) = tx
        .query_row(
            "SELECT scan_kind,state,coverage_complete,dirty_scope_watermark FROM scan_runs WHERE root_id=?1 AND scan_id=?2",
            params![root_id, scan_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|_| "Atlas could not verify completed full-scan coverage.".to_string())?;
    if kind != "full" || state != "completed" || !coverage {
        return Err("Only a successfully completed full selected-location scan can resolve root dirty state.".into());
    }
    tx.execute(
        "UPDATE index_dirty_scopes SET state='resolved',resolved_at_unix=unixepoch()
         WHERE root_id=?1 AND state='dirty' AND dirty_scope_id<=?2",
        params![root_id, watermark],
    )
    .map_err(|_| "Atlas could not resolve dirty scopes covered by the full scan.".to_string())?;
    let unresolved: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty')",
            [root_id],
            |row| row.get(0),
        )
        .map_err(|_| "Atlas could not verify remaining dirty scopes.".to_string())?;
    if unresolved {
        tx.execute(
            "UPDATE directory_usage_state SET state='dirty',source_scan_id=NULL,updated_at_unix=unixepoch() WHERE root_id=?1",
            [root_id],
        )
        .map_err(|_| "Atlas could not keep folder totals marked dirty.".to_string())?;
        tx.execute(
            "UPDATE monitor_roots SET state='dirty',error_summary='Changes were observed while the scan was running; run another full selected-location scan.',updated_at_unix=unixepoch() WHERE root_id=?1",
            [root_id],
        )
        .map_err(|_| "Atlas could not preserve monitor dirty status.".to_string())?;
    } else {
        tx.execute(
            "UPDATE directory_usage_state SET state='ready',updated_at_unix=unixepoch() WHERE root_id=?1 AND baseline_valid=1",
            [root_id],
        )
        .map_err(|_| "Atlas could not publish reconciled folder totals.".to_string())?;
        tx.execute(
            "UPDATE monitor_roots SET state='watching',error_summary=NULL,last_reconcile_at_unix=unixepoch(),updated_at_unix=unixepoch() WHERE root_id=?1",
            [root_id],
        )
        .map_err(|_| "Atlas could not publish clean monitor status.".to_string())?;
    }
    crate::storage_history::record_scan_snapshot(&tx, root_id, scan_id)?;
    tx.commit().map_err(|_| {
        "Atlas could not atomically save scan coverage and storage history.".to_string()
    })
}

pub fn mark_full_scan_incomplete(
    connection: &mut Connection,
    root_id: i64,
    scan_id: i64,
    reason: &str,
) -> Result<(), String> {
    let root_path: Option<String> = connection
        .query_row(
            "SELECT path_key FROM selected_roots WHERE root_id=?1",
            [root_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let tx = connection
        .transaction()
        .map_err(|_| "Atlas could not persist incomplete scan coverage.".to_string())?;
    if let Some(path_key) = root_path {
        tx.execute(
            "INSERT INTO index_dirty_scopes(root_id,path_key,reason) SELECT ?1,?2,?3 WHERE NOT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND path_key=?2 AND state='dirty')",
            params![root_id, path_key, reason],
        )
        .map_err(|_| "Atlas could not persist the incomplete scan dirty scope.".to_string())?;
    }
    tx.execute(
        "UPDATE directory_usage_state SET state='dirty',source_scan_id=NULL,updated_at_unix=unixepoch() WHERE root_id=?1",
        [root_id],
    )
    .map_err(|_| "Atlas could not invalidate folder totals after an incomplete scan.".to_string())?;
    tx.execute(
        "UPDATE monitor_roots SET state='dirty',error_summary=?2,updated_at_unix=unixepoch() WHERE root_id=?1",
        params![root_id, reason],
    )
    .map_err(|_| "Atlas could not mark monitoring dirty after an incomplete scan.".to_string())?;
    crate::storage_history::record_scan_snapshot(&tx, root_id, scan_id)?;
    tx.commit()
        .map_err(|_| "Atlas could not persist incomplete scan coverage.".to_string())
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use crate::migrations;

    fn fixture() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        migrations::migrate(&mut db).unwrap();
        db.execute("INSERT INTO selected_roots(canonical_path,path_key) VALUES('C:\\fixture','c:\\fixture')", []).unwrap();
        db.execute(
            "INSERT INTO directory_usage_state(root_id,state,baseline_valid) VALUES(1,'ready',1)",
            [],
        )
        .unwrap();
        db
    }

    #[test]
    fn watcher_burst_coalescing_uses_the_narrowest_common_selected_subtree() {
        let root = Path::new(r"C:\AtlasRoot");
        let paths = vec![
            PathBuf::from(r"C:\AtlasRoot\Course\Week1\a.txt"),
            PathBuf::from(r"C:\AtlasRoot\Course\Week2\b.txt"),
            PathBuf::from(r"C:\AtlasRoot\Course\Week2\c.txt"),
        ];
        assert_eq!(
            coalesce_changed_scope(root, &paths).unwrap(),
            PathBuf::from(r"C:\AtlasRoot\Course")
        );
        let accumulated = coalesce_scopes(
            root,
            &[
                Path::new(r"C:\AtlasRoot\Course\Week1"),
                Path::new(r"C:\AtlasRoot\Course\Week2"),
            ],
        )
        .unwrap();
        assert_eq!(accumulated, PathBuf::from(r"C:\AtlasRoot\Course"));
        let root_wide = vec![
            PathBuf::from(r"C:\AtlasRoot\one.txt"),
            PathBuf::from(r"C:\AtlasRoot\two.txt"),
        ];
        assert_eq!(coalesce_changed_scope(root, &root_wide).unwrap(), root);
        let outside = vec![PathBuf::from(r"D:\Outside\file.txt")];
        assert!(coalesce_changed_scope(root, &outside).is_none());
    }

    #[test]
    fn watcher_dirty_scope_and_aggregate_invalidation_are_persisted() {
        let database = Mutex::new(fixture());
        mark_dirty(&database, 1, "c:\\fixture\\nested", "test event loss").unwrap();
        let db = database.lock().unwrap();
        let dirty: (String, String) = db
            .query_row(
                "SELECT path_key,reason FROM index_dirty_scopes WHERE root_id=1 AND state='dirty'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            dirty,
            ("c:\\fixture\\nested".into(), "test event loss".into())
        );
        let state: String = db
            .query_row(
                "SELECT state FROM directory_usage_state WHERE root_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "dirty");
    }

    #[test]
    fn scoped_reconciliation_resolves_only_covered_pre_scan_dirty_scopes() {
        let database = Mutex::new(fixture());
        {
            let db = database.lock().unwrap();
            db.execute("INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture','monitoring gap')", []).unwrap();
            db.execute("INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture\\nested\\before','before refresh')", []).unwrap();
        }
        let watermark: i64 = database.lock().unwrap().query_row(
            "SELECT MAX(dirty_scope_id) FROM index_dirty_scopes WHERE root_id=1 AND state='dirty'",
            [],
            |row| row.get(0),
        ).unwrap();
        database.lock().unwrap().execute(
            "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture\\nested\\during','watcher event during refresh')",
            [],
        ).unwrap();

        resolve_dirty(&database, 1, "c:\\fixture\\nested", watermark).unwrap();
        let db = database.lock().unwrap();
        let dirty: Vec<String> = db.prepare(
            "SELECT path_key FROM index_dirty_scopes WHERE root_id=1 AND state='dirty' ORDER BY dirty_scope_id",
        ).unwrap().query_map([], |row| row.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        assert_eq!(
            dirty,
            vec!["c:\\fixture", "c:\\fixture\\nested\\during"],
            "the root gap and events newer than the refresh boundary must remain unresolved"
        );
        let before: String = db.query_row(
            "SELECT state FROM index_dirty_scopes WHERE root_id=1 AND path_key='c:\\fixture\\nested\\before'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(before, "resolved");
    }

    #[test]
    fn full_scan_resolves_only_dirty_scopes_that_precede_its_watermark_and_snapshot_is_idempotent()
    {
        let mut db = fixture();
        db.execute("INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture','before scan')", []).unwrap();
        db.execute("INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind,dirty_scope_watermark) VALUES(1,'completed',1,'full',1)", []).unwrap();
        db.execute("INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture\\new','during scan')", []).unwrap();
        complete_full_scan_and_record_snapshot(&mut db, 1, 1).unwrap();
        let remaining: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM index_dirty_scopes WHERE root_id=1 AND state='dirty'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining, 1);
        let state: String = db
            .query_row(
                "SELECT state FROM directory_usage_state WHERE root_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "dirty");
        complete_full_scan_and_record_snapshot(&mut db, 1, 1).unwrap();
        let roots: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM storage_snapshots WHERE root_id=1 AND source_scan_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let aggregate: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM storage_snapshots WHERE root_id IS NULL AND source_scan_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!((roots, aggregate), (1, 1));
        let coverage: String = db
            .query_row(
                "SELECT coverage_state FROM storage_snapshots WHERE root_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(coverage, "dirty");
    }

    #[test]
    fn incomplete_scan_persists_root_dirty_state() {
        let mut db = fixture();
        db.execute("INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind) VALUES(1,'cancelled',0,'full')", []).unwrap();
        mark_full_scan_incomplete(&mut db, 1, 1, "scan cancelled").unwrap();
        let dirty: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=1 AND state='dirty')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(dirty);
        let state: String = db
            .query_row(
                "SELECT state FROM directory_usage_state WHERE root_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "dirty");
        let coverage: String = db
            .query_row(
                "SELECT coverage_state FROM storage_snapshots WHERE root_id=1 AND source_scan_id=1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(coverage, "dirty");
    }

    #[cfg(windows)]
    #[test]
    fn failed_restart_keeps_missing_selected_root_dirty() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("atlas-restart-fixture-{unique}"));
        std::fs::create_dir_all(&root).unwrap();
        let selected = crate::scope::validate_selected_directory(root.to_str().unwrap()).unwrap();
        let connection = fixture();
        connection
            .execute(
                "UPDATE selected_roots SET canonical_path=?1,path_key=?2 WHERE root_id=1",
                params![selected.canonical_path, selected.path_key],
            )
            .unwrap();
        std::fs::remove_dir(&root).unwrap();
        let database = Arc::new(Mutex::new(connection));
        let tasks = MonitorTasks::default();
        assert!(
            tasks
                .restart_root(database.clone(), 1, Arc::new(|_| {}))
                .is_err()
        );
        let dirty: bool = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=1 AND state='dirty')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            dirty,
            "failed restart must leave the selected root marked dirty"
        );
        assert_eq!(tasks.0.lock().unwrap().len(), 0);
    }
}

fn set_monitor_state(
    database: &Mutex<Connection>,
    root_id: i64,
    path: &str,
    state: &str,
    error: Option<&str>,
    event: bool,
) {
    if let Ok(db) = database.lock() {
        let dirty: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty')",[root_id],|r|r.get(0)).unwrap_or(true);
        let prior_error: Option<String> = db
            .query_row(
                "SELECT error_summary FROM monitor_roots WHERE root_id=?1",
                [root_id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .flatten();
        let effective_state = if state == "watching" && dirty {
            "dirty"
        } else {
            state
        };
        let effective_error = if state == "watching" && dirty {
            prior_error.as_deref().or(error).or(Some("The index may be stale from downtime or an unreconciled event; run a selected-location scan."))
        } else {
            error
        };
        let _=db.execute("INSERT INTO monitor_roots(root_id,root_path,state,last_event_at_unix,error_summary) VALUES(?1,?2,?3,CASE WHEN ?5 THEN unixepoch() ELSE NULL END,?4) ON CONFLICT(root_id) DO UPDATE SET root_path=excluded.root_path,state=excluded.state,last_event_at_unix=CASE WHEN ?5 THEN unixepoch() ELSE monitor_roots.last_event_at_unix END,error_summary=excluded.error_summary,updated_at_unix=unixepoch()",params![root_id,path,effective_state,effective_error,event]);
    }
}

#[cfg(not(windows))]
pub fn start_all(
    _: &MonitorTasks,
    _: Arc<Mutex<Connection>>,
    _: InvalidationHandler,
) -> Result<(), String> {
    Ok(())
}
#[cfg(windows)]
pub fn start_all(
    tasks: &MonitorTasks,
    database: Arc<Mutex<Connection>>,
    invalidation: InvalidationHandler,
) -> Result<(), String> {
    let selected = {
        let connection = database
            .lock()
            .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
        crate::repository::list_selected_roots(&connection)
            .map_err(|_| "Atlas could not read selected locations.".to_string())?
    };
    for root in selected.into_iter().filter(|r| r.is_active) {
        // Watcher notifications are not durable across application downtime. Require a full
        // selected-root scan before reporting the index clean after every restart.
        let path_key = path_key(Path::new(&root.canonical_path));
        mark_dirty(
            &database,
            root.root_id,
            &path_key,
            "Atlas restarted and watcher events may have been missed; run a full selected-location scan.",
        )?;
        invalidation(BrowseInvalidation {
            root_id: root.root_id,
            scope_path: None,
            state: "dirty".into(),
        });
        tasks.start_root(
            root.root_id,
            root.canonical_path,
            database.clone(),
            invalidation.clone(),
        )?;
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{migrations, repository};
    use std::{
        fs,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn startup_downtime_reconciliation_and_watcher_refresh_use_disposable_fixture_only() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("atlas-monitor-fixture-{unique}"));
        fs::create_dir_all(&root).unwrap();
        let mut connection = Connection::open_in_memory().unwrap();
        migrations::migrate(&mut connection).unwrap();
        let selected = crate::scope::validate_selected_directory(root.to_str().unwrap()).unwrap();
        let root_record = repository::add_selected_root(
            &mut connection,
            &selected.canonical_path,
            &selected.path_key,
        )
        .unwrap();
        let watched = root.join("watched");
        fs::create_dir_all(&watched).unwrap();
        let database = Arc::new(Mutex::new(connection));
        let initial_scan =
            repository::begin_scan(&mut database.lock().unwrap(), root_record.root_id).unwrap();
        crate::scanner::run_scan(
            &database,
            initial_scan,
            &root,
            &[],
            &std::sync::atomic::AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        let tasks = MonitorTasks::default();
        start_all(&tasks, database.clone(), Arc::new(|_| {})).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        let scan_count: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM scan_runs WHERE root_id=?1",
                [root_record.root_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            scan_count, 1,
            "monitor startup must not trigger a root-wide scan"
        );
        let dirty_scope: bool = database.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty')",
            [root_record.root_id],
            |row| row.get(0),
        ).unwrap();
        assert!(
            dirty_scope,
            "downtime stays visibly dirty until explicit reconciliation"
        );
        tasks.stop_root(root_record.root_id);
        for _ in 0..40 {
            if database
                .lock()
                .unwrap()
                .query_row(
                    "SELECT state='stopped' FROM monitor_roots WHERE root_id=?1",
                    [root_record.root_id],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(database);
        let _ = fs::remove_dir_all(root);
    }
}
