# Atlas

**Atlas** is a local-first Windows desktop storage analyzer, metadata search engine, and preview-first file-management workspace built with **Rust, Tauri 2, SQLite (FTS5), TypeScript, React, and Tailwind CSS**.

<!-- Optional: add a single screenshot of the Overview or Storage Map here -->

## Core Capabilities

- **Incremental Filesystem Indexing & Monitoring:** Traverses user-selected roots (`walkdir`, skipping symlinks and Windows reparse points), commits metadata in 512-row SQLite transactions, preserves prior entries on cancelled or incomplete scans so unvisited files are not falsely marked missing, and monitors active directories via `ReadDirectoryChangesW` with coalesced subtree refreshes.
- **FTS5 Search & Cached Directory Aggregates:** Maintains a trigger-synchronized SQLite FTS5 index for filename/path prefix search with keyset pagination, alongside cached recursive directory totals updated incrementally via ancestor deltas.
- **Multi-Stage Exact Duplicate Detection:** Filters candidates by file size, runs 64 KiB partial SHA-256 and 1 MiB streamed full SHA-256 hashing with metadata-validated hash caching, and verifies matches byte-for-byte before publishing duplicate groups.
- **Preview-First File Operations & Recovery:** Executes Move, Rename, and Windows Recycle Bin Delete workflows through cancellable previews that release the SQLite mutex during filesystem traversal, expiring SHA-256-bound plans, live revalidation, Windows COM `IFileOperation`, per-item journaling, and SQLite reconciliation for partial failures.
- **Bounded Local Assistant (Ollama):** Connects to a local Ollama instance (`127.0.0.1:11434`, default `qwen3.5:4b`) with deterministic intent routing, execution budgets, and seven allowlisted, Rust-validated tools constrained to active indexed roots—never exposing shell access, arbitrary paths, or filesystem mutations.

## Architecture Overview

- **Backend (`src-tauri/`):** Rust + Tauri 2 command layer over a WAL-enabled SQLite database, background `spawn_blocking` workers for scans/hashing/aggregate rebuilds, and Windows Shell/COM adapters.
- **Frontend (`src/`):** React 19, TypeScript, and Tailwind CSS workspace with Overview dashboards, paginated directory Explorer, Storage Map treemaps, Duplicate analysis, Activity history, and an Assistant panel with stale-response protection.

## Synthetic Scale Benchmark

An ignored Rust harness (`benchmark_directory_totals_at_plan_scales`) evaluates SQLite aggregate construction, subtree repair, and paginated directory browsing on **in-memory synthetic indexes of up to 3M file records** (100 top-level folders, a 32-level nested chain, and 90% of files concentrated in one wide folder).

- **Scope caveats:** FTS5 synchronization triggers are disabled, physical filesystem enumeration is excluded, and query timings reflect warm in-memory samples—these numbers measure aggregate/browsing behavior, not end-to-end disk scanning or FTS5 search.
- **Observed trade-off:** On the 3M skewed fixture, full aggregate rebuild took ~31.8 s whereas targeted repair of the 2.7M-file wide subtree took ~186.3 s (vs. ~1.8 s for a deep leaf repair), illustrating why incremental repair isn't always faster than a full rebuild on highly skewed directory trees.

## Prerequisites (Windows)

- **Node.js & npm**
- **Rust** (`x86_64-pc-windows-msvc` toolchain)
- **Microsoft C++ Build Tools**
- **WebView2 Runtime** (included on Windows 10/11)

## Running & Testing

Running the Vite dev server (`npm run dev`) opens a browser demo of the UI using static sample data; it does not read local files or connect to Ollama.

Running `npm run tauri dev` launches the native Windows desktop workspace backed by local SQLite indexing and Windows Shell file operations. With a fresh index, choose a folder in Settings and run a metadata scan to populate the views.

```bash
# Install frontend dependencies
npm install

# Open the browser UI demo with sample data
npm run dev -- --open

# Run the native Tauri desktop app in development mode
npm run tauri dev

# Build the production frontend bundle
npm run build

# Run Rust backend tests (96 automated tests; 1 ignored scale benchmark)
cargo test --manifest-path src-tauri/Cargo.toml

# Run frontend tests (32 automated tests)
npm run test:ui

# Run the synthetic scale benchmark (100K / 1M / 3M entries)
cargo test --manifest-path src-tauri/Cargo.toml benchmark_directory_totals_at_plan_scales -- --ignored --nocapture
