use super::*;
use crate::migrations;
use rusqlite::Connection;
#[cfg(windows)]
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{SystemTime, UNIX_EPOCH},
};

fn operation_database() -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    migrations::migrate(&mut connection).unwrap();
    connection.execute("INSERT INTO selected_roots(canonical_path,path_key,is_active) VALUES('C:\\fixture','c:\\fixture',1)",[]).unwrap();
    connection
        .execute(
            "INSERT INTO scan_runs(root_id,state,coverage_complete) VALUES(1,'completed',1)",
            [],
        )
        .unwrap();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(1,'directory','C:\\fixture\\a','c:\\fixture\\a','a','c:\\fixture','a',NULL,0,1)",[]).unwrap();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,attributes,last_seen_scan_id) VALUES(1,'file','C:\\fixture\\a\\x.txt','c:\\fixture\\a\\x.txt','a\\x.txt','c:\\fixture\\a','x.txt','txt',12,0,1)",[]).unwrap();
    crate::repository::ensure_directory_usage_for_root(&mut connection, 1).unwrap();
    connection
}

#[test]
fn preview_metadata_uses_frontend_camel_case_and_reads_legacy_snake_case() {
    let mut connection = operation_database();
    let indexed = load_indexed_item(&connection, 2).unwrap();
    let metadata = indexed.metadata.clone();
    let preview = OperationPreview {
        plan_id: 1,
        kind: OperationKind::Delete,
        preview_digest: "test".into(),
        created_at_unix: 1,
        expires_at_unix: 2,
        affected_files: 1,
        affected_directories: 0,
        affected_bytes: 12,
        destination_path: None,
        items: vec![OperationPreviewItem {
            entry_id: indexed.entry_id,
            root_id: indexed.root_id,
            kind: indexed.kind,
            metadata: metadata.clone(),
            top_level: true,
            destination_path: None,
        }],
        warning: "test".into(),
    };

    let value = serde_json::to_value(&preview).unwrap();
    assert_eq!(
        value["items"][0]["metadata"]["canonicalPath"],
        "C:\\fixture\\a\\x.txt"
    );
    assert!(
        value["items"][0]["metadata"]
            .get("canonical_path")
            .is_none()
    );

    let mut legacy = serde_json::to_value(metadata.clone()).unwrap();
    let object = legacy.as_object_mut().unwrap();
    for (camel, snake) in [
        ("entryKind", "entry_kind"),
        ("canonicalPath", "canonical_path"),
        ("pathKey", "path_key"),
        ("relativePath", "relative_path"),
        ("parentPathKey", "parent_path_key"),
        ("sizeBytes", "size_bytes"),
        ("createdAtNs", "created_at_ns"),
        ("modifiedAtNs", "modified_at_ns"),
        ("volumeId", "volume_id"),
        ("fileId", "file_id"),
        ("identityKind", "identity_kind"),
    ] {
        let value = object.remove(camel).unwrap();
        object.insert(snake.into(), value);
    }
    assert_eq!(
        serde_json::from_value::<EntryMetadata>(legacy).unwrap(),
        metadata
    );
}

#[test]
fn absent_delete_with_shell_error_is_ambiguous_not_success() {
    let mut connection = operation_database();
    let indexed = load_indexed_item(&connection, 2).unwrap();
    let item = OperationExecutionItem {
        operation_item_id: 1,
        kind: OperationKind::Delete,
        top_level: true,
        before: OperationPreviewItem {
            entry_id: indexed.entry_id,
            root_id: indexed.root_id,
            kind: indexed.kind,
            metadata: indexed.metadata.clone(),
            top_level: true,
            destination_path: None,
        },
        source_path: indexed.metadata.canonical_path,
        destination_path: None,
    };
    let outcome = observe_outcome(&connection, &item, Some("Shell reported a failure."));
    assert_eq!(outcome.state, "ambiguous");
    assert!(
        outcome
            .message
            .unwrap()
            .contains("left the index unchanged")
    );
}

#[test]
fn undo_preview_never_offers_delete_restore_or_unreconciled_operations() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','completed','completed')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    assert!(
        preview_undo(&mut connection, operation_id)
            .unwrap_err()
            .contains("move or rename")
    );
    connection.execute("UPDATE operations SET operation_kind='move',reconciliation_state='dirty' WHERE operation_id=?1",[operation_id]).unwrap();
    assert!(
        preview_undo(&mut connection, operation_id)
            .unwrap_err()
            .contains("move or rename")
    );
}

#[test]
fn operation_history_uses_bounded_cursor_pages_with_kind_and_timestamps() {
    let mut connection = operation_database();
    for kind in ["move", "rename", "delete"] {
        connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES(?1,'{}','test','consumed',unixepoch()+60)",[kind]).unwrap();
        connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(?1,?2,'completed','completed')",params![connection.last_insert_rowid(),kind]).unwrap();
    }
    let first = list_history(&connection, None, 2).unwrap();
    assert_eq!(first.results.len(), 2);
    assert!(first.has_more);
    assert!(first.results.iter().all(|item| item.started_at_unix > 0));
    assert_eq!(first.results[0].kind, "delete");
    let next = list_history(&connection, first.next_operation_id, 2).unwrap();
    assert_eq!(next.results.len(), 1);
    assert!(!next.has_more);
}

#[test]
fn dirty_root_requests_only_the_selected_file_parent_for_scoped_reconciliation() {
    let mut connection = operation_database();
    connection.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture','incomplete root scan')",
        [],
    ).unwrap();
    let scopes = required_reconciliation_scopes(
        &connection,
        &OperationRequest {
            kind: OperationKind::Delete,
            entry_ids: vec![2],
            destination_entry_id: None,
            new_name: None,
        },
    )
    .unwrap();
    assert_eq!(scopes, vec![(1, "c:\\fixture\\a".into())]);
}

