import { useCallback, useEffect, useState } from "react";
import type { ReactNode } from "react";
import { isTauri, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./App.css";

type Section = "Overview" | "Explorer" | "Intelligence" | "Assistant" | "Activity" | "Settings";
type AppStatus = { appName: string; database: "ready"; schemaVersion: number };
type SelectedRoot = { rootId: number; canonicalPath: string; contentIndexEnabled: boolean; isActive: boolean };
type RootExclusion = { exclusionId: number; canonicalPath: string };
type ScanStatus = {
  scanId: number;
  rootId: number;
  state: string;
  directoriesVisited: number;
  filesVisited: number;
  entriesSkipped: number;
  entriesAdded: number;
  entriesModified: number;
  entriesUnchanged: number;
  entriesMoved: number;
  entriesMissing: number;
  coverageComplete: boolean;
  errorSummary: string | null;
};
type SearchResult = {
  entryId: number;
  rootId: number;
  rootPath: string;
  entryKind: "file" | "directory";
  canonicalPath: string;
  relativePath: string;
  name: string;
  extension: string | null;
  sizeBytes: number | null;
  modifiedAtNs: number | null;
};
type SearchCoverage = { rootId: number; canonicalPath: string; lastScanState: string | null; lastScanAtUnix: number | null; coverageComplete: boolean };
type SearchCursor = { name: string; sortValue: number; rootId: number; entryId: number };
type SearchPage = { results: SearchResult[]; nextCursor: SearchCursor | null; hasMore: boolean; coverage: SearchCoverage[] };

const primaryNavigation: { label: Section; icon: string }[] = [
  { label: "Overview", icon: "grid" },
  { label: "Explorer", icon: "folder" },
  { label: "Intelligence", icon: "sparkles" },
  { label: "Assistant", icon: "message" },
];

const secondaryNavigation: { label: Section; icon: string }[] = [
  { label: "Activity", icon: "clock" },
  { label: "Settings", icon: "settings" },
];

const sectionDetails: Record<Exclude<Section, "Overview">, { eyebrow: string; title: string; description: string }> = {
  Explorer: { eyebrow: "YOUR FILES", title: "File explorer", description: "Browse and search the locations you choose to index." },
  Intelligence: { eyebrow: "STORAGE INTELLIGENCE", title: "Understand your storage", description: "Find large files, duplicates, and useful cleanup opportunities with clear explanations." },
  Assistant: { eyebrow: "LOCAL AI", title: "Ask Atlas", description: "Explore your indexed files with a local assistant that keeps you in control." },
  Activity: { eyebrow: "AUDIT TRAIL", title: "Activity history", description: "Review file operations and their recovery status." },
  Settings: { eyebrow: "PREFERENCES", title: "Settings", description: "Choose indexed locations, privacy controls, and application preferences." },
};

function Icon({ name, size = 18 }: { name: string; size?: number }) {
  const common = { width: size, height: size, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 1.7, strokeLinecap: "round" as const, strokeLinejoin: "round" as const, "aria-hidden": true as const };
  const paths: Record<string, ReactNode> = {
    grid: <><rect x="3.5" y="3.5" width="7" height="7" rx="1.5" /><rect x="13.5" y="3.5" width="7" height="7" rx="1.5" /><rect x="3.5" y="13.5" width="7" height="7" rx="1.5" /><rect x="13.5" y="13.5" width="7" height="7" rx="1.5" /></>,
    folder: <><path d="M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" /><path d="M3.5 10h17" /></>,
    sparkles: <><path d="m12 3 1.4 5.6L19 10l-5.6 1.4L12 17l-1.4-5.6L5 10l5.6-1.4z" /><path d="m19 15 .7 2.3L22 18l-2.3.7L19 21l-.7-2.3L16 18l2.3-.7z" /></>,
    message: <><path d="M20 11.5a7.5 7.5 0 0 1-7.5 7.5H5l1.3-3.2A7.5 7.5 0 1 1 20 11.5Z" /><path d="M8.5 11.5h.01M12.5 11.5h.01M16.5 11.5h.01" /></>,
    clock: <><circle cx="12" cy="12" r="8.5" /><path d="M12 7v5l3.5 2" /></>,
    settings: <><circle cx="12" cy="12" r="3" /><path d="m19.3 13.5 1.1.9-1.2 2.1-1.4-.5a7.7 7.7 0 0 1-1.6.9l-.3 1.5h-2.4l-.3-1.5a7.7 7.7 0 0 1-1.6-.9l-1.4.5L9 14.4l1.1-.9a6.7 6.7 0 0 1 0-1.9L9 10.7l1.2-2.1 1.4.5a7.7 7.7 0 0 1 1.6-.9l.3-1.5h2.4l.3 1.5a7.7 7.7 0 0 1 1.6.9l1.4-.5 1.2 2.1-1.1.9a6.7 6.7 0 0 1 0 1.9Z" transform="translate(-1.5 -1.5) scale(1.12)" /></>,
    search: <><circle cx="10.8" cy="10.8" r="6.8" /><path d="m16 16 4.5 4.5" /></>,
    chevron: <path d="m9 18 6-6-6-6" />,
    arrow: <><path d="M5 12h14" /><path d="m13 6 6 6-6 6" /></>,
    drive: <><rect x="3.5" y="5" width="17" height="14" rx="2" /><path d="M7 15.5h.01M11 15.5h.01M3.5 11h17" /></>,
    shield: <><path d="M12 3 19 6v5c0 4.5-3 7.7-7 10-4-2.3-7-5.5-7-10V6z" /><path d="m9 12 2 2 4-4" /></>,
    plus: <><path d="M12 5v14M5 12h14" /></>,
  };
  return <svg {...common}>{paths[name] ?? paths.grid}</svg>;
}

function App() {
  const [section, setSection] = useState<Section>("Overview");
  const [searchOpen, setSearchOpen] = useState(false);
  const closeSearch = useCallback(() => setSearchOpen(false), []);
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [backendError, setBackendError] = useState(false);

  useEffect(() => {
    if (!isTauri()) return;
    invoke<AppStatus>("get_app_status")
      .then(setStatus)
      .catch(() => setBackendError(true));
  }, []);

  useEffect(() => {
    const onShortcut = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearchOpen(true);
      }
    };
    window.addEventListener("keydown", onShortcut);
    return () => window.removeEventListener("keydown", onShortcut);
  }, []);

  return (
    <div className="app-frame">
      <aside className="sidebar">
        <div className="brand-lockup">
          <div className="brand-mark" aria-hidden="true"><span /><span /><span /></div>
          <div><div className="brand-name">atlas</div><div className="brand-caption">STORAGE WORKSPACE</div></div>
        </div>
        <div className="nav-label">WORKSPACE</div>
        <nav className="nav-group" aria-label="Workspace">
          {primaryNavigation.map((item) => <NavItem key={item.label} {...item} active={section === item.label} onClick={() => setSection(item.label)} />)}
        </nav>
        <div className="nav-spacer" />
        <div className="nav-label">APPLICATION</div>
        <nav className="nav-group" aria-label="Application">
          {secondaryNavigation.map((item) => <NavItem key={item.label} {...item} active={section === item.label} onClick={() => setSection(item.label)} />)}
        </nav>
        <div className="sidebar-footer">
          <div className="local-status"><span className="status-dot" /><span>{backendError ? "Database unavailable" : status ? "Local database ready" : "Local-first by design"}</span></div>
          <div className="version-label">ATLAS <span>·</span> FOUNDATION</div>
        </div>
      </aside>

      <main className="main-panel">
        <header className="topbar">
          <div className="breadcrumbs"><span>Atlas</span><Icon name="chevron" size={14} /><strong>{section}</strong></div>
          <div className="topbar-tools">
            <button className="search-shell" onClick={() => setSearchOpen(true)} aria-label="Search indexed files">
              <Icon name="search" size={16} /><span>Global search</span><kbd>Ctrl K</kbd>
            </button>
            <div className="profile-mark" aria-label="Atlas local workspace">A</div>
          </div>
        </header>

        {searchOpen && <SearchPanel onClose={closeSearch} />}
        {section === "Overview" ? <Overview status={status} backendError={backendError} onOpenSettings={() => setSection("Settings")} /> : section === "Settings" ? <Settings /> : <Placeholder section={section} />}
      </main>
    </div>
  );
}

