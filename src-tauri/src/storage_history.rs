use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSnapshot {
    pub snapshot_id: i64,
    pub root_id: Option<i64>,
    pub root_path: String,
    pub indexed_bytes: i64,
    pub file_count: i64,
    pub directory_count: i64,
    pub coverage_state: String,
    pub source: String,
    pub sampled_at_unix: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageHistoryRoot {
    pub root_id: i64,
    pub snapshot_path: String,
    pub current_path: Option<String>,
    pub is_active: bool,
    pub monitor_state: Option<String>,
}

/// Scan boundaries are recorded even when partial so their coverage remains explicit. File
/// operations update the live index and journal but never create one-snapshot-per-item history.
pub fn record_scan_snapshot(
    connection: &Connection,
    root_id: i64,
    scan_id: i64,
) -> Result<(), String> {
    let (path,coverage):(String,String)=connection.query_row(
        "SELECT r.canonical_path,
            CASE WHEN EXISTS(SELECT 1 FROM index_dirty_scopes d WHERE d.root_id=r.root_id AND d.state='dirty')
                 THEN 'dirty'
                 WHEN s.state='completed' AND s.coverage_complete=1 THEN 'complete'
                 ELSE 'partial' END
         FROM selected_roots r JOIN scan_runs s ON s.root_id=r.root_id
         WHERE r.root_id=?1 AND s.scan_id=?2 AND s.state<>'running'",
        params![root_id,scan_id],|r|Ok((r.get(0)?,r.get(1)?))).optional()
        .map_err(|_|"Atlas could not read completed scan coverage for storage history.".to_string())?
        .ok_or_else(||"Storage history requires a completed scan boundary.".to_string())?;
    let (bytes, files, dirs) = root_totals(connection, root_id)?;
    connection.execute("INSERT INTO storage_snapshots(root_id,root_path,indexed_bytes,file_count,directory_count,coverage_state,source,source_scan_id) SELECT ?1,?2,?3,?4,?5,?6,'scan',?7 WHERE NOT EXISTS(SELECT 1 FROM storage_snapshots WHERE root_id=?1 AND source='scan' AND source_scan_id=?7)",params![root_id,path,bytes,files,dirs,coverage,scan_id])
        .map_err(|_|"Atlas could not save local storage history.".to_string())?;
    // Root history is bounded independently; preserve at most 400 samples per root.
    connection.execute("DELETE FROM storage_snapshots WHERE root_id=?1 AND snapshot_id NOT IN (SELECT snapshot_id FROM storage_snapshots WHERE root_id=?1 ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 400)",[root_id])
        .map_err(|_|"Atlas could not maintain local storage history.".to_string())?;
    record_aggregate_snapshot(connection, scan_id)?;
    Ok(())
}

fn record_aggregate_snapshot(connection: &Connection, scan_id: i64) -> Result<(), String> {
    let (bytes,files,dirs):(i64,i64,i64)=connection.query_row("SELECT COALESCE(SUM(CASE WHEN e.entry_kind='file' THEN e.size_bytes ELSE 0 END),0),COALESCE(SUM(e.entry_kind='file'),0),COALESCE(SUM(e.entry_kind='directory'),0) FROM indexed_entries e JOIN selected_roots r ON r.root_id=e.root_id WHERE r.is_active=1 AND e.entry_state='present'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .map_err(|_|"Atlas could not calculate aggregate storage history.".to_string())?;
    let state:String=connection.query_row("SELECT CASE WHEN EXISTS(SELECT 1 FROM index_dirty_scopes d JOIN selected_roots r ON r.root_id=d.root_id WHERE r.is_active=1 AND d.state='dirty') THEN 'dirty' WHEN EXISTS(SELECT 1 FROM selected_roots r WHERE r.is_active=1 AND NOT EXISTS(SELECT 1 FROM scan_runs s WHERE s.root_id=r.root_id AND s.scan_kind='full' AND s.state='completed' AND s.coverage_complete=1)) THEN 'partial' ELSE 'complete' END",[],|r|r.get(0))
        .map_err(|_|"Atlas could not calculate aggregate storage coverage.".to_string())?;
    connection.execute("INSERT INTO storage_snapshots(root_id,root_path,indexed_bytes,file_count,directory_count,coverage_state,source,source_scan_id) SELECT NULL,'All selected locations',?1,?2,?3,?4,'scan',?5 WHERE NOT EXISTS(SELECT 1 FROM storage_snapshots WHERE root_id IS NULL AND date(sampled_at_unix,'unixepoch')=date('now'))",params![bytes,files,dirs,state,scan_id])
        .map_err(|_|"Atlas could not save aggregate storage history.".to_string())?;
    connection.execute("DELETE FROM storage_snapshots WHERE root_id IS NULL AND snapshot_id NOT IN (SELECT snapshot_id FROM storage_snapshots WHERE root_id IS NULL ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 400)",[])
        .map_err(|_|"Atlas could not maintain aggregate storage history.".to_string())?;
    Ok(())
}

fn root_totals(connection: &Connection, root_id: i64) -> Result<(i64, i64, i64), String> {
    connection.query_row("SELECT COALESCE(SUM(CASE WHEN entry_kind='file' THEN size_bytes ELSE 0 END),0),COALESCE(SUM(entry_kind='file'),0),COALESCE(SUM(entry_kind='directory'),0) FROM indexed_entries WHERE root_id=?1 AND entry_state='present'",[root_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
        .map_err(|_|"Atlas could not calculate indexed storage history.".to_string())
}

pub fn list_snapshots(
    connection: &Connection,
    root_id: Option<i64>,
    limit: u32,
) -> Result<Vec<StorageSnapshot>, String> {
    let mut stmt=connection.prepare("SELECT snapshot_id,root_id,root_path,indexed_bytes,file_count,directory_count,coverage_state,source,sampled_at_unix FROM storage_snapshots WHERE ((?1 IS NULL AND root_id IS NULL) OR root_id=?1) ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT ?2")
        .map_err(|_|"Atlas could not prepare storage history.".to_string())?;
    stmt.query_map(params![root_id, limit.clamp(1, 400)], |r| {
        Ok(StorageSnapshot {
            snapshot_id: r.get(0)?,
            root_id: r.get(1)?,
            root_path: r.get(2)?,
            indexed_bytes: r.get(3)?,
            file_count: r.get(4)?,
            directory_count: r.get(5)?,
            coverage_state: r.get(6)?,
            source: r.get(7)?,
            sampled_at_unix: r.get(8)?,
        })
    })
    .map_err(|_| "Atlas could not read storage history.".to_string())?
    .collect::<rusqlite::Result<Vec<_>>>()
    .map_err(|_| "Atlas could not read storage history.".to_string())
}

/// Returns roots with retained history plus selected roots that have not produced a snapshot.
/// Removed roots remain visible because snapshots intentionally outlive root-index deletion.
pub fn list_history_roots(
    connection: &Connection,
    limit: u32,
) -> Result<Vec<StorageHistoryRoot>, String> {
    let mut statement = connection
        .prepare(
            "WITH known_roots AS (
                SELECT root_id FROM selected_roots
                UNION SELECT DISTINCT root_id FROM storage_snapshots WHERE root_id IS NOT NULL
             )
             SELECT k.root_id,
                    COALESCE((SELECT s.root_path FROM storage_snapshots s WHERE s.root_id=k.root_id
                              ORDER BY s.sampled_at_unix DESC,s.snapshot_id DESC LIMIT 1), r.canonical_path),
                    r.canonical_path, COALESCE(r.is_active,0)
                    , m.state
             FROM known_roots k LEFT JOIN selected_roots r ON r.root_id=k.root_id
             LEFT JOIN monitor_roots m ON m.root_id=k.root_id
             ORDER BY lower(COALESCE(r.canonical_path,
                    (SELECT s.root_path FROM storage_snapshots s WHERE s.root_id=k.root_id
                     ORDER BY s.sampled_at_unix DESC,s.snapshot_id DESC LIMIT 1))), k.root_id
             LIMIT ?1",
        )
        .map_err(|_| "Atlas could not prepare per-location storage history.".to_string())?;
    statement
        .query_map([limit.clamp(1, 100)], |row| {
            Ok(StorageHistoryRoot {
                root_id: row.get(0)?,
                snapshot_path: row.get(1)?,
                current_path: row.get(2)?,
                is_active: row.get(3)?,
                monitor_state: row.get(4)?,
            })
        })
        .map_err(|_| "Atlas could not read per-location storage history.".to_string())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| "Atlas could not read per-location storage history.".to_string())
}

/// Saves a watcher sample only after an exact targeted reconciliation left the root clean.
/// Cached directory aggregates provide totals without rescanning indexed file rows. Identical
/// consecutive totals are suppressed, so repeated watcher notifications do not inflate history.
pub fn record_monitor_snapshot(
    connection: &Connection,
    root_id: i64,
    scan_id: i64,
) -> Result<bool, String> {
    let tx = connection
        .unchecked_transaction()
        .map_err(|_| "Atlas could not begin watcher history recording.".to_string())?;
    let values: Option<(String, i64, i64, i64)> = tx
        .query_row(
            "SELECT r.canonical_path, root_usage.total_bytes, root_usage.file_count,
                    MAX(0,(SELECT COUNT(*) FROM directory_usage u WHERE u.root_id=r.root_id)-1)
             FROM selected_roots r
             JOIN directory_usage_state state ON state.root_id=r.root_id AND state.state='ready' AND state.baseline_valid=1
             JOIN directory_usage root_usage ON root_usage.root_id=r.root_id AND root_usage.path_key=r.path_key
             WHERE r.root_id=?1 AND r.is_active=1
               AND EXISTS(SELECT 1 FROM scan_runs full_scan WHERE full_scan.root_id=r.root_id
                          AND full_scan.scan_kind='full' AND full_scan.state='completed' AND full_scan.coverage_complete=1
                          AND full_scan.scan_id=(SELECT MAX(latest.scan_id) FROM scan_runs latest WHERE latest.root_id=r.root_id AND latest.scan_kind='full'))
               AND NOT EXISTS(SELECT 1 FROM index_dirty_scopes d WHERE d.root_id=r.root_id AND d.state='dirty')
               AND NOT EXISTS(SELECT 1 FROM scan_runs running WHERE running.root_id=r.root_id AND running.state='running')
               AND EXISTS(SELECT 1 FROM scan_runs targeted WHERE targeted.scan_id=?2 AND targeted.root_id=r.root_id
                          AND targeted.scan_kind='targeted' AND targeted.state='partial')",
            params![root_id, scan_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(|_| "Atlas could not verify clean watcher coverage.".to_string())?;
    let Some((path, bytes, files, directories)) = values else {
        return Err("Watcher history requires a clean selected root with a completed full-scan baseline and no active scan.".into());
    };
    let root_changed = tx
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM storage_snapshots WHERE root_id=?1
               ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 1)
             OR EXISTS(SELECT 1 FROM (SELECT root_path,indexed_bytes,file_count,directory_count,coverage_state
               FROM storage_snapshots WHERE root_id=?1 ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 1) prior
               WHERE prior.root_path<>?2 OR prior.indexed_bytes<>?3 OR prior.file_count<>?4
                  OR prior.directory_count<>?5 OR prior.coverage_state<>'complete')",
            params![root_id, path, bytes, files, directories],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| "Atlas could not compare the prior root history sample.".to_string())?;
    let mut inserted = false;
    if root_changed {
        tx.execute(
            "INSERT INTO storage_snapshots(root_id,root_path,indexed_bytes,file_count,directory_count,coverage_state,source,source_scan_id)
             VALUES(?1,?2,?3,?4,?5,'complete','monitor_reconcile',?6)",
            params![root_id, path, bytes, files, directories, scan_id],
        )
        .map_err(|_| "Atlas could not persist the watcher storage sample.".to_string())?;
        inserted = true;
        tx.execute(
            "DELETE FROM storage_snapshots WHERE root_id=?1 AND snapshot_id NOT IN
             (SELECT snapshot_id FROM storage_snapshots WHERE root_id=?1 ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 400)",
            [root_id],
        )
        .map_err(|_| "Atlas could not maintain per-location storage history.".to_string())?;
    }

    // Aggregate watcher history is eligible only when every active selected root has a clean
    // completed baseline. Per-root history can still be retained while another root is dirty.
    let aggregate_ready: bool = tx
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM selected_roots r WHERE r.is_active=1 AND (
                 NOT EXISTS(SELECT 1 FROM directory_usage_state s WHERE s.root_id=r.root_id AND s.state='ready' AND s.baseline_valid=1)
                 OR EXISTS(SELECT 1 FROM index_dirty_scopes d WHERE d.root_id=r.root_id AND d.state='dirty')
                 OR EXISTS(SELECT 1 FROM scan_runs a WHERE a.root_id=r.root_id AND a.state='running')
                 OR NOT EXISTS(SELECT 1 FROM scan_runs f WHERE f.root_id=r.root_id AND f.scan_kind='full'
                    AND f.state='completed' AND f.coverage_complete=1
                    AND f.scan_id=(SELECT MAX(x.scan_id) FROM scan_runs x WHERE x.root_id=r.root_id AND x.scan_kind='full'))
             ))",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "Atlas could not verify aggregate watcher coverage.".to_string())?;
    if aggregate_ready {
        let (all_bytes, all_files, all_directories): (i64, i64, i64) = tx
            .query_row(
                "SELECT COALESCE(SUM(u.total_bytes),0), COALESCE(SUM(u.file_count),0),
                        COALESCE(SUM((SELECT COUNT(*) FROM directory_usage d WHERE d.root_id=r.root_id)-1),0)
                 FROM selected_roots r JOIN directory_usage u ON u.root_id=r.root_id AND u.path_key=r.path_key
                 WHERE r.is_active=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|_| "Atlas could not read cached aggregate totals.".to_string())?;
        let aggregate_changed: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM (SELECT indexed_bytes,file_count,directory_count,coverage_state
                   FROM storage_snapshots WHERE root_id IS NULL ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 1) prior
                   WHERE prior.indexed_bytes<>?1 OR prior.file_count<>?2 OR prior.directory_count<>?3
                      OR prior.coverage_state<>'complete')
                   OR NOT EXISTS(SELECT 1 FROM storage_snapshots WHERE root_id IS NULL)",
                params![all_bytes, all_files, all_directories],
                |row| row.get(0),
            )
            .map_err(|_| "Atlas could not compare aggregate history.".to_string())?;
        if aggregate_changed {
            tx.execute(
                "INSERT INTO storage_snapshots(root_id,root_path,indexed_bytes,file_count,directory_count,coverage_state,source,source_scan_id)
                 VALUES(NULL,'All selected locations',?1,?2,?3,'complete','monitor_reconcile',?4)",
                params![all_bytes, all_files, all_directories, scan_id],
            )
            .map_err(|_| "Atlas could not persist aggregate watcher history.".to_string())?;
            inserted = true;
            tx.execute(
                "DELETE FROM storage_snapshots WHERE root_id IS NULL AND snapshot_id NOT IN
                 (SELECT snapshot_id FROM storage_snapshots WHERE root_id IS NULL ORDER BY sampled_at_unix DESC,snapshot_id DESC LIMIT 400)",
                [],
            )
            .map_err(|_| "Atlas could not maintain aggregate storage history.".to_string())?;
        }
    }
    tx.commit()
        .map_err(|_| "Atlas could not commit watcher storage history.".to_string())?;
    Ok(inserted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrations;

    #[test]
    fn snapshots_are_written_only_at_finished_scan_boundaries_and_keep_coverage() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrations::migrate(&mut connection).unwrap();
        connection.execute("INSERT INTO selected_roots(canonical_path,path_key) VALUES('C:\\fixture','c:\\fixture')",[]).unwrap();
        connection
            .execute(
                "INSERT INTO scan_runs(root_id,state,coverage_complete) VALUES(1,'running',0)",
                [],
            )
            .unwrap();
        assert!(record_scan_snapshot(&connection, 1, 1).is_err());
        connection
            .execute(
                "UPDATE scan_runs SET state='partial',coverage_complete=0 WHERE scan_id=1",
                [],
            )
            .unwrap();
        record_scan_snapshot(&connection, 1, 1).unwrap();
        let snapshots = list_snapshots(&connection, Some(1), 10).unwrap();
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].coverage_state, "partial");
        assert_eq!(snapshots[0].indexed_bytes, 0);
        let aggregate = list_snapshots(&connection, None, 10).unwrap();
        assert_eq!(aggregate.len(), 1);
        assert_eq!(aggregate[0].root_id, None);
        assert_eq!(aggregate[0].root_path, "All selected locations");
    }

    fn add_clean_root(
        connection: &Connection,
        path: &str,
        bytes: i64,
        files: i64,
        directories: i64,
    ) -> i64 {
        connection
            .execute(
                "INSERT INTO selected_roots(canonical_path,path_key) VALUES(?1,lower(?1))",
                [path],
            )
            .unwrap();
        let root_id = connection.last_insert_rowid();
        connection.execute("INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind) VALUES(?1,'completed',1,'full')", [root_id]).unwrap();
        connection.execute("INSERT INTO directory_usage_state(root_id,state,baseline_valid) VALUES(?1,'ready',1)", [root_id]).unwrap();
        connection.execute("INSERT INTO directory_usage(root_id,path_key,total_bytes,file_count) VALUES(?1,lower(?2),?3,?4)", params![root_id,path,bytes,files]).unwrap();
        for index in 0..directories {
            connection.execute("INSERT INTO directory_usage(root_id,path_key,total_bytes,file_count) VALUES(?1,?2,0,0)", params![root_id,format!("{}\\folder-{index}",path.to_lowercase())]).unwrap();
        }
        root_id
    }

    fn add_targeted_scan(connection: &Connection, root_id: i64) -> i64 {
        connection.execute("INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind) VALUES(?1,'partial',0,'targeted')", [root_id]).unwrap();
        connection.last_insert_rowid()
    }

    #[test]
    fn watcher_samples_are_coalesced_by_current_totals_and_root_history_survives_removal() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrations::migrate(&mut connection).unwrap();
        let first = add_clean_root(&connection, "C:\\Alpha\\Projects", 100, 3, 2);
        let second = add_clean_root(&connection, "D:\\Beta\\Projects", 250, 4, 1);
        let scan = add_targeted_scan(&connection, first);
        connection.execute("UPDATE directory_usage SET total_bytes=150 WHERE root_id=?1 AND path_key=lower(?2)", params![first,"C:\\Alpha\\Projects"]).unwrap();

        assert!(record_monitor_snapshot(&connection, first, scan).unwrap());
        assert!(
            !record_monitor_snapshot(&connection, first, scan).unwrap(),
            "unchanged totals must not add another watcher snapshot"
        );
        let history = list_snapshots(&connection, Some(first), 20).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(
            (
                history[0].indexed_bytes,
                history[0].file_count,
                history[0].directory_count
            ),
            (150, 3, 2)
        );
        assert_eq!(history[0].source, "monitor_reconcile");
        let aggregate = list_snapshots(&connection, None, 20).unwrap();
        assert_eq!(aggregate.len(), 1);
        assert_eq!(aggregate[0].indexed_bytes, 400);

        let roots = list_history_roots(&connection, 100).unwrap();
        assert_eq!(roots.len(), 2);
        assert_ne!(roots[0].root_id, roots[1].root_id);
        assert_ne!(roots[0].snapshot_path, roots[1].snapshot_path);
        connection.execute("INSERT INTO monitor_roots(root_id,root_path,state) VALUES(?1,'C:\\Alpha\\Projects','unavailable')", [first]).unwrap();
        let unavailable = list_history_roots(&connection, 100)
            .unwrap()
            .into_iter()
            .find(|root| root.root_id == first)
            .unwrap();
        assert_eq!(unavailable.monitor_state.as_deref(), Some("unavailable"));
        connection.execute("UPDATE selected_roots SET canonical_path='C:\\Moved\\Projects',path_key='c:\\moved\\projects' WHERE root_id=?1", [first]).unwrap();
        let moved = list_history_roots(&connection, 100)
            .unwrap()
            .into_iter()
            .find(|root| root.root_id == first)
            .unwrap();
        assert_eq!(moved.current_path.as_deref(), Some("C:\\Moved\\Projects"));
        assert_ne!(
            moved.current_path.as_deref(),
            Some(moved.snapshot_path.as_str())
        );
        connection
            .execute("DELETE FROM selected_roots WHERE root_id=?1", [first])
            .unwrap();
        let retained = list_history_roots(&connection, 100).unwrap();
        let removed = retained.iter().find(|root| root.root_id == first).unwrap();
        assert!(removed.current_path.is_none());
        assert_eq!(removed.snapshot_path, "C:\\Alpha\\Projects");
        assert_eq!(
            list_snapshots(&connection, Some(first), 20).unwrap().len(),
            1
        );

        connection.execute("INSERT INTO index_dirty_scopes(root_id,path_key,reason) VALUES(?1,'d:\\beta\\projects','dirty')", [second]).unwrap();
        let dirty_scan = add_targeted_scan(&connection, second);
        assert!(record_monitor_snapshot(&connection, second, dirty_scan).is_err());
        assert!(
            list_snapshots(&connection, Some(second), 20)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn watcher_snapshot_is_rejected_during_a_concurrent_scan() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrations::migrate(&mut connection).unwrap();
        let root_id = add_clean_root(&connection, "C:\\Concurrent", 100, 1, 1);
        let targeted = add_targeted_scan(&connection, root_id);
        connection.execute("INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind) VALUES(?1,'running',0,'full')", [root_id]).unwrap();
        assert!(record_monitor_snapshot(&connection, root_id, targeted).is_err());
        assert!(
            list_snapshots(&connection, Some(root_id), 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn history_round_trips_after_database_reopen_and_root_retention_is_bounded() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("atlas-history-fixture-{unique}.sqlite3"));
        {
            let mut connection = Connection::open(&path).unwrap();
            migrations::migrate(&mut connection).unwrap();
            let root_id = add_clean_root(&connection, "C:\\History", 512, 7, 2);
            connection.execute("INSERT INTO scan_runs(root_id,state,coverage_complete,scan_kind) VALUES(?1,'completed',1,'full')", [root_id]).unwrap();
            let scan_id = connection.last_insert_rowid();
            for index in 0..402 {
                connection.execute("INSERT INTO storage_snapshots(root_id,root_path,indexed_bytes,file_count,directory_count,coverage_state,source,source_scan_id,sampled_at_unix) VALUES(?1,'C:\\History',?2,7,2,'complete','scan',?3,?4)", params![root_id,index,1_000+index,1_700_000_000 + index]).unwrap();
            }
            record_scan_snapshot(&connection, root_id, scan_id).unwrap();
            assert_eq!(
                list_snapshots(&connection, Some(root_id), 500)
                    .unwrap()
                    .len(),
                400
            );
        }
        {
            let connection = Connection::open(&path).unwrap();
            let roots = list_history_roots(&connection, 10).unwrap();
            assert_eq!(roots.len(), 1);
            assert_eq!(roots[0].snapshot_path, "C:\\History");
            let history = list_snapshots(&connection, Some(roots[0].root_id), 30).unwrap();
            assert_eq!(history.len(), 30);
            assert!(
                history
                    .iter()
                    .any(|sample| sample.source == "scan" && sample.indexed_bytes == 0)
            );
        }
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = fs::remove_file(path.with_extension("sqlite3-shm"));
    }
}
