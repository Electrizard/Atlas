use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    repository::{self, SearchCoverage},
    scanner,
};

const HASH_VERSION: i64 = 1;
const PAGE_SIZE: i64 = 64;
const HASH_BUFFER_SIZE: usize = 1024 * 1024;
const PARTIAL_CHUNK_SIZE: usize = 64 * 1024;
pub const AI_MAX_CANDIDATES: u64 = 1_000;
pub const AI_MAX_CANDIDATE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct AnalysisStart {
    pub analysis_id: i64,
    pub root_ids: Vec<i64>,
    pub coverage_complete: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisStatus {
    pub analysis_id: i64,
    pub state: String,
    pub started_at_unix: i64,
    pub finished_at_unix: Option<i64>,
    pub candidates_total: u64,
    pub candidates_processed: u64,
    pub groups_found: u64,
    pub error_summary: Option<String>,
    pub coverage: Vec<SearchCoverage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateMember {
    pub entry_id: i64,
    pub root_id: i64,
    pub root_path: String,
    pub canonical_path: String,
    pub name: String,
    pub size_bytes: i64,
    pub modified_at_ns: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub group_id: i64,
    pub size_bytes: i64,
    pub savings_bytes: i64,
    pub member_count: u64,
    pub stale: bool,
    pub members: Vec<DuplicateMember>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroupPage {
    pub analysis: Option<AnalysisStatus>,
    pub result_analysis: Option<AnalysisStatus>,
    pub results: Vec<DuplicateGroup>,
    pub next_group_id: Option<i64>,
    pub has_more: bool,
}

#[derive(Debug, Clone)]
struct Candidate {
    entry_id: i64,
    root_id: i64,
    path_key: String,
    path: String,
    size_bytes: i64,
    modified_at_ns: Option<i64>,
    volume_id: Option<String>,
    file_id: Option<Vec<u8>>,
}

#[derive(Debug)]
enum HashError {
    Cancelled,
    Changed,
    Io(String),
}

pub fn begin_analysis(connection: &mut Connection) -> rusqlite::Result<AnalysisStart> {
    let roots = repository::list_selected_roots(connection)?
        .into_iter()
        .filter(|root| root.is_active)
        .collect::<Vec<_>>();
    if roots.is_empty() {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let root_ids = roots.iter().map(|root| root.root_id).collect::<Vec<_>>();
    let coverage = repository::get_search_coverage(connection)?
        .into_iter()
        .filter(|item| root_ids.contains(&item.root_id))
        .collect::<Vec<_>>();
    let coverage_complete = coverage
        .iter()
        .all(|item| item.last_scan_state.as_deref() == Some("completed") && item.coverage_complete);
    let (root_filter, values) = root_filter(&root_ids);
    let count_sql = format!(
        "SELECT COUNT(*) FROM indexed_entries e WHERE e.root_id IN ({root_filter})
         AND e.entry_state = 'present' AND e.entry_kind = 'file' AND e.size_bytes IS NOT NULL
         AND e.size_bytes IN (SELECT size_bytes FROM indexed_entries WHERE root_id IN ({root_filter})
           AND entry_state = 'present' AND entry_kind = 'file' AND size_bytes IS NOT NULL
           GROUP BY size_bytes HAVING COUNT(*) > 1)"
    );
    let candidates_total = if root_ids.is_empty() {
        0
    } else {
        connection.query_row(&count_sql, params_from_iter(values), |row| {
            row.get::<_, i64>(0)
        })? as u64
    };
    let roots_json = serde_json::to_string(&root_ids).unwrap_or_else(|_| "[]".to_string());
    let coverage_json = serde_json::to_string(&coverage).unwrap_or_else(|_| "[]".to_string());
    connection.execute(
        "INSERT INTO duplicate_analysis_runs(root_ids_json, coverage_json, state, candidates_total)
         VALUES (?1, ?2, 'running', ?3)",
        params![roots_json, coverage_json, candidates_total as i64],
    )?;
    Ok(AnalysisStart {
        analysis_id: connection.last_insert_rowid(),
        root_ids,
        coverage_complete,
    })
}

/// Estimates duplicate-analysis work from the selected-location index without opening files.
/// AI-triggered analysis checks this budget before using the existing cached hashing pipeline.
pub fn ai_candidate_work(connection: &Connection) -> rusqlite::Result<(u64, u64)> {
    let roots = repository::list_selected_roots(connection)?
        .into_iter()
        .filter(|root| root.is_active)
        .map(|root| root.root_id)
        .collect::<Vec<_>>();
    if roots.is_empty() {
        return Ok((0, 0));
    }
    let (filter, values) = root_filter(&roots);
    let sql = format!(
        "SELECT COUNT(*),COALESCE(SUM(size_bytes),0) FROM indexed_entries e
         WHERE e.root_id IN ({filter}) AND e.entry_state='present' AND e.entry_kind='file'
         AND e.size_bytes IS NOT NULL AND e.size_bytes IN
           (SELECT size_bytes FROM indexed_entries WHERE root_id IN ({filter})
            AND entry_state='present' AND entry_kind='file' AND size_bytes IS NOT NULL
            GROUP BY size_bytes HAVING COUNT(*)>1)"
    );
    connection.query_row(&sql, params_from_iter(values), |row| {
        Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64))
    })
}

pub fn run_analysis(
    database: &Mutex<Connection>,
    start: AnalysisStart,
    cancelled: &AtomicBool,
    mut report: impl FnMut(AnalysisStatus),
) -> Result<(), String> {
    let result = analyze(database, &start, cancelled, &mut report);
    match result {
        Ok((state, error)) => {
            finish_analysis(
                database,
                start.analysis_id,
                &start.root_ids,
                &state,
                error.as_deref(),
            )
            .map_err(|_| "Atlas could not safely finish duplicate analysis.".to_string())?;
            if let Some(status) = latest_status(database)
                .map_err(|_| "Atlas could not read duplicate analysis status.".to_string())?
            {
                report(status);
            }
            Ok(())
        }
        Err(error) => {
            let _ = finish_analysis(
                database,
                start.analysis_id,
                &start.root_ids,
                "failed",
                Some(&error),
            );
            Err(error)
        }
    }
}

fn analyze(
    database: &Mutex<Connection>,
    start: &AnalysisStart,
    cancelled: &AtomicBool,
    report: &mut impl FnMut(AnalysisStatus),
) -> Result<(String, Option<String>), String> {
    let mut incomplete = !start.coverage_complete;
    let mut incomplete_reason = if incomplete {
        Some("One or more selected roots have incomplete or missing scan coverage.".to_string())
    } else {
        None
    };
    let mut processed = 0u64;
    let mut after_size = None;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(("cancelled".to_string(), None));
        }
        let sizes = {
            let connection = database
                .lock()
                .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
            candidate_sizes(&connection, &start.root_ids, after_size)
                .map_err(|_| "Atlas could not enumerate duplicate candidates.".to_string())?
        };
        if sizes.is_empty() {
            break;
        }
        for size in sizes {
            if cancelled.load(Ordering::Acquire) {
                return Ok(("cancelled".to_string(), None));
            }
            after_size = Some(size);
            let mut after = None;
            loop {
                if cancelled.load(Ordering::Acquire) {
                    return Ok(("cancelled".to_string(), None));
                }
                let candidates = {
                    let connection = database.lock().map_err(|_| {
                        "Atlas's local database is temporarily unavailable.".to_string()
                    })?;
                    candidate_page(&connection, &start.root_ids, size, after, PAGE_SIZE)
                        .map_err(|_| "Atlas could not page duplicate candidates.".to_string())?
                };
                if candidates.is_empty() {
                    break;
                }
                for candidate in &candidates {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(("cancelled".to_string(), None));
                    }
                    if !load_cache(database, candidate)
                        .map_err(|_| "Atlas could not read the duplicate hash cache.".to_string())?
                        .is_some_and(|cache| cache.partial_hash.is_some())
                    {
                        match partial_hash(candidate, cancelled) {
                            Ok(Some(hash)) => {
                                if !store_partial(database, candidate, &hash).map_err(|_| {
                                    "Atlas could not save a validated partial hash.".to_string()
                                })? {
                                    incomplete = true;
                                    incomplete_reason = Some("A candidate changed in the index while its partial hash was being saved.".into());
                                    continue;
                                }
                            }
                            Ok(None) => return Ok(("cancelled".to_string(), None)),
                            Err(HashError::Changed) => {
                                incomplete = true;
                                incomplete_reason = Some(
                                    "A candidate changed or disappeared during analysis."
                                        .to_string(),
                                );
                                continue;
                            }
                            Err(HashError::Cancelled) => {
                                return Ok(("cancelled".to_string(), None));
                            }
                            Err(HashError::Io(_)) => {
                                incomplete = true;
                                incomplete_reason = Some(
                                    "A candidate could not be read during analysis.".to_string(),
                                );
                                continue;
                            }
                        }
                    }
                    processed += 1;
                }
                let groups_found = count_staged_groups(database, start.analysis_id)
                    .map_err(|_| "Atlas could not count verified duplicate groups.".to_string())?;
                update_progress(database, start.analysis_id, processed, groups_found)
                    .map_err(|_| "Atlas could not update analysis progress.".to_string())?;
                if let Some(status) = status_for_run(database, start.analysis_id)
                    .map_err(|_| "Atlas could not read analysis progress.".to_string())?
                {
                    report(status);
                }
                if candidates.len() < PAGE_SIZE as usize {
                    break;
                }
                let last = candidates.last().unwrap();
                after = Some((last.root_id, last.entry_id));
            }
            full_hash_partial_groups(
                database,
                start,
                size,
                cancelled,
                &mut incomplete,
                &mut incomplete_reason,
            )?;
            verify_full_groups(
                database,
                start,
                size,
                cancelled,
                &mut incomplete,
                &mut incomplete_reason,
            )?;
            let groups_found = count_staged_groups(database, start.analysis_id)
                .map_err(|_| "Atlas could not count verified duplicate groups.".to_string())?;
            if let Some(mut status) = status_for_run(database, start.analysis_id)
                .map_err(|_| "Atlas could not read analysis progress.".to_string())?
            {
                status.candidates_processed = processed;
                status.groups_found = groups_found;
                report(status);
            }
        }
    }
    if cancelled.load(Ordering::Acquire) {
        return Ok(("cancelled".to_string(), None));
    }
    if incomplete {
        Ok(("incomplete".to_string(), incomplete_reason))
    } else {
        Ok(("completed".to_string(), None))
    }
}

