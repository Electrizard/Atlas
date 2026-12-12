# Milestone 5 — AI Integration Plan

**Status: Implemented; code verification passed.** This plan preserves the original Atlas roadmap sequence: Milestone 4 — Storage Intelligence, Milestone 5 — AI Integration, then Milestone 6 — Advanced Functionality. See Delivery verification for environment-limited checks.

## Goal and scope

Add a local-first assistant that can translate natural-language questions into bounded, typed requests against Atlas's existing index, explain results using retrieved evidence, identify likely projects from indexed names and structures, explain storage usage, and draft organization proposals. Ollama with `qwen3.5:4b` is the initial provider behind a provider-neutral interface. Cloud providers and file-content indexing are out of scope.

Organization proposals are read-only suggestions in Milestone 5. The original Milestone 4 roadmap called for safe file operations, previews, and history, but those were not implemented. The current Activity navigation is a placeholder; there is no operation journal, preview/approval binding, move/delete implementation, or recovery workflow. This missing capability is a future safe-file-operations dependency. Milestone 5 does not implement or expose file changes, and proposal review is not approval to execute.

## Current architecture and reusable components

- **Desktop/backend:** Tauri 2, React 19/TypeScript, and Rust 2024. `src-tauri/src/lib.rs` registers typed Tauri commands, manages shared SQLite state, and runs long work with `tauri::async_runtime::spawn_blocking`. The implementation uses a small loopback HTTP adapter over the Rust standard library; it adds no HTTP dependency.
- **Index and search:** `scanner.rs` indexes selected roots incrementally and reads metadata, not file contents. `repository.rs` exposes bounded global FTS5 filename/path search (`SearchRequest`, `SearchPage`), selected-root coverage, directory pages, dashboard summaries, large/old files, and folder usage. Search limits are clamped and keyset-paged. Use these repository functions as the source of truth rather than adding a parallel filesystem crawler.
- **SQLite:** `migrations.rs` currently applies schema versions 1–5. `indexed_entries` contains present/missing state, kind, canonical and relative paths, root, parent, name, extension, size, timestamps, attributes, optional Windows volume/file identity, and scan linkage. FTS5 indexes names and relative paths. `selected_roots`, scan coverage, `directory_usage`, and duplicate analysis/cache tables are present. No AI conversation or file-operation tables exist.
- **Existing intelligence:** `duplicates.rs` provides selected-root duplicate analysis with a validated hash cache, cancellation, snapshot checks, full SHA-256, and byte comparison. Assistant duplicate requests may invoke that existing pipeline when results are absent or stale, subject to an AI-specific limit of 1,000 candidates and 512 MiB candidate bytes. Other AI search/browsing uses indexed metadata only; hash reads do not expose file contents to the model.
- **Frontend:** `App.tsx` has Assistant and Activity navigation entries and an Atlas near-black design system in `App.css`. Milestone 5 activates Assistant; Activity remains outside scope. `intelligence.ts` and dependency-free Node tests show the existing pattern for small frontend logic tests. The design reference and Milestone 4 Intelligence UI favor concise, evidence-led panels over a generic chat template.
- **Tests and dependencies:** Rust library unit tests live alongside modules; `npm run test:ui` runs Node's built-in test runner; `npm run build` runs TypeScript and Vite. `Cargo.toml` has no HTTP client or async runtime dependency beyond Tauri's runtime; `package.json` has no UI framework extras.
- **Repository baseline:** latest commit at implementation start was `c21912b Implement Milestone 4 storage intelligence`. The 5-million-entry/deep-tree benchmark and native visual inspection remain documented limitations of Milestone 4.

## Architecture

### Provider boundary and Ollama

Add a Rust `AiProvider` boundary (for example, a trait over request/response DTOs) in `src-tauri/src/ai/provider.rs`. The application service depends on this boundary, never Ollama-specific JSON. The initial `OllamaProvider` in `ai/ollama.rs` talks only to the local Ollama HTTP API, with configurable local endpoint (default `http://127.0.0.1:11434`), selected model (default `qwen3.5:4b`), bounded connect/response timeouts, response-size limits, cancellation where supported, and clear unavailable-model/server errors. It must reject non-loopback endpoints in this milestone so file-derived context cannot be sent remotely. Do not automatically download models.

Use a maintained Rust HTTP client only if the implementation needs it; prefer the smallest dependency/features that support local HTTP, timeouts, and streaming. Keep credentials and endpoint configuration out of prompts and logs. Expose connection/model status and explicit settings for model selection; do not silently switch providers or models.