#[test]
fn scoped_reconciliation_allows_only_covered_old_dirty_records() {
    let mut connection = operation_database();
    connection.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture','incomplete root scan')",
        [],
    ).unwrap();
    let watermark: i64 = connection
        .query_row(
            "SELECT MAX(dirty_scope_id) FROM index_dirty_scopes",
            [],
            |r| r.get(0),
        )
        .unwrap();
    connection.execute(
        "INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind,dirty_scope_watermark,scope_path_key,error_summary,finished_at_unix) VALUES(1,'partial',0,'targeted',?1,'c:\\fixture\\a','Targeted filesystem change reconciliation; selected-root coverage remains partial.',unixepoch())",
        [watermark],
    ).unwrap();
    let proof = OperationScopeProof {
        root_id: 1,
        scope_path_key: "c:\\fixture\\a".into(),
        scan_id: connection.last_insert_rowid(),
        dirty_scope_watermark: watermark,
    };
    assert!(reject_dirty_scope(&connection, 1, "c:\\fixture\\a\\x.txt", &[]).is_err());
    reject_dirty_scope(
        &connection,
        1,
        "c:\\fixture\\a\\x.txt",
        std::slice::from_ref(&proof),
    )
    .unwrap();
    assert!(
        reject_dirty_scope(
            &connection,
            1,
            "c:\\fixture\\b\\keep.bin",
            std::slice::from_ref(&proof),
        )
        .is_err()
    );
    let root_still_dirty: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=1 AND state='dirty' AND path_key='c:\\fixture')",
        [],
        |r| r.get(0),
    ).unwrap();
    assert!(
        root_still_dirty,
        "scoped proof must not clear global dirty state"
    );

    connection.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture\\a','event during reconciliation')",
        [],
    ).unwrap();
    assert!(
        reject_dirty_scope(
            &connection,
            1,
            "c:\\fixture\\a\\x.txt",
            std::slice::from_ref(&proof)
        )
        .is_err()
    );
}

#[cfg(windows)]
#[test]
fn dirty_root_scoped_preview_reconciles_and_executes_disposable_delete() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!("atlas-dirty-operation-{unique}"));
    let folder = root_path.join("assignments");
    fs::create_dir_all(&folder).unwrap();
    let selected_path = folder.join(format!("Atlas-disposable-{unique}.txt"));
    let unrelated_path = folder.join("keep.txt");
    fs::write(&selected_path, b"disposable Atlas operation fixture").unwrap();
    fs::write(&unrelated_path, b"preserve this fixture").unwrap();

    let selected_root =
        crate::scope::validate_selected_directory(root_path.to_str().unwrap()).unwrap();
    let mut db = Connection::open_in_memory().unwrap();
    migrations::migrate(&mut db).unwrap();
    crate::repository::add_selected_root(
        &mut db,
        &selected_root.canonical_path,
        &selected_root.path_key,
    )
    .unwrap();
    let root_id = 1;
    let scan_id = crate::repository::begin_scan(&mut db, root_id).unwrap();
    let database = Arc::new(Mutex::new(db));
    let cancelled = AtomicBool::new(false);
    crate::scanner::run_scan(
        &database,
        scan_id,
        PathBuf::from(&selected_root.canonical_path).as_path(),
        &[],
        &cancelled,
        |_| {},
    )
    .unwrap();
    crate::repository::ensure_directory_usage_for_root(&mut database.lock().unwrap(), root_id)
        .unwrap();

    let entry_id: i64 = database
        .lock()
        .unwrap()
        .query_row(
            "SELECT entry_id FROM indexed_entries WHERE path_key=?1 AND entry_state='present'",
            [selected_path
                .to_string_lossy()
                .replace('/', "\\")
                .to_lowercase()],
            |row| row.get(0),
        )
        .unwrap();
    database.lock().unwrap().execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(?1,?2,'watcher gap requiring scoped reconciliation')",
        rusqlite::params![root_id, selected_root.path_key],
    ).unwrap();
    let request = OperationRequest {
        kind: OperationKind::Delete,
        entry_ids: vec![entry_id],
        destination_entry_id: None,
        new_name: None,
    };
    let scopes = required_reconciliation_scopes(&database.lock().unwrap(), &request).unwrap();
    assert_eq!(scopes.len(), 1);
    let (scope_root_id, scope_path_key) = &scopes[0];
    let refresh =
        crate::scanner::run_targeted_refresh(&database, *scope_root_id, Path::new(scope_path_key))
            .unwrap();
    crate::monitor::resolve_dirty(
        &database,
        *scope_root_id,
        &refresh.scope_path_key,
        refresh.dirty_scope_watermark,
    )
    .unwrap();
    let proof = OperationScopeProof {
        root_id: *scope_root_id,
        scope_path_key: refresh.scope_path_key,
        scan_id: refresh.scan_id,
        dirty_scope_watermark: refresh.dirty_scope_watermark,
    };
    let preview =
        create_preview_with_reconciled_scopes(&mut database.lock().unwrap(), request, vec![proof])
            .unwrap();
    assert_eq!(preview.items.len(), 1);
    assert_eq!(
        preview.items[0].metadata.canonical_path,
        selected_path.to_string_lossy()
    );
    assert!(selected_path.exists());
    assert!(unrelated_path.exists());
    let operation_count: i64 = database
        .lock()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM operations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        operation_count, 0,
        "preview creation must not execute or journal an operation"
    );
    let plan_state: String = database
        .lock()
        .unwrap()
        .query_row(
            "SELECT state FROM operation_plans WHERE plan_id=?1",
            [preview.plan_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(plan_state, "preview");

    let (operation_id, execution) = approve_preview(
        &mut database.lock().unwrap(),
        preview.plan_id,
        &preview.preview_digest,
    )
    .unwrap();
    let item = &execution[0];
    #[cfg(windows)]
    let shell_error = crate::operations::windows::perform(
        item.kind,
        &item.source_path,
        item.destination_path.as_deref(),
    )
    .err();
    let outcome = observe_outcome(&database.lock().unwrap(), item, shell_error.as_deref());
    record_filesystem_outcome(
        &mut database.lock().unwrap(),
        item.operation_item_id,
        &outcome,
    )
    .unwrap();
    let result = reconcile_operation(&mut database.lock().unwrap(), operation_id).unwrap();
    assert_eq!(result.state, "completed", "{result:?}");
    assert_eq!(result.reconciliation_state, "completed");
    assert!(!selected_path.exists());
    assert!(unrelated_path.exists());
    let entry_state: String = database
        .lock()
        .unwrap()
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=?1",
            [entry_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(entry_state, "missing");
    let root_remains_dirty: bool = database.lock().unwrap().query_row(
        "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=?1 AND state='dirty' AND path_key=?2)",
        rusqlite::params![root_id, selected_root.path_key],
        |row| row.get(0),
    ).unwrap();
    assert!(
        root_remains_dirty,
        "local operation must not clear the unresolved root-wide watcher gap"
    );
    let _ = fs::remove_dir_all(&root_path);
}

#[test]
fn unrelated_dirty_scope_does_not_schedule_refresh_for_selected_file() {
    let mut connection = operation_database();
    connection.execute(
        "INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(1,'directory','C:\\fixture\\b','c:\\fixture\\b','b','c:\\fixture','b',NULL,0,1)",
        [],
    ).unwrap();
    connection.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,'c:\\fixture\\b','watcher observed unrelated folder change')",
        [],
    ).unwrap();
    let scopes = required_reconciliation_scopes(
        &connection,
        &OperationRequest {
            kind: OperationKind::Delete,
            entry_ids: vec![2],
            destination_entry_id: None,
            new_name: None,
        },
    )
    .unwrap();
    assert!(scopes.is_empty());
}

