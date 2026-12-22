use std::{
    ffi::c_void,
    mem::size_of,
    path::Path,
    ptr,
    sync::{
        Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;
use walkdir::{DirEntry, WalkDir};

use crate::{
    repository::{self, EntryKind, EntryMetadata, ScanOutcome, ScanProgress, UpsertCounts},
    scope::is_strict_descendant,
};

const WRITE_BATCH_SIZE: usize = 512;

#[derive(Debug, Clone)]
pub struct ScanProgressSnapshot {
    pub progress: ScanProgress,
    pub changes: UpsertCounts,
    pub state: &'static str,
    pub phase: &'static str,
    pub elapsed_seconds: u64,
    pub progress_updated_at_unix: i64,
}

#[derive(Debug, Clone)]
pub struct ScanSummary {
    pub progress: ScanProgress,
    pub changes: UpsertCounts,
    pub missing: u64,
    pub outcome: ScanOutcome,
    pub error_summary: Option<String>,
}

pub fn run_scan(
    connection: &Mutex<Connection>,
    scan_id: i64,
    root_path: &Path,
    exclusions: &[String],
    cancelled: &AtomicBool,
    mut report: impl FnMut(ScanProgressSnapshot),
) -> Result<ScanSummary, String> {
    let root_path = root_path
        .canonicalize()
        .map_err(|_| "Atlas could not access the selected folder.".to_string())?;
    let exclusion_keys = exclusions
        .iter()
        .map(|path| path_key(Path::new(path)))
        .collect::<Vec<_>>();
    let walker = WalkDir::new(&root_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !is_excluded(entry.path(), &exclusion_keys));
    let started = Instant::now();
    let mut last_progress_write = Instant::now();

    let mut progress = ScanProgress::default();
    let mut changes = UpsertCounts::default();
    let mut batch = Vec::with_capacity(WRITE_BATCH_SIZE);
    let mut outcome = ScanOutcome::Complete;
    let mut error_summary = None;

    let mut walker = walker;
    loop {
        if cancelled.load(Ordering::Acquire) {
            outcome = ScanOutcome::Cancelled;
            break;
        }
        let Some(next) = walker.next() else {
            break;
        };

        let entry = match next {
            Ok(entry) => entry,
            Err(error) => {
                progress.entries_skipped += 1;
                outcome = ScanOutcome::Partial;
                if error_summary.is_none() {
                    error_summary = Some(format!("A folder or item could not be read: {error}"));
                }
                if error
                    .io_error()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                {
                    progress.access_errors += 1;
                }
                if let Err(error) = publish_progress_if_due(
                    connection,
                    scan_id,
                    progress,
                    changes,
                    &started,
                    &mut last_progress_write,
                    &mut report,
                ) {
                    outcome = ScanOutcome::Failed;
                    error_summary = Some(error);
                    break;
                }
                continue;
            }
        };

        let file_type = entry.file_type();
        if file_type.is_dir() {
            progress.directories_discovered += 1;
        }
        if file_type.is_symlink() {
            progress.entries_skipped += 1;
            outcome = ScanOutcome::Partial;
            if error_summary.is_none() {
                error_summary = Some("A symbolic link or reparse point was skipped to keep scanning within the selected scope.".to_string());
            }
            if let Err(error) = publish_progress_if_due(
                connection,
                scan_id,
                progress,
                changes,
                &started,
                &mut last_progress_write,
                &mut report,
            ) {
                outcome = ScanOutcome::Failed;
                error_summary = Some(error);
                break;
            }
            continue;
        }

        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                progress.entries_skipped += 1;
                if error
                    .io_error()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
                {
                    progress.access_errors += 1;
                }
                outcome = ScanOutcome::Partial;
                if error_summary.is_none() {
                    error_summary = Some(format!("An item's metadata could not be read: {error}"));
                }
                if let Err(error) = publish_progress_if_due(
                    connection,
                    scan_id,
                    progress,
                    changes,
                    &started,
                    &mut last_progress_write,
                    &mut report,
                ) {
                    outcome = ScanOutcome::Failed;
                    error_summary = Some(error);
                    break;
                }
                continue;
            }
        };

        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                progress.entries_skipped += 1;
                outcome = ScanOutcome::Partial;
                if error_summary.is_none() {
                    error_summary = Some(
                        "A reparse point was skipped to keep scanning within the selected scope."
                            .to_string(),
                    );
                }
                if let Err(error) = publish_progress_if_due(
                    connection,
                    scan_id,
                    progress,
                    changes,
                    &started,
                    &mut last_progress_write,
                    &mut report,
                ) {
                    outcome = ScanOutcome::Failed;
                    error_summary = Some(error);
                    break;
                }
                continue;
            }
        }

        let is_directory = file_type.is_dir();
        if is_directory {
            progress.directories_visited += 1;
        } else {
            progress.files_visited += 1;
        }

        match entry_metadata(&entry, &metadata, &root_path, is_directory) {
            Ok(record) => batch.push(record),
            Err(error) => {
                progress.entries_skipped += 1;
                outcome = ScanOutcome::Partial;
                if error_summary.is_none() {
                    error_summary = Some(error);
                }
                if let Err(error) = publish_progress_if_due(
                    connection,
                    scan_id,
                    progress,
                    changes,
                    &started,
                    &mut last_progress_write,
                    &mut report,
                ) {
                    outcome = ScanOutcome::Failed;
                    error_summary = Some(error);
                    break;
                }
            }
        }

        if batch.len() >= WRITE_BATCH_SIZE {
            match flush_batch(
                connection,
                scan_id,
                &mut batch,
                &mut progress,
                &mut changes,
                Some(cancelled),
            ) {
                Ok(true) => {}
                Ok(false) => {
                    outcome = ScanOutcome::Cancelled;
                    batch.clear();
                    break;
                }
                Err(error) => {
                    outcome = ScanOutcome::Failed;
                    error_summary = Some(error);
                    break;
                }
            }
            report(ScanProgressSnapshot {
                progress,
                changes,
                state: "running",
                phase: "enumerating",
                elapsed_seconds: started.elapsed().as_secs(),
                progress_updated_at_unix: unix_now(),
            });
            last_progress_write = Instant::now();
        } else if let Err(error) = publish_progress_if_due(
            connection,
            scan_id,
            progress,
            changes,
            &started,
            &mut last_progress_write,
            &mut report,
        ) {
            outcome = ScanOutcome::Failed;
            error_summary = Some(error);
            break;
        }
    }

    if cancelled.load(Ordering::Acquire) && outcome != ScanOutcome::Failed {
        outcome = ScanOutcome::Cancelled;
    }
    if !batch.is_empty() && outcome != ScanOutcome::Cancelled {
        if let Err(error) = flush_batch(
            connection,
            scan_id,
            &mut batch,
            &mut progress,
            &mut changes,
            None,
        ) {
            outcome = ScanOutcome::Failed;
            error_summary = Some(error);
        }
    }

    let missing = {
        let mut database = connection
            .lock()
            .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
        repository::finish_scan(
            &mut database,
            scan_id,
            outcome,
            progress,
            error_summary.as_deref(),
        )
        .map_err(|_| {
            "Atlas could not safely finish this scan; existing entries were preserved.".to_string()
        })?
    };

    report(ScanProgressSnapshot {
        progress,
        changes,
        state: outcome.as_str(),
        phase: "complete",
        elapsed_seconds: started.elapsed().as_secs(),
        progress_updated_at_unix: unix_now(),
    });

    Ok(ScanSummary {
        progress,
        changes,
        missing,
        outcome,
        error_summary,
    })
}

