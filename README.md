# Atlas

Atlas is a local-first Windows desktop workspace for understanding and managing files. The approved stack is Tauri 2, React, TypeScript, Tailwind CSS, Rust, and SQLite.

## Current milestone

Milestone 2 (Filesystem Engine) is complete and verified. Atlas supports explicitly selected roots and exclusions, incremental metadata scans, directory indexing, global filename and metadata search, and per-root scan coverage. Scans are user-triggered; Atlas does not read file contents in this milestone.

Milestone 3 (Core Interface) is planned in [docs/MILESTONE_3_PLAN.md](docs/MILESTONE_3_PLAN.md). The dashboard treemap and Explorer are still empty/placeholder experiences while their live data views are built.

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

The current frontend build does not require Rust. A full desktop build does.
