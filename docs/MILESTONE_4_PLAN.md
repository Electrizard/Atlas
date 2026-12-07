# Milestone 4 - Storage Intelligence Plan

**Status: Implemented; core verification completed on 2026-12-07.**

## Goal

Make Atlas useful for understanding indexed storage through bounded, explainable views of large files and folders, exact duplicates, older files, empty directories, and storage recommendations. Use selected roots and indexed metadata by default. Duplicate analysis is the only planned feature that reads file bytes, and it runs only when the user starts it. No AI or destructive file operations are included.

## Existing foundation to reuse

- SQLite stores present and missing file/directory metadata, canonical and relative paths, extension, size, timestamps, root, parent, and Windows file/volume identity where available.
- Existing indexes support size, modified/created times, hierarchy, identity, and root-relative queries. Global search already supports metadata filters, largest/recent sorting, coverage, and keyset pagination.
- The dashboard exposes the largest file and selected roots. Explorer provides bounded pages, metadata, and navigation/highlighting. The Intelligence navigation entry and near-black design system already exist; Intelligence is currently a placeholder.
- Scanning is incremental and metadata-only. It does not read contents by default.

## Implementation stages

### 1. Bounded repository read models and schema

- Reuse global search for paged large-file and older-file results, adding only missing filters or response fields.
- Add bounded, stable queries for largest directories and empty directories. Define an empty directory as a present indexed directory with no present direct children; do not infer emptiness from file counts alone.
- Directory totals sum present file sizes beneath each directory; never sum directory metadata sizes. Benchmark indexed recursive queries before adding a materialized `directory_usage` table.
- Directory query benchmark: create synthetic indexes with 100,000, 1,000,000, and 5,000,000 entries, including shallow and deeply nested trees. On the documented reference machine, measure five warm-cache runs per size and report p95 latency. Targets for one top-50 page are <=150 ms at 100k, <=500 ms at 1m, and <=1,500 ms at 5m. Add `directory_usage` only if the 1m or 5m target is exceeded in at least three of five runs and query-plan/index improvements do not resolve it.
- Implementation decision: baseline measurements exceeded the 100k and 1m targets, so migration 5 adds `directory_usage` and per-root `directory_usage_state`. Atlas marks a root dirty when scanning begins and rebuilds that root's summary inside the same transaction that reconciles a complete scan. During running, partial, cancelled, or interrupted scans, it uses a live recursive query over the retained index. Existing roots are lazily summarized when first requested if no scan is active. Root removal cascades summary rows.
- Add an optional, versioned hash cache only if it avoids repeated reads in the duplicate workflow. Key each completed hash by entry and the validated identity/metadata snapshot. Never update a cache row with a partial digest; invalidate it when the snapshot changes.

### 2. Large files/folders, older files, and empty folders

- Build paged lists with size, location, type, modified/created date where available, and root coverage. Allow sorting and filters for size, age, extension, and root. Use initial defaults of >=1 GiB for large files, >=10 GiB for large directories, and not modified for >=12 months for older files.
- Make thresholds adjustable with simple controls on the Intelligence view (presets plus a custom value where useful); do not add a separate settings area. Show units and date meaning directly beside each control. Defaults are >=1 GiB for large files, >=10 GiB for large directories, and >=12 months for age. Older-file recommendations use a >=100 MiB and >=12-month default, clearly presented as a review threshold, not proof the file is unwanted.
- Reuse Explorer navigation to open a file's parent and highlight the file, or open a directory directly.
- Describe older files factually ("not modified since …"). Missing timestamps remain unknown; age alone never labels a file unnecessary.
- Only identify empty directories within sufficiently complete scan coverage. Partial or never-scanned roots must show coverage limitations rather than imply the directory is actually empty.

### 3. User-started exact duplicate analysis

- First query present files in selected, indexed roots grouped by size; skip sizes with fewer than two candidates. Refine candidates with partial hashes, then compute full hashes in bounded streaming buffers. Byte-compare full-hash matches in chunks before reporting exact duplicates.
- Run this only after the user starts analysis; do not hash during ordinary scans or enable content indexing. Validate file identity and size/timestamps before and after reads; mark changed or inaccessible candidates and never report them as verified duplicates.
- Limit work to one background file reader/hash worker, a fixed 1 MiB full-hash buffer, 64 KiB partial-hash and byte-comparison buffers, and bounded 64-entry candidate pages. Check cancellation between chunks, pages, and stages. This stays below the two-reader ceiling and caps application-managed hash memory at about 1.2 MiB plus small overhead. Keep these conservative defaults fixed for the first release; expose tuning only if profiling shows a user need. A blocked operating-system/network read may delay cancellation until that read returns, but must not block the UI.
- Persist analysis attempts with scope, start/finish time, status (`running`, `completed`, `cancelled`, `failed`, `incomplete`), progress counts, and the coverage snapshot. On startup, mark abandoned `running` attempts `incomplete`.
- Persist each fully computed hash only after before/after validation, in a small transaction. Cancellation or failure preserves these valid cache entries but discards provisional groups. Publish duplicate groups atomically only when the whole requested scope finishes successfully. A cancelled/failed/incomplete run shows its status and progress, never partial groups as complete. Keep the last completed result visibly timestamped; do not mix it with a newer incomplete attempt.
- Resume by restarting candidate enumeration and reusing only cached hashes whose identity/metadata snapshot still matches; do not persist a fragile traversal cursor. Changed candidates are rehashed, and provisional comparison state is discarded. This makes resume safe while keeping the schema and recovery model small.
- Show duplicate groups, paths, file sizes, analysis time, and potential savings (`size x (copies - 1)`). Results are informational; Atlas never automatically deletes or modifies duplicates.