fn root_filter(root_ids: &[i64]) -> (String, Vec<Value>) {
    if root_ids.is_empty() {
        return ("NULL".to_string(), Vec::new());
    }
    let placeholders = (1..=root_ids.len())
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(",");
    (
        placeholders,
        root_ids.iter().copied().map(Value::Integer).collect(),
    )
}

fn candidate_sizes(
    connection: &Connection,
    root_ids: &[i64],
    after_size: Option<i64>,
) -> rusqlite::Result<Vec<i64>> {
    if root_ids.is_empty() {
        return Ok(Vec::new());
    }
    let (filter, mut values) = root_filter(root_ids);
    values.push(Value::Integer(after_size.unwrap_or(-1)));
    values.push(Value::Integer(PAGE_SIZE));
    let sql = format!(
        "SELECT size_bytes FROM indexed_entries WHERE root_id IN ({filter}) AND entry_state='present' AND entry_kind='file' AND size_bytes IS NOT NULL AND size_bytes > ?{} AND size_bytes IN (SELECT size_bytes FROM indexed_entries WHERE root_id IN ({filter}) AND entry_state='present' AND entry_kind='file' AND size_bytes IS NOT NULL GROUP BY size_bytes HAVING COUNT(*)>1) GROUP BY size_bytes ORDER BY size_bytes LIMIT ?{}",
        root_ids.len() + 1,
        root_ids.len() + 2
    );
    // The query contains the root-id placeholders twice; duplicate the parameter values in order.
    connection
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| row.get(0))?
        .collect()
}

fn candidate_page(
    connection: &Connection,
    root_ids: &[i64],
    size: i64,
    after: Option<(i64, i64)>,
    limit: i64,
) -> rusqlite::Result<Vec<Candidate>> {
    if root_ids.is_empty() {
        return Ok(Vec::new());
    }
    let (filter, root_values) = root_filter(root_ids);
    let sql = format!(
        "SELECT e.entry_id,e.root_id,e.path_key,e.canonical_path,e.size_bytes,e.modified_at_ns,e.volume_id,e.file_id
         FROM indexed_entries e WHERE e.root_id IN ({filter}) AND e.entry_state='present' AND e.entry_kind='file' AND e.size_bytes=?{} AND (?{}=0 OR e.root_id>?{} OR (e.root_id=?{} AND e.entry_id>?{}))
         ORDER BY e.root_id,e.entry_id LIMIT ?{}",
        root_ids.len()+1, root_ids.len()+2, root_ids.len()+3, root_ids.len()+4, root_ids.len()+5, root_ids.len()+6
    );
    let mut values = root_values;
    values.push(Value::Integer(size));
    values.push(Value::Integer(i64::from(after.is_some())));
    values.push(Value::Integer(after.map(|item| item.0).unwrap_or(0)));
    values.push(Value::Integer(after.map(|item| item.0).unwrap_or(0)));
    values.push(Value::Integer(after.map(|item| item.1).unwrap_or(0)));
    values.push(Value::Integer(limit));
    connection
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| {
            Ok(Candidate {
                entry_id: row.get(0)?,
                root_id: row.get(1)?,
                path_key: row.get(2)?,
                path: row.get(3)?,
                size_bytes: row.get(4)?,
                modified_at_ns: row.get(5)?,
                volume_id: row.get(6)?,
                file_id: row.get(7)?,
            })
        })?
        .collect()
}

