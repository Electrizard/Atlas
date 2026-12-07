use std::{
    ffi::c_void,
    mem::size_of,
    path::Path,
    ptr,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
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

    let mut progress = ScanProgress::default();
    let mut changes = UpsertCounts::default();
    let mut batch = Vec::with_capacity(WRITE_BATCH_SIZE);
    let mut outcome = ScanOutcome::Complete;
    let mut error_summary = None;

    for next in walker {
        if cancelled.load(Ordering::Acquire) {
            outcome = ScanOutcome::Cancelled;
            break;
        }

        let entry = match next {
            Ok(entry) => entry,
            Err(error) => {
                progress.entries_skipped += 1;
                outcome = ScanOutcome::Partial;
                if error_summary.is_none() {
                    error_summary = Some(format!("A folder or item could not be read: {error}"));
                }
                continue;
            }
        };

        let file_type = entry.file_type();
        if file_type.is_symlink() {
            progress.entries_skipped += 1;
            outcome = ScanOutcome::Partial;
            if error_summary.is_none() {
                error_summary = Some("A symbolic link or reparse point was skipped to keep scanning within the selected scope.".to_string());
            }
            continue;
        }

        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) => {
                progress.entries_skipped += 1;
                outcome = ScanOutcome::Partial;
                if error_summary.is_none() {
                    error_summary = Some(format!("An item's metadata could not be read: {error}"));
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
            }
        }

        if batch.len() >= WRITE_BATCH_SIZE {
            flush_batch(connection, scan_id, &mut batch, &mut progress, &mut changes)?;
            report(ScanProgressSnapshot {
                progress,
                changes,
                state: "running",
            });
        }
    }

    if cancelled.load(Ordering::Acquire) {
        outcome = ScanOutcome::Cancelled;
    }
    flush_batch(connection, scan_id, &mut batch, &mut progress, &mut changes)?;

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
    });

    Ok(ScanSummary {
        progress,
        changes,
        missing,
        outcome,
        error_summary,
    })
}

fn flush_batch(
    connection: &Mutex<Connection>,
    scan_id: i64,
    batch: &mut Vec<EntryMetadata>,
    progress: &mut ScanProgress,
    aggregate: &mut UpsertCounts,
) -> Result<(), String> {
    if batch.is_empty() {
        return Ok(());
    }
    let mut database = connection
        .lock()
        .map_err(|_| "Atlas's local database is temporarily unavailable.".to_string())?;
    let counts = repository::upsert_entries(&mut database, scan_id, batch)
        .map_err(|_| "Atlas could not save a batch of file metadata.".to_string())?;
    aggregate.added += counts.added;
    aggregate.modified += counts.modified;
    aggregate.unchanged += counts.unchanged;
    aggregate.moved += counts.moved;
    repository::update_scan_progress(&database, scan_id, *progress)
        .map_err(|_| "Atlas could not save scan progress.".to_string())?;
    batch.clear();
    Ok(())
}

fn entry_metadata(
    entry: &DirEntry,
    metadata: &std::fs::Metadata,
    root_path: &Path,
    is_directory: bool,
) -> Result<EntryMetadata, String> {
    let entry_path = entry.path().to_path_buf();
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
        entry.file_name().to_string_lossy().to_string()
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
    };

    use rusqlite::Connection;

    use crate::{
        migrations::migrate,
        repository::{self, ScanOutcome},
        scope::validate_selected_directory,
    };

    use super::run_scan;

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

        let connection = database.lock().unwrap();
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