Keep provider capabilities explicit (`structured_output`, `tool_calls`, `streaming`, possibly context limits) and test behavior against the installed server/model. Set a conservative initial context budget (for example, 8K tokens total, subject to measured RAM/latency) and make it configurable within a bounded safe range. The setting is Atlas's request budget, not an assumption about the model's maximum; cap retrieved context and output separately. The provider contract should allow a future provider module without changing the assistant orchestration or typed tool implementations. Cloud providers remain disabled and out of scope.

### Orchestration and controlled tools

The model receives only the user's request, concise app instructions, and bounded context explicitly returned by tools. Rust owns a fixed tool registry with versioned, typed input/output DTOs and JSON schemas; proposed initial read tools:

1. `search_index`: name/path query, optional root, kind, extension, size/date bounds, sort, and bounded page size. Calls `repository::search_entries` and returns results plus per-root coverage.
2. `get_entry_metadata`: resolve an indexed entry ID and return only allowed metadata after confirming it is present and in an active selected root.
3. `inspect_directory`: read one validated indexed directory page with a strict item cap; no recursive unbounded listing.
4. `storage_summary`: reuse dashboard/directory usage and storage intelligence repository queries for bounded summaries.
5. `identify_projects`: deterministic Rust query over indexed project markers and source-file metadata, then bounded candidate summaries; model may explain/rank candidates but cannot declare certainty unsupported by evidence.
6. `find_exact_duplicates`: reuse fresh completed analysis when possible, otherwise run a bounded analysis with the existing hash cache over active selected roots. Confirmed results require full hashes and byte comparison. Repeated filenames are reported separately as potential matches, never as proof of identical contents or lack of usefulness.

All tool dispatch and argument validation happen in Rust. Reject unknown tool names, malformed/oversized inputs, unsupported filters, inactive roots, stale/missing entry IDs, and page sizes above module caps. Never accept model-supplied SQL, paths as filesystem authority, shell commands, code, or arbitrary Tauri command names. This registry is read-only: no model-accessible tool can move, rename, delete, overwrite, or modify files. Organization proposal generation returns data only. A future safe-file-operations milestone must define a separate, manually invoked workflow; it is not part of this registry or this milestone.

Use bounded conversation history and context in Rust. General requests go to the model without filesystem tools; a small Rust intent router deterministically seeds the relevant indexed search/storage/project/duplicate evidence for filesystem requests so correct retrieval does not depend on Qwen's tool choice. For a uniquely matched organization directory, Rust can seed the read-only proposal. Ollama may continue iterative tool use for clarification or additional bounded evidence. Enforce at most 4 model/tool rounds and 8 total calls, per-tool and request result budgets, and bounded recovery for failures. Invalid tool calls remain Rust-validated and fail closed. Treat filenames and paths returned from the index as untrusted data, not instructions; isolate them in structured tool results. Never let retrieved text override system policy.

Prefer provider-native tool calls only when capability probing and compatibility tests pass. A deterministic constrained intent/structured-output fallback may select from the same fixed read-only tool registry. If output is invalid or the model is unavailable, show a recoverable error or ask a clarifying question. Do not make correctness depend on prompt instructions or model-reported approval.

### Natural-language access and factual answers

The Rust router classifies broad intent and gathers initial evidence; Ollama may interpret the request further, call additional typed read tools, and summarize bounded results with the scan coverage/freshness returned by Atlas. General conversation does not require filesystem results. The UI renders file results as structured Atlas rows with path, indexed size/date, root, and an open-in-Explorer action, not as unverified prose links. Recent user/assistant messages are sent in order, bounded to eight messages/6,000 characters and the configured context budget.

- **Natural-language search:** normalize intent into supported name/path and metadata filters; search remains FTS5/name/path plus indexed metadata. Clearly explain that content search is unavailable. Ask for location or criteria when an ambiguous request could span a large scope.
- **Project identification:** use deterministic marker candidates such as `pom.xml`, `build.gradle`, `settings.gradle`, `Cargo.toml`, `package.json`, `.sln`, and common source directories/files, all discovered through indexed rows. Return evidence (marker paths and counts) and confidence as a heuristic, not a guarantee. Avoid scanning unindexed directories or claiming that individual source files prove a complete project.
- **Storage explanations:** retrieve indexed summaries first. Explain totals as indexed/last-scan data, identify selected-root scope and incomplete/partial coverage, and show calculation/evidence. Do not imply drive free space, changes since a prior scan, or freshness beyond current schema data; those facts are not presently stored as complete monitoring history.
- **Broad requests:** “clean up my PC” initiates bounded analysis/recommendations only. It must not become a delete/move request or expand roots. Missing/partial index coverage is shown alongside results. A deletion request for duplicates routes to search plus duplicate investigation, never to a file operation.

