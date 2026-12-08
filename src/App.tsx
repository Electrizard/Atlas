import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { isTauri, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { layoutTreemapItems, treemapExplorerTarget, treemapItemSizeLabel } from "./treemap";
import { olderFileCutoffNs, sizeThresholdBytes } from "./intelligence";
import Assistant from "./Assistant";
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
type DashboardSnapshot = { indexedBytes: number; fileCount: number; directoryCount: number; largestFile: SearchResult | null; roots: SelectedRoot[]; coverage: SearchCoverage[] };
type DirectoryChild = { entryId: number; entryKind: "file" | "directory"; name: string; canonicalPath: string; relativePath: string; extension: string | null; sizeBytes: number | null; modifiedAtNs: number | null };
type DirectoryPage = { results: DirectoryChild[]; nextName: string | null; nextEntryId: number | null; hasMore: boolean };
type TreemapItem = { key: string; name: string; itemKind: string; category: string; canonicalPath: string | null; sizeBytes: number; itemCount: number };
type TreemapSummary = { rootId: number; directoryPath: string; totalBytes: number; fileCount: number; items: TreemapItem[] };
type IntelligenceDirectory = { entryId: number; rootId: number; rootPath: string; canonicalPath: string; relativePath: string; name: string; sizeBytes: number; descendantFileCount: number; modifiedAtNs: number | null; coverageComplete: boolean; lastScanAtUnix: number | null };
type IntelligenceDirectoryPage = { results: IntelligenceDirectory[]; nextSizeBytes: number | null; nextRootId: number | null; nextEntryId: number | null; hasMore: boolean };
type EmptyDirectory = { entryId: number; rootId: number; rootPath: string; canonicalPath: string; relativePath: string; name: string; coverageComplete: boolean; lastScanAtUnix: number | null };
type EmptyDirectoryPage = { results: EmptyDirectory[]; nextName: string | null; nextRootId: number | null; nextEntryId: number | null; hasMore: boolean };
type DuplicateMember = { entryId: number; rootId: number; rootPath: string; canonicalPath: string; name: string; sizeBytes: number; modifiedAtNs: number | null };
type DuplicateGroup = { groupId: number; sizeBytes: number; savingsBytes: number; memberCount: number; stale: boolean; members: DuplicateMember[] };
type DuplicateStatus = { analysisId: number; state: string; startedAtUnix: number; finishedAtUnix: number | null; candidatesTotal: number; candidatesProcessed: number; groupsFound: number; errorSummary: string | null; coverage: SearchCoverage[] };
type DuplicateGroupPage = { analysis: DuplicateStatus | null; resultAnalysis: DuplicateStatus | null; results: DuplicateGroup[]; nextGroupId: number | null; hasMore: boolean };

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
    file: <><path d="M7 3.5h7l4 4v13H7a2 2 0 0 1-2-2v-13a2 2 0 0 1 2-2Z" /><path d="M14 3.5v4h4M8.5 12h7M8.5 15.5h7" /></>,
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
  const [explorerTarget, setExplorerTarget] = useState<{ rootId: number; path: string; highlight?: string } | null>(null);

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

        {searchOpen && <SearchPanel onClose={closeSearch} onOpenResult={(result) => { setExplorerTarget({ rootId: result.rootId, path: parentPath(result.canonicalPath), highlight: result.canonicalPath }); setSection("Explorer"); closeSearch(); }} />}
        {section === "Overview" ? <Overview status={status} backendError={backendError} onOpenSettings={() => setSection("Settings")} onOpenExplorer={(rootId, path, highlight) => { setExplorerTarget({ rootId, path, highlight }); setSection("Explorer"); }} /> : section === "Explorer" ? <Explorer target={explorerTarget} onTargetChange={setExplorerTarget} /> : section === "Intelligence" ? <Intelligence onOpenExplorer={(rootId, path, highlight) => { setExplorerTarget({ rootId, path, highlight }); setSection("Explorer"); }} /> : section === "Assistant" ? <Assistant onOpenExplorer={(rootId, path, highlight) => { setExplorerTarget({ rootId, path, highlight }); setSection("Explorer"); }} /> : section === "Settings" ? <Settings /> : <Placeholder section={section} />}
      </main>
    </div>
  );
}

function NavItem({ label, icon, active, onClick }: { label: Section; icon: string; active: boolean; onClick: () => void }) {
  return <button className={`nav-item${active ? " active" : ""}`} onClick={onClick} aria-current={active ? "page" : undefined}>
    <Icon name={icon} size={17} /><span>{label}</span>{label === "Assistant" && <span className="nav-local-tag">LOCAL</span>}
  </button>;
}

