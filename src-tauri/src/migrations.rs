use rusqlite::{Connection, TransactionBehavior};

const MILESTONE_2_SCHEMA: &str = r#"
CREATE TABLE selected_roots (
    root_id INTEGER PRIMARY KEY AUTOINCREMENT,
    canonical_path TEXT NOT NULL,
    path_key TEXT NOT NULL UNIQUE,
    is_active INTEGER NOT NULL DEFAULT 1 CHECK (is_active IN (0, 1)),
    content_index_enabled INTEGER NOT NULL DEFAULT 0 CHECK (content_index_enabled IN (0, 1)),
    created_at_unix INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at_unix INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE root_exclusions (
    exclusion_id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL REFERENCES selected_roots(root_id) ON DELETE CASCADE,
    canonical_path TEXT NOT NULL,
    path_key TEXT NOT NULL,
    created_at_unix INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE (root_id, path_key)
);

CREATE TABLE scan_runs (
    scan_id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL REFERENCES selected_roots(root_id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN ('running', 'completed', 'partial', 'cancelled', 'failed')),
    started_at_unix INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at_unix INTEGER,
    directories_visited INTEGER NOT NULL DEFAULT 0 CHECK (directories_visited >= 0),
    files_visited INTEGER NOT NULL DEFAULT 0 CHECK (files_visited >= 0),
    entries_added INTEGER NOT NULL DEFAULT 0 CHECK (entries_added >= 0),
    entries_modified INTEGER NOT NULL DEFAULT 0 CHECK (entries_modified >= 0),
    entries_unchanged INTEGER NOT NULL DEFAULT 0 CHECK (entries_unchanged >= 0),
    entries_missing INTEGER NOT NULL DEFAULT 0 CHECK (entries_missing >= 0),
    entries_skipped INTEGER NOT NULL DEFAULT 0 CHECK (entries_skipped >= 0),
    coverage_complete INTEGER NOT NULL DEFAULT 0 CHECK (coverage_complete IN (0, 1)),
    error_summary TEXT
);

CREATE INDEX scan_runs_root_started ON scan_runs(root_id, started_at_unix DESC, scan_id DESC);
CREATE INDEX scan_runs_state ON scan_runs(state, started_at_unix);
CREATE UNIQUE INDEX scan_runs_one_active_per_root ON scan_runs(root_id) WHERE state = 'running';

CREATE TABLE indexed_entries (
    entry_id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id INTEGER NOT NULL REFERENCES selected_roots(root_id) ON DELETE CASCADE,
    entry_kind TEXT NOT NULL CHECK (entry_kind IN ('file', 'directory')),
    canonical_path TEXT NOT NULL,
    path_key TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    parent_path_key TEXT,
    name TEXT NOT NULL,
    extension TEXT,
    size_bytes INTEGER CHECK (size_bytes IS NULL OR size_bytes >= 0),
    created_at_ns INTEGER,
    modified_at_ns INTEGER,
    attributes INTEGER NOT NULL DEFAULT 0 CHECK (attributes >= 0),
    volume_id TEXT,
    file_id BLOB,
    identity_kind TEXT,
    entry_state TEXT NOT NULL DEFAULT 'present' CHECK (entry_state IN ('present', 'missing')),
    last_seen_scan_id INTEGER NOT NULL REFERENCES scan_runs(scan_id) ON DELETE CASCADE,
    indexed_at_unix INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at_unix INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE (root_id, path_key)
);

CREATE INDEX indexed_entries_root_state_kind ON indexed_entries(root_id, entry_state, entry_kind, entry_id);
CREATE INDEX indexed_entries_parent ON indexed_entries(root_id, parent_path_key, entry_state, name COLLATE NOCASE, entry_id);
CREATE INDEX indexed_entries_extension ON indexed_entries(root_id, extension, entry_state, entry_id);
CREATE INDEX indexed_entries_size ON indexed_entries(root_id, size_bytes DESC, entry_state, entry_id);
CREATE INDEX indexed_entries_modified ON indexed_entries(root_id, modified_at_ns DESC, entry_state, entry_id);
CREATE INDEX indexed_entries_created ON indexed_entries(root_id, created_at_ns DESC, entry_state, entry_id);
CREATE INDEX indexed_entries_path_key ON indexed_entries(path_key, root_id);
CREATE INDEX indexed_entries_identity ON indexed_entries(root_id, volume_id, file_id, entry_state)
    WHERE volume_id IS NOT NULL AND file_id IS NOT NULL;
CREATE INDEX indexed_entries_last_seen ON indexed_entries(root_id, last_seen_scan_id, entry_state);
CREATE INDEX indexed_entries_global_name ON indexed_entries(entry_state, name COLLATE NOCASE, root_id, entry_id);
CREATE INDEX indexed_entries_global_extension ON indexed_entries(extension, entry_state, root_id, entry_id);
CREATE INDEX indexed_entries_global_size ON indexed_entries(entry_state, size_bytes DESC, root_id, entry_id);
CREATE INDEX indexed_entries_global_modified ON indexed_entries(entry_state, modified_at_ns DESC, root_id, entry_id);

CREATE VIRTUAL TABLE indexed_entries_fts USING fts5(
    name,
    relative_path,
    content='indexed_entries',
    content_rowid='entry_id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER indexed_entries_ai AFTER INSERT ON indexed_entries BEGIN
    INSERT INTO indexed_entries_fts(rowid, name, relative_path)
    VALUES (new.entry_id, new.name, new.relative_path);
END;
CREATE TRIGGER indexed_entries_ad AFTER DELETE ON indexed_entries BEGIN
    INSERT INTO indexed_entries_fts(indexed_entries_fts, rowid, name, relative_path)
    VALUES ('delete', old.entry_id, old.name, old.relative_path);
END;
CREATE TRIGGER indexed_entries_au AFTER UPDATE OF name, relative_path ON indexed_entries BEGIN
    INSERT INTO indexed_entries_fts(indexed_entries_fts, rowid, name, relative_path)
    VALUES ('delete', old.entry_id, old.name, old.relative_path);
    INSERT INTO indexed_entries_fts(rowid, name, relative_path)
    VALUES (new.entry_id, new.name, new.relative_path);
END;
"#;

const MILESTONE_4_SCHEMA: &str = r#"
CREATE TABLE duplicate_analysis_runs (
    analysis_id INTEGER PRIMARY KEY AUTOINCREMENT,
    root_ids_json TEXT NOT NULL,
    coverage_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('running', 'completed', 'cancelled', 'failed', 'incomplete')),
    started_at_unix INTEGER NOT NULL DEFAULT (unixepoch()),
    finished_at_unix INTEGER,
    candidates_total INTEGER NOT NULL DEFAULT 0,
    candidates_processed INTEGER NOT NULL DEFAULT 0,
    groups_found INTEGER NOT NULL DEFAULT 0,
    error_summary TEXT
);
CREATE INDEX duplicate_analysis_runs_started ON duplicate_analysis_runs(started_at_unix DESC, analysis_id DESC);
CREATE UNIQUE INDEX duplicate_analysis_one_running ON duplicate_analysis_runs(state) WHERE state = 'running';

CREATE TABLE duplicate_hash_cache (
    entry_id INTEGER PRIMARY KEY REFERENCES indexed_entries(entry_id) ON DELETE CASCADE,
    root_id INTEGER NOT NULL,
    path_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    modified_at_ns INTEGER,
    volume_id TEXT,
    file_id BLOB,
    partial_hash BLOB NOT NULL,
    full_hash BLOB,
    hash_version INTEGER NOT NULL,
    hashed_at_unix INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX duplicate_hash_partial ON duplicate_hash_cache(hash_version, size_bytes, partial_hash, entry_id);
CREATE INDEX duplicate_hash_full ON duplicate_hash_cache(hash_version, size_bytes, full_hash, entry_id);

CREATE TRIGGER duplicate_hash_invalidate AFTER UPDATE OF root_id, path_key, size_bytes, modified_at_ns, volume_id, file_id, entry_state ON indexed_entries
WHEN old.root_id != new.root_id OR old.path_key != new.path_key OR old.size_bytes IS NOT new.size_bytes
  OR old.modified_at_ns IS NOT new.modified_at_ns OR old.volume_id IS NOT new.volume_id
  OR old.file_id IS NOT new.file_id OR old.entry_state != new.entry_state
BEGIN DELETE FROM duplicate_hash_cache WHERE entry_id = new.entry_id; END;

CREATE TABLE duplicate_staging_groups (
    analysis_id INTEGER NOT NULL REFERENCES duplicate_analysis_runs(analysis_id) ON DELETE CASCADE,
    group_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    savings_bytes INTEGER NOT NULL,
    member_count INTEGER NOT NULL,
    PRIMARY KEY (analysis_id, group_key)
);
CREATE TABLE duplicate_staging_members (
    analysis_id INTEGER NOT NULL,
    group_key TEXT NOT NULL,
    entry_id INTEGER NOT NULL REFERENCES indexed_entries(entry_id) ON DELETE CASCADE,
    root_id INTEGER NOT NULL,
    path_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    modified_at_ns INTEGER,
    volume_id TEXT,
    file_id BLOB,
    PRIMARY KEY (analysis_id, group_key, entry_id),
    FOREIGN KEY (analysis_id, group_key) REFERENCES duplicate_staging_groups(analysis_id, group_key) ON DELETE CASCADE
);
CREATE INDEX duplicate_staging_analysis ON duplicate_staging_members(analysis_id, group_key, entry_id);

CREATE TABLE duplicate_result_groups (
    group_id INTEGER PRIMARY KEY AUTOINCREMENT,
    analysis_id INTEGER NOT NULL REFERENCES duplicate_analysis_runs(analysis_id) ON DELETE CASCADE,
    group_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    savings_bytes INTEGER NOT NULL,
    member_count INTEGER NOT NULL,
    UNIQUE (analysis_id, group_key)
);
CREATE INDEX duplicate_result_groups_page ON duplicate_result_groups(analysis_id, savings_bytes DESC, group_id);
CREATE TABLE duplicate_result_members (
    group_id INTEGER NOT NULL REFERENCES duplicate_result_groups(group_id) ON DELETE CASCADE,
    entry_id INTEGER NOT NULL REFERENCES indexed_entries(entry_id) ON DELETE CASCADE,
    root_id INTEGER NOT NULL,
    path_key TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    modified_at_ns INTEGER,
    volume_id TEXT,
    file_id BLOB,
    PRIMARY KEY (group_id, entry_id)
);
CREATE INDEX duplicate_result_members_entry ON duplicate_result_members(entry_id, group_id);
"#;

const MILESTONE_4_DIRECTORY_USAGE_SCHEMA: &str = r#"
CREATE TABLE directory_usage_state (
    root_id INTEGER PRIMARY KEY REFERENCES selected_roots(root_id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK(state IN ('dirty','ready')),
    source_scan_id INTEGER REFERENCES scan_runs(scan_id) ON DELETE SET NULL,
    updated_at_unix INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE directory_usage (
    root_id INTEGER NOT NULL REFERENCES selected_roots(root_id) ON DELETE CASCADE,
    path_key TEXT NOT NULL,
    total_bytes INTEGER NOT NULL CHECK(total_bytes >= 0),
    file_count INTEGER NOT NULL CHECK(file_count >= 0),
    PRIMARY KEY(root_id,path_key)
);
CREATE INDEX directory_usage_largest ON directory_usage(root_id,total_bytes DESC,path_key);
"#;

pub fn migrate(connection: &mut Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at_unix INTEGER NOT NULL
            );",
        )
        .map_err(|_| "Atlas could not prepare its local database.".to_string())?;

    let current_version: u32 = connection
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "Atlas could not read its local database version.".to_string())?;

    if current_version < 1 {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "Atlas could not update its local database.".to_string())?;
        transaction
            .execute_batch(
                "CREATE TABLE app_settings (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL,
                    updated_at_unix INTEGER NOT NULL DEFAULT (unixepoch())
                );
                INSERT INTO schema_migrations (version, applied_at_unix)
                VALUES (1, unixepoch());",
            )
            .map_err(|_| "Atlas could not create its initial database schema.".to_string())?;
        transaction
            .commit()
            .map_err(|_| "Atlas could not save its initial database schema.".to_string())?;
    }

    if current_version < 2 {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "Atlas could not update its local database.".to_string())?;
        transaction
            .execute_batch(MILESTONE_2_SCHEMA)
            .map_err(|error| {
                format!("Atlas could not create the filesystem index schema: {error}")
            })?;
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, applied_at_unix) VALUES (2, unixepoch())",
                [],
            )
            .map_err(|_| {
                "Atlas could not record the filesystem index schema version.".to_string()
            })?;
        transaction
            .commit()
            .map_err(|_| "Atlas could not save the filesystem index schema.".to_string())?;
    }

    if current_version < 3 {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "Atlas could not update its local database.".to_string())?;
        transaction
            .execute_batch("CREATE INDEX indexed_entries_root_relative ON indexed_entries(root_id, relative_path, entry_state, entry_kind);")
            .map_err(|_| "Atlas could not prepare efficient storage summaries.".to_string())?;
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, applied_at_unix) VALUES (3, unixepoch())",
                [],
            )
            .map_err(|_| {
                "Atlas could not record the storage summary schema version.".to_string()
            })?;
        transaction
            .commit()
            .map_err(|_| "Atlas could not save the storage summary schema.".to_string())?;
    }

    if current_version < 4 {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "Atlas could not update its local database.".to_string())?;
        transaction
            .execute_batch(MILESTONE_4_SCHEMA)
            .map_err(|error| format!("Atlas could not prepare storage intelligence: {error}"))?;
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, applied_at_unix) VALUES (4, unixepoch())",
                [],
            )
            .map_err(|_| {
                "Atlas could not record the storage intelligence schema version.".to_string()
            })?;
        transaction
            .commit()
            .map_err(|_| "Atlas could not save the storage intelligence schema.".to_string())?;
    }

    if current_version < 5 {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "Atlas could not update its local database.".to_string())?;
        transaction
            .execute_batch(MILESTONE_4_DIRECTORY_USAGE_SCHEMA)
            .map_err(|error| {
                format!("Atlas could not prepare the directory summary index: {error}")
            })?;
        transaction
            .execute(
                "INSERT INTO schema_migrations (version, applied_at_unix) VALUES (5, unixepoch())",
                [],
            )
            .map_err(|_| {
                "Atlas could not record the directory summary index version.".to_string()
            })?;
        transaction
            .commit()
            .map_err(|_| "Atlas could not save the directory summary index schema.".to_string())?;
    }

    Ok(())
}

