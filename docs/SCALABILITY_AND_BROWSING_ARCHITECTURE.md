# Large Filesystem Scalability and Unified Browsing

This technical initiative improves browsing responsiveness for large indexed roots. It does not create or renumber a roadmap milestone.

## Current data path and measured bottleneck

Atlas remains a local-first Tauri/React application. Rust owns selected-root validation and indexed metadata queries in `src-tauri/src/repository.rs`; SQLite stores `indexed_entries`, parent/path indexes, FTS, and the `directory_usage` recursive aggregate cache. Explorer calls `get_directory_page` and receives one stable keyset page (100 rows from the UI). Storage Map calls `get_treemap_summary` and returns a bounded top-item set plus an exact remainder. Both are rooted in the same selected-root index and are validated by the Tauri commands in `src-tauri/src/lib.rs`.

Before this change, Explorer already bounded IPC, but each Storage Map navigation scanned all descendant files under the selected directory, derived child folders from each path, then ranked the groups. It did not consult `directory_usage`. The frontend rendered at most 25 map items, so that React/layout work was bounded; the backend descendant query was the dominant measured issue in the synthetic fixture.

The explicit ignored benchmark `repository::tests::benchmark_directory_totals_at_plan_scales` uses a disposable in-memory SQLite database, 100 indexed directories, and synthetic file rows. Warm measurements before the query change were:

| Entries | Largest-folder page p95 | Root map p95 | Nested map p95 | 100-row child page p95 |
|---:|---:|---:|---:|---:|
| 100,000 | 15 ms | 673 ms | 54 ms | 1 ms |
| 1,000,000 | 156 ms | 12,631 ms | 953 ms | 4 ms |

The benchmark used the pre-change fixture distribution (files spread across 100 folders). These figures measure backend repository calls with SQLite's in-memory database and a warmed page cache; they are not end-to-end UI or cold-disk timings.

After the cached-child query and file-size index, the benchmark places the dataset in one very wide directory (plus 99 empty directories). Observed warm p95 results:

| Entries | Aggregate build | Largest-folder page | Root map | Widest-directory map | Widest-directory 100-row page |
|---:|---:|---:|---:|---:|---:|
| 100,000 | 407 ms | 14.4 ms | 452 µs | 291 µs | 450 µs |
| 1,000,000 | 4,509 ms | 155 ms | 460 µs | 331 µs | 633 µs |

Synthetic row insertion took 2,018 ms at 100,000 and 34,596 ms at 1,000,000 in the in-memory benchmark. Root-map p95 fell from 673 ms to 452 µs at 100k and from 12,631 ms to 460 µs at 1M. The pre/post fixtures differ in file distribution, so these are strong directional results rather than a perfectly controlled same-fixture experiment. Aggregate cache building remains material at 1M; warm interactive queries are fast after it is ready.

## Shared directory data and aggregate cache

`indexed_entries` remains the source of truth. `directory_usage` is the shared cache for recursive file bytes and counts per indexed directory, plus one selected-root row (including legacy/synthetic roots without an indexed root entry). Migration 10 records whether a usable baseline exists and tracks old directory cache keys during path changes. Both tables remain in SQLite.

- Ordinary file creates, deletes, size changes, and parent moves apply byte/file-count deltas to the affected ancestor chain in the same transaction as index upserts or scan reconciliation. File rename within a parent has no aggregate delta. Directory creation adds a zero cache row. Directory moves/renames with an established baseline move cached descendant path keys and preserve subtree totals without enumerating unrelated files.
- Complete scans reconcile unseen file totals by grouped parent deltas and remove missing/old directory cache keys. If a baseline is valid and the scan changes are exact, the cache returns to ready without a root rebuild. A first scan with no baseline finishes indexing without doing an O(N) aggregate build in its final batch; the background builder establishes the baseline afterward.
- Targeted refresh uses the same deltas and path cleanup. File operation reconciliation applies verified per-item changes transactionally with index mutations; ambiguous/partial directory outcomes invalidate the affected root baseline rather than guessing totals.
- If exact incremental maintenance cannot be established, the affected root becomes stale. A separate SQLite connection performs full repair in a worker thread. A short state check prevents competing scans/operations; readers use the primary connection and WAL snapshots while the repair writer builds and publishes in a transaction. SQLite still serializes writers, so writes may wait during a large repair.
- Directory page, Storage Map, and largest-directory requests schedule repair and return quickly with explicit `stale` or `building` aggregate state rather than synchronously performing an O(N) fallback under the app mutex. The UI polls the same response state and labels totals accordingly.
- Explorer child pages join directory aggregates when available and label stale aggregate values. File rows retain direct indexed sizes.
- The cache never makes incomplete filesystem coverage look complete. The API returns coverage state, and both views show an incomplete-index notice where relevant.

