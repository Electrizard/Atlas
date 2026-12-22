mod reconcile;
#[cfg(windows)]
pub(super) mod windows;

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::{
        Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use crate::{
    repository::{EntryKind, EntryMetadata},
    scanner, scope,
};

pub use reconcile::{
    reconcile_operation, record_filesystem_outcome, recover_interrupted_operations,
};

pub const MAX_OPERATION_ITEMS: usize = 1_000;
const MAX_SELECTED_ITEMS: usize = 100;
const PREVIEW_TTL_SECONDS: i64 = 10 * 60;

/// Resolves an indexed ID and verifies its current path and filesystem identity before opening.
pub fn validated_indexed_path(
    connection: &Connection,
    entry_id: i64,
) -> Result<(EntryKind, String), String> {
    let item = load_indexed_item(connection, entry_id)?;
    validate_live_snapshot(connection, &item)?;
    Ok((item.kind, item.metadata.canonical_path))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OperationKind {
    Move,
    Rename,
    Delete,
}

impl OperationKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Rename => "rename",
            Self::Delete => "delete",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationRequest {
    pub kind: OperationKind,
    pub entry_ids: Vec<i64>,
    pub destination_entry_id: Option<i64>,
    pub new_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationPreviewItem {
    pub entry_id: i64,
    pub root_id: i64,
    pub kind: EntryKind,
    pub metadata: EntryMetadata,
    pub top_level: bool,
    pub destination_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationPreview {
    pub plan_id: i64,
    pub kind: OperationKind,
    pub preview_digest: String,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
    pub affected_files: usize,
    pub affected_directories: usize,
    pub affected_bytes: u64,
    pub destination_path: Option<String>,
    pub items: Vec<OperationPreviewItem>,
    pub warning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewPayload {
    kind: OperationKind,
    request: OperationRequest,
    #[serde(default)]
    reconciliation_scopes: Vec<OperationScopeProof>,
    destination_path: Option<String>,
    items: Vec<OperationPreviewItem>,
    affected_files: usize,
    affected_directories: usize,
    affected_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationScopeProof {
    pub root_id: i64,
    pub scope_path_key: String,
    pub scan_id: i64,
    pub dirty_scope_watermark: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationItemResult {
    pub entry_id: Option<i64>,
    pub source_path: String,
    pub destination_path: Option<String>,
    pub filesystem_state: String,
    pub index_state: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationResult {
    pub operation_id: i64,
    pub kind: String,
    pub state: String,
    pub started_at_unix: i64,
    pub finished_at_unix: Option<i64>,
    pub can_review_undo: bool,
    pub reconciliation_state: String,
    pub recovery_state: String,
    pub error: Option<String>,
    pub items: Vec<OperationItemResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationHistoryPage {
    pub results: Vec<OperationResult>,
    pub next_operation_id: Option<i64>,
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct OperationRecordItem {
    pub operation_item_id: i64,
    pub entry_id: i64,
    pub root_id: i64,
    pub before: OperationPreviewItem,
    pub destination_path: Option<String>,
    pub filesystem_state: String,
    pub filesystem_outcome: Option<String>,
    pub index_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VerifiedOutcome {
    pub state: String,
    pub actual_path: Option<String>,
    pub actual_metadata: Option<EntryMetadata>,
    pub message: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct OperationExecutionItem {
    pub operation_item_id: i64,
    pub kind: OperationKind,
    pub top_level: bool,
    pub before: OperationPreviewItem,
    pub source_path: String,
    pub destination_path: Option<String>,
}

pub fn approve_preview(
    connection: &mut Connection,
    plan_id: i64,
    digest: &str,
) -> Result<(i64, Vec<OperationExecutionItem>), String> {
    let (kind, json, saved_digest, state, expiry): (String,String,String,String,i64) = connection.query_row(
        "SELECT operation_kind,plan_json,preview_digest,state,expires_at_unix FROM operation_plans WHERE plan_id=?1",
        [plan_id], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()
        .map_err(|_| "Atlas could not validate this operation preview.".to_string())?
        .ok_or_else(|| "This operation preview has expired. Prepare a new preview.".to_string())?;
    if state != "preview" || expiry < unix_now() || saved_digest != digest {
        return Err(
            "This operation preview is expired, changed, or already used. Prepare a new preview."
                .into(),
        );
    }
    let payload: PreviewPayload = serde_json::from_str(&json)
        .map_err(|_| "This operation preview is invalid. Prepare a new preview.".to_string())?;
    let current = build_preview(
        connection,
        payload.request.clone(),
        payload.reconciliation_scopes.clone(),
    )?;
    let current_json = serde_json::to_string(&current)
        .map_err(|_| "Atlas could not validate this operation preview.".to_string())?;
    let current_digest = format!("{:x}", Sha256::digest(current_json.as_bytes()));
    if current_digest != saved_digest || payload.kind.as_str() != kind {
        let _ = connection.execute(
            "UPDATE operation_plans SET state='invalidated' WHERE plan_id=?1",
            [plan_id],
        );
        return Err("The filesystem or index changed since this preview. Prepare and review a fresh preview.".into());
    }
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| "Atlas could not record operation approval.".to_string())?;
    for item in &payload.items {
        let active: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM scan_runs WHERE root_id=?1 AND state='running')",
                [item.root_id],
                |r| r.get(0),
            )
            .map_err(|_| "Atlas could not validate active scans.".to_string())?;
        if active {
            return Err("A selected-location scan began after this preview. Review a fresh preview after it finishes.".into());
        }
    }
    tx.execute("UPDATE operation_plans SET state='consumed',approved_at_unix=unixepoch(),consumed_at_unix=unixepoch() WHERE plan_id=?1 AND state='preview'", [plan_id])
        .map_err(|_| "Atlas could not record operation approval.".to_string())?;
    let state: String = tx
        .query_row(
            "SELECT state FROM operation_plans WHERE plan_id=?1",
            [plan_id],
            |r| r.get(0),
        )
        .map_err(|_| "Atlas could not record operation approval.".to_string())?;
    if state != "consumed" {
        return Err("This operation preview was already used.".into());
    }
    tx.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state,recovery_state) VALUES(?1,?2,'running','pending','needs_review')", params![plan_id,kind])
        .map_err(|_| "Atlas could not start the approved operation.".to_string())?;
    let operation_id = tx.last_insert_rowid();
    let mut execution = Vec::new();
    for (ordinal, item) in payload.items.iter().enumerate() {
        let before_json = serde_json::to_string(item)
            .map_err(|_| "Atlas could not save operation recovery data.".to_string())?;
        let source_key = item.metadata.path_key.clone();
        let destination_key = item
            .destination_path
            .as_deref()
            .map(|p| p.replace('/', "\\").to_lowercase());
        tx.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,destination_path,destination_path_key,before_json) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![operation_id,ordinal as i64,item.entry_id,item.root_id,if item.kind==EntryKind::Directory{"directory"}else{"file"},item.metadata.canonical_path,source_key,item.destination_path,destination_key,before_json])
            .map_err(|_| "Atlas could not save operation recovery data.".to_string())?;
        execution.push(OperationExecutionItem {
            operation_item_id: tx.last_insert_rowid(),
            kind: payload.kind,
            top_level: item.top_level,
            before: item.clone(),
            source_path: item.metadata.canonical_path.clone(),
            destination_path: item.destination_path.clone(),
        });
    }
    tx.execute(
        "UPDATE directory_usage_state SET state='dirty',updated_at_unix=unixepoch()
         WHERE root_id IN (SELECT DISTINCT root_id FROM operation_items WHERE operation_id=?1)
           AND baseline_valid=1",
        [operation_id],
    )
    .map_err(|_| "Atlas could not mark operation aggregates as updating.".to_string())?;
    tx.commit()
        .map_err(|_| "Atlas could not start the approved operation.".to_string())?;
    Ok((operation_id, execution))
}

pub(crate) fn observe_outcome(
    connection: &Connection,
    item: &OperationExecutionItem,
    shell_error: Option<&str>,
) -> VerifiedOutcome {
    let Some(target) = (if item.kind == OperationKind::Delete {
        Some(item.source_path.as_str())
    } else {
        item.destination_path.as_deref()
    }) else {
        return VerifiedOutcome {
            state: "ambiguous".into(),
            actual_path: None,
            actual_metadata: None,
            message: Some("The operation did not include an exact target path.".into()),
        };
    };
    if item.kind == OperationKind::Delete {
        if !Path::new(target).exists() {
            return if shell_error.is_none() {
                VerifiedOutcome {
                    state: "succeeded".into(),
                    actual_path: None,
                    actual_metadata: None,
                    message: None,
                }
            } else {
                VerifiedOutcome {
                    state: "ambiguous".into(),
                    actual_path: None,
                    actual_metadata: None,
                    message: Some("The item is absent, but Windows did not confirm this operation; Atlas left the index unchanged for review.".into()),
                }
            };
        }
        return VerifiedOutcome {
            state: if shell_error.is_some() {
                "failed"
            } else {
                "ambiguous"
            }
            .into(),
            actual_path: None,
            actual_metadata: None,
            message: shell_error
                .map(str::to_string)
                .or_else(|| Some("Windows returned without removing the reviewed item.".into())),
        };
    }
    let Some(dest_root) = find_root_for_path(connection, target) else {
        return VerifiedOutcome {
            state: "ambiguous".into(),
            actual_path: None,
            actual_metadata: None,
            message: Some("The destination is not inside an active selected location.".into()),
        };
    };
    if !Path::new(target).exists() {
        return VerifiedOutcome {
            state: if shell_error.is_some() {
                "failed"
            } else {
                "ambiguous"
            }
            .into(),
            actual_path: None,
            actual_metadata: None,
            message: shell_error
                .map(str::to_string)
                .or_else(|| Some("Windows did not create the reviewed destination.".into())),
        };
    }
    let root_path = match root_path_for(connection, dest_root) {
        Ok(path) => path,
        Err(error) => {
            return VerifiedOutcome {
                state: "ambiguous".into(),
                actual_path: None,
                actual_metadata: None,
                message: Some(error),
            };
        }
    };
    let metadata = match read_live_metadata(Path::new(target), &root_path) {
        Ok(value) => value,
        Err(error) => {
            return VerifiedOutcome {
                state: "ambiguous".into(),
                actual_path: None,
                actual_metadata: None,
                message: Some(error),
            };
        }
    };
    let identity_matches = item
        .before
        .metadata
        .file_id
        .as_ref()
        .zip(metadata.file_id.as_ref())
        .is_some_and(|(a, b)| a == b)
        && item
            .before
            .metadata
            .volume_id
            .as_ref()
            .zip(metadata.volume_id.as_ref())
            .is_some_and(|(a, b)| a == b);
    let source_absent = !Path::new(&item.source_path).exists();
    let stable_metadata_matches = shell_error.is_none()
        && item.before.metadata.entry_kind == metadata.entry_kind
        && item.before.metadata.size_bytes == metadata.size_bytes
        && item.before.metadata.created_at_ns == metadata.created_at_ns
        && item.before.metadata.modified_at_ns == metadata.modified_at_ns;
    if source_absent && (identity_matches || stable_metadata_matches) {
        VerifiedOutcome {
            state: "succeeded".into(),
            actual_path: Some(target.to_string()),
            actual_metadata: Some(metadata),
            message: None,
        }
    } else {
        VerifiedOutcome {state:"ambiguous".into(),actual_path:Some(target.to_string()),actual_metadata:Some(metadata),message:Some("Atlas could not verify that the destination is the same filesystem item shown in the preview.".into())}
    }
}

fn find_root_for_path(connection: &Connection, path: &str) -> Option<i64> {
    connection.query_row("SELECT root_id FROM selected_roots WHERE is_active=1 AND (?1=path_key OR substr(?1,1,length(path_key)+1)=path_key||'\\') ORDER BY length(path_key) DESC LIMIT 1",[path.replace('/',"\\").to_lowercase()],|r|r.get(0)).optional().ok().flatten()
}

pub(crate) fn history_result(
    connection: &Connection,
    operation_id: i64,
) -> Result<OperationResult, String> {
    let page = list_history(connection, Some(operation_id.saturating_add(1)), 1)?;
    page.results
        .into_iter()
        .find(|item| item.operation_id == operation_id)
        .ok_or_else(|| "Atlas could not read the operation result.".into())
}

#[derive(Clone, Copy)]
pub(crate) struct PreviewControl<'a> {
    pub cancelled: &'a AtomicBool,
    pub deadline: Instant,
}

fn check_preview_control(control: Option<PreviewControl<'_>>) -> Result<(), String> {
    if let Some(control) = control {
        if control.cancelled.load(Ordering::Acquire) {
            return Err("File-operation preview was cancelled. No operation was performed.".into());
        }
        if Instant::now() >= control.deadline {
            return Err(
                "Preparing the exact preview exceeded its time limit. No operation was performed."
                    .into(),
            );
        }
    }
    Ok(())
}

fn lock_preview_connection<'a>(
    database: &'a Mutex<Connection>,
    control: Option<PreviewControl<'_>>,
) -> Result<MutexGuard<'a, Connection>, String> {
    loop {
        check_preview_control(control)?;
        match database.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => {
                return Err("Atlas's local database is temporarily unavailable.".into());
            }
            Err(TryLockError::WouldBlock) if control.is_none() => {
                return database
                    .lock()
                    .map_err(|_| "Atlas's local database is temporarily unavailable.".into());
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

pub fn create_preview(
    connection: &mut Connection,
    request: OperationRequest,
) -> Result<OperationPreview, String> {
    create_preview_with_reconciled_scopes(connection, request, Vec::new())
}

pub(crate) fn create_preview_with_reconciled_scopes(
    connection: &mut Connection,
    request: OperationRequest,
    reconciliation_scopes: Vec<OperationScopeProof>,
) -> Result<OperationPreview, String> {
    let prepared = build_preview_prepare(connection, request, reconciliation_scopes, None)?;
    let destination_root_id = prepared.destination.as_ref().map(|item| item.root_id);
    let payload = build_preview_filesystem(prepared, None)?;
    store_preview_payload(connection, payload, destination_root_id, None)
}

pub(crate) fn create_preview_with_reconciled_scopes_controlled(
    database: &Mutex<Connection>,
    request: OperationRequest,
    reconciliation_scopes: Vec<OperationScopeProof>,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<OperationPreview, String> {
    let control = Some(PreviewControl {
        cancelled,
        deadline,
    });
    let prepared = {
        let lock_started = Instant::now();
        let connection = lock_preview_connection(database, control)?;
        crate::perf_trace(
            "operation_preview.generation_database_lock",
            lock_started,
            serde_json::json!({
                "entryIds": request.entry_ids
            }),
        );
        build_preview_prepare(&connection, request, reconciliation_scopes, control)?
    };
    let destination_root_id = prepared.destination.as_ref().map(|item| item.root_id);
    let payload = build_preview_filesystem(prepared, control)?;
    let mut connection = lock_preview_connection(database, control)?;
    store_preview_payload(&mut connection, payload, destination_root_id, control)
}

fn store_preview_payload(
    connection: &mut Connection,
    payload: PreviewPayload,
    destination_root_id: Option<i64>,
    control: Option<PreviewControl<'_>>,
) -> Result<OperationPreview, String> {
    check_preview_control(control)?;
    let now = unix_now();
    let tx = connection
        .transaction()
        .map_err(|_| "Atlas could not store this operation preview.".to_string())?;
    let mut checked_roots = HashSet::new();
    for item in &payload.items {
        if checked_roots.insert(item.root_id) {
            ensure_root_idle(&tx, item.root_id)?;
        }
        if item.top_level {
            reject_dirty_scope(
                &tx,
                item.root_id,
                &item.metadata.path_key,
                &payload.reconciliation_scopes,
            )?;
        }
        if let Some(dest_path) = &item.destination_path {
            if indexed_path_exists(&tx, dest_path)? {
                return Err("An item already exists at the proposed destination. Choose a different name or folder.".into());
            }
            if let Some(dest_root_id) = destination_root_id {
                validate_not_excluded(&tx, dest_root_id, dest_path)?;
            }
        }
    }
    let serialized = serde_json::to_string(&payload)
        .map_err(|_| "Atlas could not prepare this operation preview.".to_string())?;
    let digest = format!("{:x}", Sha256::digest(serialized.as_bytes()));
    let expires_at = now + PREVIEW_TTL_SECONDS;
    tx.execute(
        "INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES(?1,?2,?3,'preview',?4)",
        params![payload.kind.as_str(), serialized, digest, expires_at],
    )
    .map_err(|_| "Atlas could not store this operation preview.".to_string())?;
    let plan_id = tx.last_insert_rowid();
    tx.commit()
        .map_err(|_| "Atlas could not store this operation preview.".to_string())?;
    Ok(OperationPreview {
        plan_id,
        kind: payload.kind,
        preview_digest: digest,
        created_at_unix: now,
        expires_at_unix: expires_at,
        affected_files: payload.affected_files,
        affected_directories: payload.affected_directories,
        affected_bytes: payload.affected_bytes,
        destination_path: payload.destination_path,
        items: payload.items,
        warning: match payload.kind {
            OperationKind::Delete => "This confirmed operation sends items to the Windows Recycle Bin. Atlas has no permanent-delete fallback.".into(),
            OperationKind::Move => "Atlas will not overwrite or merge existing items. A cross-volume move may partially complete.".into(),
            OperationKind::Rename => "Atlas will not overwrite an existing item. Review the exact new name before continuing.".into(),
        },
    })
}

/// Returns only operation scopes whose dirty state currently intersects a selected source or
/// destination. The caller may reconcile these bounded folders before making the exact preview.
pub(crate) fn required_reconciliation_scopes(
    connection: &Connection,
    request: &OperationRequest,
) -> Result<Vec<(i64, String)>, String> {
    if request.entry_ids.is_empty() || request.entry_ids.len() > MAX_SELECTED_ITEMS {
        return Err(format!(
            "Select between 1 and {MAX_SELECTED_ITEMS} indexed items."
        ));
    }
    let mut scopes = HashSet::new();
    for entry_id in &request.entry_ids {
        let item = load_indexed_item(connection, *entry_id)?;
        let dirty = intersecting_dirty_scopes(connection, item.root_id, &item.metadata.path_key)?;
        crate::perf_trace(
            "operation_preview.dirty_scope_match",
            Instant::now(),
            serde_json::json!({
                "rootId": item.root_id,
                "path": item.metadata.canonical_path,
                "dirtyScopes": dirty.iter().map(|(id, path, reason)| serde_json::json!({"dirtyScopeId": id, "scope": path, "reason": reason})).collect::<Vec<_>>()
            }),
        );
        if !dirty.is_empty() {
            let scope = if item.kind == EntryKind::Directory {
                item.metadata.canonical_path.clone()
            } else {
                Path::new(&item.metadata.canonical_path)
                    .parent()
                    .ok_or_else(|| "The selected file has no indexed parent folder.".to_string())?
                    .to_string_lossy()
                    .to_string()
            };
            scopes.insert((item.root_id, path_key(&scope)));
        }
    }
    if request.kind == OperationKind::Move {
        let destination_id = request
            .destination_entry_id
            .ok_or_else(|| "Choose an indexed destination folder.".to_string())?;
        let destination = load_indexed_item(connection, destination_id)?;
        if destination.kind != EntryKind::Directory {
            return Err("Choose a present indexed destination folder.".into());
        }
        let dirty = intersecting_dirty_scopes(
            connection,
            destination.root_id,
            &destination.metadata.path_key,
        )?;
        crate::perf_trace(
            "operation_preview.destination_dirty_scope_match",
            Instant::now(),
            serde_json::json!({
                "rootId": destination.root_id,
                "path": destination.metadata.canonical_path,
                "dirtyScopes": dirty.iter().map(|(id, path, reason)| serde_json::json!({"dirtyScopeId": id, "scope": path, "reason": reason})).collect::<Vec<_>>()
            }),
        );
        if !dirty.is_empty() {
            scopes.insert((
                destination.root_id,
                path_key(&destination.metadata.canonical_path),
            ));
        }
    }
    let mut scopes = scopes.into_iter().collect::<Vec<_>>();
    scopes.sort();
    Ok(scopes)
}

/// Creates a fresh inverse preview for one verified move or rename. It never executes it.
pub fn preview_undo(
    connection: &mut Connection,
    operation_id: i64,
) -> Result<OperationPreview, String> {
    let (kind, state, reconciliation): (String,String,String) = connection.query_row(
        "SELECT operation_kind,state,reconciliation_state FROM operations WHERE operation_id=?1",
        [operation_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional().map_err(|_| "Atlas could not inspect this operation.".to_string())?
        .ok_or_else(|| "This operation is no longer available.".to_string())?;
    if !matches!(kind.as_str(), "move" | "rename")
        || state != "completed"
        || reconciliation != "completed"
    {
        return Err(
            "Only a fully completed and reconciled move or rename can be reviewed for undo.".into(),
        );
    }
    let top_items = {
        let mut stmt = connection.prepare("SELECT entry_id,before_json,destination_path,filesystem_state,index_state FROM operation_items WHERE operation_id=?1 ORDER BY ordinal")
            .map_err(|_| "Atlas could not inspect this operation.".to_string())?;
        stmt.query_map([operation_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(|_| "Atlas could not inspect this operation.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not inspect this operation.".to_string())?
        .into_iter()
        .filter_map(|(entry_id, json, destination, fs_state, index_state)| {
            let before: OperationPreviewItem = serde_json::from_str(&json).ok()?;
            (before.top_level && fs_state == "succeeded" && index_state == "completed").then_some((
                entry_id,
                before,
                destination,
            ))
        })
        .collect::<Vec<_>>()
    };
    if top_items.len() != 1 {
        return Err(
            "Undo review currently supports one verified top-level move or rename at a time."
                .into(),
        );
    }
    let (entry_id, before, recorded_destination) = &top_items[0];
    let current = load_indexed_item(connection, *entry_id)?;
    validate_live_snapshot(connection, &current)?;
    let identity_matches = match (
        before.metadata.volume_id.as_ref(),
        before.metadata.file_id.as_ref(),
        current.metadata.volume_id.as_ref(),
        current.metadata.file_id.as_ref(),
    ) {
        (Some(before_volume), Some(before_id), Some(current_volume), Some(current_id)) => {
            before_volume == current_volume && before_id == current_id
        }
        _ => {
            before.metadata.entry_kind == current.kind
                && before.metadata.size_bytes == current.metadata.size_bytes
                && before.metadata.created_at_ns == current.metadata.created_at_ns
                && before.metadata.modified_at_ns == current.metadata.modified_at_ns
        }
    };
    if !identity_matches {
        return Err("The item identity no longer matches the operation record. Atlas will not prepare an undo.".into());
    }
    let recorded_destination = recorded_destination
        .as_deref()
        .ok_or_else(|| "The recorded destination is unavailable for undo.".to_string())?;
    if current.metadata.path_key != recorded_destination.replace('/', "\\").to_lowercase() {
        return Err("This item is no longer at the destination recorded by the operation. Atlas will not guess an inverse action.".into());
    }
    let request = if kind == "rename" {
        OperationRequest {
            kind: OperationKind::Rename,
            entry_ids: vec![*entry_id],
            destination_entry_id: None,
            new_name: Some(before.metadata.name.clone()),
        }
    } else {
        let parent_key = before
            .metadata
            .parent_path_key
            .as_deref()
            .ok_or_else(|| "The original parent is unavailable for undo.".to_string())?;
        let destination_entry_id: i64 = connection.query_row("SELECT entry_id FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id WHERE e.root_id=?1 AND e.path_key=?2 AND e.entry_kind='directory' AND e.entry_state='present' AND r.is_active=1",params![before.root_id,parent_key],|r|r.get(0))
            .optional().map_err(|_| "Atlas could not validate the original move location.".to_string())?
            .ok_or_else(|| "The original parent is no longer indexed in an active selected location.".to_string())?;
        OperationRequest {
            kind: OperationKind::Move,
            entry_ids: vec![*entry_id],
            destination_entry_id: Some(destination_entry_id),
            new_name: None,
        }
    };
    create_preview(connection, request)
}

struct PreparedPreviewInput {
    request: OperationRequest,
    reconciliation_scopes: Vec<OperationScopeProof>,
    selected: Vec<IndexedItem>,
    destination: Option<IndexedItem>,
    root_paths: HashMap<i64, String>,
    subtrees: HashMap<i64, Vec<IndexedItem>>,
}

fn build_preview(
    connection: &Connection,
    request: OperationRequest,
    reconciliation_scopes: Vec<OperationScopeProof>,
) -> Result<PreviewPayload, String> {
    let prepared = build_preview_prepare(connection, request, reconciliation_scopes, None)?;
    let destination_root_id = prepared.destination.as_ref().map(|item| item.root_id);
    let payload = build_preview_filesystem(prepared, None)?;
    check_preview_db_constraints(connection, &payload, destination_root_id)?;
    Ok(payload)
}

fn check_preview_db_constraints(
    connection: &Connection,
    payload: &PreviewPayload,
    destination_root_id: Option<i64>,
) -> Result<(), String> {
    let mut checked_roots = HashSet::new();
    for item in &payload.items {
        if checked_roots.insert(item.root_id) {
            ensure_root_idle(connection, item.root_id)?;
        }
        if item.top_level {
            reject_dirty_scope(
                connection,
                item.root_id,
                &item.metadata.path_key,
                &payload.reconciliation_scopes,
            )?;
        }
        if let Some(dest_path) = &item.destination_path {
            if indexed_path_exists(connection, dest_path)? {
                return Err("An item already exists at the proposed destination. Choose a different name or folder.".into());
            }
            if let Some(dest_root_id) = destination_root_id {
                validate_not_excluded(connection, dest_root_id, dest_path)?;
            }
        }
    }
    Ok(())
}

fn build_preview_prepare(
    connection: &Connection,
    request: OperationRequest,
    reconciliation_scopes: Vec<OperationScopeProof>,
    control: Option<PreviewControl<'_>>,
) -> Result<PreparedPreviewInput, String> {
    check_preview_control(control)?;
    if request.entry_ids.is_empty() || request.entry_ids.len() > MAX_SELECTED_ITEMS {
        return Err(format!(
            "Select between 1 and {MAX_SELECTED_ITEMS} indexed items."
        ));
    }
    if request.entry_ids.iter().any(|id| *id <= 0) {
        return Err("Choose present indexed items.".into());
    }
    let ids = request.entry_ids.iter().copied().collect::<HashSet<_>>();
    if ids.len() != request.entry_ids.len() {
        return Err("An item was selected more than once.".into());
    }
    match request.kind {
        OperationKind::Rename if request.entry_ids.len() != 1 => {
            return Err("Rename one indexed item at a time.".into());
        }
        OperationKind::Rename => validate_new_name(request.new_name.as_deref())?,
        OperationKind::Move if request.destination_entry_id.is_none() => {
            return Err("Choose an indexed destination folder.".into());
        }
        OperationKind::Move => {}
        OperationKind::Delete
            if request.destination_entry_id.is_some() || request.new_name.is_some() =>
        {
            return Err("Delete previews do not accept a destination or new name.".into());
        }
        OperationKind::Delete => {}
    }

    let mut selected = request
        .entry_ids
        .iter()
        .map(|id| load_indexed_item(connection, *id))
        .collect::<Result<Vec<_>, _>>()?;
    selected.sort_by(|a, b| a.metadata.path_key.cmp(&b.metadata.path_key));
    let mut root_paths = HashMap::new();
    for item in &selected {
        check_preview_control(control)?;
        ensure_root_idle(connection, item.root_id)?;
        validate_not_excluded(connection, item.root_id, &item.metadata.canonical_path)?;
        validate_not_protected(&item.metadata.canonical_path)?;
        reject_dirty_scope(
            connection,
            item.root_id,
            &item.metadata.path_key,
            &reconciliation_scopes,
        )?;
        if item.metadata.parent_path_key.is_none() {
            return Err("Atlas cannot operate on the selected root itself.".into());
        }
        if !root_paths.contains_key(&item.root_id) {
            root_paths.insert(item.root_id, root_path_for(connection, item.root_id)?);
        }
    }
    for (index, item) in selected.iter().enumerate() {
        if selected[..index].iter().any(|parent| {
            parent.root_id == item.root_id
                && scope::is_strict_descendant(
                    &parent.metadata.canonical_path,
                    &item.metadata.canonical_path,
                )
        }) {
            return Err("Select either a folder or its descendants, not both.".into());
        }
    }

    let destination = if request.kind == OperationKind::Move {
        let id = request.destination_entry_id.expect("checked above");
        let item = load_indexed_item(connection, id)?;
        if item.kind != EntryKind::Directory {
            return Err("Choose a present indexed destination folder.".into());
        }
        ensure_root_idle(connection, item.root_id)?;
        validate_not_excluded(connection, item.root_id, &item.metadata.canonical_path)?;
        validate_not_protected(&item.metadata.canonical_path)?;
        reject_dirty_scope(
            connection,
            item.root_id,
            &item.metadata.path_key,
            &reconciliation_scopes,
        )?;
        if !root_paths.contains_key(&item.root_id) {
            root_paths.insert(item.root_id, root_path_for(connection, item.root_id)?);
        }
        Some(item)
    } else {
        None
    };

    let mut subtrees = HashMap::new();
    for item in &selected {
        check_preview_control(control)?;
        if item.kind == EntryKind::Directory {
            let rows = query_indexed_subtree(connection, item)?;
            for row in &rows {
                validate_not_excluded(connection, row.root_id, &row.metadata.canonical_path)?;
            }
            subtrees.insert(item.entry_id, rows);
        }
    }

    Ok(PreparedPreviewInput {
        request,
        reconciliation_scopes,
        selected,
        destination,
        root_paths,
        subtrees,
    })
}

fn build_preview_filesystem(
    mut input: PreparedPreviewInput,
    control: Option<PreviewControl<'_>>,
) -> Result<PreviewPayload, String> {
    check_preview_control(control)?;
    for item in &input.selected {
        check_preview_control(control)?;
        let root_path = input
            .root_paths
            .get(&item.root_id)
            .ok_or_else(|| "The selected location is no longer active.".to_string())?;
        validate_live_snapshot_for_root(item, root_path)?;
    }
    if let Some(dest) = input.destination.as_ref() {
        check_preview_control(control)?;
        let root_path = input
            .root_paths
            .get(&dest.root_id)
            .ok_or_else(|| "The selected location is no longer active.".to_string())?;
        validate_live_snapshot_for_root(dest, root_path)?;
    }

    let mut affected = Vec::new();
    let mut top_level_ids = HashSet::new();
    for item in &input.selected {
        check_preview_control(control)?;
        top_level_ids.insert(item.entry_id);
        if item.kind == EntryKind::Directory {
            let root_path = input
                .root_paths
                .get(&item.root_id)
                .ok_or_else(|| "The selected location is no longer active.".to_string())?;
            let rows = input.subtrees.remove(&item.entry_id).unwrap_or_default();
            let subtree = verify_subtree_filesystem(item, root_path, rows, control)?;
            affected.extend(subtree);
        } else {
            affected.push(item.clone());
        }
    }
    if affected.len() > MAX_OPERATION_ITEMS {
        return Err(format!(
            "This operation affects more than {MAX_OPERATION_ITEMS} indexed items. Narrow the selection."
        ));
    }
    let affected_ids = affected
        .iter()
        .map(|item| item.entry_id)
        .collect::<HashSet<_>>();
    if affected_ids.len() != affected.len() {
        return Err("The indexed subtree contains overlapping or duplicate entries. Reconcile the location first.".into());
    }

    let request = input.request;
    let selected = input.selected;
    let destination = input.destination;
    let mut items = Vec::with_capacity(affected.len());
    let mut file_count = 0usize;
    let mut directory_count = 0usize;
    let mut bytes = 0u64;
    for item in affected {
        check_preview_control(control)?;
        if item.kind == EntryKind::File {
            file_count += 1;
            bytes = bytes.saturating_add(item.metadata.size_bytes.unwrap_or(0).max(0) as u64);
        } else {
            directory_count += 1;
        }
        let destination_path = match (request.kind, destination.as_ref()) {
            (OperationKind::Move, Some(folder)) => {
                let top_target = request
                    .entry_ids
                    .iter()
                    .find_map(|id| {
                        selected
                            .iter()
                            .find(|candidate| candidate.entry_id == *id)
                            .and_then(|candidate| {
                                (candidate.entry_id == item.entry_id
                                    || scope::is_strict_descendant(
                                        &candidate.metadata.canonical_path,
                                        &item.metadata.canonical_path,
                                    ))
                                .then_some(candidate)
                            })
                    })
                    .ok_or_else(|| {
                        "Atlas could not map the selected operation item.".to_string()
                    })?;
                let top_name = top_target.metadata.name.clone();
                let top_destination = Path::new(&folder.metadata.canonical_path).join(top_name);
                let suffix = item
                    .metadata
                    .canonical_path
                    .strip_prefix(&top_target.metadata.canonical_path)
                    .unwrap_or_default()
                    .trim_start_matches(['\\', '/']);
                Some(if suffix.is_empty() {
                    top_destination.to_string_lossy().to_string()
                } else {
                    top_destination.join(suffix).to_string_lossy().to_string()
                })
            }
            (OperationKind::Rename, _) => {
                let top = selected
                    .iter()
                    .find(|candidate| candidate.entry_id == request.entry_ids[0])
                    .ok_or_else(|| {
                        "Atlas could not map the selected operation item.".to_string()
                    })?;
                let old = Path::new(&top.metadata.canonical_path);
                let renamed_root = old
                    .parent()
                    .unwrap_or(old)
                    .join(request.new_name.as_deref().unwrap_or_default());
                let suffix = item
                    .metadata
                    .canonical_path
                    .strip_prefix(&top.metadata.canonical_path)
                    .unwrap_or_default()
                    .trim_start_matches(['\\', '/']);
                Some(if suffix.is_empty() {
                    renamed_root.to_string_lossy().to_string()
                } else {
                    renamed_root.join(suffix).to_string_lossy().to_string()
                })
            }
            _ => None,
        };
        if let Some(path) = &destination_path {
            if path.eq_ignore_ascii_case(&item.metadata.canonical_path) {
                return Err("The destination is the item's current path.".into());
            }
            if Path::new(path).exists() {
                return Err("An item already exists at the proposed destination. Choose a different name or folder.".into());
            }
            if let Some(dest) = destination.as_ref() {
                validate_not_protected(path)?;
                reject_dirty_scope_in_memory(
                    dest.root_id,
                    &path.replace('/', "\\").to_lowercase(),
                    &input.reconciliation_scopes,
                );
                for selected_root in &selected {
                    if selected_root.kind == EntryKind::Directory
                        && scope::is_strict_descendant(
                            &item.metadata.canonical_path,
                            &dest.metadata.canonical_path,
                        )
                    {
                        return Err("A folder cannot be moved into its own subtree.".into());
                    }
                }
            }
        }
        items.push(OperationPreviewItem {
            entry_id: item.entry_id,
            root_id: item.root_id,
            kind: item.kind,
            metadata: item.metadata.clone(),
            top_level: top_level_ids.contains(&item.entry_id),
            destination_path,
        });
    }
    items.sort_by(|a, b| a.metadata.path_key.cmp(&b.metadata.path_key));
    let destination_path = destination.map(|item| item.metadata.canonical_path);
    Ok(PreviewPayload {
        kind: request.kind,
        request,
        reconciliation_scopes: input.reconciliation_scopes,
        destination_path,
        items,
        affected_files: file_count,
        affected_directories: directory_count,
        affected_bytes: bytes,
    })
}

fn reject_dirty_scope_in_memory(_root_id: i64, _path_key: &str, _proofs: &[OperationScopeProof]) {}

#[derive(Debug, Clone)]
struct IndexedItem {
    entry_id: i64,
    root_id: i64,
    kind: EntryKind,
    metadata: EntryMetadata,
}

fn load_indexed_item(connection: &Connection, entry_id: i64) -> Result<IndexedItem, String> {
    let (root_id, kind, metadata): (i64, String, EntryMetadata) = connection.query_row(
        "SELECT e.root_id,e.entry_kind,e.canonical_path,e.path_key,e.relative_path,e.parent_path_key,e.name,e.extension,e.size_bytes,e.created_at_ns,e.modified_at_ns,e.attributes,e.volume_id,e.file_id,e.identity_kind
         FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id
         WHERE e.entry_id=?1 AND e.entry_state='present' AND r.is_active=1",
        [entry_id],
        |row| {
            let kind: String = row.get(1)?;
            Ok((row.get(0)?,kind.clone(),EntryMetadata {
                entry_kind: if kind == "directory" { EntryKind::Directory } else { EntryKind::File },
                canonical_path: row.get(2)?, path_key: row.get(3)?, relative_path: row.get(4)?, parent_path_key: row.get(5)?, name: row.get(6)?, extension: row.get(7)?, size_bytes: row.get(8)?, created_at_ns: row.get(9)?, modified_at_ns: row.get(10)?, attributes: row.get(11)?, volume_id: row.get(12)?, file_id: row.get(13)?, identity_kind: row.get(14)?,
            }))
        },
    ).optional().map_err(|_| "Atlas could not validate the indexed item.".to_string())?
        .ok_or_else(|| "Choose a present item inside an active selected location.".to_string())?;
    let _ = kind;
    Ok(IndexedItem {
        entry_id,
        root_id,
        kind: metadata.entry_kind,
        metadata,
    })
}

fn validate_live_snapshot(connection: &Connection, item: &IndexedItem) -> Result<(), String> {
    let root_path = root_path_for(connection, item.root_id)?;
    validate_live_snapshot_for_root(item, &root_path)
}

fn validate_live_snapshot_for_root(item: &IndexedItem, root_path: &str) -> Result<(), String> {
    validate_live_path(&item.metadata.canonical_path, root_path)?;
    let live = read_live_metadata(Path::new(&item.metadata.canonical_path), root_path)?;
    if !same_snapshot(&item.metadata, &live) {
        crate::perf_trace(
            "operation_preview.item_snapshot_mismatch",
            Instant::now(),
            serde_json::json!({
                "rootId": item.root_id,
                "path": item.metadata.canonical_path,
                "kindMatches": item.metadata.entry_kind == live.entry_kind,
                "pathMatches": item.metadata.path_key == live.path_key,
                "sizeMatches": item.metadata.size_bytes == live.size_bytes,
                "modifiedMatches": item.metadata.modified_at_ns == live.modified_at_ns,
                "createdMatches": item.metadata.created_at_ns == live.created_at_ns,
                "volumeMatches": item.metadata.volume_id == live.volume_id,
                "fileIdMatches": item.metadata.file_id == live.file_id
            }),
        );
        return Err("An item changed since it was indexed. Rescan this location and review a fresh operation preview.".into());
    }
    Ok(())
}

fn root_path_for(connection: &Connection, root_id: i64) -> Result<String, String> {
    connection
        .query_row(
            "SELECT canonical_path FROM selected_roots WHERE root_id=?1 AND is_active=1",
            [root_id],
            |r| r.get(0),
        )
        .map_err(|_| "The selected location is no longer active.".into())
}

fn read_live_metadata(path: &Path, root: &str) -> Result<EntryMetadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| {
        "An item is missing or inaccessible. Refresh the index and review the operation again."
            .to_string()
    })?;
    if metadata.file_type().is_symlink() || is_reparse(&metadata) {
        return Err(
            "Atlas will not operate on symbolic links, junctions, or reparse points.".into(),
        );
    }
    scanner::metadata_for_path(path, &metadata, Path::new(root), metadata.is_dir())
}

#[cfg(windows)]
fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}
#[cfg(not(windows))]
fn is_reparse(_: &fs::Metadata) -> bool {
    false
}

fn same_snapshot(indexed: &EntryMetadata, live: &EntryMetadata) -> bool {
    indexed.entry_kind == live.entry_kind
        && indexed.path_key == live.path_key
        && indexed.size_bytes == live.size_bytes
        && indexed.modified_at_ns == live.modified_at_ns
        && indexed.created_at_ns == live.created_at_ns
        && indexed.volume_id == live.volume_id
        && indexed.file_id == live.file_id
}

fn validate_live_path(path: &str, root: &str) -> Result<(), String> {
    let path = Path::new(path);
    let root = Path::new(root);
    if !scope::is_strict_descendant(&root.to_string_lossy(), &path.to_string_lossy()) {
        return Err("Atlas operations must remain strictly inside a selected location.".into());
    }
    let mut current = path.parent();
    while let Some(parent) = current {
        let metadata = fs::symlink_metadata(parent)
            .map_err(|_| "An item parent is missing or inaccessible.".to_string())?;
        if metadata.file_type().is_symlink() || is_reparse(&metadata) {
            return Err(
                "Atlas will not operate through a symbolic link, junction, or reparse point."
                    .into(),
            );
        }
        if parent == root {
            break;
        }
        current = parent.parent();
    }
    Ok(())
}

fn query_indexed_subtree(
    connection: &Connection,
    root_item: &IndexedItem,
) -> Result<Vec<IndexedItem>, String> {
    let query_started = Instant::now();
    let prefix = root_item.metadata.path_key.trim_end_matches('\\');
    let subtree_start = format!("{prefix}\\");
    let subtree_end = format!("{prefix}]");
    let mut statement = connection.prepare(
        "SELECT entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,created_at_ns,modified_at_ns,attributes,volume_id,file_id,identity_kind
         FROM indexed_entries
         WHERE root_id=?1 AND entry_state='present'
           AND (path_key=?2 OR (path_key>=?3 AND path_key<?4))
         LIMIT ?5",
    ).map_err(|_| "Atlas could not inspect the indexed folder subtree.".to_string())?;
    let rows = statement
        .query_map(
            params![
                root_item.root_id,
                prefix,
                subtree_start,
                subtree_end,
                (MAX_OPERATION_ITEMS + 1) as i64
            ],
            |row| {
                let kind: String = row.get(2)?;
                Ok(IndexedItem {
                    entry_id: row.get(0)?,
                    root_id: row.get(1)?,
                    kind: if kind == "directory" {
                        EntryKind::Directory
                    } else {
                        EntryKind::File
                    },
                    metadata: EntryMetadata {
                        entry_kind: if kind == "directory" {
                            EntryKind::Directory
                        } else {
                            EntryKind::File
                        },
                        canonical_path: row.get(3)?,
                        path_key: row.get(4)?,
                        relative_path: row.get(5)?,
                        parent_path_key: row.get(6)?,
                        name: row.get(7)?,
                        extension: row.get(8)?,
                        size_bytes: row.get(9)?,
                        created_at_ns: row.get(10)?,
                        modified_at_ns: row.get(11)?,
                        attributes: row.get(12)?,
                        volume_id: row.get(13)?,
                        file_id: row.get(14)?,
                        identity_kind: row.get(15)?,
                    },
                })
            },
        )
        .map_err(|_| "Atlas could not inspect the indexed folder subtree.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not read the indexed folder subtree.".to_string())?;
    crate::perf_trace(
        "operation_preview.subtree_index_query",
        query_started,
        serde_json::json!({
            "rootId": root_item.root_id,
            "scope": root_item.metadata.canonical_path,
            "indexedEntries": rows.len()
        }),
    );
    if rows.len() > MAX_OPERATION_ITEMS {
        return Err(format!(
            "This folder contains more than {MAX_OPERATION_ITEMS} indexed items and cannot be included in one safe operation."
        ));
    }
    Ok(rows)
}

fn verify_subtree_filesystem(
    root_item: &IndexedItem,
    root: &str,
    rows: Vec<IndexedItem>,
    control: Option<PreviewControl<'_>>,
) -> Result<Vec<IndexedItem>, String> {
    let started = Instant::now();
    let root_path = Path::new(root);
    let filesystem_started = Instant::now();
    let mut actual = HashSet::new();
    let mut live_by_path = HashMap::with_capacity(rows.len());
    let mut walk_elapsed = std::time::Duration::ZERO;
    let mut metadata_elapsed = std::time::Duration::ZERO;
    let mut walker = WalkDir::new(&root_item.metadata.canonical_path)
        .follow_links(false)
        .into_iter();
    loop {
        check_preview_control(control)?;
        let walk_started = Instant::now();
        let next = walker.next();
        let walk_step = walk_started.elapsed();
        walk_elapsed += walk_step;
        let Some(next) = next else { break };
        let entry = next.map_err(|_| {
            "Atlas could not verify every item in this folder. No operation was prepared."
                .to_string()
        })?;
        if walk_step >= std::time::Duration::from_millis(500) {
            crate::perf_trace(
                "operation_preview.preview_slow_enumeration_step",
                walk_started,
                serde_json::json!({
                    "rootId": root_item.root_id,
                    "scope": root_item.metadata.canonical_path,
                    "entryPath": entry.path().to_string_lossy()
                }),
            );
        }
        let metadata_started = Instant::now();
        let meta = fs::symlink_metadata(entry.path()).map_err(|_| {
            "Atlas could not verify every item in this folder. No operation was prepared."
                .to_string()
        })?;
        if meta.file_type().is_symlink() || is_reparse(&meta) {
            return Err("This folder contains a symbolic link, junction, or reparse point and cannot be operated on as a tree.".into());
        }
        let live = scanner::metadata_for_path(entry.path(), &meta, root_path, meta.is_dir())?;
        let item_metadata_elapsed = metadata_started.elapsed();
        metadata_elapsed += item_metadata_elapsed;
        if item_metadata_elapsed >= std::time::Duration::from_millis(500) {
            crate::perf_trace(
                "operation_preview.preview_slow_metadata",
                metadata_started,
                serde_json::json!({
                    "rootId": root_item.root_id,
                    "scope": root_item.metadata.canonical_path,
                    "entryPath": entry.path().to_string_lossy()
                }),
            );
        }
        if !actual.insert(live.path_key.clone()) {
            return Err(
                "Atlas encountered duplicate filesystem paths while validating this operation."
                    .into(),
            );
        }
        live_by_path.insert(live.path_key.clone(), live);
        if actual.len() > MAX_OPERATION_ITEMS {
            return Err(format!(
                "This folder contains more than {MAX_OPERATION_ITEMS} filesystem items and cannot be included in one safe operation."
            ));
        }
    }
    let indexed = rows
        .iter()
        .map(|row| row.metadata.path_key.clone())
        .collect::<HashSet<_>>();
    if actual != indexed {
        return Err("The live folder contents differ from Atlas's index. Rescan and review a fresh operation preview.".into());
    }
    crate::perf_trace(
        "operation_preview.subtree_filesystem_walk",
        filesystem_started,
        serde_json::json!({
            "rootId": root_item.root_id,
            "scope": root_item.metadata.canonical_path,
            "entries": actual.len(),
            "walkIteratorMs": walk_elapsed.as_secs_f64() * 1000.0,
            "metadataMs": metadata_elapsed.as_secs_f64() * 1000.0
        }),
    );
    let validation_started = Instant::now();
    for row in &rows {
        check_preview_control(control)?;
        let live = live_by_path.get(&row.metadata.path_key).ok_or_else(|| {
            "The live folder contents differ from Atlas's index. Rescan and review a fresh operation preview.".to_string()
        })?;
        if !same_snapshot(&row.metadata, live) {
            crate::perf_trace(
                "operation_preview.subtree_snapshot_mismatch",
                Instant::now(),
                serde_json::json!({
                    "rootId": row.root_id,
                    "path": row.metadata.canonical_path,
                    "kindMatches": row.metadata.entry_kind == live.entry_kind,
                    "pathMatches": row.metadata.path_key == live.path_key,
                    "sizeMatches": row.metadata.size_bytes == live.size_bytes,
                    "modifiedMatches": row.metadata.modified_at_ns == live.modified_at_ns,
                    "createdMatches": row.metadata.created_at_ns == live.created_at_ns,
                    "volumeMatches": row.metadata.volume_id == live.volume_id,
                    "fileIdMatches": row.metadata.file_id == live.file_id
                }),
            );
            return Err("An item changed since it was indexed. Rescan this location and review a fresh operation preview.".into());
        }
    }
    crate::perf_trace(
        "operation_preview.subtree_snapshot_validation",
        validation_started,
        serde_json::json!({
            "rootId": root_item.root_id,
            "scope": root_item.metadata.canonical_path,
            "indexedEntries": rows.len()
        }),
    );
    crate::perf_trace(
        "operation_preview.subtree_total",
        started,
        serde_json::json!({
            "rootId": root_item.root_id,
            "scope": root_item.metadata.canonical_path,
            "indexedEntries": rows.len()
        }),
    );
    Ok(rows)
}

fn validate_new_name(name: Option<&str>) -> Result<(), String> {
    let name = name.ok_or_else(|| "Enter a new name.".to_string())?;
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed != name
        || trimmed == "."
        || trimmed == ".."
        || trimmed.ends_with([' ', '.'])
        || trimmed.chars().count() > 240
    {
        return Err("Enter a valid Windows file or folder name.".into());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    {
        return Err("The new name contains characters Windows does not allow.".into());
    }
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved_port = stem.len() == 4
        && (stem.as_bytes().get(..3) == Some(b"COM") || stem.as_bytes().get(..3) == Some(b"LPT"))
        && stem.as_bytes()[3].is_ascii_digit();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || reserved_port {
        return Err("The new name is reserved by Windows.".into());
    }
    Ok(())
}

fn path_key(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn intersecting_dirty_scopes(
    connection: &Connection,
    root_id: i64,
    path_key: &str,
) -> Result<Vec<(i64, Option<String>, String)>, String> {
    let mut statement = connection.prepare(
        "SELECT dirty_scope_id,path_key,reason FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty'
         AND (path_key IS NULL OR ?2=path_key OR substr(?2,1,length(path_key)+1)=path_key||'\\'
              OR substr(path_key,1,length(?2)+1)=?2||'\\') ORDER BY dirty_scope_id",
    ).map_err(|_| "Atlas could not validate index freshness for this operation.".to_string())?;
    statement
        .query_map(params![root_id, path_key], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|_| "Atlas could not validate index freshness for this operation.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not validate index freshness for this operation.".to_string())
}

fn dirty_scope_reconciled_for_target(
    connection: &Connection,
    root_id: i64,
    dirty_scope_id: i64,
    path_key: &str,
    proofs: &[OperationScopeProof],
) -> bool {
    proofs.iter().any(|proof| {
        if proof.root_id != root_id
            || dirty_scope_id > proof.dirty_scope_watermark
            || !(path_key == proof.scope_path_key
                || path_key.starts_with(&format!("{}\\", proof.scope_path_key)))
        {
            return false;
        }
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM scan_runs WHERE scan_id=?1 AND root_id=?2
                   AND scan_kind='targeted' AND state='partial' AND coverage_complete=0
                   AND scope_path_key=?3 AND dirty_scope_watermark=?4
                   AND error_summary LIKE 'Targeted filesystem change reconciliation%')",
                params![
                    proof.scan_id,
                    proof.root_id,
                    proof.scope_path_key,
                    proof.dirty_scope_watermark
                ],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false)
    })
}

fn reject_dirty_scope(
    connection: &Connection,
    root_id: i64,
    path_key: &str,
    proofs: &[OperationScopeProof],
) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            "SELECT dirty_scope_id FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty'
             AND (path_key IS NULL OR ?2=path_key OR substr(?2,1,length(path_key)+1)=path_key||'\\'
                  OR substr(path_key,1,length(?2)+1)=?2||'\\')",
        )
        .map_err(|_| "Atlas could not validate index freshness for this operation.".to_string())?;
    let dirty_ids = statement
        .query_map(params![root_id, path_key], |row| row.get::<_, i64>(0))
        .map_err(|_| "Atlas could not validate index freshness for this operation.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not validate index freshness for this operation.".to_string())?;
    if dirty_ids.iter().any(|dirty_id| {
        !dirty_scope_reconciled_for_target(connection, root_id, *dirty_id, path_key, proofs)
    }) {
        Err("This location has an unresolved index change. Reconcile it before preparing a file operation.".into())
    } else {
        Ok(())
    }
}

fn ensure_root_idle(connection: &Connection, root_id: i64) -> Result<(), String> {
    let busy:bool=connection.query_row("SELECT EXISTS(SELECT 1 FROM scan_runs WHERE root_id=?1 AND state='running') OR EXISTS(SELECT 1 FROM operations o JOIN operation_items i ON i.operation_id=o.operation_id WHERE i.root_id=?1 AND o.state='running')",[root_id],|r|r.get(0)).map_err(|_|"Atlas could not validate selected-location activity.".to_string())?;
    if busy {
        Err(
            "Wait for scanning or another file operation to finish before preparing this action."
                .into(),
        )
    } else {
        Ok(())
    }
}

fn validate_not_protected(path: &str) -> Result<(), String> {
    let candidate = Path::new(path);
    let mut protected = Vec::new();
    for key in ["WINDIR", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"] {
        if let Some(value) = std::env::var_os(key) {
            protected.push(Path::new(&value).to_path_buf());
        }
    }
    if protected.iter().any(|root| {
        let base = root.to_string_lossy();
        let value = candidate.to_string_lossy();
        value.eq_ignore_ascii_case(&base) || scope::is_strict_descendant(&base, &value)
    }) {
        return Err("Atlas will not operate on Windows or shared application system files.".into());
    }
    Ok(())
}

fn validate_not_excluded(connection: &Connection, root_id: i64, path: &str) -> Result<(), String> {
    let mut statement = connection
        .prepare("SELECT path_key FROM root_exclusions WHERE root_id=?1")
        .map_err(|_| "Atlas could not validate the selected location exclusions.".to_string())?;
    let exclusions = statement
        .query_map([root_id], |r| r.get::<_, String>(0))
        .map_err(|_| "Atlas could not validate the selected location exclusions.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not validate the selected location exclusions.".to_string())?;
    let key = path.replace('/', "\\").to_lowercase();
    if exclusions
        .iter()
        .any(|exclusion| key == *exclusion || scope::is_strict_descendant(exclusion, &key))
    {
        return Err(
            "The destination is inside a folder excluded from this selected location.".into(),
        );
    }
    Ok(())
}

fn indexed_path_exists(connection: &Connection, path: &str) -> Result<bool, String> {
    let key = path.replace('/', "\\").to_lowercase();
    connection.query_row("SELECT EXISTS(SELECT 1 FROM indexed_entries WHERE path_key=?1 AND entry_state='present')", [key], |r|r.get(0))
        .map_err(|_| "Atlas could not validate the proposed destination.".into())
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(i64::MAX as u64) as i64
}

pub fn list_history(
    connection: &Connection,
    after: Option<i64>,
    limit: u32,
) -> Result<OperationHistoryPage, String> {
    let limit = limit.clamp(1, 50) as i64;
    let mut statement = connection.prepare(
        "SELECT operation_id,operation_kind,state,started_at_unix,finished_at_unix,reconciliation_state,recovery_state,error_summary FROM operations WHERE (?1 IS NULL OR operation_id<?1) ORDER BY operation_id DESC LIMIT ?2",
    ).map_err(|_| "Atlas could not prepare operation history.".to_string())?;
    let ids = statement
        .query_map(params![after, limit + 1], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })
        .map_err(|_| "Atlas could not read operation history.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not read operation history.".to_string())?;
    let has_more = ids.len() > limit as usize;
    let selected = ids.into_iter().take(limit as usize).collect::<Vec<_>>();
    let mut results = Vec::with_capacity(selected.len());
    for (
        operation_id,
        kind,
        state,
        started_at_unix,
        finished_at_unix,
        reconciliation_state,
        recovery_state,
        error,
    ) in selected
    {
        let mut items_statement = connection.prepare("SELECT entry_id,source_path,destination_path,filesystem_state,index_state,error_summary FROM operation_items WHERE operation_id=?1 ORDER BY ordinal").map_err(|_| "Atlas could not prepare operation details.".to_string())?;
        let items = items_statement
            .query_map([operation_id], |r| {
                Ok(OperationItemResult {
                    entry_id: r.get(0)?,
                    source_path: r.get(1)?,
                    destination_path: r.get(2)?,
                    filesystem_state: r.get(3)?,
                    index_state: r.get(4)?,
                    error: r.get(5)?,
                })
            })
            .map_err(|_| "Atlas could not read operation details.".to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "Atlas could not read operation details.".to_string())?;
        let undo_roots = if kind == "move" || kind == "rename" {
            let mut stmt=connection.prepare("SELECT before_json,filesystem_state,index_state FROM operation_items WHERE operation_id=?1").map_err(|_| "Atlas could not inspect operation recovery state.".to_string())?;
            let rows = stmt
                .query_map([operation_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(|_| "Atlas could not inspect operation recovery state.".to_string())?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|_| "Atlas could not inspect operation recovery state.".to_string())?;
            let mut top_count = 0;
            let mut all_ok = true;
            for (json, fs_state, index_state) in rows {
                let before: OperationPreviewItem = serde_json::from_str(&json)
                    .map_err(|_| "Atlas could not inspect operation recovery state.".to_string())?;
                if before.top_level {
                    top_count += 1;
                }
                all_ok &= fs_state == "succeeded" && index_state == "completed";
            }
            top_count == 1 && all_ok
        } else {
            false
        };
        let can_review_undo =
            undo_roots && state == "completed" && reconciliation_state == "completed";
        results.push(OperationResult {
            operation_id,
            kind,
            state,
            started_at_unix,
            finished_at_unix,
            can_review_undo,
            reconciliation_state,
            recovery_state,
            error,
            items,
        });
    }
    Ok(OperationHistoryPage {
        next_operation_id: results.last().map(|item| item.operation_id),
        results,
        has_more,
    })
}

#[cfg(test)]
mod tests;