function NavItem({ label, icon, active, onClick }: { label: Section; icon: string; active: boolean; onClick: () => void }) {
  return <button className={`nav-item${active ? " active" : ""}`} onClick={onClick} aria-current={active ? "page" : undefined}>
    <Icon name={icon} size={17} /><span>{label}</span>{label === "Assistant" && <span className="nav-local-tag">LOCAL</span>}
  </button>;
}

function SearchPanel({ onClose }: { onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [extension, setExtension] = useState("");
  const [kind, setKind] = useState("");
  const [sort, setSort] = useState("name");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [coverage, setCoverage] = useState<SearchCoverage[]>([]);
  const [cursor, setCursor] = useState<SearchCursor | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [searched, setSearched] = useState(false);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) {
      setError("Global search is available in the Atlas desktop app.");
      return;
    }
    invoke<SearchCoverage[]>("get_search_coverage").then(setCoverage).catch(() => setError("Atlas could not load search coverage."));
    const onEscape = (event: KeyboardEvent) => { if (event.key === "Escape") onClose(); };
    window.addEventListener("keydown", onEscape);
    return () => window.removeEventListener("keydown", onEscape);
  }, [onClose]);

  async function runSearch(next: SearchCursor | null = null, append = false) {
    if (!query.trim() && !extension.trim() && !kind) {
      setError("Enter a name or path, or choose a metadata filter.");
      return;
    }
    setSearching(true);
    setError(null);
    try {
      const page = await invoke<SearchPage>("search_entries", {
        query: query.trim() || null,
        extension: extension.trim() || null,
        kind: kind || null,
        sort,
        cursor: next,
        limit: 30,
      });
      setResults((current) => append ? [...current, ...page.results] : page.results);
      setCoverage(page.coverage);
      setCursor(page.nextCursor);
      setHasMore(page.hasMore);
      setSearched(true);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSearching(false);
    }
  }

  const neverScanned = coverage.filter((root) => !root.lastScanState).length;
  const incomplete = coverage.filter((root) => root.lastScanState && (root.lastScanState !== "completed" || !root.coverageComplete)).length;

  return <div className="search-overlay" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
    <section className="search-dialog" role="dialog" aria-modal="true" aria-labelledby="global-search-title">
      <header className="search-dialog-header"><div><div className="eyebrow">GLOBAL INDEX SEARCH</div><h2 id="global-search-title">Find across your locations</h2></div><button className="quiet-button" onClick={onClose} aria-label="Close search">Esc&nbsp; ×</button></header>
      <form className="search-form" onSubmit={(event) => { event.preventDefault(); void runSearch(); }}>
        <label className="search-query"><Icon name="search" size={18} /><input autoFocus value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Search filenames and folder paths" aria-label="Search filenames and folder paths" /><kbd>Enter</kbd></label>
        <div className="search-filters">
          <label>File type<input value={extension} onChange={(event) => setExtension(event.target.value)} placeholder="Any extension" aria-label="Filter by extension" /></label>
          <label>Kind<select value={kind} onChange={(event) => setKind(event.target.value)} aria-label="Filter by kind"><option value="">Files and folders</option><option value="file">Files</option><option value="directory">Folders</option></select></label>
          <label>Sort<select value={sort} onChange={(event) => setSort(event.target.value)} aria-label="Sort results"><option value="name">Name A–Z</option><option value="largest">Largest first</option><option value="recently_modified">Recently modified</option></select></label>
          <button className="primary-button" type="submit" disabled={searching}>{searching ? "Searching…" : "Search"}<Icon name="arrow" size={15} /></button>
        </div>
      </form>
      <div className="coverage-summary" aria-live="polite">
        <span>{coverage.length ? `Across ${coverage.length} selected ${coverage.length === 1 ? "location" : "locations"}` : "No locations selected"}</span>
        {neverScanned > 0 && <span className="coverage-warning">{neverScanned} not scanned</span>}
        {incomplete > 0 && <span className="coverage-warning">{incomplete} partial or incomplete</span>}
        {neverScanned === 0 && incomplete === 0 && coverage.length > 0 && <span className="coverage-complete">All selected locations scanned</span>}
        <details className="coverage-details"><summary>Coverage details</summary><ul>{coverage.map((root) => <li key={root.rootId}><span>{root.canonicalPath}</span><strong>{root.lastScanState ?? "never scanned"}{root.coverageComplete ? " · complete" : root.lastScanState ? " · incomplete" : ""}</strong></li>)}</ul></details>
      </div>
      {error && <div className="search-error" role="alert">{error}</div>}
      <div className="search-results" aria-live="polite">
        {!searched ? <div className="search-empty">Search runs only against indexed names and metadata. File contents are not included.</div> : results.length === 0 ? <div className="search-empty">No matching indexed items in the searched coverage.</div> : results.map((result) => <div className="search-result" key={`${result.rootId}:${result.entryId}`}>
          <div className={`search-result-kind${result.entryKind === "directory" ? " is-folder" : ""}`}>{result.entryKind === "directory" ? "DIR" : result.extension?.slice(0, 4).toUpperCase() || "FILE"}</div>
          <div className="search-result-main"><strong>{result.name}</strong><span>{result.rootPath}{result.relativePath ? `\\${result.relativePath}` : ""}</span></div>
          <div className="search-result-meta">{result.sizeBytes === null ? "—" : formatBytes(result.sizeBytes)}{result.modifiedAtNs ? ` · ${new Date(result.modifiedAtNs / 1_000_000).toLocaleDateString()}` : ""}</div>
        </div>)}
      </div>
      {hasMore && cursor && <button className="load-more-button" onClick={() => void runSearch(cursor, true)} disabled={searching}>{searching ? "Loading…" : "Load more results"}</button>}
      <footer className="search-dialog-footer"><span>Names and metadata only · local database</span><span>Results load in pages</span></footer>
    </section>
  </div>;
}

