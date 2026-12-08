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

Milestone 3 (Core Interface) is complete; its plan and delivery notes are in [MILESTONE_3_PLAN.md](MILESTONE_3_PLAN.md). Milestone 4 (Storage Intelligence) is planned in [MILESTONE_4_PLAN.md](MILESTONE_4_PLAN.md); implementation has not started.

## Milestone 2 execution notes

- Approved additions: incremental rescans (new, modified, unchanged, moved/renamed, missing), directory entries, crash-safe stale reconciliation, and million-entry scalability using batches and bounded pagination.
- Stage 1 (schema/repository) is implemented: migration 2 adds selected roots, exclusions, scan runs, directory/file metadata, Windows identity fields, FTS5 name/path storage, per-root content-index preference (off by default), and indexes for hierarchy, type, size, timestamps, paths, identities, and scan coverage.
- Repository batches distinguish new, modified, unchanged, and identity-matched moved entries. A complete scan alone can mark unseen entries missing; startup closes abandoned runs as partial and preserves all prior entries.
- Explorer child reads use stable keyset pages capped at 500 entries. Frontend search and scanning are not wired yet.
- Stage 1 verification: `cargo test --lib` passed (6 tests) using in-memory SQLite fixtures; `cargo check` passed. No filesystem scan was run.
- Stage 2 is implemented: native Windows folder selection, canonical path validation, overlapping-root rejection, strict descendant exclusions, root removal, and a settings UI for roots/exclusions and the independent per-root content-index preference.
- Root removal deletes Atlas metadata only; it never modifies disk files. Adding roots does not start scanning. Content extraction remains unavailable even when its stored preference is enabled.
- Stage 2 verification: `cargo test --lib` passed (10 tests), including generated temporary directory and dummy-file scope tests; `cargo check` and `npm run build` passed.
- Stage 3 is implemented: explicit per-root scans run on a blocking background worker, report batched progress events, and can be cancelled. Directory and file metadata are indexed; content is never read.
- Windows identity uses a read-attributes-only handle with `FILE_ID_INFO` (volume serial plus 128-bit file ID). If the volume/provider does not supply identity, scans fall back to path and metadata.
- Rescans compare metadata, detect identity-matched moves/renames, and update unchanged rows without rewriting metadata/FTS columns. Only a complete traversal reconciles unseen entries as missing; exclusions are omitted by policy, while inaccessible or reparse entries make coverage partial.
- Stage 3 verification: `cargo test --lib` passed (13 tests) using generated temporary directories and dummy files plus in-memory SQLite; includes new/modified/unchanged/moved/missing, cancellation, exclusions, and a 1,100-file batch fixture. `cargo check` and `npm run build` passed.
- Stage 4 is implemented: a single FTS5 and metadata query spans active selected roots, returns per-root coverage, supports extension/kind/size/time filters and stable keyset pagination, and clamps result batches to 100. Name relevance orders exact filename matches, then filename prefixes, then other filename/path token matches.
- The search UI requests one page at a time and never loads the index into React state. Search coverage calls out never-scanned and partial roots. Content search remains unavailable.
- Stage 4 verification: `cargo test --lib` passed (15 tests) with in-memory SQLite and disposable temporary scanner fixtures; `cargo check` and `npm run build` passed. Tests include multi-root FTS, relevance ordering, partial/unscanned coverage, filters, and stable keyset pages.
- Stage 5 UI integration is implemented: Settings shows per-root scan status and incremental counts, subscribes to progress events, supports explicit start/cancel, and Search displays coverage states. Neither adding a root nor launching Atlas starts a scan.
- Stage 5 verification: `cargo test --lib` passed (17 tests), `cargo check` passed, and `npm run build` passed. A startup test initializes schema version 2 in a disposable temporary directory, checks SQLite integrity, confirms the roots table is empty, and cleans up through an RAII guard. A 12,000-entry in-memory synthetic index confirms SQLite uses the global extension and directory-parent indexes for bounded queries.
- Runtime verification completed on 2026-12-01: after the previous Atlas process exited and its stale Vite child was cleared, `npm run tauri dev` launched the updated app. The existing database migrated from schema version 1 to 2; `PRAGMA quick_check` returned `ok`, and journal mode is WAL.
- Live UI verification used only the disposable workspace fixture `.atlas-ui-verification` containing 3,000 zero-byte dummy files. Settings rendered root management, scan/cancel controls, and live progress; the completed test scan reported 3,000 files, 3,001 new entries including the directory, and 0 skipped. Global Search rendered coverage and returned `sample-report-00000.txt` from that fixture. No personal folders or drives were added or scanned.
- The verification fixture root and its 3,001 indexed metadata rows are still present in the migrated database pending user confirmation to remove the root through Atlas's local delete confirmation. The dummy files remain intact; no personal files were changed.