#[cfg(windows)]
#[test]
fn folder_preview_verifies_one_live_snapshot_per_indexed_item_without_executing() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!("atlas-preview-walk-{unique}"));
    let selected = root_path.join("Class.of.09");
    let nested = selected.join("week-1");
    fs::create_dir_all(&nested).unwrap();
    for index in 0..900 {
        fs::write(
            nested.join(format!("assignment-{index:03}.txt")),
            b"disposable preview fixture",
        )
        .unwrap();
    }

    let selected_root =
        crate::scope::validate_selected_directory(root_path.to_str().unwrap()).unwrap();
    let mut db = Connection::open_in_memory().unwrap();
    migrations::migrate(&mut db).unwrap();
    crate::repository::add_selected_root(
        &mut db,
        &selected_root.canonical_path,
        &selected_root.path_key,
    )
    .unwrap();
    let scan_id = crate::repository::begin_scan(&mut db, 1).unwrap();
    let database = Arc::new(Mutex::new(db));
    crate::scanner::run_scan(
        &database,
        scan_id,
        PathBuf::from(&selected_root.canonical_path).as_path(),
        &[],
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    let db = database.lock().unwrap();
    let folder_id: i64 = db
        .query_row(
            "SELECT entry_id FROM indexed_entries WHERE path_key=?1 AND entry_state='present'",
            [selected.to_string_lossy().replace('/', "\\").to_lowercase()],
            |row| row.get(0),
        )
        .unwrap();
    let request = OperationRequest {
        kind: OperationKind::Delete,
        entry_ids: vec![folder_id],
        destination_entry_id: None,
        new_name: None,
    };
    db.execute(
        "INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(1,?1,'disposable watcher event for scoped preview test')",
        [selected_root.path_key.clone()],
    ).unwrap();
    let scopes = required_reconciliation_scopes(&db, &request).unwrap();
    assert_eq!(scopes.len(), 1);
    assert!(
        scopes[0]
            .1
            .eq_ignore_ascii_case(&selected.to_string_lossy().replace('/', "\\"))
    );
    drop(db);
    let refresh = crate::scanner::run_targeted_refresh_bounded(
        &database,
        scopes[0].0,
        Path::new(&scopes[0].1),
        &AtomicBool::new(false),
        std::time::Duration::from_secs(25),
    )
    .unwrap();
    crate::monitor::resolve_dirty(
        &database,
        scopes[0].0,
        &refresh.scope_path_key,
        refresh.dirty_scope_watermark,
    )
    .unwrap();
    let proof = OperationScopeProof {
        root_id: scopes[0].0,
        scope_path_key: refresh.scope_path_key,
        scan_id: refresh.scan_id,
        dirty_scope_watermark: refresh.dirty_scope_watermark,
    };
    let mut db = database.lock().unwrap();
    let preview = create_preview_with_reconciled_scopes(&mut db, request, vec![proof]).unwrap();
    assert_eq!(preview.affected_files, 900);
    assert_eq!(preview.affected_directories, 2);
    assert!(preview.items.iter().any(|item| {
        item.metadata
            .canonical_path
            .eq_ignore_ascii_case(&nested.join("assignment-000.txt").to_string_lossy())
    }));
    assert!(selected.exists(), "preparing a preview must not execute it");
    let operations: i64 = db
        .query_row("SELECT COUNT(*) FROM operations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        operations, 0,
        "preview preparation must not create an operation"
    );
    let root_dirty: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM index_dirty_scopes WHERE root_id=1 AND state='dirty' AND path_key=?1)",
        [selected_root.path_key],
        |row| row.get(0),
    ).unwrap();
    assert!(
        root_dirty,
        "scoped reconciliation must not clear its ancestor dirty marker"
    );
    drop(db);
    let _ = fs::remove_dir_all(root_path);
}

#[cfg(windows)]
#[test]
fn rename_undo_creates_a_fresh_identity_checked_preview_without_executing() {
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    let fixture = std::env::temp_dir().join(format!(
        "atlas-undo-preview-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&fixture).unwrap();
    let old = fixture.join("before.txt");
    let current = fixture.join("after.txt");
    fs::write(&old, b"disposable undo fixture").unwrap();
    let selected = crate::scope::validate_selected_directory(fixture.to_str().unwrap()).unwrap();
    let mut connection = Connection::open_in_memory().unwrap();
    migrations::migrate(&mut connection).unwrap();
    connection.execute("INSERT INTO selected_roots(root_id,canonical_path,path_key,is_active) VALUES(1,?1,?2,1)",params![selected.canonical_path,selected.path_key]).unwrap();
    connection.execute("INSERT INTO scan_runs(scan_id,root_id,state,coverage_complete) VALUES(1,1,'completed',1)",[]).unwrap();
    let before_meta = crate::scanner::metadata_for_path(
        &old,
        &fs::symlink_metadata(&old).unwrap(),
        &fixture,
        false,
    )
    .unwrap();
    fs::rename(&old, &current).unwrap();
    let after_meta = crate::scanner::metadata_for_path(
        &current,
        &fs::symlink_metadata(&current).unwrap(),
        &fixture,
        false,
    )
    .unwrap();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,created_at_ns,modified_at_ns,attributes,volume_id,file_id,identity_kind,last_seen_scan_id) VALUES(1,'file',?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,1)",params![after_meta.canonical_path,after_meta.path_key,after_meta.relative_path,after_meta.parent_path_key,after_meta.name,after_meta.extension,after_meta.size_bytes,after_meta.created_at_ns,after_meta.modified_at_ns,after_meta.attributes,after_meta.volume_id,after_meta.file_id,after_meta.identity_kind]).unwrap();
    let entry_id = connection.last_insert_rowid();
    connection.execute("INSERT INTO operation_plans(plan_id,operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES(1,'rename','{}','old','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(operation_id,plan_id,operation_kind,state,reconciliation_state,recovery_state) VALUES(1,1,'rename','completed','completed','unavailable')",[]).unwrap();
    let before = OperationPreviewItem {
        entry_id,
        root_id: 1,
        kind: EntryKind::File,
        metadata: before_meta,
        top_level: true,
        destination_path: Some(current.to_string_lossy().into_owned()),
    };
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,destination_path,destination_path_key,before_json,filesystem_state,index_state) VALUES(1,0,1,1,'file',?1,?2,?3,?4,?5,'succeeded','completed')",params![old.to_string_lossy(),old.to_string_lossy().to_lowercase(),current.to_string_lossy(),current.to_string_lossy().to_lowercase(),serde_json::to_string(&before).unwrap()]).unwrap();
    let preview = preview_undo(&mut connection, 1).unwrap();
    assert_eq!(preview.kind, OperationKind::Rename);
    assert_eq!(preview.items.len(), 1);
    assert_eq!(
        preview.items[0].metadata.canonical_path,
        current.to_string_lossy()
    );
    assert_eq!(
        preview.items[0].destination_path.as_deref(),
        Some(old.to_string_lossy().as_ref())
    );
    assert!(old.exists() == false && current.exists());
    let _ = fs::remove_dir_all(fixture);
}

