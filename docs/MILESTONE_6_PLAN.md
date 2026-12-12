# Atlas Milestone 6 — Advanced Functionality & File Management

**Status: In progress; not complete.** Milestone 6 retains its original roadmap position and name. The current worktree contains substantial 6A and 6B implementation. Shared contextual actions and bounded Activity recovery workflows have been added, but automatic downtime reconciliation does not clear root-level dirty state, performance/reliability cases remain unverified, and a complete desktop walkthrough has not been completed. See the dated implementation status below and `docs/IMPLEMENTATION_NOTES.md` for verified results. Milestone 5 remains local; no model-accessible operation capability has been added.

## Goal and scope

Make Atlas useful for acting on indexed files through a single safe Rust operation service, with consistent contextual actions, truthful operation history, and only verified recovery claims. Add storage history and event-assisted indexing without treating notifications as a perfect record of filesystem state. Improve storage insights from explainable indexed evidence.

The work is substantial. Keep the milestone intact but deliver it in two gated implementation tracks:

1. **Milestone 6A — Safe file management:** the shared operation plan/preview/approval/execution/history foundation; Move, Rename, Recycle Bin Delete; operation-driven incremental index reconciliation; Explorer opening; reusable contextual actions in every result surface; verified undo/recovery where supported. No operation becomes available until the operation journal, index reconciliation/recovery, validation, revalidation, failure reporting, and Windows fixture verification are in place.
2. **Milestone 6B — Storage history and reliable monitoring:** storage snapshots, selected-root change watchers, bounded incremental refresh, reconciliation, history/trend UI, and explainable storage insights. Watchers must not silently downgrade index coverage or replace reconciliation scans.

Do not drop either track from Milestone 6. If implementation must be split across approvals, finish and verify 6A before exposing operations, then deliver 6B under the same Milestone 6 roadmap entry. Do not move Milestone 7 ahead of this work.

## Current architecture and verified state

- **Application shell:** Tauri 2, React/TypeScript, Tailwind CSS, Rust 2024, and SQLite. `src-tauri/src/lib.rs` owns typed Tauri commands and shared app state; longer scans and duplicate work use `spawn_blocking`. `src/App.tsx` owns navigation and composes Overview, Search, Explorer, Settings, Intelligence, Assistant, and journal-backed Activity.
- **Selected scope and indexing:** `scope.rs` canonicalizes selected directories, enforces component-boundary exclusions, and rejects overlapping roots. `scanner.rs` performs explicit incremental metadata scans in batches of 512, does not follow links, and marks reparse points skipped on Windows. Only complete scans reconcile unseen entries as missing. It does not read file contents. `operations` adds selected-root, exclusion, reparse, identity, destination, and plan revalidation for file actions.
- **SQLite:** `migrations.rs` applies schema versions 1–7. Alongside indexed metadata, FTS, scan coverage, directory totals, and duplicate hash cache, it stores expiring operation plans, durable per-item operation outcomes/reconciliation states, dirty scopes, operation provenance, storage snapshots, and selected-root monitor status.
- **Repository services:** `repository.rs` provides selected-root and exclusion access, bounded directory pages, global FTS/metadata search, coverage, treemap summaries, largest directories, and empty-directory results. `duplicates.rs` performs cancellable bounded file hashing/comparison. `operations` is the single indexed-ID operation authority; `operations/windows.rs` contains Windows Shell actions.
- **Existing UI entities:** `App.tsx` displays files and folders in global search, Overview, Explorer, treemap, Intelligence (large/older files, folders, empty directories, duplicates), and the assistant. Shared preview-first contextual actions are available on Explorer, Search, treemap details, Intelligence result rows, duplicate members, and structured Assistant results. Activity provides paged history, verified move/rename undo previews, and a Windows Recycle Bin entry point for successful delete requests.
- **Windows integration/dependencies:** Windows adapters use `IFileOperation` on a dedicated STA thread for move/rename/Recycle Bin delete, `ShellExecuteW` for explicitly requested indexed opening, and overlapped `ReadDirectoryChangesW` for advisory monitoring. Both `windows` and `windows-sys` bindings are present. No model-accessible command or arbitrary path is exposed.
- **Tests and docs:** Rust tests use in-memory SQLite and disposable temporary fixtures; UI helper tests use Node's built-in runner. The working tree also contains pre-existing uncommitted Milestone 5 work; it remains preserved and uncommitted.

### Implementation status — 2026-12-10