## Milestone 2 status

Milestone 2 (Filesystem Engine) is complete and verified. It passed 17 Rust library tests, `cargo check`, the frontend production build, a Windows Tauri dev launch, migration of the existing database from schema version 1 to 2, and `PRAGMA quick_check`. Live Settings, scan progress, and global Search were checked using only the disposable 3,000-file fixture described above. No personal locations were added or scanned.

The completed implementation includes root/exclusion management; incremental, cancellable metadata scanning with Windows identity capture; directory indexing; crash-safe missing-entry reconciliation; per-root content-index preference state; and global FTS5/metadata search with coverage and keyset pagination. Content extraction and file operations remain out of scope.

## Milestone 3 execution notes

- Added schema migration 3 with a root/relative-path index to support indexed subtree reads without a materialized aggregate cache.
- Added bounded dashboard, directory-page, and treemap read models and exposed them through read-only Tauri commands. Dashboard totals include only present file entries; directory metadata is not double-counted.
- The treemap groups descendant file bytes under immediate directories and returns direct files individually, colored by type without synthetic type tiles. It returns the top 24 entries plus an exact `More entries` remainder; all aggregation stays in SQLite. An `ANALYZE`-backed 12,000-file fixture verifies the subtree path index and bounded response.
- Explorer uses 100-entry keyset pages, optional extension filtering, breadcrumb navigation, directory-only navigation, metadata-only file rows, and explicit partial/never-scanned states. It never accumulates the full index in frontend memory.
- Dashboard statistics and location status are live. Global search can open a match's parent in Explorer and highlight that result. The zero-byte fixture route opens Explorer without drawing non-existent area.
- Frontend layout tests run with Node's built-in test runner and cover weight-proportional area conservation and zero/invalid inputs; no new dependency was added.
- Follow-up regression fix: direct file entries are now individual tiles (file type controls color only); clicking a file opens its containing Explorer folder and highlights that exact path. A temporary SQLite fixture matching `assets/`, `pack.mcmeta`, and `pack.png` asserts no `Images` tile is emitted.
- Verification on 2026-12-02: `cargo test --lib` passed 20 tests (including 12,000 indexed entries), `cargo check` passed, `npm run test:ui` passed 2 tests, and `npm run build` passed. The running Windows Tauri app displayed the live dashboard, Explorer pages, and global Search; a search result opened in Explorer. The app's existing disposable `.atlas-ui-verification` root was viewed only; no scan was started and no personal folders or drives were scanned.
- The optimized Windows Tauri executable built successfully with `npm run tauri build -- --no-bundle`. The default MSI bundling step could not download WiX because outbound network access is blocked; installer packaging was not verified.

## Milestone 4 — Storage Intelligence