#[test]
fn verified_delete_marks_only_the_item_missing_and_records_operation_provenance() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let before: OperationPreviewItem = load_indexed_item(&connection, 2)
        .map(|item| OperationPreviewItem {
            entry_id: item.entry_id,
            root_id: item.root_id,
            kind: item.kind,
            metadata: item.metadata,
            top_level: true,
            destination_path: None,
        })
        .unwrap();
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json,filesystem_state,filesystem_outcome_json) VALUES(?1,0,2,1,'file','C:\\fixture\\a\\x.txt','c:\\fixture\\a\\x.txt',?2,'succeeded',?3)",params![operation_id,serde_json::to_string(&before).unwrap(),serde_json::to_string(&VerifiedOutcome{state:"succeeded".into(),actual_path:None,actual_metadata:None,message:None}).unwrap()]).unwrap();
    reconcile_operation(&mut connection, operation_id).unwrap();
    let state: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let other: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "missing");
    assert_eq!(other, "present");
    assert_eq!(
        connection
            .query_row::<Option<i64>, _, _>(
                "SELECT last_operation_id FROM indexed_entries WHERE entry_id=2",
                [],
                |r| r.get(0)
            )
            .unwrap(),
        Some(operation_id)
    );
    let cache_state: String = connection
        .query_row(
            "SELECT state FROM directory_usage_state WHERE root_id=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(cache_state, "ready");
    let map = crate::repository::treemap_summary(
        &connection,
        1,
        Some("c:\\fixture\\a"),
        "C:\\fixture\\a",
    )
    .unwrap();
    assert_eq!(map.total_bytes, 0);
    assert_eq!(map.file_count, 0);
}

#[test]
fn invalid_name_and_unindexed_source_are_rejected() {
    assert!(validate_new_name(Some("CON.txt")).is_err());
    assert!(validate_new_name(Some("bad/name")).is_err());
    let mut connection = operation_database();
    let result = build_preview(
        &connection,
        OperationRequest {
            kind: OperationKind::Delete,
            entry_ids: vec![999],
            destination_entry_id: None,
            new_name: None,
        },
        Vec::new(),
    );
    assert!(result.is_err());
}

#[test]
fn verified_rename_updates_path_and_fts_while_unrelated_rows_remain_unchanged() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('rename','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'rename','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let before_item = load_indexed_item(&connection, 2).unwrap();
    let before = OperationPreviewItem {
        entry_id: 2,
        root_id: 1,
        kind: before_item.kind,
        metadata: before_item.metadata.clone(),
        top_level: true,
        destination_path: Some("C:\\fixture\\a\\y.md".into()),
    };
    let mut after = before_item.metadata;
    after.canonical_path = "C:\\fixture\\a\\y.md".into();
    after.path_key = "c:\\fixture\\a\\y.md".into();
    after.relative_path = "a\\y.md".into();
    after.name = "y.md".into();
    after.extension = Some("md".into());
    let outcome = VerifiedOutcome {
        state: "succeeded".into(),
        actual_path: Some(after.canonical_path.clone()),
        actual_metadata: Some(after),
        message: None,
    };
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,destination_path,destination_path_key,before_json,filesystem_state,filesystem_outcome_json) VALUES(?1,0,2,1,'file','C:\\fixture\\a\\x.txt','c:\\fixture\\a\\x.txt','C:\\fixture\\a\\y.md','c:\\fixture\\a\\y.md',?2,'succeeded',?3)",params![operation_id,serde_json::to_string(&before).unwrap(),serde_json::to_string(&outcome).unwrap()]).unwrap();
    reconcile_operation(&mut connection, operation_id).unwrap();
    let (path, relative): (String, String) = connection
        .query_row(
            "SELECT canonical_path,relative_path FROM indexed_entries WHERE entry_id=2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(path, "C:\\fixture\\a\\y.md");
    assert_eq!(relative, "a\\y.md");
    let old_hits: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM indexed_entries_fts WHERE indexed_entries_fts MATCH 'x'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let new_hits: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM indexed_entries_fts WHERE indexed_entries_fts MATCH 'y'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(old_hits, 0);
    assert_eq!(new_hits, 1);
    let unrelated: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unrelated, "present");
}