fn publish_progress_if_due(
    connection: &Mutex<Connection>,
    scan_id: i64,
    progress: ScanProgress,
    changes: UpsertCounts,
    started: &Instant,
    last_progress_write: &mut Instant,
    report: &mut impl FnMut(ScanProgressSnapshot),
) -> Result<(), String> {
    if last_progress_write.elapsed() < Duration::from_secs(1) {
        return Ok(());
    }
    let database = connection
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
    repository::update_scan_progress(&database, scan_id, progress)
        .map_err(|_| "Atlas could not save scan progress.".to_string())?;
    report(ScanProgressSnapshot {
        progress,
        changes,
        state: "running",
        phase: "enumerating",
        elapsed_seconds: started.elapsed().as_secs(),
        progress_updated_at_unix: unix_now(),
    });
    *last_progress_write = Instant::now();
    Ok(())
}

fn flush_batch(
    connection: &Mutex<Connection>,
    scan_id: i64,
    batch: &mut Vec<EntryMetadata>,
    progress: &mut ScanProgress,
    aggregate: &mut UpsertCounts,
    cancelled: Option<&AtomicBool>,
) -> Result<bool, String> {
    if batch.is_empty() {
        return Ok(true);
    }
    let mut database = connection
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
    let counts = if let Some(cancelled) = cancelled {
        let Some(counts) =
            repository::upsert_entries_cancellable(&mut database, scan_id, batch, cancelled)
                .map_err(|_| "Atlas could not save a batch of file metadata.".to_string())?
        else {
            return Ok(false);
        };
        counts
    } else {
        repository::upsert_entries(&mut database, scan_id, batch)
            .map_err(|_| "Atlas could not save a batch of file metadata.".to_string())?
    };
    aggregate.added += counts.added;
    aggregate.modified += counts.modified;
    aggregate.unchanged += counts.unchanged;
    aggregate.moved += counts.moved;
    batch.clear();
    repository::update_scan_progress(&database, scan_id, *progress)
        .map_err(|_| "Atlas could not save scan progress.".to_string())?;
    Ok(true)
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn entry_metadata(
    entry: &DirEntry,
    metadata: &std::fs::Metadata,
    root_path: &Path,
    is_directory: bool,
) -> Result<EntryMetadata, String> {
    metadata_for_path(entry.path(), metadata, root_path, is_directory)
}

/// Reconciles one bounded watcher-selected directory subtree. The run remains partial at the
/// selected-root level, so consumers never mistake a local refresh for full-root coverage.
pub fn run_targeted_refresh(
    connection: &Mutex<Connection>,
    root_id: i64,
    requested_path: &Path,
) -> Result<TargetedRefreshResult, String> {
    run_targeted_refresh_controlled(connection, root_id, requested_path, None)
}

/// Operation previews use a deadline and cancellation token so a stale-scope refresh cannot
/// leave the review dialog waiting indefinitely. Failed/cancelled scans retain dirty scopes.
pub fn run_targeted_refresh_bounded(
    connection: &Mutex<Connection>,
    root_id: i64,
    requested_path: &Path,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<TargetedRefreshResult, String> {
    run_targeted_refresh_controlled(
        connection,
        root_id,
        requested_path,
        Some((cancelled, Instant::now() + timeout)),
    )
}

fn run_targeted_refresh_controlled(
    connection: &Mutex<Connection>,
    root_id: i64,
    requested_path: &Path,
    control: Option<(&AtomicBool, Instant)>,
) -> Result<TargetedRefreshResult, String> {
    let refresh_started = Instant::now();
    const TARGET_LIMIT: usize = 10_000;
    let (root_path, exclusions, scan_id, scope_key, dirty_scope_watermark) = {
        let lock_started = Instant::now();
        let mut db = lock_targeted_connection(connection, control)?;
        crate::perf_trace(
            "operation_preview.reconcile_database_lock",
            lock_started,
            serde_json::json!({
                "rootId": root_id,
                "scope": requested_path.to_string_lossy()
            }),
        );
        let root = repository::list_selected_roots(&db)
            .map_err(|_| "Atlas could not read the selected location.".to_string())?
            .into_iter()
            .find(|r| r.root_id == root_id && r.is_active)
            .ok_or_else(|| "The monitored selected location is no longer active.".to_string())?;
        let exclusions = repository::list_exclusions(&db, root_id)
            .map_err(|_| "Atlas could not read selected-location exclusions.".to_string())?
            .into_iter()
            .map(|x| x.canonical_path)
            .collect::<Vec<_>>();
        let scope=requested_path.canonicalize().map_err(|_|"The changed folder is missing or inaccessible; selected-root reconciliation is required.".to_string())?;
        let display_scope = display_path(&scope);
        let in_root = display_scope.eq_ignore_ascii_case(&root.canonical_path)
            || is_strict_descendant(&root.canonical_path, &display_scope);
        if !in_root {
            return Err("The changed folder resolved outside the selected location.".into());
        }
        for exclusion in &exclusions {
            if display_scope.eq_ignore_ascii_case(exclusion)
                || is_strict_descendant(exclusion, &display_scope)
            {
                return Err("The changed folder is excluded from indexing.".into());
            }
        }
        let metadata = std::fs::symlink_metadata(&scope)
            .map_err(|_| "The changed folder is inaccessible.".to_string())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() || is_reparse(&metadata) {
            return Err(
                "Targeted refresh requires a normal folder inside the selected location.".into(),
            );
        }
        let scope_key = path_key(&scope);
        let scan_id =
            repository::begin_targeted_scan(&mut db, root_id, &scope_key).map_err(|_| {
                "A scan or file operation is active for this selected location.".to_string()
            })?;
        let dirty_scope_watermark = db
            .query_row(
                "SELECT dirty_scope_watermark FROM scan_runs WHERE scan_id=?1",
                [scan_id],
                |row| row.get(0),
            )
            .map_err(|_| "Atlas could not read the reconciliation boundary.".to_string())?;
        (
            root.canonical_path,
            exclusions,
            scan_id,
            scope_key,
            dirty_scope_watermark,
        )
    };
    let mut progress = ScanProgress::default();
    let result = (|| {
        let root = Path::new(&root_path).canonicalize().map_err(|_| {
            "The selected location is inaccessible during targeted refresh.".to_string()
        })?;
        let scope = requested_path
            .canonicalize()
            .map_err(|_| "The changed folder disappeared before refresh.".to_string())?;
        let exclusion_keys = exclusions
            .iter()
            .map(|p| path_key(Path::new(p)))
            .collect::<Vec<_>>();
        let mut batch = Vec::with_capacity(WRITE_BATCH_SIZE);
        let mut count = 0usize;
        let enumeration_started = Instant::now();
        let mut metadata_elapsed = Duration::ZERO;
        let mut walker = WalkDir::new(&scope)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| !is_excluded(entry.path(), &exclusion_keys));
        loop {
            check_refresh_control(control)?;
            let walk_started = Instant::now();
            let Some(next) = walker.next() else { break };
            let walk_elapsed = walk_started.elapsed();
            let entry=next.map_err(|_|"A changed subtree could not be completely enumerated; no stale entries were removed.".to_string())?;
            if walk_elapsed >= Duration::from_millis(500) {
                crate::perf_trace(
                    "operation_preview.reconcile_slow_enumeration_step",
                    walk_started,
                    serde_json::json!({
                        "rootId": root_id,
                        "scope": scope.to_string_lossy(),
                        "entryPath": entry.path().to_string_lossy()
                    }),
                );
            }
            let metadata_started = Instant::now();
            let metadata=std::fs::symlink_metadata(entry.path()).map_err(|_|"A changed subtree item disappeared during refresh; no stale entries were removed.".to_string())?;
            if metadata.file_type().is_symlink() || is_reparse(&metadata) {
                return Err("A changed subtree contains a link or reparse point; no stale entries were removed.".into());
            }
            let item = metadata_for_path(entry.path(), &metadata, &root, metadata.is_dir())?;
            let item_metadata_elapsed = metadata_started.elapsed();
            metadata_elapsed += item_metadata_elapsed;
            if item_metadata_elapsed >= Duration::from_millis(500) {
                crate::perf_trace(
                    "operation_preview.reconcile_slow_metadata",
                    metadata_started,
                    serde_json::json!({
                        "rootId": root_id,
                        "scope": scope.to_string_lossy(),
                        "entryPath": entry.path().to_string_lossy()
                    }),
                );
            }
            if item.entry_kind == EntryKind::Directory {
                progress.directories_discovered += 1;
            }
            if item.entry_kind == EntryKind::Directory {
                progress.directories_visited += 1;
            } else {
                progress.files_visited += 1;
            }
            count += 1;
            if count > TARGET_LIMIT {
                return Err("The changed subtree exceeded the targeted-refresh safety limit; run a selected-root scan.".into());
            }
            batch.push(item);
            if batch.len() >= WRITE_BATCH_SIZE {
                check_refresh_control(control)?;
                let db_lock_started = Instant::now();
                let mut db = lock_targeted_connection(connection, control)?;
                let db_lock_ms = db_lock_started.elapsed().as_secs_f64() * 1000.0;
                let db_update_started = Instant::now();
                repository::upsert_entries(&mut db, scan_id, &batch)
                    .map_err(|_| "Atlas could not update the changed subtree index.".to_string())?;
                crate::perf_trace(
                    "operation_preview.reconcile_database_batch",
                    db_update_started,
                    serde_json::json!({
                        "rootId": root_id,
                        "scope": scope.to_string_lossy(),
                        "batchEntries": batch.len(),
                        "lockWaitMs": db_lock_ms
                    }),
                );
                batch.clear();
                repository::update_scan_progress(&db, scan_id, progress)
                    .map_err(|_| "Atlas could not save targeted-refresh progress.".to_string())?;
            }
        }
        crate::perf_trace(
            "operation_preview.reconcile_enumeration",
            enumeration_started,
            serde_json::json!({
                "rootId": root_id,
                "scope": scope.to_string_lossy(),
                "entries": count,
                "metadataMs": metadata_elapsed.as_secs_f64() * 1000.0
            }),
        );
        check_refresh_control(control)?;
        if !batch.is_empty() {
            let db_lock_started = Instant::now();
            let mut db = lock_targeted_connection(connection, control)?;
            let db_lock_ms = db_lock_started.elapsed().as_secs_f64() * 1000.0;
            let db_update_started = Instant::now();
            repository::upsert_entries(&mut db, scan_id, &batch)
                .map_err(|_| "Atlas could not update the changed subtree index.".to_string())?;
            crate::perf_trace(
                "operation_preview.reconcile_database_batch",
                db_update_started,
                serde_json::json!({
                    "rootId": root_id,
                    "scope": scope.to_string_lossy(),
                    "batchEntries": batch.len(),
                    "lockWaitMs": db_lock_ms
                }),
            );
            batch.clear();
            repository::update_scan_progress(&db, scan_id, progress)
                .map_err(|_| "Atlas could not save targeted-refresh progress.".to_string())?;
        }
        let db_lock_started = Instant::now();
        let mut db = lock_targeted_connection(connection, control)?;
        crate::perf_trace(
            "operation_preview.reconcile_finish_lock",
            db_lock_started,
            serde_json::json!({
                "rootId": root_id,
                "scope": scope.to_string_lossy()
            }),
        );
        let finish_started = Instant::now();
        repository::finish_targeted_refresh(&mut db, scan_id, &scope_key, progress).map_err(
            |_| "Atlas could not finish the changed-subtree reconciliation.".to_string(),
        )?;
        crate::perf_trace(
            "operation_preview.reconcile_finish_database",
            finish_started,
            serde_json::json!({
                "rootId": root_id,
                "scope": scope.to_string_lossy(),
                "entries": count
            }),
        );
        Ok(count as u64)
    })();
    if result.is_err() {
        finish_failed_targeted_scan(connection, scan_id, progress, result.as_ref().err());
    }
    let result = result.map(|entries_seen| TargetedRefreshResult {
        scan_id,
        entries_seen,
        scope_path_key: scope_key,
        dirty_scope_watermark,
    });
    crate::perf_trace(
        "operation_preview.reconcile_total",
        refresh_started,
        serde_json::json!({
            "rootId": root_id,
            "scope": requested_path.to_string_lossy(),
            "success": result.is_ok()
        }),
    );
    result
}

fn finish_failed_targeted_scan(
    connection: &Mutex<Connection>,
    scan_id: i64,
    progress: ScanProgress,
    error: Option<&String>,
) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match connection.try_lock() {
            Ok(mut db) => {
                let _ = repository::finish_scan(
                    &mut db,
                    scan_id,
                    ScanOutcome::Failed,
                    progress,
                    error.map(String::as_str),
                );
                return;
            }
            Err(TryLockError::Poisoned(_)) => return,
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(TryLockError::WouldBlock) => return,
        }
    }
}

