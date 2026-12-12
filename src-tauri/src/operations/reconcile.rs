use rusqlite::{Connection, OptionalExtension, params};

use super::{OperationPreviewItem, OperationRecordItem, OperationResult, VerifiedOutcome};

/// Persists the executor's per-item observation before any index mutation. This is the durable
/// boundary used by startup recovery when a process exits between the Shell side effect and SQL.
pub fn record_filesystem_outcome(
    connection: &mut Connection,
    operation_item_id: i64,
    outcome: &VerifiedOutcome,
) -> Result<(), String> {
    if !matches!(
        outcome.state.as_str(),
        "succeeded" | "failed" | "skipped" | "ambiguous"
    ) {
        return Err("The filesystem executor returned an invalid outcome.".into());
    }
    let json = serde_json::to_string(outcome)
        .map_err(|_| "Atlas could not record the filesystem outcome.".to_string())?;
    let changed = connection.execute(
        "UPDATE operation_items SET filesystem_state=?1,filesystem_outcome_json=?2,error_summary=?3
         WHERE operation_item_id=?4 AND filesystem_state='pending'",
        params![outcome.state, json, outcome.message, operation_item_id],
    ).map_err(|_| "Atlas could not record the filesystem outcome.".to_string())?;
    if changed != 1 {
        return Err("The operation item was already recorded or no longer exists.".into());
    }
    Ok(())
}

