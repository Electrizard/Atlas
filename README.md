# Atlas

Atlas is a local-first Windows desktop workspace for understanding and managing files. The approved stack is Tauri 2, React, TypeScript, Tailwind CSS, Rust, and SQLite.

## Current milestone

Milestone 3 (Core Interface) is implemented and verified. The Overview uses live indexed statistics, Explorer browses paged metadata, the storage map aggregates file sizes by folder and type, and global search results open in Explorer. Scans remain user-triggered; Atlas does not read file contents.

Milestone 2's explicitly selected roots, incremental metadata scans, directory indexing, global filename and metadata search, and per-root scan coverage remain the foundation. See [docs/MILESTONE_3_PLAN.md](docs/MILESTONE_3_PLAN.md) and [docs/IMPLEMENTATION_NOTES.md](docs/IMPLEMENTATION_NOTES.md) for delivered behavior and verification.

The app stores its SQLite database under the operating system's per-user application-data directory. Verification used disposable dummy files only; no personal folders or drives were scanned.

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
