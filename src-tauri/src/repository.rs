use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectedRoot {
    pub root_id: i64,
    pub canonical_path: String,
    pub path_key: String,
    pub is_active: bool,
    pub content_index_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootExclusion {
    pub exclusion_id: i64,
    pub canonical_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootScanStatus {
    pub scan_id: i64,
    pub state: String,
    pub started_at_unix: i64,
    pub finished_at_unix: Option<i64>,
    pub directories_visited: u64,
    pub files_visited: u64,
    pub entries_added: u64,
    pub entries_modified: u64,
    pub entries_unchanged: u64,
    pub entries_missing: u64,
    pub entries_skipped: u64,
    pub coverage_complete: bool,
    pub error_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryMetadata {
    pub entry_kind: EntryKind,
    pub canonical_path: String,
    pub path_key: String,
    pub relative_path: String,
    pub parent_path_key: Option<String>,
    pub name: String,
    pub extension: Option<String>,
    pub size_bytes: Option<i64>,
    pub created_at_ns: Option<i64>,
    pub modified_at_ns: Option<i64>,
    pub attributes: i64,
    pub volume_id: Option<String>,
    pub file_id: Option<Vec<u8>>,
    pub identity_kind: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchSort {
    Name,
    Largest,
    RecentlyModified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchCursor {
    pub name: String,
    pub sort_value: i64,
    pub root_id: i64,
    pub entry_id: i64,
}

#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub query: Option<String>,
    pub root_id: Option<i64>,
    pub extension: Option<String>,
    pub kind: Option<EntryKind>,
    pub minimum_size: Option<i64>,
    pub maximum_size: Option<i64>,
    pub modified_after_ns: Option<i64>,
    pub modified_before_ns: Option<i64>,
    pub sort: SearchSort,
    pub cursor: Option<SearchCursor>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub entry_id: i64,
    pub root_id: i64,
    pub root_path: String,
    pub entry_kind: EntryKind,
    pub canonical_path: String,
    pub relative_path: String,
    pub name: String,
    pub extension: Option<String>,
    pub size_bytes: Option<i64>,
    pub modified_at_ns: Option<i64>,
    pub match_rank: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchCoverage {
    pub root_id: i64,
    pub canonical_path: String,
    pub last_scan_state: Option<String>,
    pub last_scan_at_unix: Option<i64>,
    pub coverage_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub results: Vec<SearchResult>,
    pub next_cursor: Option<SearchCursor>,
    pub has_more: bool,
    pub coverage: Vec<SearchCoverage>,
}

impl EntryKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UpsertCounts {
    pub added: u64,
    pub modified: u64,
    pub unchanged: u64,
    pub moved: u64,
}

impl UpsertCounts {
    fn record(&mut self, change: EntryChange) {
        match change {
            EntryChange::Added => self.added += 1,
            EntryChange::Modified => self.modified += 1,
            EntryChange::Unchanged => self.unchanged += 1,
            EntryChange::Moved => {
                self.moved += 1;
                self.modified += 1;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryChange {
    Added,
    Modified,
    Unchanged,
    Moved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanOutcome {
    Complete,
    Partial,
    Cancelled,
    Failed,
}

impl ScanOutcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "completed",
            Self::Partial => "partial",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ScanProgress {
    pub directories_visited: u64,
    pub files_visited: u64,
    pub entries_skipped: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryChild {
    pub entry_id: i64,
    pub entry_kind: EntryKind,
    pub name: String,
    pub canonical_path: String,
    pub relative_path: String,
    pub extension: Option<String>,
    pub size_bytes: Option<i64>,
    pub modified_at_ns: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    pub indexed_bytes: i64,
    pub file_count: i64,
    pub directory_count: i64,
    pub largest_file: Option<SearchResult>,
    pub roots: Vec<SelectedRoot>,
    pub coverage: Vec<SearchCoverage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreemapItem {
    pub key: String,
    pub name: String,
    pub item_kind: String,
    pub category: String,
    pub canonical_path: Option<String>,
    pub size_bytes: i64,
    pub item_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreemapSummary {
    pub root_id: i64,
    pub directory_path: String,
    pub total_bytes: i64,
    pub file_count: i64,
    pub items: Vec<TreemapItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryPage {
    pub results: Vec<DirectoryChild>,
    pub next_name: Option<String>,
    pub next_entry_id: Option<i64>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntelligenceDirectory {
    pub entry_id: i64,
    pub root_id: i64,
    pub root_path: String,
    pub canonical_path: String,
    pub relative_path: String,
    pub name: String,
    pub size_bytes: i64,
    pub descendant_file_count: i64,
    pub modified_at_ns: Option<i64>,
    pub coverage_complete: bool,
    pub last_scan_at_unix: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntelligenceDirectoryPage {
    pub results: Vec<IntelligenceDirectory>,
    pub next_size_bytes: Option<i64>,
    pub next_root_id: Option<i64>,
    pub next_entry_id: Option<i64>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyDirectory {
    pub entry_id: i64,
    pub root_id: i64,
    pub root_path: String,
    pub canonical_path: String,
    pub relative_path: String,
    pub name: String,
    pub coverage_complete: bool,
    pub last_scan_at_unix: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyDirectoryPage {
    pub results: Vec<EmptyDirectory>,
    pub next_name: Option<String>,
    pub next_root_id: Option<i64>,
    pub next_entry_id: Option<i64>,
    pub has_more: bool,
}

pub fn add_selected_root(
    connection: &mut rusqlite::Connection,
    canonical_path: &str,
    path_key: &str,
) -> rusqlite::Result<SelectedRoot> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT INTO selected_roots (canonical_path, path_key) VALUES (?1, ?2)",
        params![canonical_path, path_key],
    )?;
    let root_id = transaction.last_insert_rowid();
    let root = get_root_by_id(&transaction, root_id)?.expect("new root is present");
    transaction.commit()?;
    Ok(root)
}

pub fn list_selected_roots(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<Vec<SelectedRoot>> {
    let mut statement = connection.prepare(
        "SELECT root_id, canonical_path, path_key, is_active, content_index_enabled
         FROM selected_roots ORDER BY root_id",
    )?;
    let rows = statement.query_map([], root_from_row)?;
    rows.collect()
}

pub fn set_content_index_enabled(
    connection: &rusqlite::Connection,
    root_id: i64,
    enabled: bool,
) -> rusqlite::Result<bool> {
    let changed = connection.execute(
        "UPDATE selected_roots SET content_index_enabled = ?1, updated_at_unix = unixepoch()
         WHERE root_id = ?2",
        params![enabled, root_id],
    )?;
    Ok(changed == 1)
}

pub fn remove_selected_root(
    connection: &rusqlite::Connection,
    root_id: i64,
) -> rusqlite::Result<bool> {
    let removed = connection.execute("DELETE FROM selected_roots WHERE root_id = ?1", [root_id])?;
    Ok(removed == 1)
}

pub fn add_exclusion(
    connection: &rusqlite::Connection,
    root_id: i64,
    canonical_path: &str,
    path_key: &str,
) -> rusqlite::Result<i64> {
    connection.execute(
        "INSERT INTO root_exclusions (root_id, canonical_path, path_key) VALUES (?1, ?2, ?3)",
        params![root_id, canonical_path, path_key],
    )?;
    Ok(connection.last_insert_rowid())
}

pub fn list_exclusions(
    connection: &rusqlite::Connection,
    root_id: i64,
) -> rusqlite::Result<Vec<RootExclusion>> {
    let mut statement = connection.prepare(
        "SELECT exclusion_id, canonical_path FROM root_exclusions WHERE root_id = ?1 ORDER BY path_key",
    )?;
    let rows = statement.query_map([root_id], |row| {
        Ok(RootExclusion {
            exclusion_id: row.get(0)?,
            canonical_path: row.get(1)?,
        })
    })?;
    rows.collect()
}

pub fn latest_scan_status(
    connection: &rusqlite::Connection,
    root_id: i64,
) -> rusqlite::Result<Option<RootScanStatus>> {
    connection
        .query_row(
            "SELECT scan_id, state, started_at_unix, finished_at_unix, directories_visited, files_visited,
                entries_added, entries_modified, entries_unchanged, entries_missing, entries_skipped,
                coverage_complete, error_summary
             FROM scan_runs WHERE root_id = ?1 ORDER BY scan_id DESC LIMIT 1",
            [root_id],
            |row| {
                Ok(RootScanStatus {
                    scan_id: row.get(0)?,
                    state: row.get(1)?,
                    started_at_unix: row.get(2)?,
                    finished_at_unix: row.get(3)?,
                    directories_visited: row.get(4)?,
                    files_visited: row.get(5)?,
                    entries_added: row.get(6)?,
                    entries_modified: row.get(7)?,
                    entries_unchanged: row.get(8)?,
                    entries_missing: row.get(9)?,
                    entries_skipped: row.get(10)?,
                    coverage_complete: row.get::<_, i64>(11)? != 0,
                    error_summary: row.get(12)?,
                })
            },
        )
        .optional()
}

pub fn remove_exclusion(
    connection: &rusqlite::Connection,
    root_id: i64,
    exclusion_id: i64,
) -> rusqlite::Result<bool> {
    let removed = connection.execute(
        "DELETE FROM root_exclusions WHERE root_id = ?1 AND exclusion_id = ?2",
        params![root_id, exclusion_id],
    )?;
    Ok(removed == 1)
}

pub fn begin_scan(connection: &mut rusqlite::Connection, root_id: i64) -> rusqlite::Result<i64> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT INTO scan_runs (root_id, state) SELECT root_id, 'running' FROM selected_roots WHERE root_id = ?1 AND is_active = 1",
        [root_id],
    )?;
    if transaction.changes() == 0 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let scan_id = transaction.last_insert_rowid();
    transaction.execute(
        "INSERT INTO directory_usage_state(root_id,state,source_scan_id) VALUES(?1,'dirty',NULL)
         ON CONFLICT(root_id) DO UPDATE SET state='dirty',source_scan_id=NULL,updated_at_unix=unixepoch()",
        [root_id],
    )?;
    transaction.commit()?;
    Ok(scan_id)
}

pub fn upsert_entries(
    connection: &mut rusqlite::Connection,
    scan_id: i64,
    entries: &[EntryMetadata],
) -> rusqlite::Result<UpsertCounts> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let root_id = running_scan_root(&transaction, scan_id)?;
    let mut counts = UpsertCounts::default();
    for entry in entries {
        let change = upsert_one(&transaction, scan_id, root_id, entry)?;
        counts.record(change);
    }
    transaction.execute(
        "UPDATE scan_runs SET entries_added = entries_added + ?1,
            entries_modified = entries_modified + ?2,
            entries_unchanged = entries_unchanged + ?3
         WHERE scan_id = ?4 AND state = 'running'",
        params![counts.added, counts.modified, counts.unchanged, scan_id],
    )?;
    transaction.commit()?;
    Ok(counts)
}

pub fn update_scan_progress(
    connection: &rusqlite::Connection,
    scan_id: i64,
    progress: ScanProgress,
) -> rusqlite::Result<bool> {
    let changed = connection.execute(
        "UPDATE scan_runs SET directories_visited = ?1, files_visited = ?2, entries_skipped = ?3
         WHERE scan_id = ?4 AND state = 'running'",
        params![
            progress.directories_visited,
            progress.files_visited,
            progress.entries_skipped,
            scan_id
        ],
    )?;
    Ok(changed == 1)
}

/// Marks unseen entries missing only after a complete traversal. Partial, cancelled, failed,
/// and still-running scans retain all prior indexed entries for safe reconciliation.
pub fn finish_scan(
    connection: &mut rusqlite::Connection,
    scan_id: i64,
    outcome: ScanOutcome,
    progress: ScanProgress,
    error_summary: Option<&str>,
) -> rusqlite::Result<u64> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let root_id = running_scan_root(&transaction, scan_id)?;
    let (missing, coverage_complete) = if outcome == ScanOutcome::Complete {
        let missing = transaction.execute(
            "UPDATE indexed_entries SET entry_state = 'missing', updated_at_unix = unixepoch()
             WHERE root_id = ?1 AND entry_state = 'present' AND last_seen_scan_id <> ?2",
            params![root_id, scan_id],
        )? as u64;
        (missing, true)
    } else {
        (0, false)
    };

    if coverage_complete {
        rebuild_directory_usage(&transaction, root_id, Some(scan_id))?;
    } else {
        transaction.execute(
            "INSERT INTO directory_usage_state(root_id,state,source_scan_id) VALUES(?1,'dirty',NULL)
             ON CONFLICT(root_id) DO UPDATE SET state='dirty',source_scan_id=NULL,updated_at_unix=unixepoch()",
            [root_id],
        )?;
    }

    transaction.execute(
        "UPDATE scan_runs SET state = ?1, finished_at_unix = unixepoch(),
            directories_visited = ?2, files_visited = ?3, entries_skipped = ?4,
            entries_missing = ?5, coverage_complete = ?6, error_summary = ?7
         WHERE scan_id = ?8 AND state = 'running'",
        params![
            outcome.as_str(),
            progress.directories_visited,
            progress.files_visited,
            progress.entries_skipped,
            missing,
            coverage_complete,
            error_summary,
            scan_id
        ],
    )?;
    transaction.commit()?;
    Ok(missing)
}

fn rebuild_directory_usage(
    transaction: &Transaction<'_>,
    root_id: i64,
    scan_id: Option<i64>,
) -> rusqlite::Result<()> {
    transaction.execute("DELETE FROM directory_usage WHERE root_id=?1", [root_id])?;
    transaction.execute(
        "WITH RECURSIVE ancestors(root_id,path_key,size_bytes) AS (
           SELECT e.root_id,e.parent_path_key,COALESCE(e.size_bytes,0) FROM indexed_entries e
           WHERE e.root_id=?1 AND e.entry_state='present' AND e.entry_kind='file' AND e.parent_path_key IS NOT NULL
           UNION ALL
           SELECT a.root_id,d.parent_path_key,a.size_bytes FROM ancestors a JOIN indexed_entries d
             ON d.root_id=a.root_id AND d.path_key=a.path_key
           WHERE d.entry_kind='directory' AND d.entry_state='present' AND d.parent_path_key IS NOT NULL
         ), totals AS (
           SELECT root_id,path_key,SUM(size_bytes) total_bytes,COUNT(*) file_count FROM ancestors GROUP BY root_id,path_key
         )
         INSERT INTO directory_usage(root_id,path_key,total_bytes,file_count)
         SELECT d.root_id,d.path_key,COALESCE(t.total_bytes,0),COALESCE(t.file_count,0)
         FROM indexed_entries d LEFT JOIN totals t ON t.root_id=d.root_id AND t.path_key=d.path_key
         WHERE d.root_id=?1 AND d.entry_state='present' AND d.entry_kind='directory'",
        params![root_id],
    )?;
    transaction.execute(
            "INSERT INTO directory_usage_state(root_id,state,source_scan_id) VALUES(?1,'ready',?2)
         ON CONFLICT(root_id) DO UPDATE SET state='ready',source_scan_id=excluded.source_scan_id,updated_at_unix=unixepoch()",
        params![root_id, scan_id],
    )?;
    Ok(())
}

/// Lazily builds the cache for existing roots with no active scan. During a scan the cache stays
/// dirty and directory queries use the exact recursive fallback against current indexed rows.
pub fn ensure_directory_usage(connection: &mut rusqlite::Connection) -> rusqlite::Result<()> {
    let roots = list_selected_roots(connection)?;
    for root in roots.into_iter().filter(|root| root.is_active) {
        let needs_rebuild: bool = connection.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM directory_usage_state WHERE root_id=?1 AND state='ready') AND NOT EXISTS(SELECT 1 FROM scan_runs WHERE root_id=?1 AND state='running')",
            [root.root_id],
            |row| row.get(0),
        )?;
        if !needs_rebuild {
            continue;
        }
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let scan_id: Option<i64> = transaction
            .query_row(
                "SELECT scan_id FROM scan_runs WHERE root_id=?1 ORDER BY scan_id DESC LIMIT 1",
                [root.root_id],
                |row| row.get(0),
            )
            .optional()?;
        rebuild_directory_usage(&transaction, root.root_id, scan_id)?;
        transaction.commit()?;
    }
    Ok(())
}

/// Keyset-paginated children query; the UI can browse large roots without loading the full index.
pub fn list_directory_page(
    connection: &rusqlite::Connection,
    root_id: i64,
    parent_path_key: Option<&str>,
    after_name: Option<&str>,
    after_entry_id: Option<i64>,
    limit: u32,
) -> rusqlite::Result<Vec<DirectoryChild>> {
    let mut statement = connection.prepare(
        "SELECT entry_id, entry_kind, name, canonical_path, relative_path, extension, size_bytes, modified_at_ns
         FROM indexed_entries
         WHERE root_id = ?1 AND entry_state = 'present'
           AND ((?2 IS NULL AND parent_path_key IS NULL) OR parent_path_key = ?2)
           AND (?3 IS NULL OR name COLLATE NOCASE > ?3 OR (name COLLATE NOCASE = ?3 AND entry_id > ?4))
         ORDER BY name COLLATE NOCASE, entry_id LIMIT ?5",
    )?;
    let rows = statement.query_map(
        params![
            root_id,
            parent_path_key,
            after_name,
            after_entry_id.unwrap_or(0),
            limit.clamp(1, 500)
        ],
        |row| {
            let kind: String = row.get(1)?;
            Ok(DirectoryChild {
                entry_id: row.get(0)?,
                entry_kind: if kind == "directory" {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                name: row.get(2)?,
                canonical_path: row.get(3)?,
                relative_path: row.get(4)?,
                extension: row.get(5)?,
                size_bytes: row.get(6)?,
                modified_at_ns: row.get(7)?,
            })
        },
    )?;
    rows.collect()
}

pub fn directory_page(
    connection: &rusqlite::Connection,
    root_id: i64,
    parent_path_key: Option<&str>,
    after_name: Option<&str>,
    after_entry_id: Option<i64>,
    limit: u32,
    extension: Option<&str>,
) -> rusqlite::Result<DirectoryPage> {
    let limit = limit.clamp(1, 200) as usize;
    let mut statement = connection.prepare(
        "SELECT entry_id, entry_kind, name, canonical_path, relative_path, extension, size_bytes, modified_at_ns
         FROM indexed_entries WHERE root_id = ?1 AND entry_state = 'present'
           AND ((?2 IS NULL AND parent_path_key IS NULL) OR parent_path_key = ?2)
           AND (?3 IS NULL OR entry_kind = 'directory' OR lower(extension) = lower(?3))
           AND (?4 IS NULL OR name COLLATE NOCASE > ?4 OR (name COLLATE NOCASE = ?4 AND entry_id > ?5))
         ORDER BY name COLLATE NOCASE, entry_id LIMIT ?6",
    )?;
    let rows = statement.query_map(
        params![
            root_id,
            parent_path_key,
            extension,
            after_name,
            after_entry_id.unwrap_or(0),
            (limit + 1) as u32
        ],
        |row| {
            let kind: String = row.get(1)?;
            Ok(DirectoryChild {
                entry_id: row.get(0)?,
                entry_kind: if kind == "directory" {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                name: row.get(2)?,
                canonical_path: row.get(3)?,
                relative_path: row.get(4)?,
                extension: row.get(5)?,
                size_bytes: row.get(6)?,
                modified_at_ns: row.get(7)?,
            })
        },
    )?;
    let mut results = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = results.len() > limit;
    if has_more {
        results.truncate(limit);
    }
    let last = results.last();
    Ok(DirectoryPage {
        next_name: if has_more {
            last.map(|row| row.name.clone())
        } else {
            None
        },
        next_entry_id: if has_more {
            last.map(|row| row.entry_id)
        } else {
            None
        },
        results,
        has_more,
    })
}

/// Returns cached recursive sizes where available and an exact recursive fallback for dirty roots.
pub fn largest_directories(
    connection: &rusqlite::Connection,
    root_id: Option<i64>,
    minimum_size: i64,
    after_size: Option<i64>,
    after_root_id: Option<i64>,
    after_entry_id: Option<i64>,
    limit: u32,
) -> rusqlite::Result<IntelligenceDirectoryPage> {
    let limit = limit.clamp(1, 100) as usize;
    let all_ready: bool = connection.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM selected_roots r WHERE r.is_active=1 AND (?1 IS NULL OR r.root_id=?1)
          AND NOT EXISTS(SELECT 1 FROM directory_usage_state s WHERE s.root_id=r.root_id AND s.state='ready'))",
        [root_id],
        |row| row.get(0),
    )?;
    let cached_query = "SELECT d.entry_id,d.root_id,r.canonical_path,d.canonical_path,d.relative_path,d.name,
           u.total_bytes,u.file_count,d.modified_at_ns,
           COALESCE((SELECT s.coverage_complete FROM scan_runs s WHERE s.root_id=d.root_id ORDER BY s.scan_id DESC LIMIT 1),0),
           (SELECT s.finished_at_unix FROM scan_runs s WHERE s.root_id=d.root_id ORDER BY s.scan_id DESC LIMIT 1)
         FROM directory_usage u JOIN indexed_entries d ON d.root_id=u.root_id AND d.path_key=u.path_key
         JOIN selected_roots r ON r.root_id=d.root_id
         WHERE r.is_active=1 AND d.entry_state='present' AND d.entry_kind='directory'
           AND (?1 IS NULL OR d.root_id=?1) AND u.total_bytes>=?2 AND (?3 IS NULL OR d.root_id=?3)
           AND (?4 IS NULL OR u.total_bytes<?4 OR (u.total_bytes=?4 AND (d.root_id>?5 OR (d.root_id=?5 AND d.entry_id>?6))))
         ORDER BY u.total_bytes DESC,d.root_id,d.entry_id LIMIT ?7";
    let fallback_query = "WITH RECURSIVE ancestors(root_id, path_key, size_bytes) AS (
           SELECT e.root_id, e.parent_path_key, COALESCE(e.size_bytes, 0)
           FROM indexed_entries e JOIN selected_roots r ON r.root_id = e.root_id
           WHERE r.is_active = 1 AND e.entry_state = 'present' AND e.entry_kind = 'file'
             AND e.parent_path_key IS NOT NULL AND (?1 IS NULL OR e.root_id = ?1)
               AND NOT EXISTS(SELECT 1 FROM directory_usage_state s WHERE s.root_id=e.root_id AND s.state='ready')
           UNION ALL
           SELECT a.root_id, d.parent_path_key, a.size_bytes
           FROM ancestors a JOIN indexed_entries d
             ON d.root_id = a.root_id AND d.path_key = a.path_key
           WHERE d.entry_kind = 'directory' AND d.entry_state = 'present' AND d.parent_path_key IS NOT NULL
         ), fallback_totals AS (
           SELECT d.root_id,d.path_key,COALESCE(SUM(a.size_bytes),0) AS total_bytes,COUNT(a.size_bytes) AS file_count
           FROM indexed_entries d JOIN selected_roots r ON r.root_id=d.root_id
           LEFT JOIN ancestors a ON a.root_id=d.root_id AND a.path_key=d.path_key
           WHERE r.is_active=1 AND d.entry_state='present' AND d.entry_kind='directory'
             AND (?1 IS NULL OR d.root_id=?1)
             AND NOT EXISTS(SELECT 1 FROM directory_usage_state s WHERE s.root_id=d.root_id AND s.state='ready')
           GROUP BY d.root_id,d.path_key
         ), totals AS (
           SELECT u.root_id,u.path_key,u.total_bytes,u.file_count FROM directory_usage u
             JOIN directory_usage_state s ON s.root_id=u.root_id AND s.state='ready'
           UNION ALL
           SELECT f.root_id,f.path_key,f.total_bytes,f.file_count FROM fallback_totals f
             WHERE NOT EXISTS(SELECT 1 FROM directory_usage_state s WHERE s.root_id=f.root_id AND s.state='ready')
         ), rows AS (
           SELECT d.entry_id, d.root_id, r.canonical_path AS root_path, d.canonical_path,
             d.relative_path, d.name, t.total_bytes, t.file_count, d.modified_at_ns,
             COALESCE((SELECT s.coverage_complete FROM scan_runs s WHERE s.root_id = d.root_id ORDER BY s.scan_id DESC LIMIT 1), 0) AS coverage_complete,
             (SELECT s.finished_at_unix FROM scan_runs s WHERE s.root_id = d.root_id ORDER BY s.scan_id DESC LIMIT 1) AS last_scan_at
           FROM totals t JOIN indexed_entries d ON d.root_id = t.root_id AND d.path_key = t.path_key
           JOIN selected_roots r ON r.root_id = d.root_id
           WHERE r.is_active = 1 AND d.entry_state = 'present' AND d.entry_kind = 'directory'
             AND t.total_bytes >= ?2 AND (?3 IS NULL OR d.root_id = ?3)
             AND (?4 IS NULL OR t.total_bytes < ?4 OR (t.total_bytes = ?4 AND (d.root_id > ?5 OR (d.root_id = ?5 AND d.entry_id > ?6))))
         )
         SELECT entry_id, root_id, root_path, canonical_path, relative_path, name, total_bytes, file_count,
           modified_at_ns, coverage_complete, last_scan_at
         FROM rows ORDER BY total_bytes DESC, root_id, entry_id LIMIT ?7";
    let mut statement = connection.prepare(if all_ready {
        cached_query
    } else {
        fallback_query
    })?;
    let rows = statement.query_map(
        params![
            root_id,
            minimum_size.max(0),
            root_id,
            after_size,
            after_root_id.unwrap_or(0),
            after_entry_id.unwrap_or(0),
            (limit + 1) as i64
        ],
        |row| {
            Ok(IntelligenceDirectory {
                entry_id: row.get(0)?,
                root_id: row.get(1)?,
                root_path: row.get(2)?,
                canonical_path: row.get(3)?,
                relative_path: row.get(4)?,
                name: row.get(5)?,
                size_bytes: row.get(6)?,
                descendant_file_count: row.get(7)?,
                modified_at_ns: row.get(8)?,
                coverage_complete: row.get::<_, i64>(9)? != 0,
                last_scan_at_unix: row.get(10)?,
            })
        },
    )?;
    let mut results = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = results.len() > limit;
    if has_more {
        results.truncate(limit);
    }
    let last = results.last();
    Ok(IntelligenceDirectoryPage {
        next_size_bytes: if has_more {
            last.map(|item| item.size_bytes)
        } else {
            None
        },
        next_root_id: if has_more {
            last.map(|item| item.root_id)
        } else {
            None
        },
        next_entry_id: if has_more {
            last.map(|item| item.entry_id)
        } else {
            None
        },
        has_more,
        results,
    })
}

pub fn empty_directories(
    connection: &rusqlite::Connection,
    root_id: Option<i64>,
    after_name: Option<&str>,
    after_root_id: Option<i64>,
    after_entry_id: Option<i64>,
    limit: u32,
) -> rusqlite::Result<EmptyDirectoryPage> {
    let limit = limit.clamp(1, 100) as usize;
    let mut statement = connection.prepare(
        "SELECT d.entry_id, d.root_id, r.canonical_path, d.canonical_path, d.relative_path, d.name,
          COALESCE((SELECT s.coverage_complete FROM scan_runs s WHERE s.root_id = d.root_id ORDER BY s.scan_id DESC LIMIT 1), 0),
          (SELECT s.finished_at_unix FROM scan_runs s WHERE s.root_id = d.root_id ORDER BY s.scan_id DESC LIMIT 1)
         FROM indexed_entries d JOIN selected_roots r ON r.root_id = d.root_id
         WHERE r.is_active = 1 AND d.entry_state = 'present' AND d.entry_kind = 'directory'
           AND (?1 IS NULL OR d.root_id = ?1)
           AND (?2 IS NULL OR d.name COLLATE NOCASE > ?2 OR (d.name COLLATE NOCASE = ?2 AND (d.root_id > ?3 OR (d.root_id = ?3 AND d.entry_id > ?4))))
           AND EXISTS (SELECT 1 FROM scan_runs s WHERE s.root_id = d.root_id AND s.state = 'completed' AND s.coverage_complete = 1
             AND s.scan_id = (SELECT MAX(latest.scan_id) FROM scan_runs latest WHERE latest.root_id = d.root_id))
           AND NOT EXISTS (SELECT 1 FROM indexed_entries child WHERE child.root_id = d.root_id AND child.parent_path_key = d.path_key AND child.entry_state = 'present')
         ORDER BY d.name COLLATE NOCASE, d.root_id, d.entry_id LIMIT ?5",
    )?;
    let rows = statement.query_map(
        params![
            root_id,
            after_name,
            after_root_id.unwrap_or(0),
            after_entry_id.unwrap_or(0),
            (limit + 1) as i64
        ],
        |row| {
            Ok(EmptyDirectory {
                entry_id: row.get(0)?,
                root_id: row.get(1)?,
                root_path: row.get(2)?,
                canonical_path: row.get(3)?,
                relative_path: row.get(4)?,
                name: row.get(5)?,
                coverage_complete: row.get::<_, i64>(6)? != 0,
                last_scan_at_unix: row.get(7)?,
            })
        },
    )?;
    let mut results = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let has_more = results.len() > limit;
    if has_more {
        results.truncate(limit);
    }
    let last = results.last();
    Ok(EmptyDirectoryPage {
        next_name: if has_more {
            last.map(|item| item.name.clone())
        } else {
            None
        },
        next_root_id: if has_more {
            last.map(|item| item.root_id)
        } else {
            None
        },
        next_entry_id: if has_more {
            last.map(|item| item.entry_id)
        } else {
            None
        },
        has_more,
        results,
    })
}

pub fn validate_directory_path(
    connection: &rusqlite::Connection,
    root_id: i64,
    path_key: &str,
) -> rusqlite::Result<bool> {
    let root_key: Option<String> = connection
        .query_row(
            "SELECT path_key FROM selected_roots WHERE root_id = ?1 AND is_active = 1",
            [root_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(root_key) = root_key else {
        return Ok(false);
    };
    if root_key == path_key {
        return Ok(true);
    }
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM indexed_entries WHERE root_id = ?1 AND path_key = ?2 AND entry_kind = 'directory' AND entry_state = 'present')",
        params![root_id, path_key], |row| row.get(0),
    )
}

pub fn dashboard_snapshot(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<DashboardSnapshot> {
    let (indexed_bytes, file_count, directory_count) = connection.query_row(
        "SELECT COALESCE(SUM(CASE WHEN entry_kind = 'file' THEN COALESCE(size_bytes, 0) ELSE 0 END), 0),
                COALESCE(SUM(entry_kind = 'file'), 0), COALESCE(SUM(entry_kind = 'directory'), 0)
         FROM indexed_entries e JOIN selected_roots r ON r.root_id = e.root_id
         WHERE r.is_active = 1 AND e.entry_state = 'present'",
        [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let largest_file = connection
        .query_row(
            "SELECT e.entry_id, e.root_id, r.canonical_path, e.entry_kind, e.canonical_path,
                e.relative_path, e.name, e.extension, e.size_bytes, e.modified_at_ns, 0
         FROM indexed_entries e JOIN selected_roots r ON r.root_id = e.root_id
         WHERE r.is_active = 1 AND e.entry_state = 'present' AND e.entry_kind = 'file'
         ORDER BY e.size_bytes DESC, e.root_id, e.entry_id LIMIT 1",
            [],
            |row| {
                Ok(SearchResult {
                    entry_id: row.get(0)?,
                    root_id: row.get(1)?,
                    root_path: row.get(2)?,
                    entry_kind: EntryKind::File,
                    canonical_path: row.get(4)?,
                    relative_path: row.get(5)?,
                    name: row.get(6)?,
                    extension: row.get(7)?,
                    size_bytes: row.get(8)?,
                    modified_at_ns: row.get(9)?,
                    match_rank: 0,
                })
            },
        )
        .optional()?;
    Ok(DashboardSnapshot {
        indexed_bytes,
        file_count,
        directory_count,
        largest_file,
        roots: list_selected_roots(connection)?,
        coverage: get_search_coverage(connection)?,
    })
}

/// Aggregates descendant bytes into immediate directories and keeps direct files as individual
/// entries. Only the largest 24 entries cross IPC; the exact remaining bytes stay in a remainder.
pub fn treemap_summary(
    connection: &rusqlite::Connection,
    root_id: i64,
    directory_path_key: Option<&str>,
    directory_path: &str,
) -> rusqlite::Result<TreemapSummary> {
    let relative_prefix: String = if let Some(path_key) = directory_path_key {
        connection.query_row(
            "SELECT relative_path FROM indexed_entries WHERE root_id = ?1 AND path_key = ?2 AND entry_kind = 'directory' AND entry_state = 'present'",
            params![root_id, path_key], |row| row.get(0),
        )?
    } else {
        String::new()
    };
    let prefix = if relative_prefix.is_empty() {
        String::new()
    } else {
        format!("{}\\", relative_prefix.replace('/', "\\"))
    };
    let (total_bytes, file_count): (i64, i64) = connection.query_row(
        "SELECT COALESCE(SUM(COALESCE(size_bytes, 0)),0), COUNT(*) FROM indexed_entries
         WHERE root_id = ?1 AND entry_state = 'present' AND entry_kind = 'file'
           AND (?2 = '' OR (relative_path >= ?2 AND relative_path < ?3))",
        params![root_id, prefix, format!("{}\u{10ffff}", prefix)],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut statement = connection.prepare(
        "WITH scoped AS (
           SELECT COALESCE(size_bytes,0) AS bytes, relative_path, canonical_path, name AS file_name,
             CASE WHEN instr(replace(substr(relative_path, length(?2) + 1), '/', char(92)), char(92)) > 0
               THEN substr(replace(substr(relative_path, length(?2) + 1), '/', char(92)), 1,
                    instr(replace(substr(relative_path, length(?2) + 1), '/', char(92)), char(92)) - 1)
               ELSE NULL END AS child_directory,
             CASE
               WHEN lower(COALESCE(extension,'')) IN ('jpg','jpeg','png','gif','webp','bmp','tif','tiff','heic','raw') THEN 'Images'
               WHEN lower(COALESCE(extension,'')) IN ('mp4','mov','mkv','avi','webm','wmv') THEN 'Video'
               WHEN lower(COALESCE(extension,'')) IN ('mp3','wav','flac','aac','m4a','ogg') THEN 'Audio'
               WHEN lower(COALESCE(extension,'')) IN ('zip','7z','rar','gz','tar','bz2') THEN 'Archives'
               WHEN lower(COALESCE(extension,'')) IN ('pdf','doc','docx','txt','rtf','md','xls','xlsx','ppt','pptx','csv') THEN 'Documents'
               WHEN lower(COALESCE(extension,'')) IN ('rs','ts','tsx','js','jsx','py','c','cpp','h','cs','go','java','html','css','json','sql') THEN 'Code'
               ELSE 'Other files' END AS category
           FROM indexed_entries WHERE root_id = ?1 AND entry_state = 'present' AND entry_kind = 'file'
             AND (?2 = '' OR (relative_path >= ?2 AND relative_path < ?3))
         ), entries AS (
           SELECT 'directory' AS item_kind, child_directory AS name, ?2 || child_directory AS item_key,
             NULL AS canonical_path, 'directory' AS category, SUM(bytes) AS size_bytes, COUNT(*) AS item_count
           FROM scoped WHERE child_directory IS NOT NULL GROUP BY child_directory
           UNION ALL
           SELECT 'file', file_name, relative_path, canonical_path, category, bytes, 1
           FROM scoped WHERE child_directory IS NULL
         ), ranked AS (
           SELECT *, ROW_NUMBER() OVER (ORDER BY size_bytes DESC, item_kind, name COLLATE NOCASE, item_key) AS rank
           FROM entries
         ), chosen AS (SELECT * FROM ranked WHERE rank <= 24), remainder AS (
           SELECT SUM(size_bytes) AS size_bytes, SUM(item_count) AS item_count FROM ranked WHERE rank > 24
         )
         SELECT item_key, name, item_kind, category, canonical_path, size_bytes, item_count FROM chosen
         UNION ALL SELECT 'other', 'More entries', 'other', 'other', NULL, size_bytes, item_count FROM remainder WHERE COALESCE(size_bytes,0) > 0
         ORDER BY 6 DESC, 1",
    )?;
    let rows = statement.query_map(
        params![root_id, prefix, format!("{}\u{10ffff}", prefix)],
        |row| {
            Ok(TreemapItem {
                key: row.get(0)?,
                name: row.get(1)?,
                item_kind: row.get(2)?,
                category: row.get(3)?,
                canonical_path: row.get(4)?,
                size_bytes: row.get(5)?,
                item_count: row.get(6)?,
            })
        },
    )?;
    Ok(TreemapSummary {
        root_id,
        directory_path: directory_path.to_string(),
        total_bytes,
        file_count,
        items: rows.collect::<rusqlite::Result<_>>()?,
    })
}

pub fn get_search_coverage(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<Vec<SearchCoverage>> {
    let mut statement = connection.prepare(
        "SELECT r.root_id, r.canonical_path, s.state, COALESCE(s.finished_at_unix, s.started_at_unix),
            COALESCE(s.coverage_complete, 0)
         FROM selected_roots r
         LEFT JOIN scan_runs s ON s.scan_id = (
            SELECT MAX(latest.scan_id) FROM scan_runs latest WHERE latest.root_id = r.root_id
         )
         WHERE r.is_active = 1 ORDER BY r.root_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(SearchCoverage {
            root_id: row.get(0)?,
            canonical_path: row.get(1)?,
            last_scan_state: row.get(2)?,
            last_scan_at_unix: row.get(3)?,
            coverage_complete: row.get::<_, i64>(4)? != 0,
        })
    })?;
    rows.collect()
}

/// Searches all active roots and returns one keyset-paginated page. No total-index load/count occurs.
pub fn search_entries(
    connection: &rusqlite::Connection,
    request: &SearchRequest,
) -> rusqlite::Result<SearchPage> {
    if request.minimum_size.is_some_and(|value| value < 0)
        || request.maximum_size.is_some_and(|value| value < 0)
        || matches!((request.minimum_size, request.maximum_size), (Some(min), Some(max)) if min > max)
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "Invalid size range".to_string(),
        ));
    }
    if request
        .query
        .as_ref()
        .is_some_and(|query| query.chars().count() > 256)
    {
        return Err(rusqlite::Error::InvalidParameterName(
            "Search query is too long".to_string(),
        ));
    }

    let search_tokens = request
        .query
        .as_deref()
        .filter(|query| !query.trim().is_empty())
        .map(search_tokens)
        .unwrap_or_default();
    let ranked_search = !search_tokens.is_empty();
    let mut parameters = Vec::<Value>::new();
    let ranking_expression = if ranked_search {
        let exact_name = search_tokens.join(" ");
        let prefix = format!(
            "{}%",
            exact_name
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        parameters.push(Value::Text(exact_name));
        parameters.push(Value::Text(prefix));
        "CASE WHEN e.name COLLATE NOCASE = ?1 THEN 0 WHEN e.name COLLATE NOCASE LIKE ?2 ESCAPE '\\' THEN 1 ELSE 2 END".to_string()
    } else {
        "0".to_string()
    };
    let mut conditions = vec![
        "r.is_active = 1".to_string(),
        "e.entry_state = 'present'".to_string(),
    ];

    if request
        .query
        .as_deref()
        .is_some_and(|query| !query.trim().is_empty())
    {
        if ranked_search {
            let expression = fts_expression(&search_tokens)
                .expect("non-empty search tokens have an FTS expression");
            parameters.push(Value::Text(expression));
            conditions.push(format!(
                "e.entry_id IN (SELECT rowid FROM indexed_entries_fts WHERE indexed_entries_fts MATCH ?{})",
                parameters.len()
            ));
        } else {
            conditions.push("0 = 1".to_string());
        }
    }
    if let Some(root_id) = request.root_id {
        parameters.push(Value::Integer(root_id));
        conditions.push(format!("e.root_id = ?{}", parameters.len()));
    }
    if let Some(extension) = request
        .extension
        .as_deref()
        .map(|value| value.trim().trim_start_matches('.').to_lowercase())
        .filter(|value| !value.is_empty())
    {
        parameters.push(Value::Text(extension));
        conditions.push(format!("e.extension = ?{}", parameters.len()));
    }
    if let Some(kind) = request.kind {
        parameters.push(Value::Text(kind.as_str().to_string()));
        conditions.push(format!("e.entry_kind = ?{}", parameters.len()));
    }
    if let Some(minimum) = request.minimum_size {
        parameters.push(Value::Integer(minimum));
        conditions.push(format!("e.size_bytes >= ?{}", parameters.len()));
    }
    if let Some(maximum) = request.maximum_size {
        parameters.push(Value::Integer(maximum));
        conditions.push(format!("e.size_bytes <= ?{}", parameters.len()));
    }
    if let Some(after) = request.modified_after_ns {
        parameters.push(Value::Integer(after));
        conditions.push(format!("e.modified_at_ns >= ?{}", parameters.len()));
    }
    if let Some(before) = request.modified_before_ns {
        parameters.push(Value::Integer(before));
        conditions.push(format!("e.modified_at_ns <= ?{}", parameters.len()));
    }

    if let Some(cursor) = &request.cursor {
        let predicate = match request.sort {
            SearchSort::Name if ranked_search => {
                parameters.extend([
                    Value::Integer(cursor.sort_value),
                    Value::Integer(cursor.sort_value),
                    Value::Text(cursor.name.clone()),
                    Value::Text(cursor.name.clone()),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.entry_id),
                ]);
                let base = parameters.len() - 6;
                format!(
                    "(({0}) > ?{1} OR (({0}) = ?{2} AND (e.name COLLATE NOCASE > ?{3} OR (e.name COLLATE NOCASE = ?{4} AND (e.root_id > ?{5} OR (e.root_id = ?{6} AND e.entry_id > ?{7}))))))",
                    ranking_expression,
                    base,
                    base + 1,
                    base + 2,
                    base + 3,
                    base + 4,
                    base + 5,
                    base + 6
                )
            }
            SearchSort::Name => {
                parameters.extend([
                    Value::Text(cursor.name.clone()),
                    Value::Text(cursor.name.clone()),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.entry_id),
                ]);
                let base = parameters.len() - 4;
                format!(
                    "(e.name COLLATE NOCASE > ?{} OR (e.name COLLATE NOCASE = ?{} AND (e.root_id > ?{} OR (e.root_id = ?{} AND e.entry_id > ?{}))))",
                    base,
                    base + 1,
                    base + 2,
                    base + 3,
                    base + 4
                )
            }
            SearchSort::Largest => {
                parameters.extend([
                    Value::Integer(cursor.sort_value),
                    Value::Integer(cursor.sort_value),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.entry_id),
                ]);
                let base = parameters.len() - 4;
                format!(
                    "(COALESCE(e.size_bytes, -1) < ?{} OR (COALESCE(e.size_bytes, -1) = ?{} AND (e.root_id > ?{} OR (e.root_id = ?{} AND e.entry_id > ?{}))))",
                    base,
                    base + 1,
                    base + 2,
                    base + 3,
                    base + 4
                )
            }
            SearchSort::RecentlyModified => {
                parameters.extend([
                    Value::Integer(cursor.sort_value),
                    Value::Integer(cursor.sort_value),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.root_id),
                    Value::Integer(cursor.entry_id),
                ]);
                let base = parameters.len() - 4;
                format!(
                    "(COALESCE(e.modified_at_ns, -1) < ?{} OR (COALESCE(e.modified_at_ns, -1) = ?{} AND (e.root_id > ?{} OR (e.root_id = ?{} AND e.entry_id > ?{}))))",
                    base,
                    base + 1,
                    base + 2,
                    base + 3,
                    base + 4
                )
            }
        };
        conditions.push(predicate);
    }

    let order = match (request.sort, ranked_search) {
        (SearchSort::Name, true) => {
            "match_rank ASC, e.name COLLATE NOCASE ASC, e.root_id ASC, e.entry_id ASC"
        }
        (SearchSort::Name, false) => "e.name COLLATE NOCASE ASC, e.root_id ASC, e.entry_id ASC",
        (SearchSort::Largest, _) => {
            "COALESCE(e.size_bytes, -1) DESC, e.root_id ASC, e.entry_id ASC"
        }
        (SearchSort::RecentlyModified, _) => {
            "COALESCE(e.modified_at_ns, -1) DESC, e.root_id ASC, e.entry_id ASC"
        }
    };
    let limit = request.limit.clamp(1, 100) as usize;
    parameters.push(Value::Integer((limit + 1) as i64));
    let sql = format!(
        "SELECT e.entry_id, e.root_id, r.canonical_path, e.entry_kind, e.canonical_path, e.relative_path,
            e.name, e.extension, e.size_bytes, e.modified_at_ns, ({}) AS match_rank
         FROM indexed_entries e JOIN selected_roots r ON r.root_id = e.root_id
         WHERE {} ORDER BY {} LIMIT ?{}",
        ranking_expression,
        conditions.join(" AND "),
        order,
        parameters.len()
    );
    let mut statement = connection.prepare(&sql)?;
    let mut results = statement
        .query_map(rusqlite::params_from_iter(parameters.iter()), |row| {
            let kind: String = row.get(3)?;
            Ok(SearchResult {
                entry_id: row.get(0)?,
                root_id: row.get(1)?,
                root_path: row.get(2)?,
                entry_kind: if kind == "directory" {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                canonical_path: row.get(4)?,
                relative_path: row.get(5)?,
                name: row.get(6)?,
                extension: row.get(7)?,
                size_bytes: row.get(8)?,
                modified_at_ns: row.get(9)?,
                match_rank: row.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);

    let has_more = results.len() > limit;
    if has_more {
        results.truncate(limit);
    }
    let next_cursor = if has_more {
        results.last().map(|result: &SearchResult| SearchCursor {
            name: result.name.clone(),
            sort_value: match request.sort {
                SearchSort::Name if ranked_search => result.match_rank,
                SearchSort::Name => 0,
                SearchSort::Largest => result.size_bytes.unwrap_or(-1),
                SearchSort::RecentlyModified => result.modified_at_ns.unwrap_or(-1),
            },
            root_id: result.root_id,
            entry_id: result.entry_id,
        })
    } else {
        None
    };

    Ok(SearchPage {
        results,
        next_cursor,
        has_more,
        coverage: get_search_coverage(connection)?
            .into_iter()
            .filter(|item| {
                request
                    .root_id
                    .is_none_or(|root_id| item.root_id == root_id)
            })
            .collect(),
    })
}

fn search_tokens(query: &str) -> Vec<String> {
    let tokens = query
        .split(|character: char| !character.is_alphanumeric() && character != '_')
        .filter(|token| !token.is_empty())
        .take(16)
        .map(str::to_string)
        .collect::<Vec<_>>();
    tokens
}

fn fts_expression(tokens: &[String]) -> Option<String> {
    let terms = tokens
        .iter()
        .map(|token| format!("\"{}\"*", token.replace('"', "\"\"")))
        .collect::<Vec<_>>();
    (!terms.is_empty()).then(|| terms.join(" AND "))
}

fn get_root_by_id(
    connection: &rusqlite::Connection,
    root_id: i64,
) -> rusqlite::Result<Option<SelectedRoot>> {
    connection
        .query_row(
            "SELECT root_id, canonical_path, path_key, is_active, content_index_enabled FROM selected_roots WHERE root_id = ?1",
            [root_id],
            root_from_row,
        )
        .optional()
}

fn root_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SelectedRoot> {
    Ok(SelectedRoot {
        root_id: row.get(0)?,
        canonical_path: row.get(1)?,
        path_key: row.get(2)?,
        is_active: row.get::<_, i64>(3)? != 0,
        content_index_enabled: row.get::<_, i64>(4)? != 0,
    })
}

fn running_scan_root(transaction: &Transaction<'_>, scan_id: i64) -> rusqlite::Result<i64> {
    transaction.query_row(
        "SELECT root_id FROM scan_runs WHERE scan_id = ?1 AND state = 'running'",
        [scan_id],
        |row| row.get(0),
    )
}

fn upsert_one(
    transaction: &Transaction<'_>,
    scan_id: i64,
    root_id: i64,
    entry: &EntryMetadata,
) -> rusqlite::Result<EntryChange> {
    let existing = transaction
        .query_row(
            "SELECT entry_id, entry_kind, canonical_path, relative_path, parent_path_key, name, extension,
                size_bytes, created_at_ns, modified_at_ns, attributes, volume_id, file_id, identity_kind,
                entry_state
             FROM indexed_entries WHERE root_id = ?1 AND path_key = ?2",
            params![root_id, entry.path_key],
            metadata_from_row,
        )
        .optional()?;

    if let Some((entry_id, previous, previous_state)) = existing {
        let change = if metadata_equal(&previous, entry) && previous_state == "present" {
            transaction.execute(
                "UPDATE indexed_entries SET last_seen_scan_id = ?1 WHERE entry_id = ?2",
                params![scan_id, entry_id],
            )?;
            return Ok(EntryChange::Unchanged);
        } else {
            EntryChange::Modified
        };
        write_entry_update(transaction, scan_id, entry_id, entry)?;
        return Ok(change);
    }

    if let (Some(volume_id), Some(file_id)) = (&entry.volume_id, &entry.file_id) {
        let mut statement = transaction.prepare(
            "SELECT entry_id FROM indexed_entries
             WHERE root_id = ?1 AND volume_id = ?2 AND file_id = ?3 AND entry_state = 'present'
             LIMIT 2",
        )?;
        let matching_ids = statement
            .query_map(params![root_id, volume_id, file_id], |row| {
                row.get::<_, i64>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        if let [entry_id] = matching_ids.as_slice() {
            write_entry_update(transaction, scan_id, *entry_id, entry)?;
            return Ok(EntryChange::Moved);
        }
    }

    transaction.execute(
        "INSERT INTO indexed_entries (
            root_id, entry_kind, canonical_path, path_key, relative_path, parent_path_key, name, extension,
            size_bytes, created_at_ns, modified_at_ns, attributes, volume_id, file_id, identity_kind,
            entry_state, last_seen_scan_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 'present', ?16)",
        params![
            root_id,
            entry.entry_kind.as_str(),
            entry.canonical_path,
            entry.path_key,
            entry.relative_path,
            entry.parent_path_key,
            entry.name,
            entry.extension,
            entry.size_bytes,
            entry.created_at_ns,
            entry.modified_at_ns,
            entry.attributes,
            entry.volume_id,
            entry.file_id,
            entry.identity_kind,
            scan_id
        ],
    )?;
    Ok(EntryChange::Added)
}

fn metadata_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, EntryMetadata, String)> {
    let kind: String = row.get(1)?;
    Ok((
        row.get(0)?,
        EntryMetadata {
            entry_kind: if kind == "directory" {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            canonical_path: row.get(2)?,
            path_key: String::new(),
            relative_path: row.get(3)?,
            parent_path_key: row.get(4)?,
            name: row.get(5)?,
            extension: row.get(6)?,
            size_bytes: row.get(7)?,
            created_at_ns: row.get(8)?,
            modified_at_ns: row.get(9)?,
            attributes: row.get(10)?,
            volume_id: row.get(11)?,
            file_id: row.get(12)?,
            identity_kind: row.get(13)?,
        },
        row.get(14)?,
    ))
}

fn metadata_equal(left: &EntryMetadata, right: &EntryMetadata) -> bool {
    left.entry_kind == right.entry_kind
        && left.canonical_path == right.canonical_path
        && left.relative_path == right.relative_path
        && left.parent_path_key == right.parent_path_key
        && left.name == right.name
        && left.extension == right.extension
        && left.size_bytes == right.size_bytes
        && left.created_at_ns == right.created_at_ns
        && left.modified_at_ns == right.modified_at_ns
        && left.attributes == right.attributes
        && left.volume_id == right.volume_id
        && left.file_id == right.file_id
        && left.identity_kind == right.identity_kind
}

fn write_entry_update(
    transaction: &Transaction<'_>,
    scan_id: i64,
    entry_id: i64,
    entry: &EntryMetadata,
) -> rusqlite::Result<()> {
    transaction.execute(
        "UPDATE indexed_entries SET entry_kind = ?1, canonical_path = ?2, path_key = ?3, relative_path = ?4,
            parent_path_key = ?5, name = ?6, extension = ?7, size_bytes = ?8, created_at_ns = ?9,
            modified_at_ns = ?10, attributes = ?11, volume_id = ?12, file_id = ?13, identity_kind = ?14,
            entry_state = 'present', last_seen_scan_id = ?15, updated_at_unix = unixepoch()
         WHERE entry_id = ?16",
        params![
            entry.entry_kind.as_str(),
            entry.canonical_path,
            entry.path_key,
            entry.relative_path,
            entry.parent_path_key,
            entry.name,
            entry.extension,
            entry.size_bytes,
            entry.created_at_ns,
            entry.modified_at_ns,
            entry.attributes,
            entry.volume_id,
            entry.file_id,
            entry.identity_kind,
            scan_id,
            entry_id
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use crate::migrations::{migrate, recover_interrupted_scans};

    use super::{
        EntryKind, EntryMetadata, ScanOutcome, ScanProgress, SearchRequest, SearchSort,
        UpsertCounts, add_exclusion, add_selected_root, begin_scan, dashboard_snapshot,
        directory_page, empty_directories, finish_scan, largest_directories, list_directory_page,
        list_exclusions, rebuild_directory_usage, remove_exclusion, remove_selected_root,
        search_entries, set_content_index_enabled, treemap_summary, upsert_entries,
        validate_directory_path,
    };

    fn test_db() -> Connection {
        let mut connection = Connection::open_in_memory().expect("in-memory database opens");
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .expect("foreign keys are enabled");
        migrate(&mut connection).expect("schema migrates");
        connection
    }

    fn entry(
        path: &str,
        relative: &str,
        name: &str,
        kind: EntryKind,
        identity: Option<u8>,
    ) -> EntryMetadata {
        EntryMetadata {
            entry_kind: kind,
            canonical_path: path.to_string(),
            path_key: path.to_lowercase(),
            relative_path: relative.to_string(),
            parent_path_key: if relative.is_empty() {
                None
            } else {
                path.rsplit_once('\\')
                    .map(|(parent, _)| parent.to_lowercase())
            },
            name: name.to_string(),
            extension: name
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_lowercase()),
            size_bytes: (kind == EntryKind::File).then_some(42),
            created_at_ns: Some(10),
            modified_at_ns: Some(20),
            attributes: 0,
            volume_id: identity.map(|_| "volume-fixture".to_string()),
            file_id: identity.map(|value| vec![value]),
            identity_kind: identity.map(|_| "fixture-file-id".to_string()),
        }
    }

    #[test]
    fn roots_default_content_indexing_off_and_preference_is_independent() {
        let mut connection = test_db();
        let first = add_selected_root(&mut connection, "C:\\fixture-a", "c:\\fixture-a").unwrap();
        let second = add_selected_root(&mut connection, "C:\\fixture-b", "c:\\fixture-b").unwrap();
        assert!(!first.content_index_enabled);
        assert!(!second.content_index_enabled);
        assert!(set_content_index_enabled(&connection, first.root_id, true).unwrap());

        let roots = super::list_selected_roots(&connection).unwrap();
        assert!(roots[0].content_index_enabled);
        assert!(!roots[1].content_index_enabled);
    }

    #[test]
    fn empty_dashboard_reports_zero_totals_without_requiring_file_rows() {
        let connection = test_db();
        let summary = dashboard_snapshot(&connection).unwrap();
        assert_eq!(summary.indexed_bytes, 0);
        assert_eq!(summary.file_count, 0);
        assert_eq!(summary.directory_count, 0);
        assert!(summary.largest_file.is_none());
        assert!(summary.roots.is_empty());
    }

    #[test]
    fn dashboard_and_treemap_aggregate_only_present_files_without_double_counting_directories() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let mut folder = entry(
            "C:\\fixture\\docs",
            "docs",
            "docs",
            EntryKind::Directory,
            None,
        );
        folder.size_bytes = None;
        let a = entry(
            "C:\\fixture\\docs\\guide.pdf",
            "docs\\guide.pdf",
            "guide.pdf",
            EntryKind::File,
            None,
        );
        let b = entry(
            "C:\\fixture\\notes.txt",
            "notes.txt",
            "notes.txt",
            EntryKind::File,
            None,
        );
        let mut a = a;
        a.size_bytes = Some(120);
        let mut b = b;
        b.size_bytes = Some(80);
        upsert_entries(&mut connection, scan, &[folder, a, b]).unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let snapshot = dashboard_snapshot(&connection).unwrap();
        assert_eq!(snapshot.indexed_bytes, 200);
        assert_eq!(snapshot.file_count, 2);
        assert_eq!(snapshot.directory_count, 1);
        assert_eq!(snapshot.largest_file.unwrap().name, "guide.pdf");

        let map = treemap_summary(&connection, root.root_id, None, "C:\\fixture").unwrap();
        assert_eq!(map.total_bytes, 200);
        assert_eq!(map.file_count, 2);
        let folder_tile = map.items.iter().find(|item| item.name == "docs").unwrap();
        assert_eq!(folder_tile.item_kind, "directory");
        assert_eq!(folder_tile.size_bytes, 120);
        let docs_map = treemap_summary(
            &connection,
            root.root_id,
            Some("c:\\fixture\\docs"),
            "C:\\fixture\\docs",
        )
        .unwrap();
        assert_eq!(docs_map.total_bytes, 120);
        assert_eq!(
            docs_map
                .items
                .iter()
                .map(|item| item.size_bytes)
                .sum::<i64>(),
            docs_map.total_bytes
        );
    }

    #[test]
    fn treemap_shows_actual_directories_and_files_without_synthetic_type_tiles() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let mut assets = entry(
            "C:\\fixture\\assets",
            "assets",
            "assets",
            EntryKind::Directory,
            None,
        );
        assets.size_bytes = None;
        let mut image = entry(
            "C:\\fixture\\assets\\pack.png",
            "assets\\pack.png",
            "pack.png",
            EntryKind::File,
            None,
        );
        image.size_bytes = Some(64);
        let mut metadata = entry(
            "C:\\fixture\\pack.mcmeta",
            "pack.mcmeta",
            "pack.mcmeta",
            EntryKind::File,
            None,
        );
        metadata.size_bytes = Some(20);
        let mut direct_image = entry(
            "C:\\fixture\\pack.png",
            "pack.png",
            "pack.png",
            EntryKind::File,
            None,
        );
        direct_image.size_bytes = Some(80);
        upsert_entries(
            &mut connection,
            scan,
            &[assets, image, metadata, direct_image],
        )
        .unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let map = treemap_summary(&connection, root.root_id, None, "C:\\fixture").unwrap();
        assert_eq!(map.total_bytes, 164);
        assert_eq!(map.file_count, 3);
        assert_eq!(
            map.items.iter().map(|item| item.size_bytes).sum::<i64>(),
            map.total_bytes
        );
        assert_eq!(
            map.items
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>(),
            ["pack.png", "assets", "pack.mcmeta"]
        );
        assert!(!map.items.iter().any(|item| item.name == "Images"));
        let assets_tile = map.items.iter().find(|item| item.name == "assets").unwrap();
        assert_eq!(assets_tile.item_kind, "directory");
        assert_eq!(assets_tile.size_bytes, 64);
        let image_tile = map
            .items
            .iter()
            .find(|item| item.canonical_path.as_deref() == Some("C:\\fixture\\pack.png"))
            .unwrap();
        assert_eq!(image_tile.item_kind, "file");
        assert_eq!(image_tile.size_bytes, 80);
        assert_eq!(image_tile.category, "Images");
        let metadata_tile = map
            .items
            .iter()
            .find(|item| item.name == "pack.mcmeta")
            .unwrap();
        assert_eq!(metadata_tile.item_kind, "file");
        assert_eq!(metadata_tile.size_bytes, 20);
    }

    #[test]
    fn intelligence_directory_totals_are_recursive_and_empty_folders_require_no_children() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let mut rows = Vec::new();
        let mut alpha = entry(
            "C:\\fixture\\alpha",
            "alpha",
            "alpha",
            EntryKind::Directory,
            None,
        );
        alpha.size_bytes = None;
        let mut deep = entry(
            "C:\\fixture\\alpha\\deep",
            "alpha\\deep",
            "deep",
            EntryKind::Directory,
            None,
        );
        deep.size_bytes = None;
        let mut empty = entry(
            "C:\\fixture\\empty",
            "empty",
            "empty",
            EntryKind::Directory,
            None,
        );
        empty.size_bytes = None;
        let mut first = entry(
            "C:\\fixture\\alpha\\first.bin",
            "alpha\\first.bin",
            "first.bin",
            EntryKind::File,
            None,
        );
        first.size_bytes = Some(200);
        let mut nested = entry(
            "C:\\fixture\\alpha\\deep\\nested.bin",
            "alpha\\deep\\nested.bin",
            "nested.bin",
            EntryKind::File,
            None,
        );
        nested.size_bytes = Some(100);
        let mut direct = entry(
            "C:\\fixture\\direct.bin",
            "direct.bin",
            "direct.bin",
            EntryKind::File,
            None,
        );
        direct.size_bytes = Some(50);
        rows.extend([alpha, deep, empty, first, nested, direct]);
        upsert_entries(&mut connection, scan, &rows).unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let largest =
            largest_directories(&connection, Some(root.root_id), 0, None, None, None, 1).unwrap();
        assert_eq!(largest.results.len(), 1);
        assert_eq!(largest.results[0].name, "alpha");
        assert_eq!(largest.results[0].size_bytes, 300);
        assert_eq!(largest.results[0].descendant_file_count, 2);
        assert!(largest.has_more);
        let next = largest_directories(
            &connection,
            Some(root.root_id),
            0,
            largest.next_size_bytes,
            largest.next_root_id,
            largest.next_entry_id,
            10,
        )
        .unwrap();
        assert!(
            next.results
                .iter()
                .any(|item| item.name == "deep" && item.size_bytes == 100)
        );

        let empty_page =
            empty_directories(&connection, Some(root.root_id), None, None, None, 10).unwrap();
        assert_eq!(empty_page.results.len(), 1);
        assert_eq!(empty_page.results[0].name, "empty");
        assert!(empty_page.results[0].coverage_complete);

        let partial_scan = begin_scan(&mut connection, root.root_id).unwrap();
        finish_scan(
            &mut connection,
            partial_scan,
            ScanOutcome::Partial,
            ScanProgress::default(),
            Some("fixture permission skip"),
        )
        .unwrap();
        let partial_empty =
            empty_directories(&connection, Some(root.root_id), None, None, None, 10).unwrap();
        assert!(
            partial_empty.results.is_empty(),
            "partial coverage cannot certify empty folders"
        );
    }

    #[test]
    fn cached_directory_totals_track_moves_modifications_and_missing_reconciliation() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let first_scan = begin_scan(&mut connection, root.root_id).unwrap();
        let a = entry("C:\\fixture\\a", "a", "a", EntryKind::Directory, None);
        let b = entry("C:\\fixture\\b", "b", "b", EntryKind::Directory, None);
        let mut original = entry(
            "C:\\fixture\\a\\item.bin",
            "a\\item.bin",
            "item.bin",
            EntryKind::File,
            Some(1),
        );
        original.size_bytes = Some(80);
        upsert_entries(
            &mut connection,
            first_scan,
            &[a.clone(), b.clone(), original],
        )
        .unwrap();
        finish_scan(
            &mut connection,
            first_scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        let initial =
            largest_directories(&connection, Some(root.root_id), 0, None, None, None, 10).unwrap();
        assert_eq!(
            initial
                .results
                .iter()
                .find(|item| item.name == "a")
                .unwrap()
                .size_bytes,
            80
        );

        let moved_scan = begin_scan(&mut connection, root.root_id).unwrap();
        let mut moved = entry(
            "C:\\fixture\\b\\item.bin",
            "b\\item.bin",
            "item.bin",
            EntryKind::File,
            Some(1),
        );
        moved.size_bytes = Some(120);
        upsert_entries(&mut connection, moved_scan, &[a.clone(), b.clone(), moved]).unwrap();
        let during =
            largest_directories(&connection, Some(root.root_id), 0, None, None, None, 10).unwrap();
        assert_eq!(
            during
                .results
                .iter()
                .find(|item| item.name == "a")
                .unwrap()
                .size_bytes,
            0
        );
        assert_eq!(
            during
                .results
                .iter()
                .find(|item| item.name == "b")
                .unwrap()
                .size_bytes,
            120
        );
        finish_scan(
            &mut connection,
            moved_scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let partial_scan = begin_scan(&mut connection, root.root_id).unwrap();
        upsert_entries(&mut connection, partial_scan, &[a.clone(), b.clone()]).unwrap();
        let partial =
            largest_directories(&connection, Some(root.root_id), 0, None, None, None, 10).unwrap();
        assert_eq!(
            partial
                .results
                .iter()
                .find(|item| item.name == "b")
                .unwrap()
                .size_bytes,
            120
        );
        finish_scan(
            &mut connection,
            partial_scan,
            ScanOutcome::Partial,
            ScanProgress::default(),
            Some("fixture skip"),
        )
        .unwrap();

        let final_scan = begin_scan(&mut connection, root.root_id).unwrap();
        upsert_entries(&mut connection, final_scan, &[a, b]).unwrap();
        finish_scan(
            &mut connection,
            final_scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        let reconciled =
            largest_directories(&connection, Some(root.root_id), 0, None, None, None, 10).unwrap();
        assert_eq!(
            reconciled
                .results
                .iter()
                .find(|item| item.name == "b")
                .unwrap()
                .size_bytes,
            0
        );
    }

    #[test]
    fn directory_pages_are_bounded_filtered_and_validate_only_indexed_directories() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let mut rows = Vec::new();
        for n in 0..4 {
            let name = format!("item{n}.txt");
            let path = format!("C:\\fixture\\{name}");
            let mut row = entry(&path, &name, &name, EntryKind::File, None);
            row.size_bytes = Some(n);
            rows.push(row);
        }
        upsert_entries(&mut connection, scan, &rows).unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        let first = directory_page(
            &connection,
            root.root_id,
            Some("c:\\fixture"),
            None,
            None,
            2,
            Some("txt"),
        )
        .unwrap();
        assert_eq!(first.results.len(), 2);
        assert!(first.has_more);
        let second = directory_page(
            &connection,
            root.root_id,
            Some("c:\\fixture"),
            first.next_name.as_deref(),
            first.next_entry_id,
            2,
            Some("txt"),
        )
        .unwrap();
        assert_eq!(second.results.len(), 2);
        assert!(!second.has_more);
        assert!(validate_directory_path(&connection, root.root_id, "c:\\fixture").unwrap());
        assert!(!validate_directory_path(&connection, root.root_id, "c:\\outside").unwrap());
    }

    #[test]
    fn exclusions_are_root_scoped_and_removing_a_root_cascades_its_index() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let other_root = add_selected_root(&mut connection, "D:\\fixture", "d:\\fixture").unwrap();
        let exclusion_id = add_exclusion(
            &connection,
            root.root_id,
            "C:\\fixture\\skip",
            "c:\\fixture\\skip",
        )
        .unwrap();
        let exclusions = list_exclusions(&connection, root.root_id).unwrap();
        assert_eq!(exclusions.len(), 1);
        assert_eq!(exclusions[0].exclusion_id, exclusion_id);
        assert!(
            list_exclusions(&connection, other_root.root_id)
                .unwrap()
                .is_empty()
        );
        assert!(!remove_exclusion(&connection, other_root.root_id, exclusion_id).unwrap());
        assert!(remove_exclusion(&connection, root.root_id, exclusion_id).unwrap());

        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let directory = entry(
            "C:\\fixture\\folder",
            "folder",
            "folder",
            EntryKind::Directory,
            None,
        );
        upsert_entries(&mut connection, scan, &[directory]).unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        assert!(remove_selected_root(&mut connection, root.root_id).unwrap());

        let entry_count: i64 = connection
            .query_row("SELECT count(*) FROM indexed_entries", [], |row| row.get(0))
            .unwrap();
        let scan_count: i64 = connection
            .query_row("SELECT count(*) FROM scan_runs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(entry_count, 0);
        assert_eq!(scan_count, 0);
    }

    #[test]
    fn batched_upsert_distinguishes_new_unchanged_modified_and_moved_entries() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let first_scan = begin_scan(&mut connection, root.root_id).unwrap();
        let directory = entry(
            "C:\\fixture\\docs",
            "docs",
            "docs",
            EntryKind::Directory,
            Some(1),
        );
        let file = entry(
            "C:\\fixture\\docs\\report.txt",
            "docs\\report.txt",
            "report.txt",
            EntryKind::File,
            Some(2),
        );
        assert_eq!(
            upsert_entries(
                &mut connection,
                first_scan,
                &[directory.clone(), file.clone()]
            )
            .unwrap(),
            UpsertCounts {
                added: 2,
                ..UpsertCounts::default()
            }
        );
        finish_scan(
            &mut connection,
            first_scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let second_scan = begin_scan(&mut connection, root.root_id).unwrap();
        let changed_file = EntryMetadata {
            size_bytes: Some(84),
            modified_at_ns: Some(30),
            ..file.clone()
        };
        let renamed_file = EntryMetadata {
            canonical_path: "C:\\fixture\\docs\\summary.txt".to_string(),
            path_key: "c:\\fixture\\docs\\summary.txt".to_string(),
            relative_path: "docs\\summary.txt".to_string(),
            name: "summary.txt".to_string(),
            extension: Some("txt".to_string()),
            ..file.clone()
        };
        let counts = upsert_entries(
            &mut connection,
            second_scan,
            &[directory, changed_file, renamed_file],
        )
        .unwrap();
        assert_eq!(counts.unchanged, 1);
        assert_eq!(counts.modified, 2);
        assert_eq!(counts.moved, 1);
    }

    #[test]
    fn incomplete_scan_never_marks_unseen_entries_missing_but_complete_scan_does() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let initial = begin_scan(&mut connection, root.root_id).unwrap();
        let directory = entry(
            "C:\\fixture\\data",
            "data",
            "data",
            EntryKind::Directory,
            Some(1),
        );
        let file = entry(
            "C:\\fixture\\data\\keep.bin",
            "data\\keep.bin",
            "keep.bin",
            EntryKind::File,
            Some(2),
        );
        upsert_entries(&mut connection, initial, &[directory, file]).unwrap();
        finish_scan(
            &mut connection,
            initial,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let cancelled = begin_scan(&mut connection, root.root_id).unwrap();
        let missing = finish_scan(
            &mut connection,
            cancelled,
            ScanOutcome::Cancelled,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        assert_eq!(missing, 0);
        let present_after_cancel: i64 = connection
            .query_row(
                "SELECT count(*) FROM indexed_entries WHERE entry_state = 'present'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(present_after_cancel, 2);

        let complete = begin_scan(&mut connection, root.root_id).unwrap();
        let current_directory = entry(
            "C:\\fixture\\data",
            "data",
            "data",
            EntryKind::Directory,
            Some(1),
        );
        upsert_entries(&mut connection, complete, &[current_directory]).unwrap();
        let marked_missing = finish_scan(
            &mut connection,
            complete,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        assert_eq!(marked_missing, 1);
        let missing_files: i64 = connection.query_row("SELECT count(*) FROM indexed_entries WHERE entry_kind = 'file' AND entry_state = 'missing'", [], |row| row.get(0)).unwrap();
        assert_eq!(missing_files, 1);
    }

    #[test]
    fn startup_recovers_running_scan_without_removing_prior_entries() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let completed = begin_scan(&mut connection, root.root_id).unwrap();
        let directory = entry(
            "C:\\fixture\\keep",
            "keep",
            "keep",
            EntryKind::Directory,
            Some(1),
        );
        upsert_entries(&mut connection, completed, &[directory]).unwrap();
        finish_scan(
            &mut connection,
            completed,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let interrupted = begin_scan(&mut connection, root.root_id).unwrap();
        assert_eq!(recover_interrupted_scans(&connection).unwrap(), 1);
        let (state, coverage_complete, error_summary): (String, i64, Option<String>) = connection
            .query_row(
                "SELECT state, coverage_complete, error_summary FROM scan_runs WHERE scan_id = ?1",
                [interrupted],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(state, "partial");
        assert_eq!(coverage_complete, 0);
        assert!(error_summary.unwrap().contains("preserved"));
        let prior_entry_state: String = connection
            .query_row("SELECT entry_state FROM indexed_entries", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(prior_entry_state, "present");
        assert!(begin_scan(&mut connection, root.root_id).is_ok());
    }

    #[test]
    fn directory_children_use_bounded_stable_pages() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let directory = entry(
            "C:\\fixture\\docs",
            "docs",
            "docs",
            EntryKind::Directory,
            None,
        );
        let a = entry(
            "C:\\fixture\\docs\\a.txt",
            "docs\\a.txt",
            "a.txt",
            EntryKind::File,
            None,
        );
        let b = entry(
            "C:\\fixture\\docs\\b.txt",
            "docs\\b.txt",
            "b.txt",
            EntryKind::File,
            None,
        );
        upsert_entries(&mut connection, scan, &[directory, a, b]).unwrap();

        let first_page = list_directory_page(
            &connection,
            root.root_id,
            Some("c:\\fixture\\docs"),
            None,
            None,
            1,
        )
        .unwrap();
        assert_eq!(first_page.len(), 1);
        assert_eq!(first_page[0].name, "a.txt");
        let next_page = list_directory_page(
            &connection,
            root.root_id,
            Some("c:\\fixture\\docs"),
            Some(&first_page[0].name),
            Some(first_page[0].entry_id),
            1,
        )
        .unwrap();
        assert_eq!(next_page.len(), 1);
        assert_eq!(next_page[0].name, "b.txt");
    }

    #[test]
    fn global_search_spans_roots_and_reports_unscanned_or_partial_coverage() {
        let mut connection = test_db();
        let first = add_selected_root(&mut connection, "C:\\fixture-a", "c:\\fixture-a").unwrap();
        let second = add_selected_root(&mut connection, "D:\\fixture-b", "d:\\fixture-b").unwrap();
        let third = add_selected_root(&mut connection, "E:\\fixture-c", "e:\\fixture-c").unwrap();

        let first_scan = begin_scan(&mut connection, first.root_id).unwrap();
        let report_a = entry(
            "C:\\fixture-a\\reports\\annual-report.txt",
            "reports\\annual-report.txt",
            "annual-report.txt",
            EntryKind::File,
            Some(1),
        );
        let report_b = entry(
            "C:\\fixture-a\\reports\\notes.txt",
            "reports\\notes.txt",
            "notes.txt",
            EntryKind::File,
            Some(2),
        );
        let exact_report = entry(
            "C:\\fixture-a\\report",
            "report",
            "report",
            EntryKind::File,
            Some(4),
        );
        upsert_entries(
            &mut connection,
            first_scan,
            &[report_a, report_b, exact_report],
        )
        .unwrap();
        finish_scan(
            &mut connection,
            first_scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let second_scan = begin_scan(&mut connection, second.root_id).unwrap();
        let report_c = entry(
            "D:\\fixture-b\\report-final.pdf",
            "report-final.pdf",
            "report-final.pdf",
            EntryKind::File,
            Some(3),
        );
        upsert_entries(&mut connection, second_scan, &[report_c]).unwrap();
        finish_scan(
            &mut connection,
            second_scan,
            ScanOutcome::Partial,
            ScanProgress::default(),
            Some("fixture permission skip"),
        )
        .unwrap();

        let page = search_entries(
            &connection,
            &SearchRequest {
                query: Some("report".to_string()),
                root_id: None,
                extension: None,
                kind: None,
                minimum_size: None,
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: None,
                sort: SearchSort::Name,
                cursor: None,
                limit: 2,
            },
        )
        .unwrap();
        assert_eq!(page.results.len(), 2);
        assert_eq!(page.results[0].name, "report");
        assert_eq!(page.results[0].match_rank, 0);
        assert_eq!(page.results[1].name, "report-final.pdf");
        assert_eq!(page.results[1].match_rank, 1);
        assert!(page.has_more);
        assert_eq!(page.coverage.len(), 3);
        assert_eq!(
            page.coverage[0].last_scan_state.as_deref(),
            Some("completed")
        );
        assert_eq!(page.coverage[1].last_scan_state.as_deref(), Some("partial"));
        assert_eq!(page.coverage[2].root_id, third.root_id);
        assert_eq!(page.coverage[2].last_scan_state, None);

        let scoped = search_entries(
            &connection,
            &SearchRequest {
                query: None,
                root_id: Some(first.root_id),
                extension: None,
                kind: Some(EntryKind::File),
                minimum_size: None,
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: None,
                sort: SearchSort::Largest,
                cursor: None,
                limit: 20,
            },
        )
        .unwrap();
        assert!(
            scoped
                .results
                .iter()
                .all(|result| result.root_id == first.root_id)
        );
        assert_eq!(scoped.coverage.len(), 1);

        let next_page = search_entries(
            &connection,
            &SearchRequest {
                query: Some("report".to_string()),
                root_id: None,
                extension: None,
                kind: None,
                minimum_size: None,
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: None,
                sort: SearchSort::Name,
                cursor: page.next_cursor,
                limit: 2,
            },
        )
        .unwrap();
        assert_eq!(next_page.results.len(), 2);
        assert!(!next_page.has_more);
        assert_eq!(next_page.results[0].name, "annual-report.txt");
        assert_eq!(next_page.results[1].name, "notes.txt");
        assert!(
            page.results
                .iter()
                .any(|result| result.root_id == first.root_id)
        );
        assert!(
            page.results
                .iter()
                .any(|result| result.root_id == second.root_id)
        );
    }

    #[test]
    fn search_metadata_filters_and_sorting_use_stable_keyset_cursors() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let small = EntryMetadata {
            size_bytes: Some(10),
            modified_at_ns: Some(100),
            ..entry(
                "C:\\fixture\\small.pdf",
                "small.pdf",
                "small.pdf",
                EntryKind::File,
                Some(1),
            )
        };
        let large = EntryMetadata {
            size_bytes: Some(100),
            modified_at_ns: Some(200),
            ..entry(
                "C:\\fixture\\large.pdf",
                "large.pdf",
                "large.pdf",
                EntryKind::File,
                Some(2),
            )
        };
        let folder = entry(
            "C:\\fixture\\documents",
            "documents",
            "documents",
            EntryKind::Directory,
            Some(3),
        );
        upsert_entries(&mut connection, scan, &[small, large, folder]).unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();

        let first = search_entries(
            &connection,
            &SearchRequest {
                query: None,
                root_id: None,
                extension: Some(".pdf".to_string()),
                kind: Some(EntryKind::File),
                minimum_size: Some(1),
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: None,
                sort: SearchSort::Largest,
                cursor: None,
                limit: 1,
            },
        )
        .unwrap();
        assert_eq!(first.results[0].name, "large.pdf");
        assert!(first.has_more);
        let second = search_entries(
            &connection,
            &SearchRequest {
                query: None,
                root_id: None,
                extension: Some("pdf".to_string()),
                kind: Some(EntryKind::File),
                minimum_size: Some(1),
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: None,
                sort: SearchSort::Largest,
                cursor: first.next_cursor,
                limit: 1,
            },
        )
        .unwrap();
        assert_eq!(second.results[0].name, "small.pdf");
        assert!(!second.has_more);

        let older = search_entries(
            &connection,
            &SearchRequest {
                query: None,
                root_id: Some(root.root_id),
                extension: None,
                kind: Some(EntryKind::File),
                minimum_size: Some(1),
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: Some(100),
                sort: SearchSort::RecentlyModified,
                cursor: None,
                limit: 20,
            },
        )
        .unwrap();
        assert_eq!(older.results.len(), 1);
        assert_eq!(older.results[0].name, "small.pdf");

        let punctuation = search_entries(
            &connection,
            &SearchRequest {
                query: Some("!!!".to_string()),
                root_id: None,
                extension: None,
                kind: None,
                minimum_size: None,
                maximum_size: None,
                modified_after_ns: None,
                modified_before_ns: None,
                sort: SearchSort::Name,
                cursor: None,
                limit: 20,
            },
        )
        .unwrap();
        assert!(punctuation.results.is_empty());
    }

    #[test]
    fn large_synthetic_index_uses_global_extension_and_directory_indexes() {
        let mut connection = test_db();
        let root = add_selected_root(&mut connection, "C:\\fixture", "c:\\fixture").unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        let entries = (0..12_000)
            .map(|index| {
                let name = format!(
                    "item-{index:05}.{}",
                    if index % 2 == 0 { "pdf" } else { "txt" }
                );
                entry(
                    &format!("C:\\fixture\\{name}"),
                    &name,
                    &name,
                    EntryKind::File,
                    None,
                )
            })
            .collect::<Vec<_>>();
        upsert_entries(&mut connection, scan, &entries).unwrap();
        finish_scan(
            &mut connection,
            scan,
            ScanOutcome::Complete,
            ScanProgress::default(),
            None,
        )
        .unwrap();
        connection.execute_batch("ANALYZE").unwrap();

        let extension_plan = connection
            .prepare("EXPLAIN QUERY PLAN SELECT entry_id FROM indexed_entries WHERE entry_state = 'present' AND extension = 'pdf' ORDER BY root_id, entry_id LIMIT 25")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join(" ");
        let directory_plan = connection
            .prepare("EXPLAIN QUERY PLAN SELECT entry_id FROM indexed_entries WHERE root_id = 1 AND parent_path_key = 'c:\\fixture' AND entry_state = 'present' ORDER BY name COLLATE NOCASE, entry_id LIMIT 100")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join(" ");

        assert!(
            extension_plan.contains("indexed_entries_global_extension"),
            "{extension_plan}"
        );
        assert!(
            directory_plan.contains("indexed_entries_parent"),
            "{directory_plan}"
        );
        let treemap_plan = connection
            .prepare("EXPLAIN QUERY PLAN SELECT size_bytes FROM indexed_entries WHERE root_id = 1 AND entry_state = 'present' AND entry_kind = 'file' AND relative_path >= 'folder\\' AND relative_path < 'folder\\x'")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join(" ");
        assert!(
            treemap_plan.contains("indexed_entries_root_relative"),
            "{treemap_plan}"
        );
        let map = treemap_summary(&connection, root.root_id, None, "C:\\fixture").unwrap();
        assert_eq!(map.total_bytes, 12_000 * 42);
        assert_eq!(map.file_count, 12_000);
        assert!(map.items.len() <= 25);
    }

    #[test]
    #[ignore = "explicit scale benchmark; inserts a disposable synthetic SQLite index up to five million rows"]
    fn benchmark_directory_totals_at_plan_scales() {
        use std::time::Instant;

        let mut connection = test_db();
        connection
            .execute_batch("DROP TRIGGER indexed_entries_ai; DROP TRIGGER indexed_entries_ad; DROP TRIGGER indexed_entries_au;")
            .unwrap();
        let root = add_selected_root(
            &mut connection,
            "C:\\atlas-benchmark",
            "c:\\atlas-benchmark",
        )
        .unwrap();
        let scan = begin_scan(&mut connection, root.root_id).unwrap();
        connection.execute(
            "INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,last_seen_scan_id) VALUES(?1,'directory','C:\\atlas-benchmark','c:\\atlas-benchmark','',NULL,'atlas-benchmark',NULL,?2)",
            rusqlite::params![root.root_id, scan],
        ).unwrap();
        for folder in 0..100 {
            let name = format!("folder-{folder:03}");
            connection.execute(
                "INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,size_bytes,last_seen_scan_id) VALUES(?1,'directory',?2,?3,?4,'c:\\atlas-benchmark',?5,NULL,?6)",
                rusqlite::params![root.root_id,format!("C:\\atlas-benchmark\\{name}"),format!("c:\\atlas-benchmark\\{name}"),name,name,scan],
            ).unwrap();
        }

        let max_rows = std::env::var("ATLAS_DIRECTORY_BENCHMARK_MAX_ROWS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(5_000_000);
        for target in [100_000usize, 1_000_000, 5_000_000]
            .into_iter()
            .filter(|target| *target <= max_rows)
        {
            connection
                .execute("DELETE FROM indexed_entries WHERE entry_kind='file'", [])
                .unwrap();
            let transaction = connection.transaction().unwrap();
            {
                let mut insert = transaction.prepare_cached(
                    "INSERT INTO indexed_entries(root_id,entry_kind,canonical_path,path_key,relative_path,parent_path_key,name,extension,size_bytes,last_seen_scan_id) VALUES(?1,'file',?2,?3,?4,?5,?6,'bin',42,?7)",
                ).unwrap();
                for index in 0..target {
                    let parent = index % 100;
                    let parent_name = format!("folder-{parent:03}");
                    let name = format!("file-{index:07}.bin");
                    let relative = format!("{parent_name}\\{name}");
                    let path = format!("C:\\atlas-benchmark\\{relative}");
                    insert
                        .execute(rusqlite::params![
                            root.root_id,
                            path,
                            path.to_lowercase(),
                            relative.to_lowercase(),
                            format!("c:\\atlas-benchmark\\{parent_name}"),
                            name,
                            scan
                        ])
                        .unwrap();
                }
            }
            transaction.commit().unwrap();
            let transaction = connection.transaction().unwrap();
            rebuild_directory_usage(&transaction, root.root_id, Some(scan)).unwrap();
            transaction.commit().unwrap();
            let mut durations = Vec::with_capacity(5);
            for _ in 0..5 {
                let start = Instant::now();
                let page =
                    largest_directories(&connection, Some(root.root_id), 0, None, None, None, 50)
                        .unwrap();
                assert_eq!(page.results.len(), 50);
                durations.push(start.elapsed().as_millis());
            }
            durations.sort_unstable();
            eprintln!(
                "directory totals benchmark rows={target} shallow-depth warm-p95={}ms runs={durations:?}",
                durations[4]
            );
        }
    }
}