pub fn reconcile_operation(
    connection: &mut Connection,
    operation_id: i64,
) -> Result<OperationResult, String> {
    connection.execute("UPDATE operation_items SET index_state='completed' WHERE operation_id=?1 AND filesystem_state IN ('failed','skipped') AND index_state='pending'",[operation_id])
        .map_err(|_| "Atlas could not record items that did not change.".to_string())?;
    connection.execute("UPDATE operation_items SET index_state='needs_review' WHERE operation_id=?1 AND filesystem_state='ambiguous' AND index_state='pending'",[operation_id])
        .map_err(|_| "Atlas could not record items that need review.".to_string())?;
    let items = load_items(connection, operation_id)?;
    connection
        .execute(
            "UPDATE directory_usage_state SET state='dirty',updated_at_unix=unixepoch()
             WHERE root_id IN (SELECT DISTINCT root_id FROM operation_items
                               WHERE operation_id=?1 AND filesystem_state='succeeded')
               AND baseline_valid=1",
            [operation_id],
        )
        .map_err(|_| "Atlas could not mark operation aggregates as updating.".to_string())?;
    let mut failed = false;
    let mut ambiguous = false;
    for item in items
        .iter()
        .filter(|item| item.filesystem_state == "succeeded" && item.index_state == "pending")
    {
        let outcome: VerifiedOutcome = serde_json::from_str(
            item.filesystem_outcome.as_deref().unwrap_or("{}"),
        )
        .map_err(|_| {
            "A verified filesystem outcome could not be read. The index requires review."
                .to_string()
        })?;
        let covered_by_directory = items.iter().any(|directory| {
            directory.operation_item_id != item.operation_item_id
                && directory.before.top_level
                && directory.before.kind == crate::repository::EntryKind::Directory
                && directory.root_id == item.root_id
                && item
                    .before
                    .metadata
                    .path_key
                    .starts_with(&format!("{}\\", directory.before.metadata.path_key))
        });
        if let Err(error) = reconcile_one(
            connection,
            operation_id,
            item,
            &outcome,
            covered_by_directory,
        ) {
            failed = true;
            mark_dirty(
                connection,
                operation_id,
                item.root_id,
                &item.before.metadata.path_key,
                &error,
            )?;
            connection.execute(
                "UPDATE operation_items SET index_state='dirty',error_summary=?1 WHERE operation_item_id=?2",
                params![error, item.operation_item_id],
            ).map_err(|_| "Atlas could not record the failed index reconciliation.".to_string())?;
        }
    }
    let items = load_items(connection, operation_id)?;
    let has_ambiguous = items
        .iter()
        .any(|item| item.filesystem_state == "ambiguous");
    let has_index_error = items.iter().any(|item| {
        matches!(
            item.index_state.as_str(),
            "dirty" | "failed" | "needs_review"
        )
    });
    let has_partial_directory_action = items.iter().any(|top| {
        top.before.top_level
            && top.before.kind == crate::repository::EntryKind::Directory
            && top.filesystem_state == "succeeded"
            && items.iter().any(|child| {
                child.root_id == top.root_id
                    && (child.entry_id == top.entry_id
                        || child
                            .before
                            .metadata
                            .path_key
                            .starts_with(&format!("{}\\", top.before.metadata.path_key)))
                    && (child.filesystem_state != "succeeded" || child.index_state != "completed")
            })
    });
    let aggregate_outcome_uncertain =
        has_ambiguous || has_index_error || has_partial_directory_action;
    if aggregate_outcome_uncertain {
        for item in &items {
            if item.filesystem_state == "ambiguous"
                || item.index_state == "dirty"
                || (item.before.kind == crate::repository::EntryKind::Directory
                    && item.filesystem_state == "succeeded")
            {
                mark_dirty(
                    connection,
                    operation_id,
                    item.root_id,
                    &item.before.metadata.path_key,
                    "A filesystem result was ambiguous or could not be reconciled exactly.",
                )?;
                if has_partial_directory_action
                    && item.before.top_level
                    && item.before.kind == crate::repository::EntryKind::Directory
                {
                    connection.execute(
                        "UPDATE directory_usage_state SET baseline_valid=0,state='dirty',source_scan_id=NULL WHERE root_id=?1",
                        [item.root_id],
                    ).map_err(|_| "Atlas could not invalidate uncertain directory totals.".to_string())?;
                }
            }
        }
    } else {
        connection
            .execute(
                "UPDATE directory_usage_state SET state='ready',updated_at_unix=unixepoch()
                 WHERE root_id IN (SELECT DISTINCT root_id FROM operation_items
                                   WHERE operation_id=?1 AND filesystem_state='succeeded')
                   AND baseline_valid=1",
                [operation_id],
            )
            .map_err(|_| "Atlas could not publish reconciled directory aggregates.".to_string())?;
    }
    let mut filesystem_failed = false;
    let mut filesystem_succeeded = false;
    for item in &items {
        failed |= item.index_state == "dirty" || item.index_state == "failed";
        ambiguous |= item.filesystem_state == "ambiguous" || item.index_state == "needs_review";
        filesystem_failed |=
            item.filesystem_state == "failed" || item.filesystem_state == "skipped";
        filesystem_succeeded |= item.filesystem_state == "succeeded";
    }
    let state = if ambiguous {
        "needs_review"
    } else if failed || (filesystem_failed && filesystem_succeeded) {
        "partial"
    } else if filesystem_failed {
        "failed"
    } else {
        "completed"
    };
    let reconciliation = if ambiguous {
        "needs_review"
    } else if failed {
        "dirty"
    } else {
        "completed"
    };
    connection.execute(
        "UPDATE operations SET state=?1,reconciliation_state=?2,finished_at_unix=unixepoch(),
          recovery_state=CASE WHEN ?2='needs_review' THEN 'needs_review' ELSE 'unavailable' END WHERE operation_id=?3",
        params![state, reconciliation, operation_id],
    ).map_err(|_| "Atlas could not finish operation reconciliation.".to_string())?;
    super::history_result(connection, operation_id)
}