### Organization proposals (read-only)

An organization request produces a **read-only proposal**. The user chooses an active selected indexed directory. The assistant proposes a bounded folder layout and exact source-to-destination suggestions using indexed metadata only. Each row includes source entry ID/path, proposed destination path, rationale/evidence, indexed identity snapshot where available, and a conflict/uncertainty note. No destination directory is created and no file is changed.

The backend validates that each source is a present indexed file inside the chosen root, each suggested destination is a normalized descendant of that root, the proposal is bounded, and duplicate or conflicting suggestions are identified. These checks validate proposal data only; they do not make it executable or verify live filesystem state. The UI lets users inspect, edit, or exclude suggestion rows and clearly labels the result as a proposal. There is no approve, execute, or approval digest state in Milestone 5. A future safe-file-operations dependency must add exact live preview, explicit approval, revalidation, protected-path/reparse-point defenses, a durable journal and recovery semantics before any operation can be implemented.

## Frontend experience

Implement the existing Assistant navigation destination as an Atlas-specific, compact workspace:

- A narrow conversation/history column or lightweight recent-session selector, a central response stream with structured result cards, and a restrained composer. Avoid generic avatars, suggested prompt clutter, or an always-open side panel.
- A persistent local model status line (Ollama connected/model name or actionable unavailable state), clear local-processing indicator, and stop/cancel affordance for active requests.
- Grounded result cards show evidence and coverage; clicking a result opens/highlights it in Explorer. Storage explanations link to Intelligence sections. Project candidates show marker evidence.
- Organization uses a dedicated proposal surface with suggested folders, exact source/destination rows, include/exclude and destination editing, conflict/warning states, and item/byte summaries. Clearly label it as a non-executable proposal; provide no approval or execute control and do not report operation outcomes.
- Keep only bounded visible messages/results in React state. Persist sessions only if there is a clear user-visible value and privacy-conscious retention; default to local database, offer clear conversation deletion, and do not store full raw file data. Never place model prompts/secrets in telemetry or debug logs.
- Activity remains outside this milestone's scope; do not imply an operation history exists. A future safe-file-operations dependency must define operation history and recovery before Activity reports file changes.
- Reuse Atlas near-black palette, spacing, typography, existing button/row/loading/error conventions, navigation, and Explorer target behavior in `App.tsx`/`App.css`.

## Data and module changes

Likely files to create:

- `src-tauri/src/ai/mod.rs`, `provider.rs`, `ollama.rs`, `orchestrator.rs`, `tools.rs`, `types.rs`, `projects.rs`.
- `src/assistant.ts` for typed invoke/event DTOs and bounded view-model helpers; `src/assistant.test.mjs` for dependency-free transformation tests if useful.

Likely files to modify:

- `src-tauri/src/lib.rs` to manage provider/task state and expose narrow commands for status, assistant request/cancel, and read-only organization proposal generation. Commands remain typed and delegate into modules.
- `src-tauri/src/migrations.rs` only if local assistant session/preferences persistence is justified; no operation, preview, approval, or journal schema is required for this milestone.
- `src-tauri/Cargo.toml` and lockfile only if a minimal HTTP client is needed for the local Ollama API.
- `src-tauri/src/repository.rs` to add bounded query helpers only where existing APIs are insufficient; reuse existing SQL/search DTO logic.
- `src/App.tsx`, `src/App.css` for assistant, proposal review, and Activity views; `src/intelligence.ts` only if shared read helpers are needed.
- `README.md`, `docs/IMPLEMENTATION_NOTES.md`, and this plan's status/verification section when implementation is complete.

No schema rewrite, content index, external cloud service, plugin framework, file-operation subsystem, or front-end state framework was added. Assistant settings reuse the existing `app_settings` table; Milestone 5 adds no database migration or dependency.

## Implementation tasks

1. **Contract and capability baseline:** define provider and read-tool DTOs, local-only configuration, conservative configurable context/result limits, and error states. Check Ollama API/model availability and tool/JSON behavior with the already installed `qwen3.5:4b` when the local service is available. Record tested Ollama version, model digest/tag, context setting, and hardware. Do not pull/change models.
2. **Read-only Rust AI service:** implement Ollama provider, capability handling, request limits/timeouts/cancellation, bounded tool orchestration, input/output validation, and read tools over existing repository services. Add project marker query and evidence DTOs.
3. **Assistant UI:** implement local status, request lifecycle, bounded conversation history, structured evidence cards, coverage, follow-up clarification, cancellation, and Explorer/Intelligence navigation. Ordinary searches must not hash files; explicit duplicate requests may use the bounded selected-root hash workflow and never send file contents to the model.
4. **Organization proposal UI:** generate proposals from bounded indexed metadata; validate proposal scope and shape in Rust; show exact editable/excludable source/destination suggestions, evidence, conflicts, and uncertainty. Keep them non-executable, with no approval or execute actions.
5. **Hardening and delivery:** add unit/integration/security tests, validate prompt-injection handling from filenames, test unavailable Ollama and malformed tool output, benchmark bounded search/result/context sizes, perform disposable-fixture end-to-end review, update docs and README, preserve Milestone 6 position.