#[test]
fn verified_folder_move_rekeys_subtree_aggregates_without_double_counting_descendants() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(1,'directory','C:\\fixture\\b','c:\\fixture\\b','b','c:\\fixture','b',NULL,0,1)",[]).unwrap();
    connection.execute("INSERT INTO directory_usage(root_id,path_key,total_bytes,file_count) VALUES(1,'c:\\fixture\\b',0,0)",[]).unwrap();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('move','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'move','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let directory = load_indexed_item(&connection, 1).unwrap();
    let file = load_indexed_item(&connection, 2).unwrap();
    let mut moved_directory = directory.metadata.clone();
    moved_directory.canonical_path = "C:\\fixture\\b\\a".into();
    moved_directory.path_key = "c:\\fixture\\b\\a".into();
    moved_directory.relative_path = "b\\a".into();
    moved_directory.parent_path_key = Some("c:\\fixture\\b".into());
    moved_directory.name = "a".into();
    let mut moved_file = file.metadata.clone();
    moved_file.canonical_path = "C:\\fixture\\b\\a\\x.txt".into();
    moved_file.path_key = "c:\\fixture\\b\\a\\x.txt".into();
    moved_file.relative_path = "b\\a\\x.txt".into();
    moved_file.parent_path_key = Some("c:\\fixture\\b\\a".into());
    let directory_before = OperationPreviewItem {
        entry_id: 1,
        root_id: 1,
        kind: EntryKind::Directory,
        metadata: directory.metadata,
        top_level: true,
        destination_path: Some(moved_directory.canonical_path.clone()),
    };
    let file_before = OperationPreviewItem {
        entry_id: 2,
        root_id: 1,
        kind: EntryKind::File,
        metadata: file.metadata,
        top_level: false,
        destination_path: Some(moved_file.canonical_path.clone()),
    };
    for (ordinal, before, actual) in [
        (0_i64, directory_before, moved_directory),
        (1_i64, file_before, moved_file),
    ] {
        let outcome = VerifiedOutcome {
            state: "succeeded".into(),
            actual_path: Some(actual.canonical_path.clone()),
            actual_metadata: Some(actual),
            message: None,
        };
        connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,destination_path,destination_path_key,before_json,filesystem_state,filesystem_outcome_json) VALUES(?1,?2,?3,1,?4,?5,?6,?7,?8,?9,'succeeded',?10)",params![operation_id,ordinal,before.entry_id,if before.kind==EntryKind::Directory{"directory"}else{"file"},before.metadata.canonical_path,before.metadata.path_key,before.destination_path,before.destination_path.as_ref().map(|path|path.to_lowercase()),serde_json::to_string(&before).unwrap(),serde_json::to_string(&outcome).unwrap()]).unwrap();
    }
    reconcile_operation(&mut connection, operation_id).unwrap();
    let (root_bytes, folder_bytes, moved_bytes, old_rows): (i64, i64, i64, i64) = connection.query_row(
        "SELECT (SELECT total_bytes FROM directory_usage WHERE root_id=1 AND path_key='c:\\fixture'),(SELECT total_bytes FROM directory_usage WHERE root_id=1 AND path_key='c:\\fixture\\b'),(SELECT total_bytes FROM directory_usage WHERE root_id=1 AND path_key='c:\\fixture\\b\\a'),(SELECT COUNT(*) FROM directory_usage WHERE root_id=1 AND path_key='c:\\fixture\\a')",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).unwrap();
    assert_eq!(
        (root_bytes, folder_bytes, moved_bytes, old_rows),
        (12, 12, 12, 0)
    );
    let (indexed_file_path, indexed_parent): (String, String) = connection
        .query_row(
            "SELECT path_key,parent_path_key FROM indexed_entries WHERE entry_id=2",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(indexed_file_path, "c:\\fixture\\b\\a\\x.txt");
    assert_eq!(indexed_parent, "c:\\fixture\\b\\a");
    let cache_state: String = connection
        .query_row(
            "SELECT state FROM directory_usage_state WHERE root_id=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(cache_state, "ready");
}

#[test]
fn partial_outcomes_mutate_only_successful_items() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let before_item = load_indexed_item(&connection, 2).unwrap();
    let before = OperationPreviewItem {
        entry_id: 2,
        root_id: 1,
        kind: before_item.kind,
        metadata: before_item.metadata,
        top_level: true,
        destination_path: None,
    };
    let success = VerifiedOutcome {
        state: "succeeded".into(),
        actual_path: None,
        actual_metadata: None,
        message: None,
    };
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json,filesystem_state,filesystem_outcome_json) VALUES(?1,0,2,1,'file','C:\\fixture\\a\\x.txt','c:\\fixture\\a\\x.txt',?2,'succeeded',?3)",params![operation_id,serde_json::to_string(&before).unwrap(),serde_json::to_string(&success).unwrap()]).unwrap();
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json,filesystem_state) VALUES(?1,1,1,1,'directory','C:\\fixture\\a','c:\\fixture\\a',?2,'failed')",params![operation_id,serde_json::to_string(&OperationPreviewItem{entry_id:1,root_id:1,kind:EntryKind::Directory,metadata:load_indexed_item(&connection,1).unwrap().metadata,top_level:false,destination_path:None}).unwrap()]).unwrap();
    let result = reconcile_operation(&mut connection, operation_id).unwrap();
    let deleted: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let failed: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(deleted, "missing");
    assert_eq!(failed, "present");
    assert_eq!(result.state, "partial");
}

#[test]
fn index_write_failure_marks_scope_dirty_without_claiming_reconciliation_succeeded() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let item = load_indexed_item(&connection, 2).unwrap();
    let before = OperationPreviewItem {
        entry_id: 2,
        root_id: 1,
        kind: item.kind,
        metadata: item.metadata,
        top_level: true,
        destination_path: None,
    };
    let outcome = VerifiedOutcome {
        state: "succeeded".into(),
        actual_path: None,
        actual_metadata: None,
        message: None,
    };
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json,filesystem_state,filesystem_outcome_json) VALUES(?1,0,2,1,'file',?2,?3,?4,'succeeded',?5)",params![operation_id,before.metadata.canonical_path,before.metadata.path_key,serde_json::to_string(&before).unwrap(),serde_json::to_string(&outcome).unwrap()]).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_index_reconciliation BEFORE UPDATE OF entry_state ON indexed_entries WHEN OLD.entry_id=2 BEGIN SELECT RAISE(ABORT,'injected index failure'); END;").unwrap();

    let result = reconcile_operation(&mut connection, operation_id).unwrap();
    assert_eq!(result.reconciliation_state, "dirty");
    let entry_state: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(entry_state, "present");
    let item_state: String = connection
        .query_row(
            "SELECT index_state FROM operation_items WHERE operation_id=?1",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(item_state, "dirty");
    let dirty_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_dirty_scopes WHERE operation_id=?1 AND state='dirty'",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dirty_count, 1);
}