function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

function Overview({ status, backendError, onOpenSettings }: { status: AppStatus | null; backendError: boolean; onOpenSettings: () => void }) {
  return <div className="page-content">
    <div className="page-heading-row">
      <div><div className="eyebrow">STORAGE OVERVIEW <span style={{ color: "var(--subtle)", padding: "0 7px" }}>/</span> THIS PC</div><h1>Your storage, in focus.</h1><p className="page-intro">A clear view of the locations you choose to index.</p></div>
      <div className="scan-state"><span className="scan-indicator" />{backendError ? "Database unavailable" : status ? "Ready for first scan" : "Connecting to local database"}</div>
    </div>

    <div className="stats-row" aria-label="Storage statistics">
      <Stat label="Indexed storage" note="Available after your first scan" />
      <Stat label="Files indexed" note="Only in locations you select" />
      <Stat label="Largest item" note="No file data yet" />
    </div>

    <section className="map-section" aria-labelledby="storage-map-title">
      <div className="section-heading"><div><h2 id="storage-map-title">Storage map</h2><p>Area will represent file size after a scan.</p></div><div className="map-note"><Icon name="drive" size={15} />No scan data</div></div>
      <div className="treemap-panel">
        <div className="empty-treemap" aria-label="Illustrative color preview; no files are represented">
          <div className="empty-tile tile-large" /><div className="empty-tile tile-violet" /><div className="empty-tile tile-teal" /><div className="empty-tile tile-amber" />
          <div className="empty-tile tile-blue" /><div className="empty-tile tile-rose" /><div className="empty-tile tile-purple" /><div className="empty-tile tile-olive" /><div className="empty-tile tile-pink" /><div className="empty-tile tile-green" />
          <div className="empty-map-overlay">
            <div className="map-empty-icon"><Icon name="drive" size={19} /></div>
            <div className="map-empty-title">Your storage map starts here</div>
            <div className="map-empty-copy">Select folders to index. Atlas will build a size-scaled map from their files, with clear category colors.</div>
            <button className="primary-button" onClick={onOpenSettings}>Choose folders <Icon name="arrow" size={15} /></button>
          </div>
        </div>
        <div className="map-legend" aria-label="Illustrative category color key">
          <span><i className="legend-documents" />Documents</span><span><i className="legend-projects" />Projects</span><span><i className="legend-media" />Media</span><span><i className="legend-archives" />Archives</span><span><i className="legend-other" />Other</span>
          <span className="legend-note">Color key preview · no files represented</span>
        </div>
      </div>
    </section>

    <section className="locations-section" aria-labelledby="locations-title">
      <div className="locations-heading"><h2 id="locations-title">Indexed locations</h2><span className="location-count">0</span></div>
      <div className="locations-empty">
        <div className="locations-empty-copy"><div className="empty-folder-icon"><Icon name="folder" size={19} /></div><div><strong>No folders selected</strong><p>Choose specific locations to begin. Atlas never scans an entire drive without your say.</p></div></div>
        <button className="text-action" onClick={onOpenSettings}><Icon name="plus" size={15} /> Set up locations</button>
      </div>
    </section>

    <div className="privacy-note"><Icon name="shield" size={16} /><span>Private by default</span><i />Your index stays on this computer. File contents are not read by default.</div>
    <footer className="page-footer"><span>{status ? `Database schema ${status.schemaVersion} · local storage ready` : "Local workspace · awaiting backend connection"}</span><span>Atlas storage workspace</span></footer>
  </div>;
}