function SearchPanel({ onClose, onOpenResult }: { onClose: () => void; onOpenResult: (result: SearchResult) => void }) {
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
          <button className="quiet-button search-open-action" onClick={() => onOpenResult(result)}>Show in Explorer</button>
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

function parentPath(path: string) { const index = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/")); return index > 2 ? path.slice(0, index) : path; }

function Overview({ status, backendError, onOpenSettings, onOpenExplorer }: { status: AppStatus | null; backendError: boolean; onOpenSettings: () => void; onOpenExplorer: (rootId: number, path: string, highlight?: string) => void }) {
  const [snapshot, setSnapshot] = useState<DashboardSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [mapRootId, setMapRootId] = useState<number | null>(null);
  const [mapPath, setMapPath] = useState("");
  const [map, setMap] = useState<TreemapSummary | null>(null);

  const load = useCallback(async () => {
    if (!isTauri()) { setError("Indexed storage is available in the Atlas desktop app."); setLoading(false); return; }
    try { const value = await invoke<DashboardSnapshot>("get_dashboard_snapshot"); setSnapshot(value); setError(null); }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setLoading(false); }
  }, []);
  useEffect(() => { void load(); }, [load]);
  useEffect(() => {
    const usable = snapshot?.roots.find((root) => root.isActive);
    if (!usable) { setMapRootId(null); setMap(null); return; }
    const selected = snapshot?.roots.find((root) => root.rootId === mapRootId) ?? usable;
    const normalizedPath = mapPath.toLowerCase();
    const rootPrefix = `${selected.canonicalPath.toLowerCase().replace(/[\\/]$/, "")}\\`;
    const directoryPath = !mapPath || (normalizedPath !== selected.canonicalPath.toLowerCase() && !normalizedPath.startsWith(rootPrefix)) ? selected.canonicalPath : mapPath;
    if (mapRootId !== selected.rootId) setMapRootId(selected.rootId);
    if (directoryPath !== mapPath) setMapPath(directoryPath);
    setMap(null);
    void invoke<TreemapSummary>("get_treemap_summary", { rootId: selected.rootId, directoryPath }).then((value) => { setMap(value); setError(null); }).catch((cause) => setError(cause instanceof Error ? cause.message : String(cause)));
  }, [snapshot, mapRootId, mapPath]);
  const scanned = !!snapshot?.coverage.some((item) => item.lastScanState !== null);
  const coverageIncomplete = !!snapshot?.coverage.some((item) => item.lastScanState === null || item.lastScanState !== "completed" || !item.coverageComplete);
  const roots = snapshot?.roots.filter((root) => root.isActive) ?? [];
  const chooseMapRoot = (rootId: number) => { const root = roots.find((item) => item.rootId === rootId); if (root) { setMap(null); setMapRootId(rootId); setMapPath(root.canonicalPath); } };
  const drill = (item: TreemapItem) => {
    const root = roots.find((value) => value.rootId === mapRootId);
    if (!root) return;
    const target = treemapExplorerTarget(root.rootId, mapPath, item);
    if (target.action === "drill") setMapPath(target.path);
    else onOpenExplorer(target.rootId, target.path, target.highlight);
  };
  return <div className="page-content">
    <div className="page-heading-row">
      <div><div className="eyebrow">STORAGE OVERVIEW <span style={{ color: "var(--subtle)", padding: "0 7px" }}>/</span> THIS PC</div><h1>Your storage, in focus.</h1><p className="page-intro">A clear view of the locations you choose to index.</p></div>
      <div className={`scan-state${error || backendError ? " is-error" : coverageIncomplete ? " is-partial" : ""}`}><span className="scan-indicator" />{error || backendError ? "Database unavailable" : loading || !status ? "Connecting to local database" : roots.length === 0 ? "No locations selected" : scanned ? coverageIncomplete ? "Partial index coverage" : "Index coverage complete" : "Ready for first scan"}</div>
    </div>

    <div className="stats-row" aria-label="Storage statistics">
      <Stat label="Indexed storage" value={loading ? "…" : scanned ? formatBytes(snapshot?.indexedBytes ?? 0) : "—"} note={scanned ? "Present indexed files" : "Available after your first scan"} />
      <Stat label="Files indexed" value={loading ? "…" : scanned ? (snapshot?.fileCount ?? 0).toLocaleString() : "—"} note={`${(snapshot?.directoryCount ?? 0).toLocaleString()} indexed folders`} />
      <Stat label="Largest file" value={loading ? "…" : scanned && snapshot?.largestFile ? formatBytes(snapshot.largestFile.sizeBytes ?? 0) : scanned ? "None" : "—"} note={snapshot?.largestFile?.name ?? (scanned ? "No files indexed" : "No file data yet")} />
    </div>

    {error && <div className="dashboard-error" role="alert">{error}<button className="quiet-button" onClick={() => { setLoading(true); void load(); }}>Retry</button></div>}

    <section className="map-section" aria-labelledby="storage-map-title">
      <div className="section-heading"><div><h2 id="storage-map-title">Storage map</h2><p>Tile area reflects indexed file size. Select a folder tile to explore its contents.</p></div>{roots.length > 1 ? <select className="root-select" value={mapRootId ?? ""} onChange={(event) => chooseMapRoot(Number(event.target.value))} aria-label="Storage map location">{roots.map((root) => <option key={root.rootId} value={root.rootId}>{root.canonicalPath}</option>)}</select> : <div className="map-note"><Icon name="drive" size={15} />{map ? `${map.fileCount.toLocaleString()} files · ${formatBytes(map.totalBytes)}` : "Loading index"}</div>}</div>
      <div className="treemap-panel">
        {!loading && map && map.totalBytes > 0 ? <TreemapView map={map} onChoose={drill} /> : <div className="empty-treemap" aria-label="No indexed file data">
          <div className="empty-map-overlay">
            <div className="map-empty-icon"><Icon name="drive" size={19} /></div>
            <div className="map-empty-title">{loading ? "Loading indexed storage" : roots.length === 0 ? "Choose locations to begin" : map?.fileCount && map.totalBytes === 0 ? "All indexed files are zero bytes" : scanned ? "No file data in this location" : "Your storage map starts here"}</div>
            <div className="map-empty-copy">{roots.length === 0 ? "Atlas only indexes folders you explicitly select." : map?.fileCount && map.totalBytes === 0 ? "These files occupy no measurable indexed space. Browse their names and metadata in Explorer." : "Run a metadata scan in Settings. Atlas will map only files recorded in your local index."}</div>
            {!loading && roots.length === 0 && <button className="primary-button" onClick={onOpenSettings}>Choose folders <Icon name="arrow" size={15} /></button>}
            {!loading && map && map.fileCount > 0 && map.totalBytes === 0 && <button className="primary-button" onClick={() => { const root = roots.find((value) => value.rootId === mapRootId); if (root) onOpenExplorer(root.rootId, mapPath); }}>Browse zero-byte files <Icon name="arrow" size={15} /></button>}
          </div>
        </div>}
        {map && map.totalBytes > 0 && <div className="map-legend"><span>{mapPath}</span><button className="quiet-button" onClick={() => { const root = roots.find((value) => value.rootId === mapRootId); if (root) { setMapPath(root.canonicalPath); void invoke<TreemapSummary>("get_treemap_summary", { rootId: root.rootId, directoryPath: root.canonicalPath }).then(setMap); } }}>Reset map</button><button className="quiet-button" onClick={() => { const root = roots.find((value) => value.rootId === mapRootId); if (root) onOpenExplorer(root.rootId, mapPath); }}>Open in Explorer</button></div>}
      </div>
    </section>

    <section className="locations-section" aria-labelledby="locations-title">
      <div className="locations-heading"><h2 id="locations-title">Indexed locations</h2><span className="location-count">{roots.length}</span></div>
      {roots.length === 0 ? <div className="locations-empty"><div className="locations-empty-copy"><div className="empty-folder-icon"><Icon name="folder" size={19} /></div><div><strong>No folders selected</strong><p>Choose specific locations to begin. Atlas never scans an entire drive without your say.</p></div></div><button className="text-action" onClick={onOpenSettings}><Icon name="plus" size={15} /> Set up locations</button></div> : <div className="dashboard-root-list">{roots.map((root) => { const coverage = snapshot?.coverage.find((item) => item.rootId === root.rootId); return <button key={root.rootId} className="dashboard-root" onClick={() => onOpenExplorer(root.rootId, root.canonicalPath)}><Icon name="folder" size={16} /><span>{root.canonicalPath}</span><small>{coverage?.lastScanState ?? "Never scanned"}{coverage && !coverage.coverageComplete ? " · partial" : ""}</small><Icon name="chevron" size={14} /></button>; })}</div>}
    </section>

    <div className="privacy-note"><Icon name="shield" size={16} /><span>Private by default</span><i />Your index stays on this computer. File contents are not read by default.</div>
    <footer className="page-footer"><span>{status ? `Database schema ${status.schemaVersion} · local storage ready` : "Local workspace · awaiting backend connection"}</span><span>Atlas storage workspace</span></footer>
  </div>;
}

function Stat({ label, value, note }: { label: string; value: string; note: string }) {
  return <div className="stat-item"><div className="stat-label">{label}</div><div className={`stat-value${value === "—" ? " pending" : ""}`}>{value}</div><div className="stat-note">{note}</div></div>;
}

function TreemapView({ map, onChoose }: { map: TreemapSummary; onChoose: (item: TreemapItem) => void }) {
  const colors: Record<string, string> = { Documents: "#cf815f", Images: "#cb6c78", Video: "#9b6ad0", Audio: "#4ba5b0", Archives: "#c69a4d", Code: "#568cca", "Other files": "#768b53", directory: "#497d9b", other: "#68737e" };
  const tiles = layoutTreemapItems(map.items, 1000, 360);
  return <div className="real-treemap" role="group" aria-label="Storage treemap. Tile area is proportional to indexed bytes.">
    {tiles.map(({ item, rect, compact }) => {
      const sizeText = formatBytes(item.sizeBytes);
      const accessibleLabel = treemapItemSizeLabel(item.name, sizeText);
      const itemCount = item.itemKind === "directory" ? ` · ${item.itemCount.toLocaleString()} files` : "";
      return <button key={item.key} className={`treemap-tile${item.itemKind === "directory" ? " is-directory" : ""}${compact ? " is-compact" : ""}`} style={{ left: `${rect.x / 10}%`, top: `${rect.y / 3.6}%`, width: `${rect.w / 10}%`, height: `${rect.h / 3.6}%`, background: colors[item.category] ?? colors.other }} title={`${accessibleLabel}${itemCount}`} aria-label={`${item.itemKind === "directory" ? "Folder" : "File"}: ${accessibleLabel}${itemCount}`} onClick={() => onChoose(item)}><strong>{item.name}</strong><span className="treemap-size">{sizeText}{itemCount}</span>{compact && <span className="treemap-tooltip" aria-hidden="true">{accessibleLabel}{itemCount}</span>}</button>;
    })}
  </div>;
}

function Explorer({ target, onTargetChange }: { target: { rootId: number; path: string; highlight?: string } | null; onTargetChange: (target: { rootId: number; path: string; highlight?: string }) => void }) {
  const [roots, setRoots] = useState<SelectedRoot[]>([]);
  const [coverage, setCoverage] = useState<SearchCoverage[]>([]);
  const [rootId, setRootId] = useState<number | null>(target?.rootId ?? null);
  const [path, setPath] = useState(target?.path ?? "");
  const [page, setPage] = useState<DirectoryPage | null>(null);
  const [cursor, setCursor] = useState<{ name: string; id: number } | null>(null);
  const [previous, setPrevious] = useState<{ name: string; id: number }[]>([]);
  const [extension, setExtension] = useState("");
  const [filter, setFilter] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { if (!isTauri()) { setError("Explorer is available in the Atlas desktop app."); setLoading(false); return; } void Promise.all([invoke<SelectedRoot[]>("get_selected_roots"), invoke<SearchCoverage[]>("get_search_coverage")]).then(([value, coverageValue]) => { const active = value.filter((root) => root.isActive); setRoots(active); setCoverage(coverageValue); if (!rootId && active.length) { setRootId(active[0].rootId); setPath(active[0].canonicalPath); } }).catch(() => setError("Atlas could not load indexed locations.")); }, []);
  useEffect(() => { if (target) { setRootId(target.rootId); setPath(target.path); setCursor(null); setPrevious([]); setPage(null); } }, [target?.rootId, target?.path, target?.highlight]);
  const root = roots.find((item) => item.rootId === rootId);
  const loadPage = useCallback(async (next = cursor) => {
    if (!root || !path) return;
    setLoading(true); setError(null);
    try { const result = await invoke<DirectoryPage>("get_directory_page", { rootId: root.rootId, directoryPath: path, afterName: next?.name ?? null, afterEntryId: next?.id ?? null, limit: 100, extension: filter || null }); setPage(result); }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); setPage(null); }
    finally { setLoading(false); }
  }, [root, path, cursor, filter]);
  useEffect(() => { if (root && path) void loadPage(null); }, [root?.rootId, path, filter]);
  const navigate = (nextPath: string) => { setPath(nextPath); setCursor(null); setPrevious([]); onTargetChange({ rootId: rootId!, path: nextPath }); };
  const goNext = () => { if (!page?.nextName || page.nextEntryId === null) return; const next = { name: page.nextName, id: page.nextEntryId }; setPrevious((current) => [...current, cursor ?? { name: "", id: 0 }]); setCursor(next); void loadPage(next); };
  const goPrevious = () => { if (!previous.length) return; const stack = [...previous]; const prev = stack.pop()!; setPrevious(stack); const next = prev.id === 0 ? null : prev; setCursor(next); void loadPage(next); };
  const relative = root && path.toLowerCase().startsWith(root.canonicalPath.toLowerCase()) ? path.slice(root.canonicalPath.length).replace(/^[\\/]+/, "") : "";
  const crumbs = relative ? relative.split(/[\\/]/).filter(Boolean) : [];
  return <div className="page-content explorer-page">
    <div className="page-heading-row"><div><div className="eyebrow">YOUR FILES</div><h1>File explorer</h1><p className="page-intro">Browse the metadata Atlas has indexed in your selected locations.</p></div>{roots.length > 0 && <select className="root-select" value={rootId ?? ""} aria-label="Indexed location" onChange={(event) => { const chosen = roots.find((item) => item.rootId === Number(event.target.value)); if (chosen) { setRootId(chosen.rootId); setPath(chosen.canonicalPath); setCursor(null); setPrevious([]); onTargetChange({ rootId: chosen.rootId, path: chosen.canonicalPath }); } }}>{roots.map((item) => <option key={item.rootId} value={item.rootId}>{item.canonicalPath}</option>)}</select>}</div>
    <div className="explorer-toolbar"><div className="explorer-breadcrumbs"><button onClick={() => root && navigate(root.canonicalPath)}>{root?.canonicalPath ?? "No selected locations"}</button>{crumbs.map((crumb, index) => { const parent = `${root!.canonicalPath.replace(/[\\/]$/, "")}\\${crumbs.slice(0, index + 1).join("\\")}`; return <span key={parent}><Icon name="chevron" size={13} /><button onClick={() => navigate(parent)}>{crumb}</button></span>; })}</div><label className="explorer-filter">Type<input value={extension} onChange={(event) => setExtension(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { setFilter(extension.trim().replace(/^\./, "")); setCursor(null); } }} placeholder="e.g. pdf" aria-label="Filter by extension" /></label><button className="quiet-button" onClick={() => { setFilter(extension.trim().replace(/^\./, "")); setCursor(null); }}>Filter</button></div>
    {error && <div className="dashboard-error" role="alert">{error}</div>}
    {root && coverage.some((item) => item.rootId === root.rootId && item.lastScanState !== null && (item.lastScanState !== "completed" || !item.coverageComplete)) && <div className="coverage-warning explorer-coverage">This location has partial scan coverage. Some folders or files may not appear.</div>}
    {!root && !loading ? <div className="explorer-empty"><strong>No indexed locations yet</strong><p>Add a location and run a scan in Settings. Atlas never scans folders automatically.</p></div> : coverage.find((item) => item.rootId === rootId)?.lastScanState === null ? <div className="explorer-empty"><strong>This location has not been scanned</strong><p>Run a metadata scan in Settings to browse its indexed folders and files.</p></div> : <><div className="explorer-table-head"><span>Name</span><span>Type</span><span>Size</span><span>Modified</span></div><div className="explorer-rows" aria-live="polite">{loading ? <div className="explorer-empty">Loading indexed entries…</div> : page?.results.length ? page.results.map((item) => <div key={item.entryId} className={`explorer-row${item.entryKind === "directory" ? " is-folder" : ""}${target?.highlight === item.canonicalPath ? " is-highlighted" : ""}`} role={item.entryKind === "directory" ? "button" : undefined} tabIndex={item.entryKind === "directory" ? 0 : undefined} onClick={() => item.entryKind === "directory" && navigate(item.canonicalPath)} onKeyDown={(event) => { if (item.entryKind === "directory" && (event.key === "Enter" || event.key === " ")) navigate(item.canonicalPath); }} title={item.canonicalPath}><span><Icon name={item.entryKind === "directory" ? "folder" : "file"} size={16} />{item.name}</span><span>{item.entryKind === "directory" ? "Folder" : item.extension ? `.${item.extension}` : "File"}</span><span>{item.sizeBytes === null ? "—" : formatBytes(item.sizeBytes)}</span><span>{item.modifiedAtNs ? new Date(item.modifiedAtNs / 1_000_000).toLocaleString() : "—"}</span></div>) : <div className="explorer-empty">{filter ? "No indexed entries match this extension in the folder." : "This indexed folder is empty."}</div>}</div><div className="explorer-pagination"><button className="quiet-button" onClick={goPrevious} disabled={!previous.length || loading}>Previous page</button><span>{page?.results.length ?? 0} entries on this page · pages are limited to 100</span><button className="quiet-button" onClick={goNext} disabled={!page?.hasMore || loading}>Next page</button></div></>}
  </div>;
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

