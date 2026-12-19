# Atlas

**Atlas** is a local-first Windows desktop storage analyzer, search engine, and safe file-management workspace built with **Rust, Tauri 2, SQLite (FTS5), TypeScript, React, and Tailwind CSS**.

## Core Capabilities

- **Batched Filesystem Indexing & Monitoring:** Traverses user-selected roots (`walkdir`, skipping symlinks and Windows reparse points), batches metadata writes in 512-row SQLite transactions, tracks per-root scan coverage, and monitors active directories via `ReadDirectoryChangesW`.
- **Fast Search & Hierarchical Storage Analytics:** Uses a 12-migration SQLite schema with FTS5 prefix indexing, keyset pagination, and recursive CTE directory-usage rollups maintained incrementally via ancestor deltas (verified up to 3M synthetic entries).
- **Multi-Stage Exact Duplicate Detection:** Shortlists same-size files, computes 64 KiB partial and 1 MiB buffered full SHA-256 hashes cached against Windows file identity, and verifies matches byte-for-byte before confirming duplicate groups.
- **Safe, Preview-First File Operations:** Executes Move, Rename, and Recycle Bin Delete workflows through expiring SHA-256-bound plans, live file-identity revalidation, Windows COM `IFileOperation`, per-item journaling, and index reconciliation.
- **Bounded Local Assistant (Ollama):** Connects to a local Ollama instance (`127.0.0.1:11434`, default `qwen3.5:4b`) over raw TCP sockets with deterministic intent routing and seven read-only tools constrained strictly to canonicalized active roots—never exposing shell access, arbitrary paths, or destructive mutations.

## Architecture Overview

- **Backend (`src-tauri/`):** Rust + Tauri 2 exposing 39 IPC commands over a WAL-enabled SQLite database, background `spawn_blocking` workers for scans/hashing/aggregations, and Windows Shell/COM adapters.
- **Frontend (`src/`):** React 19, TypeScript, and Tailwind CSS workspace featuring Overview dashboards, paginated directory Explorer, interactive Storage Map treemaps, Duplicate investigation views, Activity history, and an Assistant panel.

## Prerequisites (Windows)

- **Node.js & npm**
- **Rust** (with the `x86_64-pc-windows-msvc` toolchain)
- **Microsoft C++ Build Tools**
- **WebView2 Runtime** (included on Windows 10/11)

## Running & Testing

The browser opens the Dusk demo. It uses illustrative storage totals, a small
sample file list and keyword matching for assistant queries. It does not read
local files or connect to Ollama. The static site can also be served directly
from `public/site/` or the built `dist/site/` directory.

`npm run tauri dev` launches the Dusk desktop workspace with the native index
and file operation safeguards. Overview shows the latest 30 storage samples
within the chosen period and groups up to 30 recently modified files by size.
The separate Storage map view explores the selected location. With a fresh
index, choose a location in Settings and run a metadata scan to populate it.

```bash
# Install frontend dependencies
npm install

# Open the Dusk browser demo with sample data
npm run dev -- --open

# Run the full Tauri desktop app in development mode
npm run tauri dev

# Build the production frontend bundle
npm run build

# Run Rust backend tests (86 unit & integration tests)
cargo test --manifest-path src-tauri/Cargo.toml

# Run frontend tests (30 tests)
npm run test:ui

# Run the synthetic scale benchmark (100K / 1M / 3M entries)
cargo test --manifest-path src-tauri/Cargo.toml benchmark_directory_totals_at_plan_scales -- --ignored --nocapture
```
