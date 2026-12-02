# Atlas

Atlas is a local-first Windows desktop workspace for understanding and managing files. The approved stack is Tauri 2, React, TypeScript, Tailwind CSS, Rust, and SQLite.

## Current milestone

Milestone 1 establishes the desktop shell, navigation, design tokens, Tauri command boundary, local SQLite startup, and schema migration baseline. The feature sections are intentionally inactive until their implementation milestones.

The app creates its SQLite database under the operating system's per-user application-data directory. It does not scan folders or read file contents in this milestone.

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