struct CachedHash {
    partial_hash: Option<Vec<u8>>,
    full_hash: Option<Vec<u8>>,
}

fn load_cache(
    database: &Mutex<Connection>,
    candidate: &Candidate,
) -> rusqlite::Result<Option<CachedHash>> {
    let connection = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    connection.query_row(
        "SELECT partial_hash,full_hash FROM duplicate_hash_cache c JOIN indexed_entries e ON e.entry_id=c.entry_id
         WHERE c.entry_id=?1 AND c.hash_version=?2 AND e.entry_state='present' AND c.root_id=e.root_id AND c.path_key=e.path_key
           AND c.size_bytes=e.size_bytes AND c.modified_at_ns IS e.modified_at_ns AND c.volume_id IS e.volume_id AND c.file_id IS e.file_id
           AND e.entry_id=?3 AND e.root_id=?4 AND e.path_key=?5 AND e.size_bytes=?6 AND e.modified_at_ns IS ?7 AND e.volume_id IS ?8 AND e.file_id IS ?9",
        params![candidate.entry_id,HASH_VERSION,candidate.entry_id,candidate.root_id,candidate.path_key,candidate.size_bytes,candidate.modified_at_ns,candidate.volume_id,candidate.file_id],
        |row| Ok(CachedHash{partial_hash:row.get(0)?,full_hash:row.get(1)?}),
    ).optional()
}

fn store_partial(
    database: &Mutex<Connection>,
    candidate: &Candidate,
    partial: &[u8],
) -> rusqlite::Result<bool> {
    let mut connection = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let transaction = connection.transaction()?;
    let changed = transaction.execute(
        "INSERT INTO duplicate_hash_cache(entry_id,root_id,path_key,size_bytes,modified_at_ns,volume_id,file_id,partial_hash,full_hash,hash_version)
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,NULL,?9 WHERE EXISTS(SELECT 1 FROM indexed_entries WHERE entry_id=?1 AND root_id=?2 AND path_key=?3 AND size_bytes=?4 AND modified_at_ns IS ?5 AND volume_id IS ?6 AND file_id IS ?7 AND entry_state='present')
         ON CONFLICT(entry_id) DO UPDATE SET root_id=excluded.root_id,path_key=excluded.path_key,size_bytes=excluded.size_bytes,modified_at_ns=excluded.modified_at_ns,volume_id=excluded.volume_id,file_id=excluded.file_id,partial_hash=excluded.partial_hash,full_hash=NULL,hash_version=excluded.hash_version,hashed_at_unix=unixepoch()",
        params![candidate.entry_id,candidate.root_id,candidate.path_key,candidate.size_bytes,candidate.modified_at_ns,candidate.volume_id,candidate.file_id,partial,HASH_VERSION],
    )?;
    transaction.commit()?;
    Ok(changed == 1)
}

fn store_full(
    database: &Mutex<Connection>,
    candidate: &Candidate,
    partial: &[u8],
    full: &[u8],
) -> rusqlite::Result<bool> {
    let mut connection = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let transaction = connection.transaction()?;
    let changed = transaction.execute(
        "UPDATE duplicate_hash_cache SET full_hash=?1,hashed_at_unix=unixepoch() WHERE entry_id=?2 AND root_id=?3 AND path_key=?4 AND size_bytes=?5 AND modified_at_ns IS ?6 AND volume_id IS ?7 AND file_id IS ?8 AND partial_hash=?9 AND hash_version=?10
         AND EXISTS(SELECT 1 FROM indexed_entries WHERE entry_id=?2 AND root_id=?3 AND path_key=?4 AND size_bytes=?5 AND modified_at_ns IS ?6 AND volume_id IS ?7 AND file_id IS ?8 AND entry_state='present')",
        params![full,candidate.entry_id,candidate.root_id,candidate.path_key,candidate.size_bytes,candidate.modified_at_ns,candidate.volume_id,candidate.file_id,partial,HASH_VERSION],
    )?;
    transaction.commit()?;
    Ok(changed == 1)
}

fn partial_hash(
    candidate: &Candidate,
    cancelled: &AtomicBool,
) -> Result<Option<Vec<u8>>, HashError> {
    let mut file = File::open(&candidate.path).map_err(|error| HashError::Io(error.to_string()))?;
    validate_file(&file, candidate)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; PARTIAL_CHUNK_SIZE];
    let first_len = candidate.size_bytes.min(PARTIAL_CHUNK_SIZE as i64) as usize;
    file.seek(SeekFrom::Start(0))
        .map_err(|error| HashError::Io(error.to_string()))?;
    read_hash_chunk(&mut file, &mut buffer[..first_len], &mut hash, cancelled)?;
    if candidate.size_bytes > PARTIAL_CHUNK_SIZE as i64 {
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(
            (candidate.size_bytes - PARTIAL_CHUNK_SIZE as i64) as u64,
        ))
        .map_err(|error| HashError::Io(error.to_string()))?;
        read_hash_chunk(&mut file, &mut buffer, &mut hash, cancelled)?;
    }
    validate_file(&file, candidate)?;
    Ok(Some(hash.finalize().to_vec()))
}

fn full_hash(
    candidate: &Candidate,
    partial: &[u8],
    cancelled: &AtomicBool,
) -> Result<Option<Vec<u8>>, HashError> {
    let mut file = File::open(&candidate.path).map_err(|error| HashError::Io(error.to_string()))?;
    validate_file(&file, candidate)?;
    file.seek(SeekFrom::Start(0))
        .map_err(|error| HashError::Io(error.to_string()))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; HASH_BUFFER_SIZE];
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        let count = file
            .read(&mut buffer)
            .map_err(|error| HashError::Io(error.to_string()))?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    validate_file(&file, candidate)?;
    let _ = partial;
    Ok(Some(hash.finalize().to_vec()))
}

