# Atlas

Atlas is a local-first Windows desktop workspace for understanding and managing files. The approved stack is Tauri 2, React, TypeScript, Tailwind CSS, Rust, and SQLite.

## Current milestone

Milestone 6 (Advanced Functionality & File Management) is in progress and not complete. The current uncommitted implementation includes preview-first Move/Rename/Recycle Bin Delete through one Rust operation service, per-item journaling and index reconciliation, shared contextual actions across file-result surfaces, paginated Activity history, identity-checked move/rename undo previews, Windows Recycle Bin handoff, selected-root watcher retries/refresh, and scan-boundary storage history. Indexed-item opening is validated by backend entry ID. Root-wide downtime dirty state still requires a complete selected-root scan; no app-managed Recycle Bin restore exists. Full monitor/crash/performance coverage and a manual visual walkthrough remain outstanding. Automated checks pass; the current Tauri dev command was blocked by an existing Vite process lock, and manual walkthrough is unverified. See [docs/MILESTONE_6_PLAN.md](docs/MILESTONE_6_PLAN.md) for actual scope and limitations.

Milestone 5 (AI Integration) is implemented. Atlas includes a local Ollama assistant with bounded Rust orchestration for general conversation, contextual follow-ups, natural-language indexed search, project identification, storage explanations, duplicate investigation, and read-only organization proposals. The default model is `qwen3.5:4b`; a conservative 8,192-token context budget is configurable in the Assistant view. Atlas does not automatically download models.

Assistant tools cannot move, rename, delete, overwrite, or modify files. Ordinary search uses indexed metadata. An explicit exact-duplicate request can initiate a bounded local hash analysis of same-size candidate files in active selected locations; verified groups require full hashes and byte comparison. The model receives metadata and results, never file contents. Filename matches are only potential duplicates, and Atlas never judges that a file is unnecessary from its name. Organization suggestions show exact indexed source/destination paths and can be reviewed or edited in the UI; they are not executable. See [docs/MILESTONE_5_PLAN.md](docs/MILESTONE_5_PLAN.md).

Milestone 4 (Storage Intelligence) remains implemented and verified. Atlas provides bounded large-file, recursive folder-size, older-file, and empty-folder views; user-started exact duplicate analysis; and explainable review recommendations. Duplicate analysis uses streamed hashes, retains snapshot-valid cache entries, and reports stale or interrupted results clearly. Ordinary scanning and browsing remain metadata-only.

Milestone 2's explicitly selected roots, incremental metadata scans, directory indexing, global filename and metadata search, and per-root scan coverage remain the foundation. See [docs/MILESTONE_3_PLAN.md](docs/MILESTONE_3_PLAN.md) and [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md) for delivered behavior and verification.

The app stores its SQLite database under the operating system's per-user application-data directory. Verification used disposable dummy files only; no personal folders or drives were scanned.

The completed Milestone 4 plan and implementation notes are in [docs/MILESTONE_4_PLAN.md](docs/MILESTONE_4_PLAN.md) and [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md). Milestone 5 implementation notes and limitations are recorded in [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md).

Large-index browsing and incremental aggregate maintenance are documented in [docs/SCALABILITY_AND_BROWSING_ARCHITECTURE.md](docs/SCALABILITY_AND_BROWSING_ARCHITECTURE.md). The 100k, 1M, and 3M synthetic aggregate benchmarks have completed. This technical initiative remains in progress pending native Explorer/Storage Map walkthrough and larger-scale native contention validation; automated tests use disposable fixtures and do not scan C:.

Responsiveness and refresh behavior follow-up: Overview and Explorer now retain same-scope results during refresh and reuse mounted view state. The dashboard reads cached aggregate totals and performs its SQLite query off the synchronous command path. A live development-window check on the existing C: index measured Explorer/Storage Map transitions at 137–168 ms without starting a scan. Cold-start timing and a long idle refresh observation remain unverified; see [the implementation notes](docs/IMPLEMENTATION_NOTES.md) and [the browsing architecture](docs/SCALABILITY_AND_BROWSING_ARCHITECTURE.md).

## Development prerequisites

- Node.js and npm
- Rust with the MSVC toolchain
- Microsoft C++ Build Tools
- WebView2 Runtime

On Windows, Tauri uses WebView2 for rendering. The installer will be configured to ensure that runtime is available. See the [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/) for the current toolchain requirements.

## Run

```powershell
npm install
npm run tauri dev
```

Build the frontend bundle with:

```powershell
npm run build
```

Run the small dependency-free treemap layout tests with `npm run test:ui`.

The current frontend build does not require Rust. A full desktop build does.
