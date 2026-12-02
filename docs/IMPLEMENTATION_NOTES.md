# Atlas implementation notes

This file keeps cross-milestone requirements visible while the application is built incrementally. It does not activate later features early.

## Approved foundation

- Tauri 2 with React, TypeScript, Tailwind CSS, Rust, and SQLite.
- Windows 10 compatibility is required; Windows 11 should be tested when practical.
- Users select indexed locations. Atlas does not silently add or scan a whole drive.
- Metadata indexing is the default. Content indexing is opt-in and configured independently per folder.
- Ollama is the first AI provider and runs locally. Cloud providers are deferred.
- AI initiated file changes require approval of the exact reviewed operation plan.
- Normal cleanup can move items to the Windows Recycle Bin, but cannot permanently delete them.

## Requirements to carry into later milestones

### Global search

Search must span every currently indexed root from a single query path. Use indexed name and metadata fields with SQLite FTS5 for filename search and appropriate B-tree indexes for extension/type, parent, size, timestamps, root, and identity lookups. Design query pagination and ranking for large indexes. Keep optional content search separate and filter it by the per-folder content-indexing setting. Report stale or incomplete scan coverage so global results do not imply that an unscanned location was searched.

### File identity and preview validation

Capture Windows volume identity and file ID when available, alongside size, timestamps, and canonical path. Use those identifiers to detect replacement and rename/move cases between preview and execution. Treat identifiers as filesystem-specific and fall back to conservative metadata/path validation where they are unavailable. Reopen handles and validate again immediately before an operation; never treat an indexed path alone as authorization.

### Crash-resilient operation journal

Persist an operation plan and per-item intent before touching the filesystem. Record explicit states such as `prepared`, `executing`, `succeeded`, `failed`, and `needs_reconciliation`, and update each item as it is verified. On startup, reconcile unfinished records against the captured file/volume identities and actual source/destination state. A crash between a filesystem side effect and its journal update must lead to reconciliation or a stopped operation, never an assumed success. Do not promise undo unless the journal has enough verified information to perform it safely.

### Recycle Bin compatibility

Verify the chosen Windows Shell deletion API and restoration behavior with disposable fixtures on supported local filesystems and locations, including removable media where available. Check behavior across volumes, unsupported or unavailable Recycle Bin configurations, same-name conflicts, and partial failures. Record the Shell result and verify the file's resulting state. If the filesystem or location does not support recoverable deletion, stop and explain the limitation; do not silently fall back to permanent deletion.

### Per-folder content index controls

Persist an independent content-indexing setting for each selected root/folder. Turning it off must stop future extraction and remove that location's extracted text and full-text index entries while preserving metadata. Make the removal result observable to the user and test that subsequent search no longer returns removed content.

### Safety tests

Filesystem and operation tests must use generated temporary directories, dummy files, and where possible disposable test volumes/fixtures. They must never use the user's personal folders or selected production roots. Include tests for unapproved actions, changed plans, scope expansion, path boundaries, protected roots, reparse points, collisions, changed identities, crash recovery, and Recycle Bin results.

## Milestone 1 status

- Tauri/React/TypeScript shell and navigation are scaffolded.
- Tailwind is integrated and the Atlas dark design tokens and shell styles are established.
- Rust opens a per-user SQLite database, enables WAL and foreign keys, and applies a versioned initial schema migration.
- A typed status command connects the frontend to the Rust backend.
- No folders are scanned and no file contents are read in this milestone.
- `cargo check` and the frontend production build pass with the Visual Studio developer environment and Windows SDK 10.0.22000.0 loaded.
- `npm run tauri dev` compiles and launches the Atlas process. The per-user SQLite database passes `PRAGMA quick_check`, reports WAL mode, and contains migration version 1.
- The unused opener plugin was removed from dependencies; its leftover capability permission was also removed so Tauri can generate its permission manifest.

## Next milestone

Implement user-selected roots and exclusions, Windows metadata scanning, volume/file identity capture, global filename/metadata search foundations, scan progress and cancellation, and temporary-directory scanner tests. Keep the content extractor disabled by default and make its per-folder state persistent before indexing any content.