The root map now reads the root aggregate and ranks its immediate child directories/files. Folder navigation reads the selected folder aggregate and ranks only its immediate children. It never walks descendant file rows during normal map navigation. A partial `indexed_entries_parent_file_size` index lets the file half of a very wide directory return the top items without sorting/materializing every child. The Rust merger considers at most 24 file candidates and 24 directory candidates, returns at most 24 visible items plus a remainder tile, and preserves indexed file access through Explorer. Migration 9 adds that SQLite index; no entry data is rewritten.

## Explorer, Storage Map, and shared location

Explorer remains a stable, keyset-paginated table (100 results per request in the UI). It does not retrieve descendants or construct a flat root tree. Large folders remain accessible through next/previous pages and extension filtering. Since each render is bounded to one page, virtualization is not currently needed and would add complexity without reducing the current row bound.

Storage Map remains a lazy hierarchy: it requests the current directory only, calculates the layout for the bounded returned items, and sends `More entries` to the current directory in Explorer. The squarified layout and component rendering therefore remain bounded by the map response rather than total root size.

The current root and directory are lifted into the existing top-level `explorerTarget` state. Explorer navigation updates it; Storage Map reads and updates it. Switching between the two views therefore retains the same selected root and directory. Existing file selection/highlight handoff from Search/Intelligence continues to use this target.

Operation completion refreshes Explorer's current page. The operation reconciler updates affected totals directly when its per-item outcome is verified; otherwise it dirties the root for background repair. Scans and watcher refreshes share repository reconciliation and retain coverage state.

## Scan and database coexistence

Repository pages and map payloads stay bounded. The existing scanner commits metadata in batches and releases the SQLite mutex between batches, so a browsing command can run between writes. During an active scan, browsing does not launch a competing aggregate rebuild. The scan's stale/building state is visible in the response.

The implementation does not introduce a connection pool. Normal commands keep the existing app connection mutex and short transactions. Aggregate repair is the exception: one bounded-per-root worker opens a separate connection to the same WAL database, allowing read queries to proceed without waiting on the app mutex. Rebuild publication is atomic. The repair transaction can still contend with other SQLite writers, and multiple large dirty roots are serialized by the scheduler.

## Verification and performance

The ignored scale benchmark uses an in-memory SQLite database with 100 folders, a 32-level nested chain, and a file distribution of 90% under one wide folder and 10% spread along the deep chain. Each target is a number of file rows, plus 133 indexed directory rows (selected-root entry, 100 top-level folders, and 32 deep folders). It reports setup, initial/full aggregate build, wide and narrow subtree repair, five cache-only deltas (p95), and warm Explorer/Map queries separately. Query and delta timings are p95 of five warm samples; build/repair figures are one run. This synthetic distribution differs from the earlier spread-folder fixture, so comparisons across those phases are directional. The benchmark does not include real filesystem work, FTS-trigger costs (triggers are disabled for setup), cold disk, or native UI rendering. It is explicit and ignored in the default suite.

Completed synthetic run on 2026-12-11 (Windows, in-memory SQLite, warm queries):

| File rows (+133 directories) | Setup insert | Initial aggregate | Cache-only create / delete / resize / move p95 | Wide subtree repair (90% of files) | Deep leaf repair | Full rebuild | Largest-directory p95 | Root / wide / deep Map p95 | 100-row page p95 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 100k | 2.095 s | 0.912 s | 104 / 36 / 223 / 553 µs | 6.110 s | 56 ms | 0.898 s | 16.036 ms | 444 / 276 / 283 µs | 467 µs |
| 1M | 23.732 s | 9.607 s | 120 / 38 / 35 / 656 µs | 62.310 s | 575 ms | 10.031 s | 170.768 ms | 441 / 298 / 300 µs | 489 µs |
| 3M | 74.259 s | 31.656 s | 92 / 36 / 35 / 543 µs | 186.259 s | 1.754 s | 31.780 s | 481.128 ms | 401 / 284 / 298 µs | 464 µs |