fn reconcile_one(
    connection: &mut Connection,
    operation_id: i64,
    item: &OperationRecordItem,
    outcome: &VerifiedOutcome,
    covered_by_directory: bool,
) -> Result<(), String> {
    let tx = connection
        .transaction()
        .map_err(|_| "Atlas could not start index reconciliation.".to_string())?;
    if item.before.metadata.entry_kind == crate::repository::EntryKind::File
        && outcome.state != "succeeded"
    {
        return Err("The filesystem outcome was not verified.".into());
    }
    let mut new_root_id = None;
    match outcome.actual_metadata.as_ref() {
        None => {
            let changed = tx
                .execute(
                    "UPDATE indexed_entries SET entry_state='missing',last_operation_id=?1
                 WHERE entry_id=?2 AND root_id=?3 AND path_key=?4 AND entry_state='present'",
                    params![
                        operation_id,
                        item.entry_id,
                        item.root_id,
                        item.before.metadata.path_key
                    ],
                )
                .map_err(|_| "Atlas could not update the indexed deletion.".to_string())?;
            if changed != 1 {
                return Err(
                    "The indexed item no longer matches the verified operation preview.".into(),
                );
            }
        }
        Some(metadata) => {
            if outcome.actual_path.as_deref() != Some(metadata.canonical_path.as_str()) {
                return Err("The verified path and metadata did not agree.".into());
            }
            let root_id = find_root(&tx, &metadata.canonical_path)?;
            new_root_id = Some(root_id);
            let root_path: String = tx
                .query_row(
                    "SELECT canonical_path FROM selected_roots WHERE root_id=?1",
                    [root_id],
                    |r| r.get(0),
                )
                .map_err(|_| "The destination selected location is unavailable.".to_string())?;
            let relative = std::path::Path::new(&metadata.canonical_path)
                .strip_prefix(&root_path)
                .map_err(|_| {
                    "The verified destination is outside a selected location.".to_string()
                })?
                .to_string_lossy()
                .replace('/', "\\");
            let changed = tx.execute(
                "UPDATE indexed_entries SET root_id=?1,entry_kind=?2,canonical_path=?3,path_key=?4,relative_path=?5,parent_path_key=?6,name=?7,extension=?8,size_bytes=?9,created_at_ns=?10,modified_at_ns=?11,attributes=?12,volume_id=?13,file_id=?14,identity_kind=?15,entry_state='present',last_operation_id=?16
                 WHERE entry_id=?17 AND root_id=?18 AND path_key=?19 AND entry_state='present'",
                params![root_id, if metadata.entry_kind==crate::repository::EntryKind::Directory{"directory"}else{"file"},metadata.canonical_path,metadata.path_key,relative,metadata.parent_path_key,metadata.name,metadata.extension,metadata.size_bytes,metadata.created_at_ns,metadata.modified_at_ns,metadata.attributes,metadata.volume_id,metadata.file_id,metadata.identity_kind,operation_id,item.entry_id,item.root_id,item.before.metadata.path_key],
            ).map_err(|_| "Atlas could not update the indexed path.".to_string())?;
            if changed != 1 {
                return Err(
                    "The indexed item no longer matches the verified operation preview.".into(),
                );
            }
        }
    }
    let aggregate_ok = covered_by_directory
        || crate::repository::reconcile_operation_aggregate_change(
            &tx,
            item.root_id,
            &item.before.metadata,
            outcome
                .actual_metadata
                .as_ref()
                .and_then(|metadata| new_root_id.map(|root_id| (root_id, metadata))),
        )
        .map_err(|_| "Atlas could not update indexed folder totals.".to_string())?;
    if !aggregate_ok {
        return Err("Folder totals were already stale and need reconciliation.".into());
    }
    tx.execute(
        "UPDATE operation_items SET index_state='completed' WHERE operation_item_id=?1",
        [item.operation_item_id],
    )
    .map_err(|_| "Atlas could not record completed index reconciliation.".to_string())?;
    tx.commit()
        .map_err(|_| "Atlas could not commit index reconciliation.".to_string())?;
    Ok(())
}

fn find_root(connection: &Connection, path: &str) -> Result<i64, String> {
    connection.query_row(
        "SELECT root_id FROM selected_roots WHERE is_active=1 AND (?1=path_key OR substr(?1,1,length(path_key)+1)=path_key||'\\') ORDER BY length(path_key) DESC LIMIT 1",
        [path.replace('/',"\\").to_lowercase()], |r|r.get(0))
        .optional().map_err(|_| "Atlas could not identify the destination selected location.".to_string())?
        .ok_or_else(|| "The destination is not inside an active selected location.".to_string())
}

fn mark_dirty(
    connection: &Connection,
    operation_id: i64,
    root_id: i64,
    path_key: &str,
    reason: &str,
) -> Result<(), String> {
    connection.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,operation_id,reason)
         SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(
           SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND path_key=?2 AND operation_id=?3 AND state='dirty'
         )",
        params![root_id, path_key, operation_id, reason],
    ).map_err(|_| "Atlas could not record the index scope that needs reconciliation.".to_string())?;
    connection.execute(
        "UPDATE directory_usage_state SET state='dirty',source_scan_id=NULL,baseline_valid=0 WHERE root_id=?1",
        [root_id],
    ).map_err(|_| "Atlas could not invalidate directory totals for reconciliation.".to_string())?;
    Ok(())
}

