# Milestone 2 — Filesystem Engine Plan

> **Status: Complete and verified (2026-12-01).** See [implementation notes](IMPLEMENTATION_NOTES.md) for test, runtime, migration, integrity, and UI verification results.

## Goal

Build the first safe, user-scoped filesystem layer: users choose roots and exclusions, Atlas scans file metadata, records filesystem identity where available, and searches indexed names and metadata across all completed roots. Scans must report progress and coverage accurately, support cancellation, and never imply that unscanned locations were searched.

This milestone does not read file contents, perform cleanup or move/delete operations, or add AI behavior. Per-root content-indexing preference state must exist before any later content extraction is introduced; its default is off.

The scanner must also be incremental: identify new, modified, unchanged, moved/renamed, and missing entries using filesystem identity and metadata where available. Directories are indexed as entries. Missing entries are reconciled only after a fully completed traversal; interrupted or partial scans preserve existing index rows.

## Work sequence

### 1. Storage schema and repository layer

- Add a versioned SQLite migration for selected roots, exclusions, scan runs, indexed file metadata, and per-root content-index preference.
- Store canonical root paths and stable root IDs. Store file name, relative and canonical paths, parent, extension/type, size, modified/created timestamps when available, attributes, and scan/root association.
- Index directories and files in the same hierarchy so Explorer can page through real parent/child relationships.
- Store volume and file identity where available and compare identity plus metadata on rescans to distinguish new, moved, modified, and unchanged entries.
- Add B-tree indexes for root, parent, extension/type, size, timestamps, path, and identity lookups.
- Add SQLite FTS5 for filename/path-token search across all roots. Keep any future extracted-content index logically separate from metadata and leave it empty in this milestone.
- Make scan writes batched and transaction-safe. A cancelled or interrupted scan must leave an explicit run state and coverage record, not appear complete.
- Reconcile unseen entries as missing only in the same transaction that marks a complete scan finished. Startup recovery marks abandoned runs partial and never removes entries.

### 2. Root selection and scope controls

- Add Tauri commands to list, add, update, and remove selected roots and exclusions; validate paths in Rust rather than trusting frontend values.
- Make the user select folders explicitly. Do not auto-add a drive, home directory, or common folder.
- Normalize paths, detect duplicate or nested roots, show the effective scope, and prevent exclusions from silently widening it.
- Define handling for inaccessible locations and reparse points before scanning: report skips clearly and do not follow links outside the approved scope.
- Persist an independent content-indexing setting per root, default off. This milestone stores and displays the preference only; it does not extract content.

### 3. Metadata scanner and identity capture

- Enumerate only selected roots, applying exclusions and cancellation checks throughout traversal.
- Capture metadata without opening or reading file contents.
- On Windows, capture volume identity and file ID where available, alongside canonical path, size, and timestamps. Treat IDs as filesystem-scoped and unavailable IDs as normal.
- Classify inaccessible, disappearing, or changing items as skipped/changed with useful reasons; do not silently mark partial enumeration as complete.
- Persist scan start/end times, item counts, errors, cancellation state, and coverage for every root.

### 4. Global filename and metadata search

- Implement one query path over every selected, indexed root. Search FTS5 filename/path fields and combine with indexed metadata filters and sort orders.
- Support pagination and stable ordering for large indexes. Include root, file identity, size, type, and timestamps in result records for later preview/execution validation.
- Use keyset pagination for directory browsing and bounded, background database work; do not load an entire root or global index into frontend memory. Validate query plans with large synthetic indexes before calling the stage complete.
- Clearly distinguish complete, partial, paused, and never-scanned roots in search coverage. A global result must not suggest it covers unavailable or unscanned locations.
- Keep content search unavailable while extraction is disabled; do not return or imply content matches.

### 5. Progress, cancellation, and UI integration

- Add scan commands with start, progress subscription, cancellation, and final summary. Progress should include the active root, files/folders visited, indexed/skipped counts, and current run state where those values are knowable.
- Add selected-root management and scan status UI, plus global filename/metadata search in the existing shell.
- Surface partial coverage and errors without interrupting the user with a modal for every skipped file.
- Preserve the near-black visual system. Use accent color for active scans and category colors only for data visualization; keep empty states honest when no metadata exists.

### 6. Automated safety verification

- Run all filesystem tests against generated temporary directories with dummy files only. Never point tests at personal folders, configured production roots, or the user's real files.
- Cover root selection boundaries, exclusions, duplicate/nested roots, inaccessible paths, reparse-point scope, metadata correctness, cancellation, interrupted/partial coverage, identity capture/fallback, FTS5 across multiple roots, filters, pagination, and content-index preference default/persistence.
- Assert that the scanner does not read file contents and that unselected paths are never enumerated.
- Keep fixtures disposable and clean them up even when tests fail.
- Build and run on Windows 10-compatible toolchains; test on Windows 11 where practical. Document platform-specific skips and SDK/runtime assumptions.

## Acceptance criteria

- Users can explicitly add and remove selected roots and exclusions; a whole drive is never included without a deliberate selection.
- Metadata scanning is cancellable, reports per-root coverage and partial failures, and writes no extracted content.
- Rescans distinguish new, modified, unchanged, moved/renamed, and missing entries; incomplete scans never mark unseen entries missing.
- Directories and files are both indexed, with parent-child queries that return bounded pages.
- Volume and file IDs are persisted where Windows supplies them, with conservative fallback fields when they are unavailable.
- One search query spans all indexed roots, supports indexed name/metadata filters and pagination, and accurately reports incomplete coverage.
- Per-root content indexing is stored and off by default; no content is extracted in this milestone.
- Automated tests use temporary dummy fixtures only and cover scope safety, cancellation, identity, and global search behavior.
- Frontend production build, Rust checks, application launch, database migrations, and the temporary-directory test suite pass on the available Windows 10-compatible environment.

## Out of scope

- Content extraction or content search.
- Duplicate analysis, storage recommendations, or AI assistance.
- File moves, cleanup, Recycle Bin integration, undo, or operation journaling.
- Any indexing or test run against personal files without explicit folder selection.

## Approved additions

- Incremental rescans that minimize metadata writes while detecting new, modified, unchanged, moved/renamed, and missing entries.
- Stale-data reconciliation that reflects external filesystem changes without deleting valid rows after partial or interrupted scans.
- Directory entries for the future Explorer hierarchy.
- Scalability for potentially millions of entries using bounded batches, indexed queries, keyset pagination, and background scanning; the frontend must not hold the full index.