Cache-only deltas run inside transactions against an already-built in-memory aggregate table; they exclude filesystem I/O, entry upsert/index maintenance, and FTS trigger costs. Move moves one file between shallow parents. The wide targeted-repair scope covers nearly the entire index and is slower than a full rebuild at every size; the current scheduler uses full-root repair after invalidation and does not select this targeted helper. The deep leaf contains about 0.3% of files, and targeted repair scales with that subtree. The 3M process peaked around 3.36 GB working set, so this is not a low-memory workload.

Historical browsing comparison (the earlier baseline spread files across 100 folders; the new rows use the documented 90%-wide / 10%-deep distribution, so this is directional rather than a controlled same-fixture comparison):

| Entries | Root Map before cache | Current root Map | Explorer page before | Current Explorer page |
|---:|---:|---:|---:|---:|
| 100k | 673 ms | 444 µs | 1 ms | 467 µs |
| 1M | 12,631 ms | 441 µs | 4 ms | 489 µs |
| 3M | Not measured | 401 µs | Not measured | 464 µs |

Verification commands:

```powershell
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --manifest-path src-tauri/Cargo.toml --lib
cargo check --manifest-path src-tauri/Cargo.toml
npm.cmd run test:ui
npm.cmd run build
```

Verification on 2026-12-11: `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`, `cargo check --manifest-path src-tauri/Cargo.toml`, and the full `cargo test --manifest-path src-tauri/Cargo.toml` passed (70 passed, 1 ignored scale benchmark). `npm.cmd run test:ui` passed 20 tests and `npm.cmd run build` passed. The explicit 100k/1M/3M benchmark passed. The separate 100k file-backed WAL test measured worker rebuild 381 ms and combined Map/page p95 2.001 ms. `npm.cmd run tauri -- build --no-bundle` passed. Atlas created a native window with a nonzero HWND under isolated temporary app data. The desktop automation bridge failed initialization, so no Explorer/Map navigation walkthrough is claimed. No personal roots or real C: drive scan were used.

## Remaining limitations

- First-time aggregate construction and full-root repair are O(indexed entries). Ordinary file changes and verified operation changes update ancestor totals in the same SQL transaction. If incremental confidence is lost, repair is deferred to the background worker.
- Targeted subtree repair is beneficial only for relatively narrow subtrees. Repairing 90% of the fixture took about 5.5–5.9 times as long as a full rebuild (6.1 vs 0.9 s at 100k; 186 vs 31.8 s at 3M). The current scheduler uses full-root repair after invalidation; the targeted helper is not automatically selected based on estimated scope cost.
- A full repair uses one SQLite write transaction, so other readers can continue through WAL while other writers wait. The measured reader test uses a 100k file-backed fixture; concurrent writer latency during a 3M repair was not measured.
- A million immediate files still requires a bounded top-item read from the SQLite file-size index. The separate wide-folder benchmark reports this case; no permanent file-access limit is imposed.
- Native window creation succeeded, but Explorer/Map UI navigation and visual consistency remain unverified because the desktop automation bridge could not initialize. Actual Windows cold-cache/database-contention behavior also remains unmeasured.
- The in-memory synthetic benchmark is not a proxy for every volume, storage medium, reparse-point mix, permission profile, or machine. User data was not used to build benchmark fixtures.

## Responsiveness and refresh stability follow-up — 2026-12-11

### Confirmed lifecycle causes

- On Windows startup, `monitor::start_all` marks each active selected root dirty to represent downtime. This does **not** start a scan. With a valid cached baseline, cached totals can remain labeled stale until a user starts a scan; therefore polling stale data forever was not a valid recovery strategy.
- The earlier frontend refreshed the map for every non-ready aggregate state every 1.5 seconds. Each map request set the displayed map to `null`. Explorer's corresponding request set `loading`, and its row region replaced the existing page with a loading message. That combination explains the repeatable short disappearance without requiring a scan or watcher event.
- `App` conditionally rendered Overview and Explorer. Switching sections unmounted the previous view. Returning to Overview fetched the dashboard and map again; returning to Explorer fetched roots/coverage and the current page again. The shared root/path target existed, but result caches and mounted view state did not survive.
- The old dashboard query summed every present file row for totals and independently ranked the largest file. It ran through a synchronous Tauri command. This is a confirmed scale-dependent query on the startup path; the exact reported 30-second C: stall was not captured with a before-change runtime trace, so it cannot be attributed to that SQL alone with certainty.