- Migration 4 adds persisted duplicate-analysis attempts, per-analysis staging, atomically published groups, and a SHA-256 hash cache. Cache entries are usable only while indexed path, size, modified time, volume ID, and file ID match. Scanner metadata changes invalidate the cache. Startup turns abandoned runs into `incomplete` and removes their provisional groups while preserving validated hashes.
- Migration 5 adds `directory_usage` and per-root `directory_usage_state`. A scan marks the cache dirty; a fully completed scan rebuilds all directory sums and file counts in the same transaction as missing-entry reconciliation. Partial, cancelled, running, or interrupted scans use the live recursive query, so retained entries are not lost and stale cache values are not shown. Existing roots are lazily summarized when first queried outside a scan.
- Added bounded repository commands for largest files and recursive folders, older files, and verified empty folders. Folder results use keyset pagination; all returned lists clamp their page sizes. Empty-folder queries require a latest completed scan with complete coverage. File and folder thresholds are adjustable in the Intelligence view (defaults: 1 GiB, 10 GiB, 100 MiB plus 12 months for older-file review). Root scope applies to file/folder/empty-folder lists; duplicate analysis intentionally spans all active selected roots.
- Added user-started exact duplicate analysis only. One background worker uses at most a 1 MiB full-hash buffer and 64 KiB partial/compare buffers. Candidates are grouped by size, then partial SHA-256, full SHA-256, and chunked byte comparison. Hashes are stored only after pre/post filesystem validation and DB snapshot validation. Cancellation/failed/incomplete attempts discard partial groups; valid cache entries remain reusable. Results preserve a separate last-completed timestamp and mark entries stale after identity/metadata changes.
- Replaced the Intelligence placeholder with paged Large files, Largest folders, Older files, Exact duplicates, Empty folders, and Recommendations views. Results navigate to the existing Explorer with files highlighted. Scan completion refreshes result data and surfaces partial index coverage. Recommendations are factual review prompts and never claim old/large items are unwanted or report empty-folder savings.
- Directory-query baseline, five warm runs on a shallow in-memory synthetic fixture: p95 494 ms at 100k and 5,343 ms at 1m rows. With the materialized summary: 14 ms at 100k and 364 ms at 1m. The in-memory 5m fixture was stopped at 2.2 GiB process memory; deep-tree and 5m measurements are not verified. The benchmark harness remains opt-in/ignored and can be bounded with `ATLAS_DIRECTORY_BENCHMARK_MAX_ROWS`.
- Verification on 2026-12-07: `cargo test --lib` passed 28 tests (1 benchmark ignored); `cargo check` passed; `npm run test:ui` passed 7 tests; `npm run build` passed. `npm run tauri dev` compiled and launched `atlas.exe` with a disposable WebView2 profile. The temporary-database startup test verified schema version 5 and SQLite `PRAGMA quick_check = ok`. The native computer-use host was unavailable, so direct window inspection was not completed. Filesystem tests used only generated temporary directories and dummy files; no personal roots were scanned.

## Milestone 5 — AI Integration

- Implemented a provider-neutral chat contract in `src-tauri/src/ai/provider.rs` and a standard-library HTTP Ollama adapter in `src-tauri/src/ai/ollama.rs`. Requests are sent only to `127.0.0.1:11434`; non-local providers and automatic model downloads are not supported. Default model is `qwen3.5:4b`.
- Assistant settings reuse `app_settings`; the initial context budget is 8,192 tokens and can be changed from 2,048 through 16,384 in the UI. Requests are bounded to 2,000 user characters, four model/tool rounds, eight calls, 12 KB combined tool output (8 KB per call), a 2 MiB HTTP response, a 120-second response timeout, and a 700-token model response cap.
- Added a fixed Rust read-tool registry for indexed search, entry metadata, bounded directory inspection, indexed storage summaries, project-marker/source grouping, latest completed duplicate results, and read-only organization proposals. Search and results are paged/capped; coverage accompanies relevant evidence. AI tools never initiate duplicate hashing or call file-operation commands.
- Organization proposals use indexed file extensions to suggest categories and exact source/destination paths. They report collisions visible in the index and explicitly say live destination state is unverified. The Assistant UI allows edits/exclusions for review only; it has no approve/execute controls. No file-operation executor, operation journal, approval digest, or recovery code was added.
- Implemented the near-black Assistant workspace with local Ollama/model status, configurable model/context, cancellation, evidence cards, Explorer navigation, coverage states, and editable non-executable proposal rows. Assistant turns remain in memory only. Activity remains a placeholder.
- Rust test suite: 36 passed, 0 failed, 1 existing scale benchmark ignored. `cargo check`, `npm.cmd run build`, and `npm.cmd run test:ui` (10 passed) succeeded. The test suite includes a fake-provider end-to-end tool round trip and proposal no-side-effect fixture. No dependency or schema migration was added.
- Tauri dev compiled and launched using an isolated WebView2 data override. Native visual inspection was unavailable because the Windows computer-use helper could not initialize. Ollama was not available in the execution environment (`ollama` not on PATH; no listener on port 11434), so live `qwen3.5:4b` capability/inference remains unverified. The app exposes an actionable unavailable state. No model was downloaded, no filesystem scan was started, and no personal roots were scanned.
- Safe file operations remain explicitly deferred. Before any file changes can be exposed, a future milestone must implement exact previews, direct explicit approval, Rust validation and immediate revalidation, protected-path/reparse-point handling, durable journaling, interruption reconciliation, truthful partial-failure reporting, and verified recovery semantics.