fn lock_targeted_connection<'a>(
    connection: &'a Mutex<Connection>,
    control: Option<(&AtomicBool, Instant)>,
) -> Result<MutexGuard<'a, Connection>, String> {
    loop {
        check_refresh_control(control)?;
        match connection.try_lock() {
            Ok(connection) => return Ok(connection),
            Err(TryLockError::Poisoned(_)) => {
                return Err("Atlas's local database is temporarily unavailable.".into());
            }
            Err(TryLockError::WouldBlock) if control.is_none() => {
                return connection
                    .lock()
                    .map_err(|_| "Atlas's local database is temporarily unavailable.".into());
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn check_refresh_control(control: Option<(&AtomicBool, Instant)>) -> Result<(), String> {
    if let Some((cancelled, deadline)) = control {
        if cancelled.load(Ordering::Acquire) {
            return Err("Folder reconciliation was cancelled. The index remains marked for reconciliation; retry before reviewing this operation.".into());
        }
        if Instant::now() >= deadline {
            return Err("Folder reconciliation exceeded its time limit. The index remains marked for reconciliation; retry or run a selected-location scan before reviewing this operation.".into());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetedRefreshResult {
    pub scan_id: i64,
    pub entries_seen: u64,
    pub scope_path_key: String,
    pub dirty_scope_watermark: i64,
}

pub fn metadata_for_path(
    path: &Path,
    metadata: &std::fs::Metadata,
    root_path: &Path,
    is_directory: bool,
) -> Result<EntryMetadata, String> {
    let entry_path = path.to_path_buf();
    let canonical_path = display_path(&entry_path);
    let relative_path = entry_path
        .strip_prefix(root_path)
        .map_err(|_| "A scanned item resolved outside the selected folder.".to_string())?
        .to_string_lossy()
        .to_string();
    let name = if relative_path.is_empty() {
        root_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| canonical_path.clone())
    } else {
        entry_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| canonical_path.clone())
    };
    let parent_path_key = if relative_path.is_empty() {
        None
    } else {
        entry_path.parent().map(path_key)
    };
    let size_bytes = if is_directory {
        None
    } else {
        Some(
            i64::try_from(metadata.len())
                .map_err(|_| "A file's size is outside Atlas's supported range.".to_string())?,
        )
    };

    #[cfg(windows)]
    let (attributes, volume_id, file_id, identity_kind) = {
        use std::os::windows::fs::MetadataExt;
        let (volume, file) = windows_file_identity(&entry_path);
        let kind =
            (volume.is_some() && file.is_some()).then(|| "windows-file-id-info-v1".to_string());
        (metadata.file_attributes() as i64, volume, file, kind)
    };
    #[cfg(not(windows))]
    let (attributes, volume_id, file_id, identity_kind) = (0, None, None, None);

    Ok(EntryMetadata {
        entry_kind: if is_directory {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        canonical_path,
        path_key: path_key(&entry_path),
        relative_path,
        parent_path_key,
        name: name.clone(),
        extension: if is_directory {
            None
        } else {
            Path::new(&name)
                .extension()
                .map(|ext| ext.to_string_lossy().to_lowercase())
        },
        size_bytes,
        created_at_ns: metadata.created().ok().and_then(system_time_to_unix_ns),
        modified_at_ns: metadata.modified().ok().and_then(system_time_to_unix_ns),
        attributes,
        volume_id,
        file_id,
        identity_kind,
    })
}

fn path_key(path: &Path) -> String {
    display_path(path).replace('/', "\\").to_lowercase()
}

fn display_path(path: &Path) -> String {
    let raw_path = path.to_string_lossy();
    if let Some(unc) = raw_path.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{unc}")
    } else if let Some(path) = raw_path.strip_prefix("\\\\?\\") {
        path.to_string()
    } else {
        raw_path.to_string()
    }
}

fn is_excluded(candidate: &Path, exclusion_keys: &[String]) -> bool {
    let candidate_key = path_key(candidate);
    exclusion_keys.iter().any(|exclusion| {
        candidate_key == *exclusion || is_strict_descendant(exclusion, &candidate_key)
    })
}

#[cfg(windows)]
fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(_: &std::fs::Metadata) -> bool {
    false
}

fn system_time_to_unix_ns(value: SystemTime) -> Option<i64> {
    let duration = value.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_nanos()).ok()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::{
            Mutex,
            atomic::{AtomicBool, AtomicU64, Ordering},
        },
        time::Duration,
    };

    use rusqlite::Connection;

    use crate::{
        migrations::migrate,
        repository::{self, ScanOutcome},
        scope::validate_selected_directory,
    };

    use super::{run_scan, run_targeted_refresh, run_targeted_refresh_bounded};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);

    struct TempFixture(PathBuf);

    impl TempFixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "atlas-scanner-test-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).expect("temporary scanner fixture is created");
            Self(path)
        }

        fn root(&self) -> PathBuf {
            let root = self.0.join("selected-root");
            fs::create_dir_all(&root).expect("selected fixture root is created");
            root
        }
    }

    impl Drop for TempFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn database_for(root: &PathBuf) -> (Mutex<Connection>, i64) {
        let mut connection = Connection::open_in_memory().expect("in-memory database opens");
        migrate(&mut connection).expect("schema migrates");
        let canonical =
            validate_selected_directory(root.to_str().unwrap()).expect("fixture root validates");
        let root = repository::add_selected_root(
            &mut connection,
            &canonical.canonical_path,
            &canonical.path_key,
        )
        .expect("fixture root is recorded");
        (Mutex::new(connection), root.root_id)
    }

    fn scan(
        database: &Mutex<Connection>,
        root_id: i64,
        root_path: &PathBuf,
        exclusions: &[String],
        cancelled: &AtomicBool,
    ) -> super::ScanSummary {
        let scan_id = {
            let mut connection = database.lock().unwrap();
            repository::begin_scan(&mut connection, root_id).expect("fixture scan starts")
        };
        run_scan(database, scan_id, root_path, exclusions, cancelled, |_| {})
            .expect("fixture scan finishes")
    }

    #[test]
    fn cancellation_during_large_scan_persists_progress_and_does_not_complete_coverage() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        for index in 0..1_400 {
            fs::write(root.join(format!("entry-{index:04}.txt")), b"fixture").unwrap();
        }
        let (database, root_id) = database_for(&root);
        let cancelled = AtomicBool::new(false);
        let scan_id = repository::begin_scan(&mut database.lock().unwrap(), root_id).unwrap();
        let mut running_updates = 0;
        let summary = run_scan(&database, scan_id, &root, &[], &cancelled, |snapshot| {
            if snapshot.state == "running" {
                running_updates += 1;
                cancelled.store(true, Ordering::Release);
            }
        })
        .unwrap();

        assert_eq!(summary.outcome, ScanOutcome::Cancelled);
        assert!(
            running_updates >= 1,
            "batch progress is emitted before cancellation is observed"
        );
        assert!(summary.progress.files_visited > 0);
        assert!(summary.progress.files_visited < 1_400);
        assert_eq!(summary.missing, 0);

        let connection = database.lock().unwrap();
        let status = repository::scan_status_by_id(&connection, scan_id)
            .unwrap()
            .unwrap();
        assert_eq!(status.state, "cancelled");
        assert!(!status.coverage_complete);
        assert_eq!(status.files_visited, summary.progress.files_visited);
        assert_eq!(status.entries_added, summary.changes.added);
    }

    #[test]
    fn targeted_refresh_reconciles_only_the_changed_subtree_and_stays_partial() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        let watched = root.join("watched");
        fs::create_dir(&watched).unwrap();
        let stale = watched.join("stale.txt");
        fs::write(&stale, b"old").unwrap();
        let unrelated = root.join("unrelated.txt");
        fs::write(&unrelated, b"keep").unwrap();
        let (database, root_id) = database_for(&root);
        let cancelled = AtomicBool::new(false);
        scan(&database, root_id, &root, &[], &cancelled);
        fs::remove_file(&stale).unwrap();
        let added = watched.join("added.txt");
        fs::write(&added, b"new").unwrap();
        run_targeted_refresh(&database, root_id, &watched)
            .expect("bounded subtree refresh completes");
        let connection = database.lock().unwrap();
        let stale_state: String = connection
            .query_row(
                "SELECT entry_state FROM indexed_entries WHERE canonical_path=?1",
                [stale.to_string_lossy().as_ref()],
                |r| r.get(0),
            )
            .unwrap();
        let added_state: String = connection
            .query_row(
                "SELECT entry_state FROM indexed_entries WHERE canonical_path=?1",
                [added.to_string_lossy().as_ref()],
                |r| r.get(0),
            )
            .unwrap();
        let unrelated_state: String = connection
            .query_row(
                "SELECT entry_state FROM indexed_entries WHERE canonical_path=?1",
                [unrelated.to_string_lossy().as_ref()],
                |r| r.get(0),
            )
            .unwrap();
        let latest:(String,bool)=connection.query_row("SELECT state,coverage_complete FROM scan_runs WHERE root_id=?1 ORDER BY scan_id DESC LIMIT 1",[root_id],|r|Ok((r.get(0)?,r.get::<_,i64>(1)?!=0))).unwrap();
        assert_eq!(stale_state, "missing");
        assert_eq!(added_state, "present");
        assert_eq!(unrelated_state, "present");
        assert_eq!(latest, ("partial".into(), false));
    }

    #[test]
    fn failed_targeted_reconciliation_preserves_dirty_state_and_can_be_retried() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        let watched = root.join("watched");
        fs::create_dir(&watched).unwrap();
        fs::write(watched.join("indexed.txt"), b"before").unwrap();
        let (database, root_id) = database_for(&root);
        let cancelled = AtomicBool::new(false);
        scan(&database, root_id, &root, &[], &cancelled);
        let scope_key = watched.to_string_lossy().replace('/', "\\").to_lowercase();
        database.lock().unwrap().execute(
            "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(?1,?2,'test watcher change')",
            rusqlite::params![root_id, scope_key],
        ).unwrap();

        fs::remove_dir_all(&watched).unwrap();
        assert!(run_targeted_refresh(&database, root_id, &watched).is_err());
        let dirty_after_failure: bool = database.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty' AND path_key=?2)",
            rusqlite::params![root_id, scope_key],
            |row| row.get(0),
        ).unwrap();
        assert!(
            dirty_after_failure,
            "failed refresh must not clear the dirty scope"
        );

        fs::create_dir(&watched).unwrap();
        fs::write(watched.join("indexed.txt"), b"after retry").unwrap();
        let refresh = run_targeted_refresh(&database, root_id, &watched).unwrap();
        crate::monitor::resolve_dirty(
            &database,
            root_id,
            &refresh.scope_path_key,
            refresh.dirty_scope_watermark,
        )
        .unwrap();
        let dirty_after_retry: bool = database.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty' AND path_key=?2)",
            rusqlite::params![root_id, scope_key],
            |row| row.get(0),
        ).unwrap();
        assert!(
            !dirty_after_retry,
            "only the successfully reconciled scope should clear"
        );
    }

    #[test]
    fn cancelled_targeted_reconciliation_keeps_dirty_scope_blocking_operations() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        let watched = root.join("watched");
        fs::create_dir(&watched).unwrap();
        fs::write(watched.join("indexed.txt"), b"before").unwrap();
        let (database, root_id) = database_for(&root);
        let not_cancelled = AtomicBool::new(false);
        scan(&database, root_id, &root, &[], &not_cancelled);
        let scope_key = watched.to_string_lossy().replace('/', "\\").to_lowercase();
        database.lock().unwrap().execute(
            "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(?1,?2,'test watcher change')",
            rusqlite::params![root_id, scope_key],
        ).unwrap();

        let cancelled = AtomicBool::new(true);
        let error = run_targeted_refresh_bounded(
            &database,
            root_id,
            &watched,
            &cancelled,
            Duration::from_secs(10),
        )
        .unwrap_err();
        assert!(error.contains("cancelled"));
        let dirty: bool = database.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty' AND path_key=?2)",
            rusqlite::params![root_id, scope_key],
            |row| row.get(0),
        ).unwrap();
        assert!(dirty, "cancellation must not clear unresolved index state");

        let timed_out = AtomicBool::new(false);
        let error =
            run_targeted_refresh_bounded(&database, root_id, &watched, &timed_out, Duration::ZERO)
                .unwrap_err();
        assert!(error.contains("time limit"));
        let dirty_after_timeout: bool = database.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty' AND path_key=?2)",
            rusqlite::params![root_id, scope_key],
            |row| row.get(0),
        ).unwrap();
        assert!(
            dirty_after_timeout,
            "timeout must keep unresolved state dirty"
        );
    }

    #[test]
    fn scan_indexes_mcmeta_and_real_sizes_for_treemap_children() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        let assets = root.join("assets");
        fs::create_dir(&assets).unwrap();
        fs::write(assets.join("nested.bin"), b"asset data").unwrap();
        fs::write(root.join("pack.mcmeta"), b"metadata bytes").unwrap();
        fs::write(root.join("pack.png"), b"image bytes here").unwrap();

        let (database, root_id) = database_for(&root);
        let no_exclusions: [String; 0] = [];
        let not_cancelled = AtomicBool::new(false);
        let summary = scan(&database, root_id, &root, &no_exclusions, &not_cancelled);
        assert_eq!(summary.outcome, ScanOutcome::Complete);

        let mut connection = database.lock().unwrap();
        repository::ensure_directory_usage_for_root(&mut connection, root_id).unwrap();
        let metadata_size: i64 = connection
            .query_row(
                "SELECT size_bytes FROM indexed_entries WHERE root_id = ?1 AND name = 'pack.mcmeta' AND entry_state = 'present'",
                [root_id],
                |row| row.get(0),
            )
            .expect(".mcmeta file is indexed with its metadata size");
        assert_eq!(metadata_size, b"metadata bytes".len() as i64);

        let map = repository::treemap_summary(&connection, root_id, None, &root.to_string_lossy())
            .expect("treemap query returns the scanned direct children");
        assert_eq!(
            map.items
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["pack.png", "pack.mcmeta", "assets"]
        );
        let assets_tile = map.items.iter().find(|item| item.name == "assets").unwrap();
        let png_tile = map
            .items
            .iter()
            .find(|item| item.name == "pack.png")
            .unwrap();
        let metadata_tile = map
            .items
            .iter()
            .find(|item| item.name == "pack.mcmeta")
            .unwrap();
        assert_eq!(assets_tile.size_bytes, b"asset data".len() as i64);
        assert_eq!(png_tile.size_bytes, b"image bytes here".len() as i64);
        assert_eq!(metadata_tile.size_bytes, b"metadata bytes".len() as i64);
        assert_eq!(
            map.items.iter().map(|item| item.size_bytes).sum::<i64>(),
            map.total_bytes
        );
    }

    #[test]
    fn rescans_detect_new_unchanged_modified_moved_and_missing_entries() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        let docs = root.join("docs");
        fs::create_dir(&docs).unwrap();
        let alpha = docs.join("alpha.txt");
        let beta = docs.join("beta.txt");
        fs::write(&alpha, b"small fixture").unwrap();
        fs::write(&beta, b"unchanged fixture").unwrap();
        let (database, root_id) = database_for(&root);
        let no_exclusions: [String; 0] = [];
        let not_cancelled = AtomicBool::new(false);

        let first = scan(&database, root_id, &root, &no_exclusions, &not_cancelled);
        assert_eq!(first.outcome, ScanOutcome::Complete);
        assert_eq!(first.changes.added, 4); // selected root, docs directory, and two files
        assert_eq!(first.progress.directories_visited, 2);
        assert_eq!(first.progress.files_visited, 2);

        let second = scan(&database, root_id, &root, &no_exclusions, &not_cancelled);
        assert!(
            second.changes.unchanged >= 3,
            "the unchanged pass should avoid rewriting the majority of rows"
        );

        fs::write(&alpha, b"a changed fixture with a longer size").unwrap();
        fs::write(docs.join("new.txt"), b"new fixture").unwrap();
        let third = scan(&database, root_id, &root, &no_exclusions, &not_cancelled);
        assert_eq!(third.changes.modified, 1);
        assert_eq!(third.changes.added, 1);
        let renamed = docs.join("renamed.txt");
        let has_windows_identity: bool = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM indexed_entries WHERE root_id = ?1 AND volume_id IS NOT NULL AND file_id IS NOT NULL)",
                [root_id],
                |row| row.get(0),
            )
            .unwrap_or(false);
        fs::rename(&alpha, &renamed).unwrap();
        let rename_scan = scan(&database, root_id, &root, &no_exclusions, &not_cancelled);
        if has_windows_identity {
            assert_eq!(rename_scan.changes.moved, 1);
            assert_eq!(rename_scan.changes.added, 0);
        } else {
            assert_eq!(rename_scan.changes.moved, 0);
            assert_eq!(rename_scan.changes.added, 1);
        }

        fs::remove_file(renamed).unwrap();
        let fourth = scan(&database, root_id, &root, &no_exclusions, &not_cancelled);
        assert_eq!(fourth.outcome, ScanOutcome::Complete);
        assert_eq!(fourth.missing, 1);
        let missing_entries: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM indexed_entries WHERE entry_state = 'missing'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(missing_entries, if has_windows_identity { 1 } else { 2 });
    }

    #[test]
    fn exclusions_are_not_enumerated_and_cancelled_rescans_preserve_prior_rows() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        let included = root.join("included");
        let excluded = root.join("excluded");
        fs::create_dir(&included).unwrap();
        fs::create_dir(&excluded).unwrap();
        fs::write(included.join("keep.txt"), b"safe fixture").unwrap();
        fs::write(excluded.join("skip.txt"), b"excluded fixture").unwrap();
        let (database, root_id) = database_for(&root);
        let exclusion = fs::canonicalize(&excluded)
            .unwrap()
            .to_string_lossy()
            .to_string();
        let not_cancelled = AtomicBool::new(false);

        let first = scan(
            &database,
            root_id,
            &root,
            std::slice::from_ref(&exclusion),
            &not_cancelled,
        );
        assert_eq!(first.outcome, ScanOutcome::Complete);
        let excluded_count: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT count(*) FROM indexed_entries WHERE root_id = ?1 AND name = 'skip.txt'",
                [root_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(excluded_count, 0);

        fs::write(included.join("later.txt"), b"later fixture").unwrap();
        let cancelled = AtomicBool::new(true);
        let second = scan(
            &database,
            root_id,
            &root,
            std::slice::from_ref(&exclusion),
            &cancelled,
        );
        assert_eq!(second.outcome, ScanOutcome::Cancelled);
        assert_eq!(second.missing, 0);
        let prior_rows: i64 = database
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM indexed_entries WHERE root_id = ?1 AND entry_state = 'present'", [root_id], |row| row.get(0))
            .unwrap();
        assert_eq!(prior_rows, 3); // root, included directory, and keep.txt
    }

    #[test]
    fn scanner_flushes_large_directories_in_bounded_batches() {
        let fixture = TempFixture::new();
        let root = fixture.root();
        for index in 0..1100 {
            fs::write(root.join(format!("fixture-{index:04}.txt")), b"x").unwrap();
        }
        let (database, root_id) = database_for(&root);
        let result = scan(&database, root_id, &root, &[], &AtomicBool::new(false));
        assert_eq!(result.outcome, ScanOutcome::Complete);
        assert_eq!(result.changes.added, 1101);
        assert_eq!(result.progress.files_visited, 1100);
    }
}