fn read_hash_chunk(
    file: &mut File,
    buffer: &mut [u8],
    hash: &mut Sha256,
    cancelled: &AtomicBool,
) -> Result<(), HashError> {
    let mut filled = 0;
    while filled < buffer.len() {
        if cancelled.load(Ordering::Acquire) {
            return Err(HashError::Cancelled);
        }
        let count = file
            .read(&mut buffer[filled..])
            .map_err(|error| HashError::Io(error.to_string()))?;
        if count == 0 {
            return Err(HashError::Changed);
        }
        filled += count;
    }
    hash.update(buffer);
    Ok(())
}

fn validate_file(file: &File, candidate: &Candidate) -> Result<(), HashError> {
    let metadata = file
        .metadata()
        .map_err(|error| HashError::Io(error.to_string()))?;
    if metadata.len() != candidate.size_bytes as u64 {
        return Err(HashError::Changed);
    }
    if let (Some(expected), Ok(actual)) = (candidate.modified_at_ns, metadata.modified()) {
        if system_time_to_ns(actual) != Some(expected) {
            return Err(HashError::Changed);
        }
    }
    #[cfg(windows)]
    {
        let (volume, file_id) = scanner::windows_file_identity(Path::new(&candidate.path));
        if candidate.volume_id.is_some() && candidate.volume_id != volume {
            return Err(HashError::Changed);
        }
        if candidate.file_id.is_some() && candidate.file_id != file_id {
            return Err(HashError::Changed);
        }
    }
    Ok(())
}

fn system_time_to_ns(value: SystemTime) -> Option<i64> {
    i64::try_from(value.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()
}

fn partial_hash_page(
    database: &Mutex<Connection>,
    roots: &[i64],
    size: i64,
    after: Option<&[u8]>,
) -> rusqlite::Result<Vec<Vec<u8>>> {
    let (filter, mut values) = root_filter(roots);
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT c.partial_hash FROM duplicate_hash_cache c JOIN indexed_entries e ON e.entry_id=c.entry_id
         WHERE c.root_id IN ({filter}) AND c.size_bytes=?{} AND c.hash_version=?{} AND (?{} IS NULL OR c.partial_hash>?{})
           AND e.entry_state='present' AND e.root_id=c.root_id AND e.path_key=c.path_key AND e.size_bytes=c.size_bytes
           AND e.modified_at_ns IS c.modified_at_ns AND e.volume_id IS c.volume_id AND e.file_id IS c.file_id
         GROUP BY c.partial_hash HAVING COUNT(*)>1 ORDER BY c.partial_hash LIMIT ?{}",
        roots.len()+1, roots.len()+2, roots.len()+3, roots.len()+3, roots.len()+4
    );
    values.push(Value::Integer(size));
    values.push(Value::Integer(HASH_VERSION));
    values.push(after.map_or(Value::Null, |value| Value::Blob(value.to_vec())));
    values.push(Value::Integer(32));
    let connection = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    connection
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| row.get(0))?
        .collect()
}

fn full_hash_partial_groups(
    database: &Mutex<Connection>,
    start: &AnalysisStart,
    size: i64,
    cancelled: &AtomicBool,
    incomplete: &mut bool,
    reason: &mut Option<String>,
) -> Result<(), String> {
    let mut after: Option<Vec<u8>> = None;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        let hashes = partial_hash_page(database, &start.root_ids, size, after.as_deref())
            .map_err(|_| "Atlas could not compare partial duplicate hashes.".to_string())?;
        if hashes.is_empty() {
            return Ok(());
        }
        let page_len = hashes.len();
        for hash in hashes {
            if cancelled.load(Ordering::Acquire) {
                return Ok(());
            }
            after = Some(hash.clone());
            let mut cursor = None;
            loop {
                let candidates = candidates_for_partial(
                    database,
                    &start.root_ids,
                    size,
                    &hash,
                    cursor,
                    PAGE_SIZE,
                )
                .map_err(|_| "Atlas could not page partial-hash matches.".to_string())?;
                if candidates.is_empty() {
                    break;
                }
                for candidate in &candidates {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    let cached = load_cache(database, candidate)
                        .map_err(|_| "Atlas could not read a cached hash.".to_string())?;
                    if cached
                        .as_ref()
                        .and_then(|cache| cache.full_hash.as_ref())
                        .is_some()
                    {
                        continue;
                    }
                    match full_hash(candidate, &hash, cancelled) {
                        Ok(Some(full)) => {
                            if !store_full(database, candidate, &hash, &full).map_err(|_| {
                                "Atlas could not save a validated file hash.".to_string()
                            })? {
                                *incomplete = true;
                                *reason = Some("A candidate changed in the index while its full hash was being saved.".into());
                            }
                        }
                        Ok(None) | Err(HashError::Cancelled) => return Ok(()),
                        Err(HashError::Changed) => {
                            *incomplete = true;
                            *reason = Some(
                                "A candidate changed or disappeared while it was being hashed."
                                    .to_string(),
                            );
                        }
                        Err(HashError::Io(message)) => {
                            *incomplete = true;
                            *reason = Some(format!("A candidate could not be read: {message}"));
                        }
                    }
                }
                if candidates.len() < PAGE_SIZE as usize {
                    break;
                }
                let last = candidates.last().unwrap();
                cursor = Some((last.root_id, last.entry_id));
            }
        }
        if page_len < 32 {
            return Ok(());
        }
    }
}

fn candidates_for_partial(
    database: &Mutex<Connection>,
    roots: &[i64],
    size: i64,
    partial: &[u8],
    after: Option<(i64, i64)>,
    limit: i64,
) -> rusqlite::Result<Vec<Candidate>> {
    candidates_for_hash(database, roots, size, partial, "partial_hash", after, limit)
}