### 4. Explainable recommendations and Intelligence UI

- Replace the Intelligence placeholder with cohesive sections for large files/folders, older files, duplicates, empty folders, and recommendations. Reuse Explorer targets, existing result rows, loading/error states, pagination, and design tokens.
- Generate recommendations from explicit rules over indexed data: verified duplicate savings, user-visible age/size thresholds, large items, and empty folders. Show the evidence, scope, threshold, and bytes involved. Empty folders claim no storage savings; old files are review candidates, not presumed waste.
- Give duplicate results an analysis timestamp and the exact entry identity/size/time snapshot used for each member. On each display, compare those snapshots with current indexed rows; if a member is now missing, replaced, or has changed metadata/identity, mark the group stale and require reanalysis before describing it as currently verified. Display results as verified as of their analysis time and last known scan; an unscanned external change cannot be detected until Atlas scans that selected root again.
- Large-file, older-file, empty-folder, and recommendation views should be derived from current indexed data rather than persisted as snapshots. Refresh after scan completion or root changes, and label results with each root's last scan/coverage. While a scan is running or coverage is incomplete, disclose that results reflect the current partial index. Do not imply freshness beyond the indexed data.
- Keep all result queries bounded and keep only the current page and summary data in React state. Do not add arbitrary command execution, automatic cleanup, overwrite, or deletion.

### 5. Verification and documentation

- Use disposable temporary directories and dummy files only. Cover exact duplicates, same-size different content, chunked large-file hashing, zero-byte files, changed/replaced files during analysis, cache invalidation, cancellation at each stage, process interruption, restart/resume, incomplete coverage, size/age filters, empty/non-empty directories, paging, stale group detection, and recommendation explanations.
- Assert that cancelled/failed attempts never publish partial groups, while already validated cache rows survive. Assert interrupted hash writes cannot leave cache entries marked complete.
- Use synthetic SQLite indexes at 100k, 1m, and 5m entries to check query plans, p95 directory-query targets, and bounded response sizes. Verify directory totals after add/modify/move/missing transitions and confirm totals never double-count directories. Record benchmark hardware and warm/cold conditions.
- Run Rust tests/checks, UI tests, frontend production build, schema migration/integrity checks, and a Windows 10-compatible Tauri launch; test Windows 11 where practical. Never scan personal folders or drives during tests.
- Update README and implementation notes with shipped behavior and verification results after implementation.

## Acceptance criteria

- Users can inspect paged, correctly sized large-file and directory results and navigate to them in Explorer.
- Duplicate groups are verified by streamed content comparison, include explainable savings and analysis time, and never trigger file changes.
- Cancelled, failed, and interrupted analyses are clearly distinct from completed analyses; none presents partial groups as complete, and safe cached hashes can be reused on restart.
- Hashing has bounded readers, buffers, and queued work; ordinary scanning and browsing do not read file contents.
- Older-file results are filterable, thresholds are adjustable and understandable, and age is never treated as proof that a file is unnecessary.
- Empty-directory results distinguish true empty folders from folders with indexed children and show coverage limits.
- Recommendations cite the indexed facts, thresholds, freshness, and calculations that produced them.
- Stale duplicate results are marked and require reanalysis when indexed member identity or metadata changes.
- Queries and rendering remain bounded; tests use disposable fixtures only.

## Out of scope

- AI assistance, content extraction/search, automatic deletion or cleanup, moves/overwrites, Recycle Bin integration, and arbitrary shell commands.

## Delivery verification

- Migration 4 adds duplicate-analysis attempts, atomic staging/published groups, and a SHA-256 cache keyed by the validated path/size/time/volume/file identity snapshot. Migration 5 adds the per-root `directory_usage` cache and dirty/ready state.
- Duplicate hashing runs one worker off the UI thread with streaming buffers. Tests use temporary fixtures containing 3 MiB identical files, same-size different content, and zero-byte files; they cover cache reuse, cancellation, interrupted-run recovery, stale snapshots, and cache invalidation.
- Directory benchmarks used a synthetic, shallow in-memory SQLite index and five warm reads. Before caching, p95 was 494 ms at 100k entries and 5,343 ms at 1m. After caching, p95 was 14 ms at 100k and 364 ms at 1m. Both measured targets pass. The 5m fixture was stopped when fixture generation reached 2.2 GiB process memory; the 5m target and deep-tree benchmark remain unverified on this machine.
- Rust library suite: 28 passed, 1 explicit scale benchmark ignored. `cargo check`, UI tests (7 passed), and frontend production build passed. Tauri dev compiled and launched successfully using a disposable WebView2 profile. The startup test verifies schema version 5 and `PRAGMA quick_check` returns `ok`.
- Native visual inspection was unavailable because the computer-use host did not connect. No filesystem scan ran against personal locations; all filesystem fixtures were generated temporary directories.