type IntelligenceTab = "Files" | "Folders" | "Older" | "Duplicates" | "Empty" | "Recommendations";
function Intelligence({ onOpenExplorer }: { onOpenExplorer: (rootId: number, path: string, highlight?: string) => void }) {
  const [tab, setTab] = useState<IntelligenceTab>("Files");
  const [roots, setRoots] = useState<SelectedRoot[]>([]);
  const [coverage, setCoverage] = useState<SearchCoverage[]>([]);
  const [rootId, setRootId] = useState<number | null>(null);
  const [largeGiB, setLargeGiB] = useState(1);
  const [folderGiB, setFolderGiB] = useState(10);
  const [olderMonths, setOlderMonths] = useState(12);
  const [olderMiB, setOlderMiB] = useState(100);
  const olderCutoffRef = useRef<number | null>(null);
  const [files, setFiles] = useState<SearchResult[]>([]);
  const [fileCursor, setFileCursor] = useState<SearchCursor | null>(null);
  const [fileMore, setFileMore] = useState(false);
  const [directories, setDirectories] = useState<IntelligenceDirectory[]>([]);
  const [directoryCursor, setDirectoryCursor] = useState<IntelligenceDirectoryPage | null>(null);
  const [directoryMore, setDirectoryMore] = useState(false);
  const [emptyDirectories, setEmptyDirectories] = useState<EmptyDirectory[]>([]);
  const [emptyCursor, setEmptyCursor] = useState<EmptyDirectoryPage | null>(null);
  const [emptyMore, setEmptyMore] = useState(false);
  const [duplicateStatus, setDuplicateStatus] = useState<DuplicateStatus | null>(null);
  const [duplicateResultStatus, setDuplicateResultStatus] = useState<DuplicateStatus | null>(null);
  const [duplicateGroups, setDuplicateGroups] = useState<DuplicateGroup[]>([]);
  const [duplicateCursor, setDuplicateCursor] = useState<number | null>(null);
  const [duplicateMore, setDuplicateMore] = useState(false);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const loadFiles = async (older: boolean, cursor: SearchCursor | null = null, append = false) => {
    setLoading(true); setError(null);
    try {
      const cutoff = older
        ? cursor && append && olderCutoffRef.current !== null
          ? olderCutoffRef.current
          : olderFileCutoffNs(Date.now(), olderMonths)
        : null;
      if (older && (!cursor || !append)) olderCutoffRef.current = cutoff;
      const page = await invoke<SearchPage>("search_entries", {
        query: null, rootId, extension: null, kind: "file", minimumSize: older ? sizeThresholdBytes(olderMiB, "MiB", 100) : sizeThresholdBytes(largeGiB, "GiB", 1),
        maximumSize: null, modifiedAfterNs: null,
        modifiedBeforeNs: cutoff,
        sort: older ? "recently_modified" : "largest", cursor, limit: 30,
      });
      setFiles((current) => append ? [...current, ...page.results] : page.results);
      setFileCursor(page.nextCursor); setFileMore(page.hasMore);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setLoading(false); }
  };
  const loadDirectories = async (cursor: IntelligenceDirectoryPage | null = null, append = false) => {
    setLoading(true); setError(null);
    try {
      const page = await invoke<IntelligenceDirectoryPage>("get_largest_directories", {
        rootId, minimumSize: sizeThresholdBytes(folderGiB, "GiB", 10),
        afterSizeBytes: cursor?.nextSizeBytes ?? null, afterRootId: cursor?.nextRootId ?? null,
        afterEntryId: cursor?.nextEntryId ?? null, limit: 30,
      });
      setDirectories((current) => append ? [...current, ...page.results] : page.results);
      setDirectoryCursor(page); setDirectoryMore(page.hasMore);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setLoading(false); }
  };
  const loadEmpty = async (cursor: EmptyDirectoryPage | null = null, append = false) => {
    setLoading(true); setError(null);
    try {
      const page = await invoke<EmptyDirectoryPage>("get_empty_directories", {
        rootId, afterName: cursor?.nextName ?? null, afterRootId: cursor?.nextRootId ?? null,
        afterEntryId: cursor?.nextEntryId ?? null, limit: 30,
      });
      setEmptyDirectories((current) => append ? [...current, ...page.results] : page.results);
      setEmptyCursor(page); setEmptyMore(page.hasMore);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setLoading(false); }
  };
  const loadDuplicates = async (cursor: number | null = null, append = false) => {
    setLoading(true); setError(null);
    try {
      const page = await invoke<DuplicateGroupPage>("get_duplicate_groups", { afterGroupId: cursor, limit: 20 });
      setDuplicateStatus(page.analysis); setDuplicateResultStatus(page.resultAnalysis); setDuplicateGroups((current) => append ? [...current, ...page.results] : page.results);
      setDuplicateCursor(page.nextGroupId); setDuplicateMore(page.hasMore);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setLoading(false); }
  };
  const refresh = () => {
    if (!isTauri()) { setError("Storage intelligence is available in the Atlas desktop app."); return; }
    if (tab === "Files") void loadFiles(false);
    else if (tab === "Older") void loadFiles(true);
    else if (tab === "Folders") void loadDirectories();
    else if (tab === "Empty") void loadEmpty();
    else if (tab === "Duplicates" || tab === "Recommendations") void loadDuplicates();
  };

  useEffect(() => {
    if (!isTauri()) { setError("Storage intelligence is available in the Atlas desktop app."); return; }
    void Promise.all([invoke<SelectedRoot[]>("get_selected_roots"), invoke<SearchCoverage[]>("get_search_coverage"), invoke<DuplicateGroupPage>("get_duplicate_groups", { afterGroupId: null, limit: 20 })])
      .then(([selected, coverages, dupes]) => {
        setRoots(selected.filter((root) => root.isActive)); setDuplicateStatus(dupes.analysis); setDuplicateResultStatus(dupes.resultAnalysis); setDuplicateGroups(dupes.results); setDuplicateCursor(dupes.nextGroupId); setDuplicateMore(dupes.hasMore);
        setCoverage(coverages);
      }).catch((cause) => setError(cause instanceof Error ? cause.message : String(cause)));
    let unlisten: (() => void) | undefined;
    void listen<DuplicateStatus>("atlas://duplicate-progress", (event) => {
      setDuplicateStatus(event.payload);
      if (event.payload.state !== "running") void loadDuplicates();
    }).then((stop) => { unlisten = stop; });
    return () => unlisten?.();
  }, []);
  useEffect(() => { if (!loading && isTauri()) refresh(); }, [tab, rootId]);
  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    const refreshOnFocus = () => { if (active && document.visibilityState === "visible") refresh(); };
    document.addEventListener("visibilitychange", refreshOnFocus);
    return () => { active = false; document.removeEventListener("visibilitychange", refreshOnFocus); };
  }, [tab, rootId]);
  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    void listen<ScanStatus>("atlas://scan-progress", (event) => {
      if (event.payload.state !== "running") {
        void invoke<SearchCoverage[]>("get_search_coverage").then(setCoverage);
        refresh();
      }
    }).then((stop) => { unlisten = stop; });
    return () => unlisten?.();
  }, [tab, rootId, largeGiB, folderGiB, olderMonths, olderMiB]);

  const tabs: IntelligenceTab[] = ["Files", "Folders", "Older", "Duplicates", "Empty", "Recommendations"];
  const openFile = (file: SearchResult) => onOpenExplorer(file.rootId, parentPath(file.canonicalPath), file.canonicalPath);
  const openDirectory = (root: number, path: string) => onOpenExplorer(root, path);
  const startDuplicates = async () => {
    setBusy(true); setError(null);
    try { await invoke<number>("start_duplicate_analysis"); setDuplicateStatus(await invoke<DuplicateStatus | null>("get_duplicate_analysis_status") ?? null); }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setBusy(false); }
  };
  const cancelDuplicates = async () => {
    setBusy(true);
    try { await invoke<boolean>("cancel_duplicate_analysis"); }
    catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
    finally { setBusy(false); }
  };
  const cutoffDate = new Date(Date.now() - olderMonths * 30.4375 * 86400000).toLocaleDateString();
  const currentCoverage = rootId == null ? coverage : coverage.filter((item) => item.rootId === rootId);
  const currentScanCoverage = roots.length > 0;
  const incompleteCoverage = currentCoverage.filter((root) => !root.lastScanState || root.lastScanState !== "completed" || !root.coverageComplete);
  const anyStaleGroups = duplicateGroups.some((group) => group.stale);

  return <div className="page-content intelligence-page">
    <div className="eyebrow">STORAGE INTELLIGENCE</div>
    <div className="page-heading-row"><div><h1>Understand your storage</h1><p className="page-intro">Evidence from indexed locations, with every threshold and estimate visible.</p></div><button className="quiet-button" onClick={refresh} disabled={loading}>Refresh index view</button></div>
    <div className="intelligence-controls">
      <label>Large files ≥ <input type="number" min="0" max="100000" step="1" value={largeGiB} onChange={(e) => setLargeGiB(Number(e.target.value))} /> GiB</label>
      <label>Large folders ≥ <input type="number" min="0" max="100000" step="1" value={folderGiB} onChange={(e) => setFolderGiB(Number(e.target.value))} /> GiB</label>
      <label>Older files ≥ <input type="number" min="0" step="1" value={olderMiB} onChange={(e) => setOlderMiB(Number(e.target.value))} /> MiB</label>
      <label>Not modified for <input type="number" min="1" max="240" step="1" value={olderMonths} onChange={(e) => setOlderMonths(Number(e.target.value))} /> months</label>
      <label>Folder scope <select value={rootId ?? "all"} onChange={(e) => setRootId(e.target.value === "all" ? null : Number(e.target.value))}><option value="all">All selected roots</option>{roots.map((root) => <option key={root.rootId} value={root.rootId}>{root.canonicalPath}</option>)}</select></label>
    </div>
    <nav className="intelligence-tabs" aria-label="Storage intelligence sections">{tabs.map((item) => <button key={item} className={tab === item ? "is-active" : ""} onClick={() => setTab(item)}>{item}</button>)}</nav>
    {error && <div className="dashboard-error" role="alert">{error}</div>}
    {!currentScanCoverage && <div className="intelligence-notice">Add and scan a location in Settings to see results. Atlas has not scanned any folders automatically.</div>}
    {currentScanCoverage && incompleteCoverage.length > 0 && <div className="intelligence-notice is-warning">Index coverage is incomplete for {incompleteCoverage.length} {incompleteCoverage.length === 1 ? "selected location" : "selected locations"}. Results reflect indexed data and may omit items outside completed scans.</div>}
    {loading && <div className="intelligence-state">Loading indexed results…</div>}
    {!loading && tab === "Files" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">LARGE FILES</div><h2>Files at least {largeGiB} GiB</h2></div><span>Largest first · first 30 results</span></div>{files.length === 0 ? <IntelligenceEmpty text="No indexed files meet this size threshold." /> : <div className="intelligence-list">{files.map((file) => <button className="intelligence-row" key={file.entryId} onClick={() => openFile(file)}><span className="intelligence-name"><strong>{file.name}</strong><small>{file.canonicalPath}</small></span><span>{formatBytes(file.sizeBytes ?? 0)}</span><span>{file.modifiedAtNs ? new Date(file.modifiedAtNs / 1_000_000).toLocaleDateString() : "Date unknown"}</span><span className="intelligence-link">Open in Explorer →</span></button>)}</div>}{fileMore && <button className="load-more-button" disabled={loading} onClick={() => void loadFiles(false, fileCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Older" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">OLDER FILES</div><h2>At least {olderMiB} MiB · not modified since {cutoffDate}</h2></div><span>Review candidates · age does not mean unnecessary</span></div>{files.length === 0 ? <IntelligenceEmpty text="No files match these size and age thresholds, or modification dates are unavailable." /> : <div className="intelligence-list">{files.map((file) => <button className="intelligence-row" key={file.entryId} onClick={() => openFile(file)}><span className="intelligence-name"><strong>{file.name}</strong><small>{file.canonicalPath}</small></span><span>{formatBytes(file.sizeBytes ?? 0)}</span><span>{file.modifiedAtNs ? new Date(file.modifiedAtNs / 1_000_000).toLocaleDateString() : "Date unknown"}</span><span className="intelligence-link">Open in Explorer →</span></button>)}</div>}{fileMore && <button className="load-more-button" disabled={loading} onClick={() => void loadFiles(true, fileCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Folders" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">LARGEST FOLDERS</div><h2>Recursive indexed size ≥ {folderGiB} GiB</h2></div><span>File sizes summed once from descendants</span></div>{directories.length === 0 ? <IntelligenceEmpty text="No folders meet this threshold in the selected index." /> : <div className="intelligence-list">{directories.map((directory) => <button className="intelligence-row" key={directory.entryId} onClick={() => openDirectory(directory.rootId, directory.canonicalPath)}><span className="intelligence-name"><strong>{directory.name}</strong><small>{directory.canonicalPath}</small></span><span>{formatBytes(directory.sizeBytes)}</span><span>{directory.descendantFileCount.toLocaleString()} files</span><span className="intelligence-link">{directory.coverageComplete ? "Indexed coverage" : "Partial coverage"} · Open →</span></button>)}</div>}{directoryMore && <button className="load-more-button" disabled={loading} onClick={() => void loadDirectories(directoryCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Empty" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">EMPTY FOLDERS</div><h2>No indexed direct children</h2></div><span>Only considered empty with complete root coverage</span></div>{emptyDirectories.length === 0 ? <IntelligenceEmpty text="No currently indexed empty folders were found." /> : <div className="intelligence-list">{emptyDirectories.map((directory) => <button className="intelligence-row" key={directory.entryId} onClick={() => openDirectory(directory.rootId, directory.canonicalPath)}><span className="intelligence-name"><strong>{directory.name}</strong><small>{directory.canonicalPath}</small></span><span>{directory.coverageComplete ? "Empty · complete scan" : "Possible empty · partial scan"}</span><span>{directory.lastScanAtUnix ? new Date(directory.lastScanAtUnix * 1000).toLocaleDateString() : "Never scanned"}</span><span className="intelligence-link">Open in Explorer →</span></button>)}</div>}{emptyMore && <button className="load-more-button" disabled={loading} onClick={() => void loadEmpty(emptyCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Duplicates" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">EXACT DUPLICATES</div><h2>Verified byte-identical files</h2></div><div className="intelligence-actions">{duplicateStatus?.state === "running" ? <button className="quiet-button cancel-scan" disabled={busy} onClick={() => void cancelDuplicates()}>Cancel analysis</button> : <button className="primary-button" disabled={busy || roots.length === 0} onClick={() => void startDuplicates()}>{duplicateStatus && ["cancelled", "failed", "incomplete"].includes(duplicateStatus.state) ? "Resume with cached hashes" : "Analyze selected roots"}</button>}</div></div><DuplicateStatusLine status={duplicateStatus} onRefresh={() => void loadDuplicates()} />{duplicateResultStatus && <div className="intelligence-result-time">Last completed results · verified as of {duplicateResultStatus.finishedAtUnix ? new Date(duplicateResultStatus.finishedAtUnix * 1000).toLocaleString() : new Date(duplicateResultStatus.startedAtUnix * 1000).toLocaleString()}</div>}{anyStaleGroups && <div className="intelligence-notice is-warning">Some results are stale because indexed file identity or metadata changed. Rescan the selected locations and reanalyze to verify them again.</div>}{duplicateGroups.length === 0 ? <IntelligenceEmpty text={duplicateStatus?.state === "completed" ? "The completed analysis found no exact duplicate groups." : "Start an analysis to compare candidate file contents. Ordinary scans never read file bytes."} /> : <div className="duplicate-group-list">{duplicateGroups.map((group) => <article className={`duplicate-group${group.stale ? " is-stale" : ""}`} key={group.groupId}><header><strong>{formatBytes(group.sizeBytes)} each</strong><span>{group.memberCount} files · up to {formatBytes(group.savingsBytes)} potential savings{group.stale ? " · stale" : ""}</span></header>{group.members.map((member) => <button className="duplicate-member" key={member.entryId} onClick={() => onOpenExplorer(member.rootId, parentPath(member.canonicalPath), member.canonicalPath)}><span>{member.canonicalPath}</span><b>Open →</b></button>)}{group.memberCount > group.members.length && <small>{group.memberCount - group.members.length} additional locations in this group</small>}</article>)}</div>}{duplicateMore && <button className="load-more-button" disabled={loading} onClick={() => void loadDuplicates(duplicateCursor, true)}>Load next 20 groups</button>}</section>}
    {!loading && tab === "Recommendations" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">EVIDENCE BASED</div><h2>Review opportunities</h2></div><span>Rules use current index and visible thresholds</span></div><div className="recommendation-list">
      <article><div className="recommendation-mark">01</div><div><h3>Review large files</h3><p>Files at least {largeGiB} GiB are listed in the Large files view, ordered by indexed size. Their size alone does not indicate whether they are safe to remove.</p><button className="quiet-button" onClick={() => setTab("Files")}>Review large files →</button></div></article>
      <article><div className="recommendation-mark">02</div><div><h3>Review older files</h3><p>Files at least {olderMiB} MiB and not modified since {cutoffDate} may deserve a review. Age and size do not show that a file is unwanted.</p><button className="quiet-button" onClick={() => setTab("Older")}>Review older files →</button></div></article>
      <article><div className="recommendation-mark">03</div><div><h3>Inspect verified duplicates</h3><p>{duplicateStatus?.state === "completed" ? `${duplicateGroups.reduce((sum, group) => sum + group.savingsBytes, 0) ? "The current visible groups show " + formatBytes(duplicateGroups.reduce((sum, group) => sum + group.savingsBytes, 0)) + " potential savings." : "The latest completed analysis found no duplicate groups."} Results are verified as of ${duplicateStatus.finishedAtUnix ? new Date(duplicateStatus.finishedAtUnix * 1000).toLocaleString() : "the recorded analysis time"}.` : "Start a user-requested byte comparison to estimate potential savings. No files are changed."}</p><button className="quiet-button" onClick={() => setTab("Duplicates")}>Review duplicates →</button></div></article>
      <article><div className="recommendation-mark">04</div><div><h3>Check empty folders</h3><p>Empty directory findings do not imply recoverable storage. Partial scan coverage is labeled and should be checked before relying on a result.</p><button className="quiet-button" onClick={() => setTab("Empty")}>Review folders →</button></div></article>
    </div></section>}
    <div className="privacy-note"><Icon name="shield" size={16} /><span>Local and explainable</span><i />Only duplicate analysis reads file bytes, after you start it.</div>
  </div>;
}

function IntelligenceEmpty({ text }: { text: string }) { return <div className="intelligence-state">{text}</div>; }
function DuplicateStatusLine({ status, onRefresh }: { status: DuplicateStatus | null; onRefresh: () => void }) {
  if (!status) return <div className="intelligence-notice">No duplicate analysis has been run. Hashing starts only when requested.</div>;
  const label = status.state === "running" ? `Analysis running · ${status.candidatesProcessed.toLocaleString()} of ${status.candidatesTotal.toLocaleString()} candidate files processed` : status.state === "completed" ? `Completed ${status.finishedAtUnix ? new Date(status.finishedAtUnix * 1000).toLocaleString() : ""} · ${status.groupsFound} verified groups` : status.state === "cancelled" ? "Cancelled · partial results discarded; validated hashes are retained" : status.state === "incomplete" ? "Incomplete · partial groups were not published" : `Failed · ${status.errorSummary ?? "partial groups were not published"}`;
  return <div className={`intelligence-notice${status.state === "running" ? " is-running" : ""}`}>{label}{status.errorSummary ? ` · ${status.errorSummary}` : ""}{status.state === "incomplete" && <button className="quiet-button" onClick={onRefresh}>Refresh</button>}</div>;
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