### Changes made

- Dashboard totals now come from the existing root and directory aggregate cache. The largest-file lookup uses the existing global size index. `get_dashboard_snapshot` is asynchronous and runs its SQLite work in Tauri's blocking pool. Missing, stale, and ready aggregate states are returned explicitly, and selected-root aggregate repair is scheduled as before.
- Overview remains mounted from startup. Explorer mounts on first use and remains mounted while hidden. Both continue using the shared selected-root/current-directory target. The map remembers fetched scope and revision so a view switch does not issue a duplicate query for the same cached directory. Explorer reuses its cached page for the same root, directory, cursor, and extension.
- Refreshes keep same-scope data visible. Failed requests retain the previous response. A response is accepted only if its request ID and normalized root/directory/page scope are still current. If a background rebuild temporarily returns `building`, existing same-scope data remains on screen while the active builder is polled. Persistent `stale` state is labeled and not polled.
- Scan terminal events refresh the active view; if a view is hidden, its refresh is deferred until it is shown again. Ordinary root/path navigation still fetches the newly requested scope. Payload bounds are unchanged: Explorer is one 100-row page and Storage Map is capped at 24 visible entries plus its remainder tile, so virtualization was not indicated.
- Development diagnostics are opt-in. Backend startup/query timings require a debug build launched with `ATLAS_PERF_LOG=1`. Frontend timestamps, request reason/scope, cache state, scan-running status, displayed-data preservation, and component lifecycle logs require development mode and `localStorage.setItem('atlasPerfLog','1')` in the WebView DevTools console. No file contents are logged. React StrictMode can produce a simulated initial mount/unmount pair in development.

### Measured results and limits

| Measurement | Before | After | Evidence |
|---|---:|---:|---|
| Dashboard snapshot query, 100k file-backed SQLite fixture, warm p95 | 45.181 ms | 0.330 ms | Same repository benchmark and fixture; after-query plan uses `indexed_entries_global_size` for largest-file ordering |
| Map plus 100-row page while separate aggregate rebuild runs | 2.001 ms in the prior run | 2.787 ms | Separate 100k file-backed run; rebuild was 383 ms. Variation is expected; both are query-only timings |
| Explorer → Overview transition with existing 1.739M-file C: index | Not captured before | 137 ms | Live Tauri development window, no scan; coordinate action through visible view and accessibility state completion |
| Overview → Explorer transition with the same indexed root | Not captured before | 168 ms | Live Tauri development window, no scan; page contents appeared and remained available |
| Cold start, first usable Explorer/Map, periodic blank frequency/duration | Reported ~30 s / ~10 s / ~0.5 s | Not measured end-to-end | The user-owned process was already running; it was not restarted and no full C: scan was started |

The SQL metric is not an end-to-end startup measurement. The transition measurements are one live run rather than a benchmark distribution. Startup-stage logging is now available for a future debug launch, but no claim is made that the reported cold-start delay has been measured after the changes. UI refresh frequency and request duration likewise require opt-in frontend/backend logs during a longer idle run.

### Verification

On 2026-12-11, `cargo fmt --manifest-path src-tauri/Cargo.toml`, `cargo check --manifest-path src-tauri/Cargo.toml`, and `cargo test --manifest-path src-tauri/Cargo.toml --lib` passed (71 passed, 0 failed, 1 explicit scale benchmark ignored). `npm.cmd run test:ui` passed 24 tests and `npm.cmd run build` passed. The focused 100k file-backed contention test passed and emitted the query measurements above. `npm.cmd run tauri -- build --no-bundle` built `src-tauri/target/release/atlas.exe`. The live debug app already owned the user's indexed root; it was left running and used only for read-only view navigation. No scan or filesystem operation was started.

Remaining verification: restart timing against the same indexed database, first-use latency after restart, and an extended idle run with opt-in diagnostics. The live Tauri transition check covers the current development frontend; the release executable was built but not relaunched against user data.