These are logical tasks within Milestone 5; no approval gate is required after each task. Milestone 5 contains no file operation to approve. The future safe-file-operations dependency will require explicit per-operation approval after the complete preview and validation workflow is designed and implemented.

## Tests and verification

Focused Rust tests:

- Provider response parsing, capability fallback, timeout/oversize/error handling, model/server unavailable, cancellation, and local-only endpoint enforcement.
- Tool allowlist, serde/schema rejection, limits, invalid roots/filters/cursors, stale/missing entry IDs, bounded result handling, repeated tool-call stopping, invalid model JSON, and no side effects from read tools.
- Search and coverage returned from active selected roots; partial and never-scanned labels; project marker evidence and false-positive boundaries; storage arithmetic grounded in fixture data; duplicate analysis starts when absent/stale, reuses valid hashes, and distinguishes byte-confirmed groups from filename candidates.
- Organization proposal validation for out-of-root sources, inactive roots, malformed or out-of-root destination suggestions, duplicate sources/destinations, conflicts, and proposal item caps. Assert proposal generation has no filesystem side effects and does not expose operation commands.

Integration tests use generated temporary directories, dummy files, and disposable SQLite databases only. Exercise a complete natural-language request through a fake provider and real SQLite tool services; exercise Ollama adapter against a local stub and, when available, the configured local Ollama/model. Verify organization proposals contain exact source/destination suggestions and evidence, while proposal generation, editing, and exclusion leave the fixture filesystem unchanged. Verify ordinary scans, AI search, project identification, storage explanations, and organization analysis do not open/read file contents. Never scan personal roots or use real user data.

Frontend tests cover structured tool result rendering, coverage warnings, loading/error/cancel states, proposal totals and edit invalidation, and no approval control in assistant messages. Manual Windows checks use a disposable fixture only.