fn load_items(
    connection: &Connection,
    operation_id: i64,
) -> Result<Vec<OperationRecordItem>, String> {
    let mut statement = connection.prepare(
        "SELECT operation_item_id,entry_id,root_id,before_json,destination_path,filesystem_state,filesystem_outcome_json,index_state FROM operation_items WHERE operation_id=?1 ORDER BY ordinal")
        .map_err(|_| "Atlas could not read operation reconciliation items.".to_string())?;
    statement
        .query_map([operation_id], |r| {
            let before: OperationPreviewItem = serde_json::from_str(&r.get::<_, String>(3)?)
                .map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(OperationRecordItem {
                operation_item_id: r.get(0)?,
                entry_id: r.get(1)?,
                root_id: r.get(2)?,
                before,
                destination_path: r.get(4)?,
                filesystem_state: r.get(5)?,
                filesystem_outcome: r.get(6)?,
                index_state: r.get(7)?,
            })
        })
        .map_err(|_| "Atlas could not read operation reconciliation items.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not read operation reconciliation items.".to_string())
}

pub fn recover_interrupted_operations(connection: &mut Connection) -> Result<u64, String> {
    let ids = {
        let mut statement = connection.prepare("SELECT operation_id FROM operations WHERE state='running' AND reconciliation_state IN ('pending','running')")
            .map_err(|_| "Atlas could not inspect interrupted operations.".to_string())?;
        statement
            .query_map([], |r| r.get::<_, i64>(0))
            .map_err(|_| "Atlas could not inspect interrupted operations.".to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|_| "Atlas could not inspect interrupted operations.".to_string())?
    };
    for id in &ids {
        let kind_text: String = connection
            .query_row(
                "SELECT operation_kind FROM operations WHERE operation_id=?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| "Atlas could not inspect interrupted operations.".to_string())?;
        let kind: super::OperationKind = serde_json::from_str(&format!("\"{kind_text}\""))
            .map_err(|_| "Atlas found an invalid interrupted operation record.".to_string())?;
        let items = load_items(connection, *id)?;
        for item in items.iter().filter(|i| i.filesystem_state == "pending") {
            let execution = super::OperationExecutionItem {
                operation_item_id: item.operation_item_id,
                kind,
                top_level: true,
                before: item.before.clone(),
                source_path: item.before.metadata.canonical_path.clone(),
                destination_path: item.destination_path.clone(),
            };
            let source_exists = std::path::Path::new(&execution.source_path).exists();
            let destination_exists = execution
                .destination_path
                .as_deref()
                .is_some_and(|path| std::path::Path::new(path).exists());
            let outcome = if kind == super::OperationKind::Delete {
                super::VerifiedOutcome{state:if source_exists{"failed"}else{"ambiguous"}.into(),actual_path:None,actual_metadata:None,message:Some(if source_exists{"Interrupted before Atlas could verify the delete; the indexed item is still present."}else{"The item disappeared during an interrupted delete, but Recycle Bin placement cannot be proven."}.into())}
            } else if kind != super::OperationKind::Delete && source_exists && !destination_exists {
                super::VerifiedOutcome{state:"failed".into(),actual_path:None,actual_metadata:None,message:Some("Interrupted before Atlas could verify the operation; the source remains at its original path.".into())}
            } else {
                super::observe_outcome(
                    connection,
                    &execution,
                    Some(
                        "Operation was interrupted; Atlas inspected the source and destination without retrying.",
                    ),
                )
            };
            if outcome.state == "ambiguous" {
                mark_dirty(
                    connection,
                    *id,
                    item.root_id,
                    &item.before.metadata.path_key,
                    "Operation interrupted before its outcome was durably recorded; this index scope requires review.",
                )?;
            }
            super::record_filesystem_outcome(connection, item.operation_item_id, &outcome)?;
        }
        reconcile_operation(connection, *id)?;
    }
    Ok(ids.len() as u64)
}
