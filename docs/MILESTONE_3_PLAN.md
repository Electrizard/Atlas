# Milestone 3 — Core Interface Plan

**Status:** Complete and verified (2026-12-02).

## Goal

Turn the existing shell into a useful daily interface by connecting real indexed metadata to the dashboard, Explorer, and storage treemap. Reuse the Milestone 2 SQLite repository and global search. Keep the near-black visual system, show honest empty/partial states, and never load the full index into the frontend.

## Delivered implementation

- Rust exposes a live dashboard snapshot with present file bytes/count, directory count, largest file, active roots, and per-root coverage.
- A version 3 migration adds a `(root_id, relative_path, entry_state, entry_kind)` index for bounded subtree summaries; SQLite remains authoritative.
- Explorer has location selection, hierarchical breadcrumbs, extension filtering, directory navigation, metadata rows, and stable 100-entry pages. File rows are read-only.
- The treemap summarizes actual immediate directories and individual direct files in SQLite, returns the largest 24 plus an exact `More entries` remainder, drills into directories, and selects file tiles in Explorer. File categories affect color only; they do not create synthetic tiles. Zero-byte entries remain accessible in Explorer without fabricated tile area.
- Global Search retains its FTS5 path and opens a result's parent in Explorer with the match highlighted.
- Empty, never-scanned, partial, loading, and database-error states use real coverage and index data. No scan starts automatically.

## Prioritized implementation stages

### 1. Add bounded read models and Tauri commands

- Define typed Rust responses for a dashboard snapshot (indexed bytes, file count, largest file, active roots, and coverage) and treemap/directory summaries.
- Count file sizes from **present file entries only**; directory entries provide hierarchy and must not be included in byte totals. Include partial, never-scanned, and stale coverage in the response.
- Expose the existing directory-page repository function through Tauri. Add the smallest needed path/breadcrumb lookup so search results and directory rows can open the right Explorer location.
- Design treemap responses as bounded direct-child aggregates, not a list of every file. Return a top-N page plus an accurately sized “Other” remainder when a directory has many children.
- Benchmark SQL plans and response time against synthetic indexes. Prefer queries over existing indexes; add a transactionally maintained directory-aggregate read model only if measured recursive aggregation is too slow. Keep SQLite as the source of truth.

### 2. Connect the real dashboard

- Replace fixed zero/placeholder values with the dashboard snapshot: total indexed file size, file count, largest file, and selected-location/coverage status.
- Show loading, database error, no selected locations, never scanned, partial scan, and complete states distinctly. Never render illustrative colors as real file data.
- Reuse the existing `Overview`, `Stat`, location section, `formatBytes`, and design tokens; extract small components only where it improves reuse.

### 3. Build functional Explorer navigation

- Add root selection, breadcrumbs, parent/back navigation, and a paged directory listing backed by `list_directory_page`.
- Display directories and files with type, size, and modified time; directory rows navigate, while file rows expose metadata only. Do not add file operations in this milestone.
- Keep pages bounded and sorted with stable cursors. Handle empty folders, vanished entries, and incomplete root coverage without implying the entire disk was searched.
- Reuse existing root/exclusion commands and search result types instead of adding a second filesystem index API.

### 4. Build the interactive storage treemap

- Render the backend’s bounded aggregates with a squarified layout. Tile area represents indexed file bytes; deterministic category colors use the existing palette.
- Add hover/focus details for path, size, and item count. Clicking a directory drills into its children; a “show in Explorer” action opens the same location there.
- Preserve size accuracy when limiting visible tiles by including a remainder group. Give zero-byte items a list/detail route rather than implying they occupy meaningful area.
- Keep layout computation limited to the returned aggregate page; do not transfer all indexed entries to React.

### 5. Connect global search and finish the experience

- Reuse the existing Search panel, `search_entries` command, filters, coverage, and keyset cursor.
- Add a result action that opens the result’s root and parent in Explorer and highlights the match. Keep global search usable from both Overview and Explorer.
- Polish loading, errors, empty/partial coverage, keyboard focus, responsive behavior, and reduced-motion states using the existing design system.

## Architecture decisions

- Keep SQLite and Rust as the authoritative query layer; React holds only the current page and bounded visualization summaries.
- Use one shared definition of “indexed size”: sum present file sizes, never directory sizes, and report scope/coverage beside aggregates.
- Preserve the existing FTS5 global search path. Explorer navigation is a destination for a search result, not a second search implementation.
- Prefer read-only backend commands and existing schema/indexes. Only add a migration for aggregate caching if synthetic-scale measurements show a real need.
- Use directory aggregates as treemap nodes, with top-N plus remainder behavior; use the same root/path identifiers as Explorer.
- Keep this milestone to browsing, visualization, and metadata search. Content extraction, AI, cleanup, moves, and deletion remain excluded.

## Reuse map

| Existing piece | Milestone 3 use |
| --- | --- |
| Near-black CSS variables, surfaces, typography, responsive rules | All new views |
| `Icon`, `Stat`, `formatBytes`, `Overview` | Dashboard and shared visual primitives |
| Root management and coverage commands | Dashboard location summary and Explorer root picker |
| `repository::list_directory_page` | New Explorer Tauri command; retain its 500-row cap |
| `repository::search_entries`, `SearchPanel`, search DTOs | Global Search and “show in Explorer” navigation |
| `indexed_entries` FTS and B-tree indexes | Dashboard/treemap/Explorer reads, after plan and scale checks |

## Verification plan

- Rust tests for dashboard totals, multiple roots, directories not double-counted, missing/partial coverage, treemap remainder conservation, and stable directory pages.
- Use generated temporary directories and dummy files only. Never run tests against personal folders or drives.
- Build the frontend and run the Windows Tauri app. Visually verify Overview, Explorer, treemap interactions, Search-to-Explorer navigation, and empty/partial states.
- Exercise large synthetic indexes and inspect query plans/latency before deciding whether aggregate caching is needed. Test Windows 10-compatible builds and Windows 11 where practical.