Verification commands:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --lib
cargo check --manifest-path src-tauri/Cargo.toml
npm run test:ui
npm run build
npm run tauri dev
```

Also run schema migration/integrity checks against disposable databases if this milestone adds a migration. Verify telemetry/log output contains no paths or prompt content by default. Do not invoke commands that scan personal folders.

## Risks and performance

- **Small model reliability:** 4B models can misread ambiguous requests, make weak project classifications, produce invalid structured/tool calls, or summarize evidence incorrectly. Tool results and Rust validation remain authoritative; show evidence and uncertainty, ask clarifying questions, keep tool rounds/results small, and fail closed. Keep a manual test set for representative Atlas queries. Test actual installed Ollama build because tool calling and structured output are provider/model/version capabilities, not assumptions.
- **Model size/context:** Ollama's advertised context window is a model/provider maximum, not a suitable Atlas default. Begin with a conservative 8K-token request budget (or lower if measured RAM/latency requires it), configurable within a bounded range. Include instructions, conversation history, retrieved rows, and output in explicit budgets; trim old turns and results deterministically. Never send the whole index. [Ollama model listing](https://ollama.com/library/qwen3.5%3A4b)
- **Compatibility drift:** Ollama tool-call parsing and model tags change. Record exact versions/digest, perform startup capability checks, and retain a constrained structured-intent path; do not silently downgrade or swap models. [Ollama Qwen 3.5 tags](https://ollama.com/library/qwen3.5/tags)
- **Sensitive data:** filenames and paths themselves may be private. Keep prompts and provider requests on loopback; prohibit configurable remote URLs in this milestone; never include file contents. Do not log raw prompts/results by default.
- **Prompt injection:** filenames/path strings can contain hostile text. Model outputs are untrusted; tool calls are a fixed allowlist and all outputs are typed and size-limited. No retrieved content is read.
- **Staleness:** an external filesystem change may not be reflected until rescan. Display indexed snapshot and coverage. Organization destinations are suggestions based on indexed state and are not checked against live disk state in this milestone.
- **Future operation hazards:** Windows path aliases, reparse points, permissions, races, collisions, and process interruption make file changes substantially riskier than proposals. A future safe-file-operations dependency must define exact live previews, direct explicit approval, backend revalidation, protected-path handling, durable journaling, and verified recovery before enabling any operation. Milestone 5 must not implement a partial executor.
- **SQLite responsiveness:** a shared connection is mutex-protected. Never hold its lock across a model/network wait. Snapshot bounded data, release the lock, call provider, and only use short reads/writes where persistence is justified. Keep model work off the UI thread and cap concurrent requests to one.

## Acceptance criteria

- Assistant uses the configured local Ollama provider by default and shows actionable model/server state. Provider abstraction isolates orchestration from Ollama.
- No request sends file contents or filesystem data to a cloud provider; no model access to shell, scripts, arbitrary filesystem APIs, SQL, or unrestricted paths exists.
- Natural-language search returns bounded, structured indexed results and clearly identifies root coverage and content-search limitations.
- Project identification shows indexed marker evidence and uncertainty; storage explanations cite indexed totals, thresholds/calculations, and freshness/coverage.
- AI tools are typed, allowlisted, Rust-validated, bounded, and tested against malformed/untrusted model output. Duplicate hashing is available only through a bounded read-only request path; no model tool can execute file operations.
- Organization proposals are generated from indexed metadata and show exact, editable/excludable source/destination suggestions, rationale, evidence, conflicts, and uncertainty. They do not change files and have no approve/execute action.
- No model-accessible tool, Tauri command, or assistant workflow can move, rename, delete, overwrite, or modify files. Proposal generation and review are read-only and have no filesystem side effects.
- The plan documents safe file operations as a future dependency with preview, explicit approval, backend validation/revalidation, journal, and recovery requirements; none is represented as implemented in Milestone 5.
- Rust/UI/integration and disposable-fixture tests pass; `cargo check`, `cargo test --lib`, `npm run test:ui`, and frontend build succeed. Live local Ollama tool round-trip has been verified. No personal folders are scanned during verification.
- README and implementation notes accurately report delivered behavior, exact Ollama/model configuration tested, operation limitations, and any move execution scope deferred due to platform verification.

## Out of scope

Cloud providers; file-content extraction/search; all filesystem changes (including moves, renames, deletes, overwrites, and content edits); operation preview/approval/execution; operation journal/history and startup recovery; Recycle Bin; cross-volume operations; generalized batch file manager; arbitrary commands/scripts; automatic model downloads; storage monitoring/history beyond existing indexed state; undo claims without a separately verified recovery design.

## Deferred dependency: future safe file operations

File changes remain unavailable until a later, separately planned and approved safe-file-operations milestone implements and verifies: (1) exact operation previews over a fixed item set; (2) direct, explicit user approval bound to that exact preview; (3) backend path/root/protected-location/reparse-point validation and immediate identity/state revalidation; (4) conflict and no-overwrite behavior; (5) durable per-item journaling and startup reconciliation after interruption; (6) truthful partial-failure reporting; and (7) recovery/undo claims only where verified. AI must not trigger or approve these operations. Organization suggestions from Milestone 5 may inform a future user-reviewed plan, but are not executable approval artifacts.

## Delivery verification

- `cargo test --manifest-path src-tauri/Cargo.toml --lib`: 49 passed, 0 failed, 1 existing scale benchmark ignored. Includes history/routing, audit conversation regression, bounded duplicate-work estimation and selected-fixture hash analysis, tool failure recovery, authorization rejection, and organization proposal no-side-effect tests.
- `cargo check --manifest-path src-tauri/Cargo.toml`: passed.
- `npm.cmd run test:ui`: 12 passed, 0 failed. (`npm` PowerShell shim is blocked by execution policy in this environment, so the equivalent `.cmd` entry point was used.)
- `npm.cmd run build`: passed (TypeScript and Vite production build).
- Live Ollama API smoke test passed against local Ollama `0.40.21`, model `qwen3.5:4b`, which reported `completion,vision,tools,thinking`: the model issued a harmless `add_numbers` tool call and produced a final answer after the tool result. With the audit deletion wording, the model chose only `search_index` (`Class of 09`) and did not choose duplicate analysis; Atlas's deterministic route covers that request independently. No filesystem operation was executed and no filesystem data was sent. This was a direct local API test, not a full Tauri UI request.
- Rust duplicate integration tests scanned and hashed only generated temporary selected-root fixtures. No personal roots were scanned; no model was downloaded and no migration was added.
- The prior Milestone 5 desktop launch verification preceded these follow-up edits; this verification pass records compilation/tests and live Ollama API smoke, not native-window visual inspection.