fn candidates_for_hash(
    database: &Mutex<Connection>,
    roots: &[i64],
    size: i64,
    hash: &[u8],
    column: &str,
    after: Option<(i64, i64)>,
    limit: i64,
) -> rusqlite::Result<Vec<Candidate>> {
    let (filter, mut values) = root_filter(roots);
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    // Column name is selected only from this module's static allowlist.
    let sql = format!(
        "SELECT e.entry_id,e.root_id,e.path_key,e.canonical_path,e.size_bytes,e.modified_at_ns,e.volume_id,e.file_id
         FROM duplicate_hash_cache c JOIN indexed_entries e ON e.entry_id=c.entry_id
         WHERE c.root_id IN ({filter}) AND c.size_bytes=?{} AND c.{column}=?{} AND c.hash_version=?{}
           AND e.entry_state='present' AND e.root_id=c.root_id AND e.path_key=c.path_key AND e.size_bytes=c.size_bytes
           AND e.modified_at_ns IS c.modified_at_ns AND e.volume_id IS c.volume_id AND e.file_id IS c.file_id
           AND (?{}=0 OR e.root_id>?{} OR (e.root_id=?{} AND e.entry_id>?{}))
         ORDER BY e.root_id,e.entry_id LIMIT ?{}",
        roots.len()+1,roots.len()+2,roots.len()+3,roots.len()+4,roots.len()+5,roots.len()+6,roots.len()+7,roots.len()+8
    );
    values.extend([
        Value::Integer(size),
        Value::Blob(hash.to_vec()),
        Value::Integer(HASH_VERSION),
        Value::Integer(i64::from(after.is_some())),
        Value::Integer(after.map_or(0, |v| v.0)),
        Value::Integer(after.map_or(0, |v| v.0)),
        Value::Integer(after.map_or(0, |v| v.1)),
        Value::Integer(limit),
    ]);
    let connection = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    connection
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| {
            Ok(Candidate {
                entry_id: row.get(0)?,
                root_id: row.get(1)?,
                path_key: row.get(2)?,
                path: row.get(3)?,
                size_bytes: row.get(4)?,
                modified_at_ns: row.get(5)?,
                volume_id: row.get(6)?,
                file_id: row.get(7)?,
            })
        })?
        .collect()
}

fn verify_full_groups(
    database: &Mutex<Connection>,
    start: &AnalysisStart,
    size: i64,
    cancelled: &AtomicBool,
    incomplete: &mut bool,
    reason: &mut Option<String>,
) -> Result<(), String> {
    let mut after: Option<Vec<u8>> = None;
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        let hashes = full_hash_page(database, &start.root_ids, size, after.as_deref())
            .map_err(|_| "Atlas could not enumerate full-hash matches.".to_string())?;
        if hashes.is_empty() {
            return Ok(());
        }
        let page_len = hashes.len();
        for hash in hashes {
            if cancelled.load(Ordering::Acquire) {
                return Ok(());
            }
            after = Some(hash.clone());
            let first =
                candidates_for_hash(database, &start.root_ids, size, &hash, "full_hash", None, 1)
                    .map_err(|_| "Atlas could not load a duplicate candidate.".to_string())?
                    .into_iter()
                    .next();
            let Some(representative) = first else {
                continue;
            };
            let count = full_hash_count(database, &start.root_ids, size, &hash)
                .map_err(|_| "Atlas could not count duplicate candidates.".to_string())?;
            if count < 2 {
                continue;
            }
            let group_key = hex(&hash);
            create_staging_group(database, start.analysis_id, &group_key, size, count)
                .map_err(|_| "Atlas could not stage verified duplicate results.".to_string())?;
            let mut cursor = None;
            let mut mismatch = false;
            loop {
                let candidates = candidates_for_hash(
                    database,
                    &start.root_ids,
                    size,
                    &hash,
                    "full_hash",
                    cursor,
                    PAGE_SIZE,
                )
                .map_err(|_| "Atlas could not page duplicate candidates.".to_string())?;
                if candidates.is_empty() {
                    break;
                }
                for candidate in &candidates {
                    if cancelled.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    match files_equal(&representative, candidate, cancelled) {
                        Ok(true) => {
                            add_staging_member(database, start.analysis_id, &group_key, candidate)
                                .map_err(|_| {
                                "Atlas could not save a verified duplicate member.".to_string()
                            })?
                        }
                        Ok(false) => {
                            mismatch = true;
                            *incomplete = true;
                            *reason=Some("A full-hash match failed byte comparison; the result was withheld.".to_string());
                            break;
                        }
                        Err(HashError::Cancelled) => return Ok(()),
                        Err(HashError::Changed) => {
                            mismatch = true;
                            *incomplete = true;
                            *reason = Some(
                                "A duplicate candidate changed during byte comparison.".to_string(),
                            );
                            break;
                        }
                        Err(HashError::Io(message)) => {
                            mismatch = true;
                            *incomplete = true;
                            *reason = Some(format!(
                                "A duplicate candidate could not be verified: {message}"
                            ));
                            break;
                        }
                    }
                }
                if mismatch || candidates.len() < PAGE_SIZE as usize {
                    break;
                }
                let last = candidates.last().unwrap();
                cursor = Some((last.root_id, last.entry_id));
            }
            if mismatch {
                discard_staging_group(database, start.analysis_id, &group_key)
                    .map_err(|_| "Atlas could not discard an unverified result.".to_string())?;
                return Ok(());
            }
        }
        if page_len < 32 {
            return Ok(());
        }
    }
}

fn full_hash_page(
    database: &Mutex<Connection>,
    roots: &[i64],
    size: i64,
    after: Option<&[u8]>,
) -> rusqlite::Result<Vec<Vec<u8>>> {
    let (filter, mut values) = root_filter(roots);
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT c.full_hash FROM duplicate_hash_cache c JOIN indexed_entries e ON e.entry_id=c.entry_id WHERE c.root_id IN ({filter}) AND c.size_bytes=?{} AND c.hash_version=?{} AND c.full_hash IS NOT NULL AND (?{} IS NULL OR c.full_hash>?{}) AND e.entry_state='present' AND e.root_id=c.root_id AND e.path_key=c.path_key AND e.size_bytes=c.size_bytes AND e.modified_at_ns IS c.modified_at_ns AND e.volume_id IS c.volume_id AND e.file_id IS c.file_id GROUP BY c.full_hash HAVING COUNT(*)>1 ORDER BY c.full_hash LIMIT ?{}",
        roots.len() + 1,
        roots.len() + 2,
        roots.len() + 3,
        roots.len() + 3,
        roots.len() + 4
    );
    values.extend([
        Value::Integer(size),
        Value::Integer(HASH_VERSION),
        after.map_or(Value::Null, |v| Value::Blob(v.to_vec())),
        Value::Integer(32),
    ]);
    let c = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.prepare(&sql)?
        .query_map(params_from_iter(values), |r| r.get(0))?
        .collect()
}