- **Implemented and automated-tested:** migrations 6–7; immutable bounded operation previews and explicit approval; Rust revalidation; Windows move, rename, and Recycle Bin delete; durable per-item journaling; operation-driven index reconciliation for verified outcomes; startup interrupted-operation review; shared contextual actions on Explorer, Search, treemap details, Intelligence result rows, duplicate members, and structured Assistant results; backend-validated Explorer/default-app opening; paginated Activity history; identity-checked move/rename undo as a fresh previewed operation; honest Recycle Bin recovery text and an Open Windows Recycle Bin action; scan-boundary storage snapshots; selected-root watcher retry, overflow dirtying, and bounded targeted refresh.
- **Implemented with limits:** operation reconciliation invalidates directory summaries and recomputes recursive totals from indexed rows; it does not maintain ready aggregate deltas. Watchers use 64 KiB buffers and a 32-root cap, with five bounded restart attempts and backoff. Startup/restart attempts one bounded targeted refresh (up to the scanner's 10,000-entry limit); root-wide downtime dirty state remains visible until a complete selected-root scan verifies coverage. A watcher remains advisory. No app-managed Recycle Bin restore is supported or claimed.
- **Still incomplete or not fully verified:** a full manual visual walkthrough; injected watcher restart/overflow failure coverage and broader concurrency/performance cases required by the plan; recovery across every possible filesystem/database crash point; and automatic clearing of root-wide downtime dirty state without a full selected-root scan. The Activity undo path is gated to a completed, reconciled single-item move/rename whose current identity and original destination can be revalidated. Bulk move/rename undo and delete restore are not offered.
- **Action coverage:** Explorer, Search, treemap detail/action list, large/older/empty-directory Intelligence rows, duplicate members, Assistant search/project/directory/proposal/storage evidence, and Activity recovery. Aggregate dashboard cards do not expose unsupported/inert controls; the Overview treemap provides the corresponding entity actions.
- **Verification rerun on 2026-12-10:** `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` passed; `cargo test --manifest-path src-tauri/Cargo.toml` passed 63 tests, 0 failed, 1 ignored; `cargo check --manifest-path src-tauri/Cargo.toml` passed; `npm.cmd run test:ui` passed 17 tests; `npm.cmd run build` passed. The follow-up adds next/previous Explorer cursor-stack and invalid-cursor regression tests. Windows disposable-fixture tests cover Shell move/rename/Recycle Bin behavior, open actions, watcher downtime refresh, per-item reconciliation, and undo-preview validation. `npm.cmd test` is not configured (no `test` script); `test:ui` is the configured UI suite.
- **Desktop launch/manual check:** the Atlas window was present and its accessibility tree showed the Overview screen with local database ready. A fresh `npm.cmd run tauri dev` attempt returned a Vite command-lock error because another Vite process already owned port 1420; the cargo-launched Atlas window still loaded that existing local frontend. Computer-use screenshot targeting was inconsistent and navigation clicks were out of bounds, so no workflow walkthrough is claimed.

Milestone 6 remains **incomplete**. The core safe operation flow, entity action coverage, Activity pagination, verified move/rename undo review, and Windows Recycle Bin handoff are delivered. Acceptance remains open for a reliable automatic root-wide downtime reconciliation path, the remaining monitor/crash/performance test matrix, and an end-to-end visual walkthrough. Do not declare the milestone complete based only on the passing current automated suite.

## Design decisions

1. **One backend authority:** all operations originate from a fixed typed Rust command/API and one operation service. Components send an indexed entry ID (or a set of IDs) and explicit operation parameters, not an arbitrary model-supplied path. Rust resolves current indexed rows and validates each live path and identity.
2. **Preview is a bound plan:** preview captures an immutable operation kind, exact source item set, destination/name where relevant, per-item identity/metadata snapshot, root IDs, conflict status, and a digest/random opaque plan ID. The execution command accepts only a reviewed plan ID plus explicit user confirmation. It never accepts replacement paths or changed item lists. Any stale source, destination, identity, scope, or conflict invalidates the preview and requires a new review.
3. **No overwrites or guessed conflict handling:** a destination/name collision is shown in preview and blocks execution. Atlas does not silently overwrite, merge, or rename-on-collision. A move destination must be an existing indexed directory within an active selected root and outside configured exclusions; source and destination cannot be a selected-root boundary or protected system location. A future create-folder feature is outside this plan.
4. **Recycle Bin or no delete:** deletion is only queued through the Windows Shell file-operation API with an explicit recycle-on-delete flag. If the target volume, Windows configuration, or Shell operation cannot honor/report the request, Atlas fails closed; it never falls back to permanent deletion. UI confirmation is Atlas's explicit confirmation, not an implicit Shell prompt.
5. **Undo claims are evidence-bound:** move/rename undo is an inverse operation only when the original identity is still at the recorded destination and the old source is available. Conflicts require fresh review; no clobbering. A Recycle Bin delete is not marked app-undoable merely because Windows accepted a recycle request. App-managed restore is exposed only if a supported public Shell path is implemented and verified; otherwise the operation history says recovery is through Windows Recycle Bin and offers to open it. Windows Explorer's transient undo stack is not a durable Atlas journal.
6. **Operations are not AI tools:** no model-accessible tool, command, prompt, or hidden path parameter can plan-and-execute or approve an operation. AI file cards may provide a user-clicked “Review action” entry point into the same preview UI. Only a direct user gesture in Atlas can approve the exact preview.
7. **Monitoring is advisory until reconciled:** watcher events are hints to refresh selected-root index state. A lost/overflowed event, watcher restart, root change, or index inconsistency marks scope dirty and schedules/requires reconciliation. Atlas reports last successful scan/reconcile time and incomplete coverage; it never claims every change was observed.

## Safe operation architecture

### Operation flow and persisted records

Add an operations module with typed DTOs and separate orchestration, persistence, validation, and Windows adapter layers:

1. `preview_operation` resolves requested indexed IDs from active selected roots, validates the operation and destination, snapshots identity and metadata, and produces exact item rows plus warnings. Folder previews enumerate the complete affected subtree within a strict initial cap (proposed maximum: 1,000 filesystem entries per operation); if enumeration exceeds the cap, contains a reparse point, or is incomplete, reject the operation and require the user to narrow it. The UI must expose all preview rows through accessible pagination and show total affected files/folders, bytes, source, destination, conflicts, and policy warnings.
2. The user reviews those exact rows and presses a clearly labeled operation-specific confirmation. Confirmation creates a durable execution record bound to the preview digest. A generic “clean up” confirmation is not sufficient. Delete confirmation names the Recycle Bin behavior. Bulk review identifies every member and the partial-failure behavior.
3. `execute_operation` reloads the persisted plan, verifies it has not expired or been consumed, checks the digest and confirmation record, re-reads selected-root state, canonical paths, source/destination existence, file/volume identity where available, type, and relevant timestamps/size, rechecks protected roots, reparse points, and collisions, and then records the operation as running before invoking Windows Shell. A changed snapshot invalidates the plan before any side effect.
4. Execute in a dedicated Windows Shell worker. Persist start and per-item state before/after each side effect. Capture per-item HRESULT/Shell outcome, cancellation, and post-operation state. Never hold the SQLite mutex across Shell calls. After each item, persist the observed filesystem outcome and run the operation-to-index reconciliation layer described below; the filesystem result is authoritative, not the old index. Index reconciliation has its own durable per-item/operation state and is not considered complete merely because Shell execution succeeded.
5. Return structured operation and per-item outcomes: succeeded, failed, skipped/stale, cancelled, partially completed, recovery available, or recovery unavailable. Do not report bulk success when only some items succeeded. On startup, reconcile interrupted operations from recorded identities and source/destination/Recycle Bin evidence; ambiguous states stop as `needs_review`, never guessed success or automatic retry.

Schema migration 6 should add versioned `operation_plans`, `operation_plan_items`, `operations`, and `operation_items` (or an equivalent compact schema). Store canonical source/destination, operation kind, root/identity snapshots, preview digest, timestamps, status, error codes/safe summaries, and undo/recovery capability. Do not persist raw AI prompts. Add status/cleanup policies for expired unapproved previews and bounded history retention. A plan must not be reusable after execution, cancellation with side effects, expiration, or invalidation.

### Required operation-to-index reconciliation

Operation-driven reconciliation is core Milestone 6A behavior, not an optimization or a reason to request a full-root scan after every successful operation. Add a dedicated Rust reconciliation service (for example `operations/reconcile.rs`) that consumes durable, verified per-item outcomes from the Windows executor and uses indexed identities plus known old/new paths to update SQLite directly in bounded transactions.

- **Delete file:** mark the matching indexed entry missing only after the executor verifies that the file is absent from its original path and records the Recycle Bin outcome. Invalidate or update its parent and ancestor `directory_usage` totals, search-visible state, duplicate state, and relevant cached Intelligence responses.
- **Delete folder:** mark the indexed folder and every indexed descendant in its captured subtree missing only when the folder deletion outcome is verified. Use root-aware, component-bounded path keys/identity snapshots; do not prefix-match sibling names. Update all affected ancestors and folder summaries, search visibility, FTS-dependent results, duplicate groups/cache, and derived Intelligence data. If the live subtree differs from the preview or outcome, do not assume unindexed descendants were removed; mark the scope dirty for reconciliation/review.
- **Move/rename file:** update its canonical/relative path, name, parent key, root association when the destination is another active selected root, operation/update timestamps, and FTS/search representation from the verified destination identity. Preserve the existing entry identity where possible; do not rescan unrelated paths.
- **Move/rename folder:** update the folder and every indexed descendant path/root/parent relationship using one validated old-prefix-to-new-prefix mapping and bounded SQL. Maintain FTS rows and directory usage keys/totals for both old and new ancestor chains. Validate destination collision and subtree invariants before applying. Handle cross-root scan provenance explicitly so `last_seen_scan_id` does not falsely point at a scan for the wrong root; add operation provenance/schema where needed.
- **Partial bulk operations:** reconcile only items individually verified successful. Failed/skipped items keep their prior indexed state. Ambiguous items remain unchanged and mark the narrowest known root/subtree dirty. Never optimistically apply the whole batch because the overall Shell request returned success.
- **Immediate derived-data consistency:** within one short, bounded SQLite transaction limited by the operation preview's affected-item cap, update the indexed rows and maintain/recompute the affected `directory_usage` rows so Explorer, Intelligence, and treemap queries show correct totals immediately. Target the old/new ancestors and moved subtree; do not invoke a full selected-root scan or full-root aggregate rebuild for a simple known file operation. Keep search results, FTS, duplicate groups/hash cache, and Intelligence views consistent with the updated entry state/identity. If the transaction fails, it must roll back the index edits as a unit.
- **Reconciliation journal:** persist `index_reconciliation_state` (at least pending, running, completed, dirty/failed, and needs_review) and safe error summary per operation and per item. Persist each verified Shell outcome before applying its database change. Only report an operation fully reconciled when every verified successful item has its index update committed. If the index transaction fails after filesystem success, retain the pre-written durable outcome, expose the mismatch, and mark affected scopes dirty in a separate journal transaction if possible; schedule targeted refresh and fall back to full-root reconciliation only when identity/path evidence is insufficient or targeted refresh fails. If SQLite is unavailable before the outcome/dirty state can be persisted, leave the item unresolved and use startup recovery against the durable preview and actual filesystem state; never claim the index is reconciled.
- **Crash recovery:** startup examines operations with filesystem execution complete/in-progress but reconciliation pending. Compare the durable before snapshot, actual source/destination paths, file IDs/volume IDs and metadata, and operation-specific Recycle Bin evidence before applying an idempotent index update. If evidence uniquely identifies the result, reconcile it once. If no outcome can be established, preserve existing rows, mark the affected subtree/root dirty and operation needs_review, and require targeted/full reconciliation; never infer success from the intended operation or retry a destructive action.
- **Coordination and watcher echo:** serialize or coordinate operation execution/reconciliation with scans, duplicate analysis, and watcher refresh at affected-root granularity. Record operation IDs, expected identities and old/new paths so watcher notifications caused by Atlas's own operation can be correlated and suppressed/coalesced after successful reconciliation. Do not discard an unmatched or conflicting event as self-generated; mark scope dirty and process it as possible external change. Do not create a storage-history snapshot for each operation; operation history is separate, and storage snapshots remain at scan/reconciled monitoring boundaries.

Add a durable dirty-scope record or equivalent root/subtree reconciliation marker so failures survive process exit. A dirty scope must block claims of complete/fresh affected data, surface through coverage/status, and clear only after a verified targeted refresh or full reconciliation. Targeted refresh should be preferred for known paths; full-root scanning is the bounded correctness fallback, not the normal post-operation path.

### Windows execution and path safety

- Prefer `IFileOperation` for user-facing move/rename/delete semantics. Windows documents it as the Shell replacement for `SHFileOperation`, and it supports per-item progress/error reporting. The interface requires a COM single-threaded apartment; create a controlled STA worker and handle COM initialization/uninitialization on that thread. Do not call it from an assumed Tauri/MTA worker. Test callbacks and cancellation without blocking the UI.
- For delete, explicitly set the Shell's Recycle Bin flag (`FOFX_RECYCLEONDELETE` and the appropriate supported flags) and disallow fallback to permanent deletion. The Windows Shell documentation describes this flag and `FOFX_ADDUNDORECORD`; the latter is an Explorer/session undo affordance, not sufficient persistent recovery for Atlas. Validate actual behavior on supported local, removable, and network locations. Unsupported/no-Recycle-Bin cases fail with an actionable result.
- For move, use Shell move semantics for same-volume and cross-volume operations, but treat cross-volume move as non-atomic copy-plus-delete. Record each item, verify destination identity/content metadata and source disposition, and report leftovers/partial failures. Never enable overwrite or rename-on-collision. If exact validation cannot establish the outcome, stop and mark for review.
- For rename, validate a single leaf name (no separators, dot traversal, device names, invalid/reserved characters, trailing dot/space, or empty names), maintain extension by default but allow an explicit full new name, reject collisions, and bind the new name to the preview. For folders, enumerate/cap and validate their descendants as for move/delete.
- Reuse `scope::is_strict_descendant` only for component-boundary comparisons, not as the whole operation security check. Add handle-based metadata/path validation to distinguish links and reparse points and to compare volume/file IDs with the scan snapshot. Reject the selected root itself, ancestors outside the selected root, protected Windows/system/app-data paths, paths that canonicalize outside scope, and trees containing reparse points. Reject inaccessible or incomplete trees. Revalidate immediately before execution and verify afterward. Document the residual race inherent in Shell path-based operations; a changed or ambiguous outcome must not be retried automatically.
- Opening items is a separate read-only action: Rust accepts an indexed entry ID, revalidates it in an active selected root, then uses a narrow Windows Shell API. For directories, open that directory in Explorer. For files, open the parent and select the item where supported; a separate user-initiated Open action can use the registered default application. Use Shell APIs such as `SHOpenFolderAndSelectItems` and `ShellExecuteW` with fixed verbs and validated paths; never invoke `cmd`, PowerShell, a model-provided command, or interpolate arbitrary shell text. Missing/moved items return a clear error and a refresh option.

### Recovery, history, and Activity

- The Activity view becomes the operation history and recovery surface. Show time, operation kind, exact item count, status, details per item, failures, and whether recovery is available. Preserve enough result rows to explain partial actions; use paging and bounded retention.
- Provide persistent app-managed undo for successful move/rename only after verifying the item still has the recorded identity at the recorded destination and the original source is safe and collision-free. Undo itself is another preview/confirmed operation and is journaled. Use the same executor, validation, and no-overwrite policy.
- For Recycle Bin deletion, persist original paths and Shell-reported outcome but label it “sent to Recycle Bin” rather than “undoable.” Investigate supported public restore mechanics before promising in-app restoration. If unavailable or not reliable across target Windows versions/volumes, give a safe “Open Recycle Bin” action instead; users can restore through Windows. Never manipulate `$Recycle.Bin` files directly or permanently purge them.
- Journal each item before side effects and after verified completion. Recovery must recognize before/after/ambiguous states, including crash between filesystem result and journal update. No automatic roll-forward/rollback in ambiguous states. Report a recovery review state and allow manual Explorer inspection.

## Application-wide contextual actions

Build shared frontend components (for example `FileActionMenu`, `OperationReviewDialog`, and `OperationProgress`) around typed item references and operation DTOs. Keep filesystem logic in Rust. Every file/folder card passes a stable `entryId`, root ID, kind, display path, and current snapshot for display; Rust always reloads and validates the item. A list action can request a multi-item preview using a bounded array of indexed IDs.

Integration inventory and behavior:

| Surface | Current behavior | Milestone 6 behavior |
| --- | --- | --- |
| Explorer | 100-row pages; folders navigate; files are static rows | Keyboard-accessible selection and shared context actions; Open in Explorer/default app; Move/Rename/Delete via preview |
| Global Search | Bounded metadata rows; “Show in Explorer” | Shared actions on structured rows, with selection state retained for multi-select |
| Overview / storage treemap | Directory and file tiles navigate/drill; small tiles remain accessible buttons | Selecting a tile exposes a detail/action panel; actions do not alter treemap hierarchy. Provide an accessible list/selection path for compact tiles; confirm by keyboard and pointer |
| Intelligence | Large/older files, large/empty folders, duplicate groups navigate to Explorer | Action menu uses exact result identity; folder actions operate on the folder/subtree preview; duplicate-group selection can populate an explicit review set but never auto-select a “keeper” or delete automatically |
| AI Assistant | Structured indexed results navigate to Explorer; prose is not actionable | Only structured result cards show Open/Review action controls. “Review action” opens the normal preview, never executes or approves. No file-operation tool is added to the model |
| Settings / selected-root rows | Add/remove roots, exclusions, content-index preference, scan controls | Keep root-level scope controls distinct from item actions; prevent destructive actions on the selected root itself |
| Activity | Placeholder | Journal-backed operation details, failure/partial outcomes, and supported undo/recovery |

Use accessible buttons and keyboard operation, not right-click as the sole path. A selection detail panel/menu can keep tiny treemap tiles operable without forcing contextual controls inside every rectangle. For large lists, support explicit multi-select and a bounded bulk preview. Confirmation lists are paged but include a complete manifest/count/digest, and execution is refused if the plan cannot represent every affected item.

## Storage history and monitoring

### Storage history

- Reuse `scan_runs` for scan times, coverage, and deltas; add migration 7 storage snapshot tables for per-root and aggregate indexed bytes, present file/directory counts, timestamp, source scan IDs, and coverage/freshness. A global snapshot may combine roots only if each root's last successful scan time is displayed; don't imply they are synchronized.
- Capture snapshots after successful completed scans and after a watcher batch has been fully reconciled. Do not write a full-index snapshot for each raw filesystem event. Avoid duplicate points when counts/bytes and coverage are unchanged. If monitoring and startup are enabled, a bounded daily sample may be taken on app start only when the selected-root snapshot is current; do not silently start a scan.
- Keep history local, compact, and retention-bounded. Initial policy proposal: daily per-root/global points, retain 400 days, then optional weekly rollups for older history. Confirm storage-growth cost with synthetic data before locking retention. Expose delete-history/retention behavior in Settings if history is user-controlled. Never claim available/free disk space from indexed size.
- Show total indexed-size/count trends, per-root growth, scan coverage, and scan/change events. Label gaps, partial samples, changed roots, excluded paths, and time range. Growth is a difference between indexed snapshots, not a complete account of all volume writes.

### Selected-root change monitoring and incremental indexing

- Add a Windows `monitor.rs` service using overlapped `ReadDirectoryChangesW` only for explicitly selected active roots. Start/stop watchers with root activation and app lifecycle. No whole-drive or implicit-root subscription. Filter for file/directory names, size, and last-write changes needed by existing metadata, and avoid reading file contents. Keep watcher count, native handles, buffers, and event queue bounded.
- Coalesce bursts by path/file identity and debounce before database writes. Do not enqueue an unbounded event per write. Read event notifications off the UI thread, then apply updates in bounded transactions. Rename pairs are hints; resolve identities when possible, otherwise mark affected parents dirty and refresh them. A directory create/delete/rename invalidates the affected subtree/parent summaries.
- Treat `ReadDirectoryChangesW` as lossy. Microsoft documents that buffer overflow can discard the event batch and reports zero bytes/overflow; when this occurs mark root coverage dirty and schedule a full reconciliation. Also reconcile after startup/downtime, watcher restart, root replacement, database inconsistency, or unsupported filesystem. Use explicit full scans as the source of truth. Network shares/removable media and permission failures may have different support; expose “monitoring unavailable” and retain manual scans.
- Keep full scans and event refreshes coordinated per root. A monitor must not write through a scan or operation in a way that makes `finish_scan` misclassify unseen entries. Add per-root task coordination or equivalent mutual exclusion for scan, operation, and reconciliation work. A root change during active work cancels/invalidates safely.
- Initial delivery should use event-assisted targeted directory refresh for common create/change/delete/rename cases and full-root reconciliation on overflow or gaps. If robust targeted refresh cannot maintain identity/coverage invariants, ship watchers as dirty-root detection plus explicit/scheduled scan only; do not claim incremental correctness until verified. UI shows last event received, last reconciliation, pending/dirty state, and coverage.
- Do not derive “last opened” from modified time. Windows last-access time can be disabled/coarsened and is outside the initial monitoring contract. The example “not opened in a year” remains unsupported unless a separate privacy/performance design demonstrates a trustworthy source.

## Advanced storage intelligence

Prefer a small set of explainable insights based on verified existing data:

- Storage growth by selected root and indexed directory, with exact comparison periods, changed bytes/counts, and scan freshness.
- Duplicate group changes and validated potential savings across completed analyses; stale groups stay clearly labeled.
- Actionable review cards for large/old/duplicate items with source evidence and a direct route into a user-reviewed operation preview.
- Folder growth/large directory trends only when two comparable, sufficiently covered snapshots exist. Do not infer cleanup value, “unnecessary” status, or savings for empty directories. No automatic cleanup, bulk operation, or AI execution.

Do not add a new scoring engine until the facts above are reliable and users can inspect each contributing entry.

## Likely modules and files

Create:

- `src-tauri/src/operations/mod.rs`: operation DTOs, plan lifecycle, safety policy, validation orchestration, status and result types.
- `src-tauri/src/operations/repository.rs`: plan/item/journal persistence, expiry, history paging, startup reconciliation queries.
- `src-tauri/src/operations/reconcile.rs`: verified-outcome-to-index updates, subtree path rewrites/missing transitions, targeted directory-usage maintenance, dirty-scope recording, startup recovery, and watcher-echo correlation.
- `src-tauri/src/operations/windows.rs`: Windows STA worker and `IFileOperation`/Shell adapter, progress sink, per-item result collection, Explorer/open actions. Keep unsafe COM and Win32 code isolated here.
- `src-tauri/src/monitor.rs` and likely `src-tauri/src/monitor/windows.rs`: selected-root watcher lifecycle, bounded event/coalescing queue, dirty-state and refresh coordination.
- `src-tauri/src/history.rs`: snapshot creation, retention/rollup, and bounded trend queries (may be folded into repository if it remains small).
- `src/operations.ts` and dependency-free `src/operations.test.mjs`: typed UI state/view helpers and validation of response rendering.
- `src/FileActionMenu.tsx`, `src/OperationReviewDialog.tsx`, and `src/Activity.tsx`: shared action and review UI; progress/result and history components can be split if useful.

Modify:

- `src-tauri/src/lib.rs`: register narrow preview/confirm/execute/cancel/status/undo/history/open commands; manage operation and monitor task state; coordinate work by selected root. Commands accept IDs and typed parameters only.
- `src-tauri/src/migrations.rs`: sequential schema migrations for operation journal, reconciliation/dirty-scope state, and storage snapshots; preserve migration 1–5 behavior.
- `src-tauri/src/repository.rs`: current indexed-item validation/lookup, bounded subtree mutations, path/FTS updates, and targeted `directory_usage` changes; reuse existing indexes and transaction patterns.
- `src-tauri/src/scope.rs`: add operation-specific path/ancestor/protected-location helpers, or keep this logic behind a dedicated validator if that avoids expanding generic scope code.
- `src-tauri/src/scanner.rs`: expose bounded targeted directory refresh and reconciliation entry points without weakening complete-scan missing-entry rules.
- `src-tauri/src/duplicates.rs`: coordinate duplicate reads with operations/scans and invalidate affected cached groups/hash entries when identities/index state change; do not duplicate hashing logic.
- `src-tauri/Cargo.toml` / lockfile only if existing `windows-sys` bindings cannot provide needed safe Shell COM APIs; choose the narrowest feature/dependency and document why.
- `src/App.tsx`, `src/Assistant.tsx`, `src/treemap.ts`, `src/intelligence.ts`, and `src/App.css`: structured entity actions, selection/review flows, Open commands, history, watcher status, and accessible layouts.
- `README.md`, `docs/IMPLEMENTATION_NOTES.md`, and this plan's status/verification section only after behavior is implemented and verified.

No SQL or arbitrary filesystem tool is exposed to Ollama. No unrelated React rewrite, database rewrite, cloud provider, or content indexing is included.

## Implementation order and dependencies

### Phase 0 — Windows feasibility and safety contract

Build a no-side-effect Windows prototype with disposable files to verify COM STA initialization, `IFileOperation` flags/results, progress callbacks, deletion-to-Recycle-Bin behavior, cross-volume move outcome, Explorer open/select behavior, and binding/dependency sufficiency. Set the supported Windows/filesystem matrix. Resolve whether public, reliable per-item Recycle Bin restore is possible. Do not use personal data or add production commands yet.

**Gate:** if Recycle Bin cannot be guaranteed for a supported target, deletion is unavailable for that target; there is no permanent-delete fallback. If the Shell adapter cannot report item outcomes sufficiently, stop before exposing destructive execution and revise the design.

### Phase 1 — Durable operation plans and journal

Add schema migration 6, typed operation DTOs, selected-root indexed ID resolution, protected path/reparse policy, immutable preview digest, expiry, explicit confirmation binding, root-level coordination, per-item filesystem outcome and index-reconciliation states, durable dirty scopes, and startup recovery records. Implement the operation-to-index reconciliation layer against an injected executor before enabling any real Shell side effects. The layer must atomically update indexed metadata/FTS visibility, affected subtree paths and hierarchy, directory-usage totals, duplicate state, and operation reconciliation status for verified outcomes; failed/ambiguous items remain unchanged and dirty. Include crash recovery that can idempotently reconcile uniquely verified outcomes. Implement fake/injected executor and database-failure injection tests. Expose preview/status/history behind Tauri without file-changing execution.

**Dependency:** both the durable operation journal and operation-driven reconciliation/recovery must pass their Rust fixture tests before any Move/Rename/Delete UI or Tauri execution command can be enabled.

### Phase 2 — Windows executor and recovery

Implement validated Explorer/default-app open, then Move/Rename and Recycle Bin Delete through the STA Shell adapter. For each item, durably record the observed executor outcome, reconcile only verified successes immediately, verify resulting index/search/FTS and directory totals, and mark failed or ambiguous updates dirty without optimistic writes. Watcher events generated by Atlas operations must be correlated with the operation journal so they do not duplicate or conflict with these direct updates. Add per-item journal transitions, cancellation/partial reporting, targeted fallback refresh, and supported identity-checked undo for move/rename. Only add app-driven Recycle Bin restore if Phase 0 proved a public, reliable API on supported targets; otherwise history links to Windows Recycle Bin and does not say undo.

**Gate:** disposable Windows integration/failure tests and crash-injection recovery must pass before destructive commands are enabled in release builds.

### Phase 3 — Shared contextual actions and Activity

Add reusable structured file/folder action components and operation review/progress dialogs. Integrate all surfaces in the inventory table. Add selection and complete-item preview for bounded bulk operations. The Assistant can only open the same review dialog from structured results. Implement Activity from the journal, including partial failures, stale/failed plans, recovery status, and operation detail.

**Dependency:** all UI actions call the same Tauri preview/execute commands; no component-specific filesystem implementation.

### Phase 4 — Storage snapshots and monitoring foundation

Add migration 7 snapshot schema and retention. Record snapshots only at safe completed-scan/reconciled boundaries. Implement selected-root watcher lifecycle, bounded queues, root dirty state, event coalescing, targeted refresh, and full-scan fallback on overflow/gap. Add UI freshness/monitoring state and history charts/summary using the existing design system.

**Gate:** prove event overflow, missed downtime events, watcher failure, root removal, and concurrent scan/operation cases converge to an honest dirty state and a correct complete reconciliation.

### Phase 5 — Insights, performance, security, release

Add only trend/review insights backed by the snapshot and operation evidence. Benchmark SQLite migration/query/page sizes, watcher memory/handle/queue limits, operation preview enumeration limits, and large-tree responsiveness. Finish security review, Windows desktop check, docs, and acceptance verification.

## Testing and verification strategy

Use only generated disposable temporary roots and dummy files. A destructive Windows integration run must use an isolated test account/VM or otherwise ensure the fixture is the only possible target; never add personal roots or perform deletes in user-selected production locations.

**Rust operation and reconciliation tests:** malformed DTOs; entry ID outside active roots; stale/missing/replaced identity; path traversal/alias/component-prefix confusion; selected root/protected path; reparse points/junctions/symlinks at each ancestor and in a folder tree; inaccessible descendants; preview expiry/digest tampering/reuse; explicit approval absent or mismatched; destination disappearance/collision; no-overwrite behavior; concurrent scan/duplicate/operation exclusion; per-item failure, cancellation, partial completion, and recovery classification. Verify file delete updates present/missing state and parent/ancestor aggregates without full-root scan; folder delete marks all indexed descendants missing; file move/rename updates path/name/parent/root as appropriate and FTS search; folder move/rename rewrites every indexed descendant and directory-usage key/total; source and destination ancestor totals are correct immediately; unrelated rows remain byte-for-byte unchanged. Test mixed bulk outcomes update only verified successes. Inject failure after Shell success but before/within the SQLite transaction and assert the durable outcome remains, the affected scope becomes dirty, and targeted/full reconciliation repairs it. Inject crashes before/after each journal, filesystem, and index boundary; assert restart reconciliation is idempotent and ambiguous cases become `needs_review`/dirty without guessed updates or silent retries.

**Windows integration tests:** verify `IFileOperation` STA setup/teardown and flags; same-volume and cross-volume move; rename; nested file/folder delete to Recycle Bin; Recycle Bin disabled/unavailable behavior with no permanent fallback; permission denial, locked file, collision, Shell cancellation, selected Explorer item, open directory, default app invocation (mock or safe registered test extension), Unicode/long paths, reparse rejection, and exact post-operation/index state. Test restore only if a supported implementation is selected. Validate all returned Shell/HRESULT/aborted state, not just a zero HRESULT.

**History/recovery tests:** history transitions `planned → approved → running → completed/failed/partial/cancelled/needs_review`; per-item records match actual fixture tree; interrupted startup reconciliation at every crash point; inverse move/rename refuses changed identity/collision; Recycle Bin status is not mislabeled undoable; history paging, retention, and no prompt/path leakage in logs.

**Monitor/index tests:** event create/change/delete/rename, burst coalescing, duplicate/late/out-of-order events, directory subtree invalidation, overflow/no bytes, app restart gap, root removal, inaccessible root, buffer allocation failure, unsupported/network/removable root, concurrent scan and operation coordination, and eventual full-reconciliation equality against a fresh full scan. Verify operation-originated watcher echoes are suppressed only when identity/path matches a journaled successful outcome; unrelated or mismatched notifications still dirty and reconcile. Assert snapshot changes occur only at safe boundaries and dirty/partial status remains visible until repaired.

**Performance/UI tests:** synthetic SQLite indexes at 100k and 1m entries; preview counts and exact pagination; 10k-item generated directory for bounded behavior; operation list/detail paging and retention; watcher queue/memory ceiling; no main-thread blocking; focus/keyboard/screen-reader access to compact treemap items and contextual menus; exact affected-item review for bulk operations; AI entity actions only launch preview. Keep existing Rust, Node UI, and frontend build tests passing.

**Verification commands (PowerShell):**

```powershell
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --manifest-path src-tauri/Cargo.toml --lib
cargo check --manifest-path src-tauri/Cargo.toml
npm.cmd run test:ui
npm.cmd run build
npm.cmd run tauri dev
```

On disposable databases, verify all migrations and `PRAGMA integrity_check`/FTS integrity. Windows Shell tests require a Windows desktop session and the dedicated disposable fixture. Record unsupported platform/filesystem cases rather than marking them passed. No destructive testing against user data.

## Risks and limitations

- **Shell success is not transactional:** `IFileOperation` may stop, prompt, or partially process a bulk request. Verify per-item and operation-aborted state and reconcile actual source/destination; no all-or-nothing claim.
- **Recycle Bin behavior varies:** local volume settings, removable media, network locations, quotas, and Shell configuration affect recoverability. Explicitly request recycle behavior, verify it, and fail closed on uncertainty. Do not implement permanent deletion as a fallback. Public per-item restore support remains a Phase 0 decision.
- **TOCTOU and reparse points:** canonical path checks alone are insufficient. Use handles, identities, ancestor/tree validation, immediate revalidation, conservative rejection, post-validation, and journal review. Shell path operations still have residual races; document and test them rather than promising race-free atomicity.
- **Cross-volume moves:** effectively copy/delete and can fail between those effects; undo may not preserve all metadata/identity. Keep per-item state and avoid claiming atomic or reversible results unless verified.
- **COM threading:** `IFileOperation` requires STA; a generic `spawn_blocking` worker may not have the required apartment or message handling. Isolate Shell work on a purpose-built STA thread and test lifetime/callback behavior.
- **Watcher loss and platform support:** `ReadDirectoryChangesW` buffers can overflow and network buffer limits differ. Some roots cannot be watched reliably. Mark dirty and reconcile; never equate watcher uptime with complete coverage. NTFS USN journal is not the default: it is volume-level and may require privileges/configuration and does not cover all filesystems equally.
- **Database consistency:** scanning, duplicate hashing, monitoring, and operations all touch shared metadata. Coordinate per root and invalidate directory totals, FTS/search, duplicate cache/results, and history at well-defined transaction boundaries.
- **History retention:** unbounded snapshots and journal manifests can grow indefinitely. Add explicit retention, bounded queries, and predictable cascade/cleanup rules without removing active recovery records.
- **Milestone size:** safe operation infrastructure plus contextual integration is already a major release; reliable monitoring, historical trends, recovery, and performance work add another. The 6A/6B gates keep all objectives visible while reducing pressure to ship unsafe partial operations.

## Acceptance criteria

### Milestone 6A — Safe file management

- Every supported operation is represented by a typed, immutable, expiring preview; the preview lists every affected item and accurate scope/count/bytes/conflicts. Backend revalidation binds execution to exact reviewed identities and invalidates stale previews.
- Move, rename, and delete use one Rust-controlled operation system and Windows Shell adapter. Delete explicitly targets Recycle Bin; unavailable recycle behavior fails without permanent deletion. There is no overwrite, silent merge, collision rename, arbitrary shell, or arbitrary-path command.
- Every verified successful item is reconciled into SQLite directly from its executor outcome: delete updates missing state; file move/rename updates its indexed path/name/parent and FTS; folder move/rename updates all indexed descendants; folder delete updates its subtree; affected directory totals/treemap/search/duplicate/Intelligence state are correct immediately. No full selected-root reindex is required for a known successful operation.
- Partial operations update only individually verified successes; failed/skipped entries remain unchanged; ambiguous outcomes and DB failures persist a dirty scope and schedule targeted refresh, escalating to full-root reconciliation only when needed. Unrelated index entries remain unchanged.
- Per-item operation and index-reconciliation status is durable. Startup can idempotently reconcile a uniquely verified side effect across the filesystem/database crash gap; ambiguous states require review/reconciliation and never optimistic index edits. Existing complete scans still reconcile external filesystem changes correctly.
- Watchers do not redundantly apply Atlas-originated operation echoes, but mismatched/unmatched events still reconcile as possible external changes. Operation history is separate; no storage snapshot is written for each file action.
- Move/rename undo works only after identity/collision validation; delete is labeled recoverable only when the chosen restore mechanism is verified.
- Open in Explorer selects a file or opens a folder; Open uses the default app for an explicitly chosen validated file. Both handle moved/missing/inaccessible entries gracefully and expose no model-controlled execution.
- Explorer, Search, Overview/treemap, Intelligence, and structured Assistant results expose shared, keyboard-accessible contextual actions. Bulk actions enumerate and review exact items. AI can only open a preview for user review.
- Activity shows operation outcomes and truthful recovery state. Rust, Windows fixture, crash-recovery, UI, and security tests pass; Windows verification results and limitations are recorded.

### Milestone 6B — History and monitoring

- Local per-root and aggregate indexed-storage snapshots show time, scan coverage, and root freshness; growth/trend calculations are reproducible and retention-bounded.
- Watchers are restricted to active selected roots, use bounded resources, coalesce events, and update/reconcile metadata without reading contents. Overflow, downtime, root changes, or unsupported filesystems mark coverage dirty until a verified reconciliation completes.
- Snapshot and event histories distinguish observed changes from reconstructed scan changes; no claim of perfect monitoring or last-opened-time intelligence is made.
- Existing scan, duplicate, storage, and AI behavior remains correct, bounded, and usable with Ollama unavailable. Synthetic performance/reliability tests and migration integrity checks pass; release docs state filesystem limitations.

### Full milestone completion

Both 6A and 6B acceptance sections are satisfied. If one track is deferred, report Milestone 6 as incomplete and preserve the original remaining objectives in the roadmap.

## Platform references

- Microsoft documents `IFileOperation` as the Windows Shell interface replacing `SHFileOperation`, supporting move/rename/delete and per-item progress/error handling, and requiring a single-threaded apartment: [IFileOperation](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nn-shobjidl_core-ifileoperation).
- `IFileOperation::SetOperationFlags` documents `FOFX_RECYCLEONDELETE`, `FOFX_ADDUNDORECORD`, and other operation flags; Explorer's undo stack is session-held and is not Atlas's durable journal: [SetOperationFlags](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-ifileoperation-setoperationflags).
- Windows documents `ReadDirectoryChangesW` buffer overflow behavior and the need to enumerate/reconcile when changes are lost: [ReadDirectoryChangesW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-readdirectorychangesw).
- `FILE_ID_INFO` supplies volume serial and 128-bit file identity when supported by the filesystem: [FILE_ID_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_id_info).
- `SHOpenFolderAndSelectItems` opens Explorer with specified items selected; `ShellExecuteW` opens a validated file/folder through the Shell: [Shell functions](https://learn.microsoft.com/en-us/windows/win32/shell/functions), [ShellExecuteW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shellexecutew).

These references guide design only. They do not replace target-Windows testing of Atlas's Rust bindings, Shell flags, Recycle Bin results, or supported filesystems.

### Monitoring correctness and watcher reliability follow-up � 2026-12-11

Pass 1 now persists watcher notification loss as dirty root/subtree state, invalidates cached folder aggregates, and emits scoped `atlas://browse-invalidated` events. Overview and Explorer batch watcher events and refresh only affected map/page scopes while keeping unrelated cached Explorer paths. Settings provides an in-app restart action for unavailable/stopped monitors; the action explicitly requires a later full selected-root scan to restore index confidence. Full scans capture a dirty-scope watermark at start and atomically resolve only prior scopes with the scan-boundary snapshot. Newer event scopes remain dirty. Rust and UI tests cover dirty persistence, scan watermark/idempotency, incomplete scans, and scoped invalidation.

This follow-up does not claim that monitoring is lossless or that a restart reconciles the filesystem. Native interactive walkthrough, injected OS notification loss, and long-running watcher stress remain to be verified. Milestone 6 remains in progress until all 6A/6B criteria and desktop verification are satisfied.

## Pass 2 implementation status - 2026-12-12

Per-root history discovery/retrieval, removed-root retention, watcher-triggered snapshotting, duplicate suppression, coverage gating, monitor status messaging, and focused Rust fixtures are implemented in the current worktree. Per-root history identifies locations by stable root ID and full path, shows timestamp/source/coverage, and limits displays to 30 samples while retaining at most 400 per root. Watcher snapshots are created only after a bounded targeted refresh with a current complete full-scan baseline, ready aggregates, no dirty scopes, and no active scan. Unchanged root and aggregate totals are suppressed. Root-level changes, overflow, dirty state, or ambiguous scopes remain dirty and require a full selected-root scan.

Automated Pass 2 verification passed on 2026-12-12. Pass 2 remains in progress because no native desktop workflow or live watcher burst was exercised; Milestone 6 remains incomplete pending those checks. Watchers remain advisory; no claim of complete filesystem event capture or automatic downtime reconciliation is made.


## Pass 3 implementation status - 2026-12-12

Operation reconciliation and startup recovery now treat journal/index write errors as failures instead of suppressing them. Index reconciliation failure records a dirty scope and invalidates root aggregate confidence while leaving the indexed item unchanged. If recovery cannot persist an interrupted item outcome, startup recovery returns an error and preserves the running/pending journal for retry. Confirmed unchanged-source failures remain indexed as-is without being mislabeled ambiguous; uncertain outcomes stay review-required and dirty. Recovery does not retry filesystem operations, and terminal records are not processed again.

New SQLite fault-injection tests cover failed index writes, failed recovery outcome writes and subsequent retry, and repeated recovery. `cargo test --manifest-path src-tauri/Cargo.toml --lib` passed (81 passed, 0 failed, 1 ignored), including the existing Windows disposable-fixture move/rename/recycle test. Verification also passed: `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check`, `cargo check --manifest-path src-tauri/Cargo.toml`, `npm.cmd run test:ui` (29 passed), `npm.cmd run build`, `npm.cmd run tauri -- build --no-bundle`, and `git diff --check`. The native build produced `src-tauri/target/release/atlas.exe` and was not launched for a manual Activity/undo walkthrough. Milestone 6 remains in progress; existing watcher, desktop, and broader recovery limitations above still apply.


## Final Windows validation status - 2026-12-12

The final automated verification passed: formatting check; full Rust suite (81 passed, 0 failed, 1 ignored); cargo check; UI tests (29 passed); frontend production build; Tauri no-bundle build; and git diff --check. The release executable was built at src-tauri/target/release/atlas.exe.

A 13-file synthetic fixture was created at C:\Users\elect\AppData\Local\Temp\Atlas-M6-final-validation-c3c148f25157469b8526b8a5892e1732\fixture-root with nested academic/project folders, duplicate files, and operation-specific files. Atlas failed to expose a targetable desktop window: its first isolated-profile launch failed WebView2 creation with 0x800700AA (resource in use); the retry with an isolated WebView2 profile remained without a visible window. The retry process was stopped. No root was selected in Atlas, so no actual scan, navigation, search, operation, Activity/Undo, watcher, or UI storage-history flow was completed. The existing automated Windows Shell fixture remains limited to the Shell adapter and is not a substitute for app UI validation.

Milestone 6A/6B are **not ready to mark complete**. Desktop and live-filesystem acceptance criteria remain unverified due to this WebView2 launch blocker. The generated fixture/profile remain in the temp directory for follow-up inspection. No commit or push was made.

## Development desktop validation retry - 2026-12-12

The requested `npm.cmd run tauri -- dev` workflow was attempted with task-specific temporary `APPDATA` and the existing synthetic fixture. Vite started at `http://localhost:1420/`. On the first attempt the Rust app panicked during WebView2 creation with `0x800700AA` (resource in use). A Vite lock record from that run referenced PID 32852; the PID was verified exited and only that generated stale lock file was removed. The next clean dev attempt started Vite and `target/debug/atlas.exe`. With a task-specific WebView2 data folder, the process remained alive with a blank title, but Windows desktop inventory exposed no Atlas window; the task-owned process was stopped. No unrelated process or Windows WebView setting was changed.

The retry behavior does not establish whether the issue is an app window-creation defect or a desktop/WebView2 environment limitation. The isolated app-data profile had no roots; the normal profile was not launched because startup would attach watchers to every existing selected root and mark them dirty. The fixture from the prior section remains unselected and unchanged. No manual application, file-operation, Activity/Undo, watcher, or storage-history workflow was completed. Milestone 6 remains incomplete pending a visible dev window and those manual validations.
Closure-pass verification on 2026-12-12: `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check` passed; `cargo check --manifest-path src-tauri/Cargo.toml` passed; full `cargo test --manifest-path src-tauri/Cargo.toml` passed (81 passed, 0 failed, 1 ignored); `npm.cmd run test:ui` passed (29); `npm.cmd run build` passed; `npm.cmd run tauri -- build --no-bundle` passed and produced `src-tauri/target/release/atlas.exe`; `git diff --check` passed. No Atlas process or Vite listener remains from this validation. Git worktree changes remain uncommitted as before.