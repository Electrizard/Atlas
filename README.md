# Atlas

Atlas is a local-first Windows desktop workspace for understanding and managing files. The approved stack is Tauri 2, React, TypeScript, Tailwind CSS, Rust, and SQLite.

## Current milestone

Milestone 5 (AI Integration) is implemented. Atlas includes a local Ollama assistant with bounded Rust tools over the indexed filesystem: natural-language filename/metadata search, project-marker identification, indexed storage explanations, completed duplicate-result lookup, and read-only organization proposals. The default model is `qwen3.5:4b`; a conservative 8,192-token context budget is configurable in the Assistant view. Atlas does not automatically download models.

Assistant tools are read-only. They do not read file contents, and they cannot move, rename, delete, overwrite, or modify files. Organization suggestions show exact indexed source/destination paths and can be reviewed or edited in the UI; they are not executable. Future safe file operations require a separate implementation of exact previews, explicit approval, backend revalidation, journaling, and recovery. See [docs/MILESTONE_5_PLAN.md](docs/MILESTONE_5_PLAN.md).

Milestone 4 (Storage Intelligence) remains implemented and verified. Atlas provides bounded large-file, recursive folder-size, older-file, and empty-folder views; user-started exact duplicate analysis; and explainable review recommendations. Duplicate analysis uses streamed hashes, retains snapshot-valid cache entries, and reports stale or interrupted results clearly. Ordinary scanning and browsing remain metadata-only.

Milestone 2's explicitly selected roots, incremental metadata scans, directory indexing, global filename and metadata search, and per-root scan coverage remain the foundation. See [docs/MILESTONE_3_PLAN.md](docs/MILESTONE_3_PLAN.md) and [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md) for delivered behavior and verification.

The app stores its SQLite database under the operating system's per-user application-data directory. Verification used disposable dummy files only; no personal folders or drives were scanned.

The completed Milestone 4 plan and implementation notes are in [docs/MILESTONE_4_PLAN.md](docs/MILESTONE_4_PLAN.md) and [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md). Milestone 5 implementation notes and limitations are recorded in [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md).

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