fn full_hash_count(
    database: &Mutex<Connection>,
    roots: &[i64],
    size: i64,
    hash: &[u8],
) -> rusqlite::Result<u64> {
    let (filter, mut values) = root_filter(roots);
    if roots.is_empty() {
        return Ok(0);
    }
    let sql = format!(
        "SELECT COUNT(*) FROM duplicate_hash_cache c JOIN indexed_entries e ON e.entry_id=c.entry_id WHERE c.root_id IN ({filter}) AND c.size_bytes=?{} AND c.full_hash=?{} AND c.hash_version=?{} AND e.entry_state='present' AND e.root_id=c.root_id AND e.path_key=c.path_key AND e.size_bytes=c.size_bytes AND e.modified_at_ns IS c.modified_at_ns AND e.volume_id IS c.volume_id AND e.file_id IS c.file_id",
        roots.len() + 1,
        roots.len() + 2,
        roots.len() + 3
    );
    values.extend([
        Value::Integer(size),
        Value::Blob(hash.to_vec()),
        Value::Integer(HASH_VERSION),
    ]);
    let c = database.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.query_row(&sql, params_from_iter(values), |r| r.get::<_, i64>(0))
        .map(|v| v as u64)
}

fn files_equal(a: &Candidate, b: &Candidate, cancelled: &AtomicBool) -> Result<bool, HashError> {
    if a.size_bytes != b.size_bytes {
        return Ok(false);
    }
    let mut left = File::open(&a.path).map_err(|e| HashError::Io(e.to_string()))?;
    let mut right = File::open(&b.path).map_err(|e| HashError::Io(e.to_string()))?;
    validate_file(&left, a)?;
    validate_file(&right, b)?;
    let mut lb = vec![0u8; PARTIAL_CHUNK_SIZE];
    let mut rb = vec![0u8; PARTIAL_CHUNK_SIZE];
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Err(HashError::Cancelled);
        }
        let lc = left
            .read(&mut lb)
            .map_err(|e| HashError::Io(e.to_string()))?;
        let rc = right
            .read(&mut rb)
            .map_err(|e| HashError::Io(e.to_string()))?;
        if lc != rc || lb[..lc] != rb[..rc] {
            return Ok(false);
        }
        if lc == 0 {
            break;
        }
    }
    validate_file(&left, a)?;
    validate_file(&right, b)?;
    Ok(true)
}

fn create_staging_group(
    db: &Mutex<Connection>,
    analysis: i64,
    key: &str,
    size: i64,
    count: u64,
) -> rusqlite::Result<()> {
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.execute("INSERT OR IGNORE INTO duplicate_staging_groups(analysis_id,group_key,size_bytes,savings_bytes,member_count) VALUES(?1,?2,?3,?4,?5)",params![analysis,key,size,size.saturating_mul(count.saturating_sub(1) as i64),count as i64])?;
    Ok(())
}
fn add_staging_member(
    db: &Mutex<Connection>,
    analysis: i64,
    key: &str,
    item: &Candidate,
) -> rusqlite::Result<()> {
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.execute("INSERT OR IGNORE INTO duplicate_staging_members(analysis_id,group_key,entry_id,root_id,path_key,size_bytes,modified_at_ns,volume_id,file_id) SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9 WHERE EXISTS(SELECT 1 FROM indexed_entries WHERE entry_id=?3 AND root_id=?4 AND path_key=?5 AND size_bytes=?6 AND modified_at_ns IS ?7 AND volume_id IS ?8 AND file_id IS ?9 AND entry_state='present')",params![analysis,key,item.entry_id,item.root_id,item.path_key,item.size_bytes,item.modified_at_ns,item.volume_id,item.file_id])?;
    Ok(())
}
fn discard_staging_group(db: &Mutex<Connection>, analysis: i64, key: &str) -> rusqlite::Result<()> {
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.execute(
        "DELETE FROM duplicate_staging_groups WHERE analysis_id=?1 AND group_key=?2",
        params![analysis, key],
    )?;
    Ok(())
}

fn update_progress(
    db: &Mutex<Connection>,
    analysis: i64,
    processed: u64,
    groups: u64,
) -> rusqlite::Result<()> {
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.execute("UPDATE duplicate_analysis_runs SET candidates_processed=?1,groups_found=?2 WHERE analysis_id=?3 AND state='running'",params![processed as i64,groups as i64,analysis])?;
    Ok(())
}
fn count_staged_groups(db: &Mutex<Connection>, analysis: i64) -> rusqlite::Result<u64> {
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.query_row(
        "SELECT COUNT(*) FROM duplicate_staging_groups WHERE analysis_id=?1",
        [analysis],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n as u64)
}