#[cfg(windows)]
pub(crate) fn windows_file_identity(path: &Path) -> (Option<String>, Option<Vec<u8>>) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo,
            GetFileInformationByHandleEx, OPEN_EXISTING,
        },
    };

    let path_text = path.to_string_lossy();
    let extended_path = if path_text.starts_with("\\\\?\\") {
        path_text.to_string()
    } else if let Some(unc) = path_text.strip_prefix("\\\\") {
        format!("\\\\?\\UNC\\{unc}")
    } else {
        format!("\\\\?\\{path_text}")
    };
    let wide_path = Path::new(&extended_path)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();

    // SAFETY: wide_path is nul-terminated; the requested handle only reads attributes and shares access.
    let handle = unsafe {
        CreateFileW(
            wide_path.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return (None, None);
    }

    let mut info = FILE_ID_INFO::default();
    // SAFETY: info is writable and sized for FILE_ID_INFO; handle remains open for the call.
    let succeeded = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast::<c_void>(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    // SAFETY: handle was returned by CreateFileW and is closed exactly once here.
    unsafe { CloseHandle(handle) };

    if succeeded == 0 {
        return (None, None);
    }
    (
        Some(format!("win32-volume:{:016x}", info.VolumeSerialNumber)),
        Some(info.FileId.Identifier.to_vec()),
    )
}

#[cfg(not(windows))]
pub(crate) fn windows_file_identity(_path: &Path) -> (Option<String>, Option<Vec<u8>>) {
    (None, None)
}