function Stat({ label, note }: { label: string; note: string }) {
  return <div className="stat-item"><div className="stat-label">{label}</div><div className="stat-value pending" aria-label={`${label}: not available until a scan`}>—</div><div className="stat-note">{note}</div></div>;
}

function Settings() {
  const [roots, setRoots] = useState<SelectedRoot[]>([]);
  const [exclusions, setExclusions] = useState<Record<number, RootExclusion[]>>({});
  const [scanStatuses, setScanStatuses] = useState<Record<number, ScanStatus | null>>({});
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function loadRoots() {
    const selected = await invoke<SelectedRoot[]>("get_selected_roots");
    setRoots(selected);
    const pairs = await Promise.all(selected.map(async (root) => [root.rootId, await invoke<RootExclusion[]>("get_root_exclusions", { rootId: root.rootId })] as const));
    setExclusions(Object.fromEntries(pairs));
    const statuses = await Promise.all(selected.map(async (root) => [root.rootId, await invoke<ScanStatus | null>("get_root_scan_status", { rootId: root.rootId })] as const));
    setScanStatuses(Object.fromEntries(statuses));
  }

  useEffect(() => {
    if (!isTauri()) {
      setError("Folder management is available in the Atlas desktop app.");
      return;
    }
    loadRoots().catch(() => setError("Atlas could not load selected locations."));
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<ScanStatus>("atlas://scan-progress", (event) => {
      const payload = event.payload;
      setScanStatuses((current) => ({ ...current, [payload.rootId]: { ...current[payload.rootId], ...payload } as ScanStatus }));
    }).then((stop) => {
      if (disposed) stop(); else unlisten = stop;
    }).catch(() => setError("Atlas could not subscribe to scan progress."));
    return () => { disposed = true; unlisten?.(); };
  }, []);

  async function runAction(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await action();
      await loadRoots();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  function addRoot() {
    void runAction(async () => {
      const path = await invoke<string | null>("select_folder");
      if (path) await invoke("add_selected_root", { path });
    });
  }

  function removeRoot(root: SelectedRoot) {
    if (!window.confirm(`Remove ${root.canonicalPath} from Atlas? Its indexed metadata will be removed. Files on disk will not be changed.`)) return;
    void runAction(async () => { await invoke("remove_selected_root", { rootId: root.rootId }); });
  }

  function addExclusion(root: SelectedRoot) {
    void runAction(async () => {
      const path = await invoke<string | null>("select_folder");
      if (path) await invoke("add_root_exclusion", { rootId: root.rootId, path });
    });
  }

  function startScan(root: SelectedRoot) {
    void runAction(async () => { await invoke("start_scan", { rootId: root.rootId }); });
  }

  function cancelScan(root: SelectedRoot) {
    void runAction(async () => { await invoke("cancel_scan", { rootId: root.rootId }); });
  }

  return <div className="page-content settings-page">
    <div className="eyebrow">PREFERENCES</div><h1>Settings</h1><p className="page-intro">Choose the locations Atlas may index and control local indexing preferences.</p>
    <section className="settings-section" aria-labelledby="locations-settings-title">
      <div className="settings-section-heading"><div><span className="eyebrow">INDEX SCOPE</span><h2 id="locations-settings-title">Selected locations</h2><p>Atlas only scans folders you add here. Start each metadata scan explicitly.</p></div><button className="primary-button" onClick={addRoot} disabled={busy}><Icon name="plus" size={15} /> Add folder</button></div>
      {error && <div className="settings-error" role="alert">{error}</div>}
      {roots.length === 0 ? <div className="settings-empty"><div className="empty-folder-icon"><Icon name="folder" size={19} /></div><div><strong>No folders selected</strong><p>Select a specific folder to define Atlas's index scope. Whole drives are never added automatically.</p></div></div> : <div className="root-list">
        {roots.map((root) => <article className="root-item" key={root.rootId}>
          <div className="root-heading"><div className="root-icon"><Icon name="folder" size={17} /></div><div className="root-path"><strong>{root.canonicalPath}</strong><span>{root.isActive ? "Selected location" : "Paused"}</span></div><button className="quiet-button danger-button" onClick={() => removeRoot(root)} disabled={busy || scanStatuses[root.rootId]?.state === "running"}>Remove</button></div>
          <ScanStatusLine status={scanStatuses[root.rootId] ?? null} />
          <div className="root-scan-actions">{scanStatuses[root.rootId]?.state === "running" ? <button className="quiet-button cancel-scan" onClick={() => cancelScan(root)} disabled={busy}>Cancel scan</button> : <button className="quiet-button scan-action" onClick={() => startScan(root)} disabled={busy || !root.isActive}>Scan metadata</button>}</div>
          <div className="root-preference"><div><strong>Content indexing</strong><p>Preference is saved per folder. Content extraction is not implemented in this milestone.</p></div><button type="button" role="switch" aria-checked={root.contentIndexEnabled} aria-label={`Content indexing preference for ${root.canonicalPath}`} className={`toggle-switch${root.contentIndexEnabled ? " on" : ""}`} onClick={() => void runAction(async () => { await invoke("set_content_index_enabled", { rootId: root.rootId, enabled: !root.contentIndexEnabled }); })} disabled={busy}><span /></button></div>
          <div className="exclusions-heading"><span>EXCLUDED FOLDERS</span><button className="quiet-button" onClick={() => addExclusion(root)} disabled={busy || scanStatuses[root.rootId]?.state === "running"}>Add exclusion</button></div>
          {(exclusions[root.rootId] ?? []).length === 0 ? <div className="no-exclusions">No exclusions</div> : <ul className="exclusion-list">{exclusions[root.rootId].map((exclusion) => <li key={exclusion.exclusionId}><span>{exclusion.canonicalPath}</span><button className="quiet-button" onClick={() => void runAction(async () => { await invoke("remove_root_exclusion", { rootId: root.rootId, exclusionId: exclusion.exclusionId }); })} disabled={busy}>Remove</button></li>)}</ul>}
        </article>)}
      </div>}
    </section>
    <div className="privacy-note"><Icon name="shield" size={16} /><span>Private by default</span><i />No file contents are read while managing locations.</div>
    <footer className="page-footer"><span>Local workspace · user-selected scope</span><span>Atlas storage workspace</span></footer>
  </div>;
}

function ScanStatusLine({ status }: { status: ScanStatus | null }) {
  if (!status) return <div className="scan-status-line">Not scanned yet</div>;
  if (status.state === "running") return <div className="scan-status-line is-running"><span className="scan-indicator" />Scanning metadata · {status.directoriesVisited} folders · {status.filesVisited} files visited · {status.entriesAdded} new · {status.entriesModified} changed</div>;
  const stateLabel = status.state === "completed" ? "Scan complete" : status.state === "cancelled" ? "Scan cancelled; prior entries preserved" : status.state === "partial" ? "Partial scan; prior entries preserved" : "Scan failed; prior entries preserved";
  const coverage = status.coverageComplete ? "Complete coverage" : `${status.entriesSkipped} skipped`;
  const error = status.errorSummary ? ` · ${status.errorSummary}` : "";
  return <div className={`scan-status-line${status.state === "completed" ? " is-complete" : " is-partial"}`}>{stateLabel} · {status.filesVisited} files · {status.entriesAdded} new · {status.entriesModified} changed · {status.entriesUnchanged} unchanged · {status.entriesMoved} moved · {status.entriesMissing} missing · {coverage}{error}</div>;
}

function Placeholder({ section }: { section: Exclude<Section, "Overview"> }) {
  const detail = sectionDetails[section];
  return <div className="page-content section-placeholder">
    <div className="eyebrow">{detail.eyebrow}</div><h1>{detail.title}</h1><p className="page-intro">{detail.description}</p>
    <section className="coming-panel"><div className="coming-mark"><Icon name="sparkles" size={19} /></div><div><div className="eyebrow">FOUNDATION MILESTONE</div><h2>This section is being prepared</h2><p>Navigation and the visual system are in place. The feature will be implemented in its planned milestone, with its safety and privacy behavior verified before it becomes active.</p></div><span className="coming-number">01</span></section>
    <footer className="page-footer"><span>Atlas desktop foundation</span><span>Local-first workspace</span></footer>
  </div>;
}

export default App;