fn status_for_run(
    db: &Mutex<Connection>,
    analysis: i64,
) -> rusqlite::Result<Option<AnalysisStatus>> {
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    c.query_row("SELECT analysis_id,state,started_at_unix,finished_at_unix,candidates_total,candidates_processed,groups_found,error_summary,coverage_json FROM duplicate_analysis_runs WHERE analysis_id=?1",[analysis],|r|{let json:String=r.get(8)?;Ok(AnalysisStatus{analysis_id:r.get(0)?,state:r.get(1)?,started_at_unix:r.get(2)?,finished_at_unix:r.get(3)?,candidates_total:r.get::<_,i64>(4)? as u64,candidates_processed:r.get::<_,i64>(5)? as u64,groups_found:r.get::<_,i64>(6)? as u64,error_summary:r.get(7)?,coverage:serde_json::from_str(&json).unwrap_or_default()})}).optional()
}
pub fn latest_status(db: &Mutex<Connection>) -> rusqlite::Result<Option<AnalysisStatus>> {
    let id = {
        let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
        c.query_row(
            "SELECT analysis_id FROM duplicate_analysis_runs ORDER BY analysis_id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?
    };
    match id {
        Some(id) => status_for_run(db, id),
        None => Ok(None),
    }
}

fn finish_analysis(
    db: &Mutex<Connection>,
    analysis: i64,
    roots: &[i64],
    requested_state: &str,
    error: Option<&str>,
) -> rusqlite::Result<()> {
    let mut c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let tx = c.transaction()?;
    let stale: i64 = tx.query_row("SELECT (SELECT COUNT(*) FROM duplicate_staging_members m LEFT JOIN indexed_entries e ON e.entry_id=m.entry_id WHERE m.analysis_id=?1 AND (e.entry_id IS NULL OR e.entry_state!='present' OR e.root_id!=m.root_id OR e.path_key!=m.path_key OR e.size_bytes!=m.size_bytes OR e.modified_at_ns IS NOT m.modified_at_ns OR e.volume_id IS NOT m.volume_id OR e.file_id IS NOT m.file_id)) + (SELECT COUNT(*) FROM duplicate_staging_groups g WHERE g.analysis_id=?1 AND g.member_count != (SELECT COUNT(*) FROM duplicate_staging_members m WHERE m.analysis_id=g.analysis_id AND m.group_key=g.group_key))", [analysis], |r| r.get(0))?;
    let (candidates_total, candidates_processed): (i64, i64) = tx.query_row(
        "SELECT candidates_total,candidates_processed FROM duplicate_analysis_runs WHERE analysis_id=?1",
        [analysis],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let current_candidates = if roots.is_empty() {
        0
    } else {
        let (filter, values) = root_filter(roots);
        let count_sql = format!(
            "SELECT COUNT(*) FROM indexed_entries e WHERE e.root_id IN ({filter}) AND e.entry_state='present' AND e.entry_kind='file' AND e.size_bytes IS NOT NULL AND e.size_bytes IN (SELECT size_bytes FROM indexed_entries WHERE root_id IN ({filter}) AND entry_state='present' AND entry_kind='file' AND size_bytes IS NOT NULL GROUP BY size_bytes HAVING COUNT(*)>1)"
        );
        tx.query_row(&count_sql, params_from_iter(values), |row| {
            row.get::<_, i64>(0)
        })?
    };
    let mut state = requested_state;
    let mut final_error = error.map(str::to_string);
    if requested_state == "completed"
        && (stale > 0
            || candidates_total != candidates_processed
            || candidates_total != current_candidates)
    {
        state = "incomplete";
        final_error = Some(
            "The indexed candidate set or file identity/metadata changed before results could be published.".into(),
        );
    }
    if state == "completed" {
        tx.execute("INSERT INTO duplicate_result_groups(analysis_id,group_key,size_bytes,savings_bytes,member_count) SELECT analysis_id,group_key,size_bytes,savings_bytes,member_count FROM duplicate_staging_groups WHERE analysis_id=?1",[analysis])?;
        tx.execute("INSERT INTO duplicate_result_members(group_id,entry_id,root_id,path_key,size_bytes,modified_at_ns,volume_id,file_id) SELECT g.group_id,m.entry_id,m.root_id,m.path_key,m.size_bytes,m.modified_at_ns,m.volume_id,m.file_id FROM duplicate_staging_members m JOIN duplicate_result_groups g ON g.analysis_id=m.analysis_id AND g.group_key=m.group_key WHERE m.analysis_id=?1",[analysis])?;
    }
    tx.execute(
        "DELETE FROM duplicate_staging_groups WHERE analysis_id=?1",
        [analysis],
    )?;
    let groups: i64 = tx.query_row(
        "SELECT COUNT(*) FROM duplicate_result_groups WHERE analysis_id=?1",
        [analysis],
        |r| r.get(0),
    )?;
    tx.execute("UPDATE duplicate_analysis_runs SET state=?1,finished_at_unix=unixepoch(),groups_found=CASE WHEN ?1='completed' THEN ?2 ELSE 0 END,error_summary=?3 WHERE analysis_id=?4",params![state,groups,final_error,analysis])?;
    tx.commit()
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

pub fn duplicate_groups_page(
    db: &Mutex<Connection>,
    after_group_id: Option<i64>,
    limit: u32,
) -> rusqlite::Result<DuplicateGroupPage> {
    let analysis = latest_status(db)?;
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let Some(completed_id)=c.query_row("SELECT analysis_id FROM duplicate_analysis_runs WHERE state='completed' ORDER BY analysis_id DESC LIMIT 1",[],|r|r.get::<_,i64>(0)).optional()? else{return Ok(DuplicateGroupPage{analysis,result_analysis:None,results:Vec::new(),next_group_id:None,has_more:false});};
    drop(c);
    let result_analysis = status_for_run(db, completed_id)?;
    let c = db.lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    let limit = limit.clamp(1, 50) as usize;
    let mut rows=c.prepare("SELECT g.group_id,g.size_bytes,g.savings_bytes,g.member_count,EXISTS(SELECT 1 FROM duplicate_result_members m LEFT JOIN indexed_entries e ON e.entry_id=m.entry_id WHERE m.group_id=g.group_id AND (e.entry_id IS NULL OR e.entry_state!='present' OR e.root_id!=m.root_id OR e.path_key!=m.path_key OR e.size_bytes!=m.size_bytes OR e.modified_at_ns IS NOT m.modified_at_ns OR e.volume_id IS NOT m.volume_id OR e.file_id IS NOT m.file_id)) FROM duplicate_result_groups g WHERE g.analysis_id=?1 AND (?2 IS NULL OR g.group_id>?2) ORDER BY g.group_id LIMIT ?3")?;
    let records = rows
        .query_map(
            params![completed_id, after_group_id, (limit + 1) as i64],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)? as u64,
                    r.get::<_, i64>(4)? != 0,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = records.len() > limit;
    let selected = records.into_iter().take(limit).collect::<Vec<_>>();
    let mut results = Vec::new();
    for (group_id, size_bytes, savings_bytes, member_count, stale) in selected {
        let members = {
            let mut st=c.prepare("SELECT m.entry_id,m.root_id,r.canonical_path,e.canonical_path,e.name,m.size_bytes,m.modified_at_ns FROM duplicate_result_members m JOIN indexed_entries e ON e.entry_id=m.entry_id JOIN selected_roots r ON r.root_id=m.root_id WHERE m.group_id=?1 ORDER BY m.root_id,m.path_key LIMIT 10")?;
            st.query_map([group_id], |r| {
                Ok(DuplicateMember {
                    entry_id: r.get(0)?,
                    root_id: r.get(1)?,
                    root_path: r.get(2)?,
                    canonical_path: r.get(3)?,
                    name: r.get(4)?,
                    size_bytes: r.get(5)?,
                    modified_at_ns: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        results.push(DuplicateGroup {
            group_id,
            size_bytes,
            savings_bytes,
            member_count,
            stale,
            members,
        });
    }
    let next_group_id = if has_more {
        results.last().map(|g| g.group_id)
    } else {
        None
    };
    Ok(DuplicateGroupPage {
        analysis,
        result_analysis,
        results,
        next_group_id,
        has_more,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{migrations::migrate, repository, scanner, scope::validate_selected_directory};
    use std::{fs, path::PathBuf, sync::atomic::AtomicU64};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "atlas-duplicates-test-{}-{}",
                std::process::id(),
                NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scanned_fixture() -> (Fixture, Mutex<Connection>, i64) {
        let fixture = Fixture::new();
        let root = fixture.0.join("selected");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("copy-a.bin"), vec![0x2a; 3 * 1024 * 1024]).unwrap();
        fs::write(root.join("copy-b.bin"), vec![0x2a; 3 * 1024 * 1024]).unwrap();
        fs::write(
            root.join("same-size-different.bin"),
            vec![0x7b; 3 * 1024 * 1024],
        )
        .unwrap();
        fs::write(root.join("empty-a.bin"), []).unwrap();
        fs::write(root.join("empty-b.bin"), []).unwrap();

        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        migrate(&mut connection).unwrap();
        let validated = validate_selected_directory(root.to_str().unwrap()).unwrap();
        let selected = repository::add_selected_root(
            &mut connection,
            &validated.canonical_path,
            &validated.path_key,
        )
        .unwrap();
        let database = Mutex::new(connection);
        let scan_id =
            repository::begin_scan(&mut database.lock().unwrap(), selected.root_id).unwrap();
        let summary = scanner::run_scan(
            &database,
            scan_id,
            &root,
            &[],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(summary.outcome, repository::ScanOutcome::Complete);
        (fixture, database, selected.root_id)
    }

    #[test]
    fn duplicate_analysis_finds_only_byte_identical_files_and_reuses_valid_hashes() {
        let (_fixture, database, _) = scanned_fixture();
        let start = begin_analysis(&mut database.lock().unwrap()).unwrap();
        assert_eq!(
            latest_status(&database).unwrap().unwrap().candidates_total,
            5
        );
        run_analysis(&database, start, &AtomicBool::new(false), |_| {}).unwrap();

        let page = duplicate_groups_page(&database, None, 50).unwrap();
        assert_eq!(page.analysis.unwrap().state, "completed");
        assert_eq!(page.results.len(), 2);
        let group = page
            .results
            .iter()
            .find(|group| group.size_bytes == 3 * 1024 * 1024)
            .unwrap();
        assert_eq!(group.savings_bytes, 3 * 1024 * 1024);
        assert_eq!(group.member_count, 2);
        assert!(!group.stale);
        assert_eq!(group.members.len(), 2);
        let zero_group = page
            .results
            .iter()
            .find(|group| group.size_bytes == 0)
            .unwrap();
        assert_eq!(zero_group.savings_bytes, 0);
        assert_eq!(zero_group.member_count, 2);
        let cache_before: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM duplicate_hash_cache WHERE full_hash IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cache_before, 4);

        let second = begin_analysis(&mut database.lock().unwrap()).unwrap();
        run_analysis(&database, second, &AtomicBool::new(false), |_| {}).unwrap();
        let cache_after: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM duplicate_hash_cache WHERE full_hash IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cache_after, cache_before);
    }

    #[test]
    fn ai_duplicate_work_estimate_is_scoped_to_active_indexed_roots() {
        let (_fixture, database, _) = scanned_fixture();
        assert_eq!(
            ai_candidate_work(&database.lock().unwrap()).unwrap(),
            (5, 9 * 1024 * 1024)
        );
        database
            .lock()
            .unwrap()
            .execute("UPDATE selected_roots SET is_active=0 WHERE root_id=1", [])
            .unwrap();
        assert_eq!(
            ai_candidate_work(&database.lock().unwrap()).unwrap(),
            (0, 0)
        );
    }

    #[test]
    fn ai_duplicate_work_estimate_is_limited_to_active_indexed_roots_and_candidates() {
        let (_fixture, database, _) = scanned_fixture();
        let work = ai_candidate_work(&database.lock().unwrap()).unwrap();
        assert_eq!(work, (5, 9 * 1024 * 1024));
        database
            .lock()
            .unwrap()
            .execute("UPDATE selected_roots SET is_active=0 WHERE root_id=1", [])
            .unwrap();
        assert_eq!(
            ai_candidate_work(&database.lock().unwrap()).unwrap(),
            (0, 0)
        );
    }

    #[test]
    fn cancellation_keeps_valid_hash_cache_and_does_not_publish_partial_groups() {
        let (_fixture, database, _) = scanned_fixture();
        let completed = begin_analysis(&mut database.lock().unwrap()).unwrap();
        run_analysis(&database, completed, &AtomicBool::new(false), |_| {}).unwrap();
        let prior_group_count = duplicate_groups_page(&database, None, 50)
            .unwrap()
            .results
            .len();

        let interrupted = begin_analysis(&mut database.lock().unwrap()).unwrap();
        let analysis_id = interrupted.analysis_id;
        let cancelled = AtomicBool::new(true);
        run_analysis(&database, interrupted, &cancelled, |_| {}).unwrap();
        let latest = latest_status(&database).unwrap().unwrap();
        assert_eq!(latest.state, "cancelled");
        let published = duplicate_groups_page(&database, None, 50).unwrap();
        assert_eq!(published.results.len(), prior_group_count);
        let staged: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM duplicate_staging_groups WHERE analysis_id=?1",
                [analysis_id],
                |r| r.get(0),
            )
            .unwrap();
        let staged_members: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM duplicate_staging_members WHERE analysis_id=?1",
                [analysis_id],
                |r| r.get(0),
            )
            .unwrap();
        let cached: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM duplicate_hash_cache WHERE full_hash IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(staged, 0);
        assert_eq!(staged_members, 0);
        assert_eq!(cached, 4);
    }

    #[test]
    fn changed_index_snapshot_marks_previously_verified_groups_stale_and_invalidates_cache() {
        let (fixture, database, root_id) = scanned_fixture();
        let first = begin_analysis(&mut database.lock().unwrap()).unwrap();
        run_analysis(&database, first, &AtomicBool::new(false), |_| {}).unwrap();
        assert!(
            duplicate_groups_page(&database, None, 50)
                .unwrap()
                .results
                .iter()
                .all(|group| !group.stale)
        );

        let root = fixture.0.join("selected");
        fs::write(root.join("copy-b.bin"), vec![0x2a; 100_001]).unwrap();
        let scan_id = repository::begin_scan(&mut database.lock().unwrap(), root_id).unwrap();
        let scan = scanner::run_scan(
            &database,
            scan_id,
            &root,
            &[],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(scan.outcome, repository::ScanOutcome::Complete);

        let page = duplicate_groups_page(&database, None, 50).unwrap();
        assert!(
            page.results
                .iter()
                .find(|group| group.size_bytes == 3 * 1024 * 1024)
                .unwrap()
                .stale
        );
        let cached: i64 = database
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM duplicate_hash_cache WHERE entry_id=(SELECT entry_id FROM indexed_entries WHERE name='copy-b.bin')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(cached, 0);
    }
}