#[test]
fn interrupted_delete_with_missing_source_becomes_review_required_without_optimistic_index_change()
{
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let item = load_indexed_item(&connection, 2).unwrap();
    let before = OperationPreviewItem {
        entry_id: 2,
        root_id: 1,
        kind: item.kind,
        metadata: item.metadata,
        top_level: true,
        destination_path: None,
    };
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json) VALUES(?1,0,2,1,'file','C:\\fixture\\a\\x.txt','c:\\fixture\\a\\x.txt',?2)",params![operation_id,serde_json::to_string(&before).unwrap()]).unwrap();
    assert_eq!(recover_interrupted_operations(&mut connection).unwrap(), 1);
    let entry_state: String = connection
        .query_row(
            "SELECT entry_state FROM indexed_entries WHERE entry_id=2",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let op_state: String = connection
        .query_row(
            "SELECT state FROM operations WHERE operation_id=?1",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    let dirty: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_dirty_scopes WHERE operation_id=?1 AND state='dirty'",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(entry_state, "present");
    assert_eq!(op_state, "needs_review");
    assert_eq!(dirty, 1);
    assert_eq!(recover_interrupted_operations(&mut connection).unwrap(), 0);
    let dirty_after_restart: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM index_dirty_scopes WHERE operation_id=?1 AND state='dirty'",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(dirty_after_restart, 1);
}

#[test]
fn interrupted_operation_recovery_surfaces_database_failure_and_can_retry_safely() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','running','pending')",[]).unwrap();
    let operation_id = connection.last_insert_rowid();
    let item = load_indexed_item(&connection, 2).unwrap();
    let before = OperationPreviewItem {
        entry_id: 2,
        root_id: 1,
        kind: item.kind,
        metadata: item.metadata,
        top_level: true,
        destination_path: None,
    };
    connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json) VALUES(?1,0,2,1,'file','C:\\fixture\\a\\missing.txt','c:\\fixture\\a\\missing.txt',?2)",params![operation_id,serde_json::to_string(&before).unwrap()]).unwrap();
    connection.execute_batch("CREATE TRIGGER fail_recovery_write BEFORE UPDATE ON operation_items WHEN OLD.filesystem_state='pending' AND NEW.filesystem_state='ambiguous' BEGIN SELECT RAISE(ABORT,'injected recovery failure'); END;").unwrap();

    assert!(recover_interrupted_operations(&mut connection).is_err());
    let still_running: String = connection
        .query_row(
            "SELECT state FROM operations WHERE operation_id=?1",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(still_running, "running");
    let still_pending: String = connection
        .query_row(
            "SELECT filesystem_state FROM operation_items WHERE operation_id=?1",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(still_pending, "pending");

    connection
        .execute_batch("DROP TRIGGER fail_recovery_write;")
        .unwrap();
    assert_eq!(recover_interrupted_operations(&mut connection).unwrap(), 1);
    let reviewed: String = connection
        .query_row(
            "SELECT state FROM operations WHERE operation_id=?1",
            [operation_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reviewed, "needs_review");
}

#[test]
fn verified_folder_delete_updates_the_indexed_subtree_and_preserves_unrelated_entries() {
    let mut connection = operation_database();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(1,'directory','C:\\fixture\\a\\nested','c:\\fixture\\a\\nested','a\\nested','c:\\fixture\\a','nested',NULL,0,1)",[]).unwrap();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,attributes,last_seen_scan_id) VALUES(1,'file','C:\\fixture\\a\\nested\\y.txt','c:\\fixture\\a\\nested\\y.txt','a\\nested\\y.txt','c:\\fixture\\a\\nested','y.txt','txt',20,0,1)",[]).unwrap();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(1,'directory','C:\\fixture\\b','c:\\fixture\\b','b','c:\\fixture','b',NULL,0,1)",[]).unwrap();
    connection.execute("INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,attributes,last_seen_scan_id) VALUES(1,'file','C:\\fixture\\b\\keep.bin','c:\\fixture\\b\\keep.bin','b\\keep.bin','c:\\fixture\\b','keep.bin','bin',77,0,1)",[]).unwrap();
    connection
        .execute("DELETE FROM directory_usage WHERE root_id=1", [])
        .unwrap();
    connection
        .execute(
            "UPDATE directory_usage_state SET state='dirty' WHERE root_id=1",
            [],
        )
        .unwrap();
    crate::repository::ensure_directory_usage_for_root(&mut connection, 1).unwrap();
    connection.execute("INSERT INTO operation_plans(operation_kind,plan_json,preview_digest,state,expires_at_unix) VALUES('delete','{}','test','consumed',unixepoch()+60)",[]).unwrap();
    connection.execute("INSERT INTO operations(plan_id,operation_kind,state,reconciliation_state) VALUES(1,'delete','running','pending')",[]).unwrap();
    let op = connection.last_insert_rowid();
    for (ordinal, id) in [1_i64, 2, 3, 4].into_iter().enumerate() {
        let indexed = load_indexed_item(&connection, id).unwrap();
        let before = OperationPreviewItem {
            entry_id: id,
            root_id: 1,
            kind: indexed.kind,
            metadata: indexed.metadata,
            top_level: id == 1,
            destination_path: None,
        };
        let outcome = VerifiedOutcome {
            state: "succeeded".into(),
            actual_path: None,
            actual_metadata: None,
            message: None,
        };
        connection.execute("INSERT INTO operation_items(operation_id,ordinal,entry_id,root_id,entry_kind,source_path,source_path_key,before_json,filesystem_state,filesystem_outcome_json) VALUES(?1,?2,?3,1,?4,?5,?6,?7,'succeeded',?8)",params![op,ordinal as i64,id,if before.kind==EntryKind::Directory{"directory"}else{"file"},before.metadata.canonical_path,before.metadata.path_key,serde_json::to_string(&before).unwrap(),serde_json::to_string(&outcome).unwrap()]).unwrap();
    }
    reconcile_operation(&mut connection, op).unwrap();
    for id in [1_i64, 2, 3, 4] {
        let state: String = connection
            .query_row(
                "SELECT entry_state FROM indexed_entries WHERE entry_id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "missing");
    }
    for id in [5_i64, 6] {
        let state: String = connection
            .query_row(
                "SELECT entry_state FROM indexed_entries WHERE entry_id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "present");
    }
    let dashboard = crate::repository::dashboard_snapshot(&connection).unwrap();
    assert_eq!(dashboard.indexed_bytes, 77);
    assert_eq!(dashboard.file_count, 1);
}

#[test]
fn subtree_query_uses_path_key_index_with_and_without_analyze() {
    let connection = operation_database();
    connection.execute(
        "INSERT INTO selected_roots(root_id,canonical_path,path_key) VALUES(2,'D:\\Other','d:\\other')",
        [],
    ).unwrap();
    connection
        .execute(
            "INSERT INTO scan_runs(scan_id,root_id,state) VALUES(2,2,'completed')",
            [],
        )
        .unwrap();
    for (id, root, kind, path, parent, name) in [
        (
            10_i64,
            1_i64,
            "directory",
            "C:\\fixture\\Class.of.09",
            "c:\\fixture",
            "Class.of.09",
        ),
        (
            11,
            1,
            "directory",
            "C:\\fixture\\Class.of.09\\empty",
            "c:\\fixture\\class.of.09",
            "empty",
        ),
        (
            12,
            1,
            "directory",
            "C:\\fixture\\Class.of.09\\sub",
            "c:\\fixture\\class.of.09",
            "sub",
        ),
        (
            13,
            1,
            "file",
            "C:\\fixture\\Class.of.09\\sub\\a.txt",
            "c:\\fixture\\class.of.09\\sub",
            "a.txt",
        ),
        (
            14,
            1,
            "directory",
            "C:\\fixture\\Class.of.09-backup",
            "c:\\fixture",
            "Class.of.09-backup",
        ),
        (
            15,
            1,
            "file",
            "C:\\fixture\\Class.of.09-backup\\keep.txt",
            "c:\\fixture\\class.of.09-backup",
            "keep.txt",
        ),
        (
            16,
            1,
            "directory",
            "C:\\fixture\\Class.of.09_2",
            "c:\\fixture",
            "Class.of.09_2",
        ),
        (
            17,
            1,
            "file",
            "C:\\fixture\\Class.of.09_2\\keep2.txt",
            "c:\\fixture\\class.of.09_2",
            "keep2.txt",
        ),
        (
            18,
            2,
            "directory",
            "D:\\Other\\Class.of.09",
            "d:\\other",
            "Class.of.09",
        ),
    ] {
        let key = path.to_lowercase();
        connection.execute(
            "INSERT INTO indexed_entries(entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,0,?2)",
            params![id, root, kind, path, key, name, parent, name, if kind == "file" { Some(10_i64) } else { None }],
        ).unwrap();
    }
    for i in 0..500 {
        let p = format!("C:\\fixture\\bulk\\item-{i}.txt");
        connection.execute(
            "INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(1,'file',?1,?2,?3,'c:\\fixture\\bulk',?4,1,0,1)",
            params![p, p.to_lowercase(), format!("bulk\\item-{i}.txt"), format!("item-{i}.txt")],
        ).unwrap();
    }

    let root_item = load_indexed_item(&connection, 10).unwrap();
    for with_analyze in [false, true] {
        if with_analyze {
            connection.execute_batch("ANALYZE").unwrap();
        }
        let mut plan_stmt = connection.prepare(
            "EXPLAIN QUERY PLAN
             SELECT entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,created_at_ns,modified_at_ns,attributes,volume_id,file_id,identity_kind
             FROM indexed_entries
             WHERE root_id=?1 AND entry_state='present'
               AND (path_key=?2 OR (path_key>=?3 AND path_key<?4))
             LIMIT ?5",
        ).unwrap();
        let plans = plan_stmt
            .query_map(
                params![
                    1_i64,
                    "c:\\fixture\\class.of.09",
                    "c:\\fixture\\class.of.09\\",
                    "c:\\fixture\\class.of.09]",
                    1001_i64
                ],
                |r| r.get::<_, String>(3),
            )
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let joined = plans.join(" | ");
        assert!(
            joined.contains("sqlite_autoindex_indexed_entries_1"),
            "expected path_key index usage (analyze={with_analyze}), got: {joined}"
        );
        assert!(
            !joined.contains("indexed_entries_global_modified")
                && !joined.contains("SCAN indexed_entries"),
            "unexpected full scan (analyze={with_analyze}): {joined}"
        );
    }

    let rows = query_indexed_subtree(&connection, &root_item).unwrap();
    let ids = rows.iter().map(|r| r.entry_id).collect::<Vec<_>>();
    assert_eq!(ids, vec![10, 11, 12, 13]);
}

#[test]
fn targeted_refresh_path_range_isolates_similarly_prefixed_siblings() {
    let mut connection = operation_database();
    connection.execute(
        "INSERT INTO indexed_entries(entry_id,root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES
         (10,1,'directory','C:\\fixture\\Class.of.09','c:\\fixture\\class.of.09','Class.of.09','c:\\fixture','Class.of.09',NULL,0,1),
         (11,1,'file','C:\\fixture\\Class.of.09\\gone.txt','c:\\fixture\\class.of.09\\gone.txt','Class.of.09\\gone.txt','c:\\fixture\\class.of.09','gone.txt',25,0,1),
         (12,1,'directory','C:\\fixture\\Class.of.09-extra','c:\\fixture\\class.of.09-extra','Class.of.09-extra','c:\\fixture','Class.of.09-extra',NULL,0,1),
         (13,1,'file','C:\\fixture\\Class.of.09-extra\\keep.txt','c:\\fixture\\class.of.09-extra\\keep.txt','Class.of.09-extra\\keep.txt','c:\\fixture\\class.of.09-extra','keep.txt',40,0,1),
         (14,1,'directory','C:\\fixture\\Class.of.09_2','c:\\fixture\\class.of.09_2','Class.of.09_2','c:\\fixture','Class.of.09_2',NULL,0,1),
         (15,1,'file','C:\\fixture\\Class.of.09_2\\keep2.txt','c:\\fixture\\class.of.09_2\\keep2.txt','Class.of.09_2\\keep2.txt','c:\\fixture\\class.of.09_2','keep2.txt',60,0,1)",
        [],
    ).unwrap();
    connection
        .execute("DELETE FROM directory_usage WHERE root_id=1", [])
        .unwrap();
    connection
        .execute(
            "UPDATE directory_usage_state SET state='dirty',baseline_valid=0 WHERE root_id=1",
            [],
        )
        .unwrap();
    crate::repository::ensure_directory_usage_for_root(&mut connection, 1).unwrap();

    let scan_id =
        crate::repository::begin_targeted_scan(&mut connection, 1, "c:\\fixture\\class.of.09")
            .unwrap();
    // Mark only the directory itself seen in this targeted scan; gone.txt was not seen.
    connection
        .execute(
            "UPDATE indexed_entries SET last_seen_scan_id=?1 WHERE entry_id=10",
            [scan_id],
        )
        .unwrap();
    let missing = crate::repository::finish_targeted_refresh(
        &mut connection,
        scan_id,
        "c:\\fixture\\class.of.09",
        crate::repository::ScanProgress::default(),
    )
    .unwrap();
    assert_eq!(missing, 1);
    for (id, expected_state) in [
        (10_i64, "present"),
        (11, "missing"),
        (12, "present"),
        (13, "present"),
        (14, "present"),
        (15, "present"),
    ] {
        let state: String = connection
            .query_row(
                "SELECT entry_state FROM indexed_entries WHERE entry_id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, expected_state, "entry_id {id} state mismatch");
    }
}

#[test]
fn controlled_preview_honors_cancellation_and_deadline_without_storing_plan() {
    let database = Arc::new(Mutex::new(operation_database()));
    let request = OperationRequest {
        kind: OperationKind::Delete,
        entry_ids: vec![2],
        destination_entry_id: None,
        new_name: None,
    };

    let cancelled = AtomicBool::new(true);
    let err = create_preview_with_reconciled_scopes_controlled(
        &database,
        request.clone(),
        Vec::new(),
        &cancelled,
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    )
    .unwrap_err();
    assert!(err.contains("cancelled"));

    let not_cancelled = AtomicBool::new(false);
    let err = create_preview_with_reconciled_scopes_controlled(
        &database,
        request,
        Vec::new(),
        &not_cancelled,
        std::time::Instant::now() - std::time::Duration::from_millis(1),
    )
    .unwrap_err();
    assert!(err.contains("time limit"));

    let plans: i64 = database
        .lock()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM operation_plans", [], |r| r.get(0))
        .unwrap();
    assert_eq!(plans, 0);
}

#[cfg(windows)]
#[test]
fn controlled_preview_releases_database_mutex_during_filesystem_walk() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!("atlas-preview-lock-{unique}"));
    let folder = root_path.join("Class.of.09");
    fs::create_dir_all(&folder).unwrap();
    for i in 0..50 {
        fs::write(folder.join(format!("file-{i}.txt")), b"lock-release-check").unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let selected_root =
        crate::scope::validate_selected_directory(root_path.to_str().unwrap()).unwrap();
    let mut db = Connection::open_in_memory().unwrap();
    migrations::migrate(&mut db).unwrap();
    crate::repository::add_selected_root(
        &mut db,
        &selected_root.canonical_path,
        &selected_root.path_key,
    )
    .unwrap();
    let scan_id = crate::repository::begin_scan(&mut db, 1).unwrap();
    let database = Arc::new(Mutex::new(db));
    crate::scanner::run_scan(
        &database,
        scan_id,
        PathBuf::from(&selected_root.canonical_path).as_path(),
        &[],
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    crate::scanner::run_targeted_refresh_bounded(
        &database,
        1,
        &folder,
        &AtomicBool::new(false),
        std::time::Duration::from_secs(10),
    )
    .unwrap();

    let folder_id: i64 = database
        .lock()
        .unwrap()
        .query_row(
            "SELECT entry_id FROM indexed_entries WHERE path_key=?1 AND entry_state='present'",
            [folder.to_string_lossy().replace('/', "\\").to_lowercase()],
            |r| r.get(0),
        )
        .unwrap();
    let request = OperationRequest {
        kind: OperationKind::Delete,
        entry_ids: vec![folder_id],
        destination_entry_id: None,
        new_name: None,
    };

    let prepared = {
        let guard = database.lock().unwrap();
        build_preview_prepare(&guard, request, Vec::new(), None).unwrap()
    };
    // The database mutex is dropped before build_preview_filesystem runs.
    let lock_available_during_fs = database.try_lock().is_ok();
    assert!(
        lock_available_during_fs,
        "database mutex must be unlocked during filesystem traversal"
    );
    let payload = build_preview_filesystem(prepared, None).unwrap();
    assert_eq!(payload.affected_files, 50);

    let _ = fs::remove_dir_all(root_path);
}

#[cfg(windows)]
#[test]
fn controlled_preview_succeeds_for_large_nested_disposable_directory() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root_path = std::env::temp_dir().join(format!("atlas-preview-large-{unique}"));
    let target = root_path.join("Class.of.09");
    for sub in ["week-1", "week-2", "week-3"] {
        fs::create_dir_all(target.join(sub)).unwrap();
    }
    for i in 0..950 {
        let sub = match i % 3 {
            0 => "week-1",
            1 => "week-2",
            _ => "week-3",
        };
        fs::write(
            target.join(sub).join(format!("item-{i:04}.txt")),
            b"large-fixture",
        )
        .unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let selected_root =
        crate::scope::validate_selected_directory(root_path.to_str().unwrap()).unwrap();
    let mut db = Connection::open_in_memory().unwrap();
    migrations::migrate(&mut db).unwrap();
    crate::repository::add_selected_root(
        &mut db,
        &selected_root.canonical_path,
        &selected_root.path_key,
    )
    .unwrap();
    let scan_id = crate::repository::begin_scan(&mut db, 1).unwrap();
    let database = Arc::new(Mutex::new(db));
    crate::scanner::run_scan(
        &database,
        scan_id,
        PathBuf::from(&selected_root.canonical_path).as_path(),
        &[],
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    crate::scanner::run_targeted_refresh_bounded(
        &database,
        1,
        &target,
        &AtomicBool::new(false),
        std::time::Duration::from_secs(10),
    )
    .unwrap();

    // Add unrelated indexed rows in a second root to simulate a populated index.
    {
        let conn = database.lock().unwrap();
        conn.execute("INSERT INTO selected_roots(root_id,canonical_path,path_key) VALUES(2,'D:\\Unrelated','d:\\unrelated')", []).unwrap();
        conn.execute(
            "INSERT INTO scan_runs(scan_id,root_id,state) VALUES(99,2,'completed')",
            [],
        )
        .unwrap();
        for i in 0..3000 {
            let p = format!("D:\\Unrelated\\f-{i}.txt");
            conn.execute(
                "INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,attributes,last_seen_scan_id) VALUES(2,'file',?1,?2,?3,'d:\\unrelated',?4,1,0,99)",
                params![p, p.to_lowercase(), format!("f-{i}.txt"), format!("f-{i}.txt")],
            ).unwrap();
        }
    }

    let folder_id: i64 = database
        .lock()
        .unwrap()
        .query_row(
            "SELECT entry_id FROM indexed_entries WHERE path_key=?1 AND entry_state='present'",
            [target.to_string_lossy().replace('/', "\\").to_lowercase()],
            |r| r.get(0),
        )
        .unwrap();
    let started = std::time::Instant::now();
    let preview = create_preview_with_reconciled_scopes_controlled(
        &database,
        OperationRequest {
            kind: OperationKind::Delete,
            entry_ids: vec![folder_id],
            destination_entry_id: None,
            new_name: None,
        },
        Vec::new(),
        &AtomicBool::new(false),
        std::time::Instant::now() + std::time::Duration::from_secs(25),
    )
    .unwrap();
    assert_eq!(preview.affected_files, 950);
    assert_eq!(preview.affected_directories, 4);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));

    let _ = fs::remove_dir_all(root_path);
}