/// Closes scan records left running by a process crash without reconciling or deleting entries.
pub fn recover_interrupted_scans(connection: &rusqlite::Connection) -> rusqlite::Result<u64> {
    let recovered = connection.execute(
        "UPDATE scan_runs SET state = 'partial', finished_at_unix = unixepoch(), coverage_complete = 0,
            error_summary = COALESCE(error_summary, 'Application stopped before this scan completed; indexed entries were preserved.')
         WHERE state = 'running'",
        [],
    )?;
    Ok(recovered as u64)
}

pub fn recover_interrupted_duplicate_analyses(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<u64> {
    let transaction = connection.unchecked_transaction()?;
    let recovered = transaction.execute(
        "UPDATE duplicate_analysis_runs SET state = 'incomplete', finished_at_unix = unixepoch(),
         error_summary = COALESCE(error_summary, 'Application stopped before analysis completed; verified hash cache entries were preserved.')
         WHERE state = 'running'",
        [],
    )?;
    transaction.execute("DELETE FROM duplicate_staging_groups WHERE analysis_id IN (SELECT analysis_id FROM duplicate_analysis_runs WHERE state = 'incomplete')", [])?;
    transaction.commit()?;
    Ok(recovered as u64)
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{migrate, recover_interrupted_duplicate_analyses};

    #[test]
    fn migration_creates_filesystem_schema_and_fts5() {
        let mut connection = Connection::open_in_memory().expect("in-memory database opens");
        migrate(&mut connection).expect("migrations apply");

        let version: u32 = connection
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .expect("schema version is readable");
        assert_eq!(version, 5);

        connection
            .execute(
                "INSERT INTO indexed_entries_fts(indexed_entries_fts) VALUES ('integrity-check')",
                [],
            )
            .expect("FTS5 index is available");

        let default_content_setting: i64 = connection
            .query_row(
                "INSERT INTO selected_roots (canonical_path, path_key) VALUES ('C:/fixture', 'c:/fixture') RETURNING content_index_enabled",
                [],
                |row| row.get(0),
            )
            .expect("root defaults can be read");
        assert_eq!(default_content_setting, 0);
    }

    #[test]
    fn interrupted_duplicate_run_becomes_incomplete_and_discards_provisional_groups() {
        let mut connection = Connection::open_in_memory().expect("in-memory database opens");
        migrate(&mut connection).expect("schema migrations apply");
        connection.execute("INSERT INTO duplicate_analysis_runs(root_ids_json,coverage_json,state) VALUES ('[]','[]','running')", []).unwrap();
        let analysis_id = connection.last_insert_rowid();
        connection.execute("INSERT INTO duplicate_staging_groups(analysis_id,group_key,size_bytes,savings_bytes,member_count) VALUES (?1,'staged',10,10,2)", [analysis_id]).unwrap();

        recover_interrupted_duplicate_analyses(&connection).expect("interrupted run is recovered");

        let state: String = connection
            .query_row(
                "SELECT state FROM duplicate_analysis_runs WHERE analysis_id=?1",
                [analysis_id],
                |row| row.get(0),
            )
            .unwrap();
        let staging: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM duplicate_staging_groups WHERE analysis_id=?1",
                [analysis_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(state, "incomplete");
        assert_eq!(staging, 0);
    }
}
