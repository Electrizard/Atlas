import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { isTauri, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { layoutTreemapItems, treemapExplorerTarget, treemapItemSizeLabel } from "./treemap";
import { olderFileCutoffNs, sizeThresholdBytes } from "./intelligence";
import { canReviewUndo, hasIndexedActionTarget, operationChoices, type OperationKind } from "./operationActions";
import { explorerFolderTarget, invalidateExplorerPagesForScope, invalidateExplorerRootPages, joinInFlightRequest, nextExplorerCursor, popExplorerCursor, readExplorerPageCache, writeExplorerPageCache, type ExplorerCursor, type ExplorerPageCacheEntry } from "./explorerPaging";
import Assistant from "./Assistant";
import { mergeScanProgress, mergeScanProgressBatch, scanProgressIsStalled } from "./scanProgress";
import { withOperationPreviewTimeout } from "./operationPreview";
import { browseInvalidationAffectsPath, browseScopeKey, canReuseBrowseResult, isLatestBrowseResponse, shouldPollAggregate, shouldRetainCachedBrowseResult, type BrowseInvalidation } from "./browseLifecycle";
import { DuskDashboard, Terrain } from "./DuskDashboard";
import "./App.css";
import "./dusk.css";

type Section = "Storage map" | "Overview" | "Explorer" | "Intelligence" | "Assistant" | "Activity" | "Settings";
type AppStatus = { appName: string; database: "ready"; schemaVersion: number };
type SelectedRoot = { rootId: number; canonicalPath: string; contentIndexEnabled: boolean; isActive: boolean };
type RootExclusion = { exclusionId: number; canonicalPath: string };
type ScanStatus = {
  scanId: number;
  rootId: number;
  scanKind: string;
  state: string;
  phase: string;
  startedAtUnix: number;
  finishedAtUnix?: number | null;
  elapsedSeconds: number;
  progressUpdatedAtUnix: number;
  directoriesDiscovered: number;
  directoriesVisited: number;
  filesVisited: number;
  entriesSkipped: number;
  accessErrors: number;
  entriesAdded: number;
  entriesModified: number;
  entriesUnchanged: number;
  entriesMoved: number;
  entriesMissing: number;
  coverageComplete?: boolean;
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
type DashboardSnapshot = { indexedBytes: number; fileCount: number; directoryCount: number; aggregateState: "ready" | "stale" | "building"; largestFile: SearchResult | null; roots: SelectedRoot[]; coverage: SearchCoverage[] };
type DirectoryChild = { entryId: number; entryKind: "file" | "directory"; name: string; canonicalPath: string; relativePath: string; extension: string | null; sizeBytes: number | null; aggregateSizeBytes: number | null; aggregateFileCount: number | null; modifiedAtNs: number | null };
type DirectoryPage = { results: DirectoryChild[]; aggregateState: "ready" | "stale" | "building"; nextName: string | null; nextEntryId: number | null; hasMore: boolean };
type TreemapItem = { key: string; entryId: number | null; name: string; itemKind: string; category: string; canonicalPath: string | null; sizeBytes: number; itemCount: number };
type TreemapSummary = { rootId: number; directoryPath: string; totalBytes: number; fileCount: number; aggregateState: "ready" | "stale" | "building"; coverageComplete: boolean; items: TreemapItem[] };
type IntelligenceDirectory = { entryId: number; rootId: number; rootPath: string; canonicalPath: string; relativePath: string; name: string; sizeBytes: number; descendantFileCount: number; modifiedAtNs: number | null; coverageComplete: boolean; lastScanAtUnix: number | null };
type IntelligenceDirectoryPage = { aggregateState: "ready" | "stale" | "building"; results: IntelligenceDirectory[]; nextSizeBytes: number | null; nextRootId: number | null; nextEntryId: number | null; hasMore: boolean };
type EmptyDirectory = { entryId: number; rootId: number; rootPath: string; canonicalPath: string; relativePath: string; name: string; coverageComplete: boolean; lastScanAtUnix: number | null };
type EmptyDirectoryPage = { results: EmptyDirectory[]; nextName: string | null; nextRootId: number | null; nextEntryId: number | null; hasMore: boolean };
type DuplicateMember = { entryId: number; rootId: number; rootPath: string; canonicalPath: string; name: string; sizeBytes: number; modifiedAtNs: number | null };
type DuplicateGroup = { groupId: number; sizeBytes: number; savingsBytes: number; memberCount: number; stale: boolean; members: DuplicateMember[] };
type DuplicateStatus = { analysisId: number; state: string; startedAtUnix: number; finishedAtUnix: number | null; candidatesTotal: number; candidatesProcessed: number; groupsFound: number; errorSummary: string | null; coverage: SearchCoverage[] };
type OperationPreview = { planId: number; kind: OperationKind; previewDigest: string; expiresAtUnix: number; affectedFiles: number; affectedDirectories: number; affectedBytes: number; destinationPath: string | null; items: { entryId: number; metadata: { canonicalPath: string; name: string }; destinationPath: string | null }[]; warning: string };
type OperationResult = { operationId: number; kind: string; state: string; startedAtUnix: number; finishedAtUnix: number | null; canReviewUndo:boolean; reconciliationState: string; recoveryState: string; error: string | null; items: { entryId: number | null; sourcePath: string; destinationPath: string | null; filesystemState: string; indexState: string; error: string | null }[] };
type StorageSnapshot = { snapshotId: number; rootId: number | null; rootPath: string; indexedBytes: number; fileCount: number; directoryCount: number; coverageState: string; source: string; sampledAtUnix: number };
type StorageHistoryRoot = { rootId: number; snapshotPath: string; currentPath: string | null; isActive: boolean; monitorState: string | null };
type MonitorStatus = { rootId: number; rootPath: string; state: string; lastEventAtUnix: number | null; lastReconcileAtUnix: number | null; errorSummary: string | null };
type DuplicateGroupPage = { analysis: DuplicateStatus | null; resultAnalysis: DuplicateStatus | null; results: DuplicateGroup[]; nextGroupId: number | null; hasMore: boolean };

function traceBrowse(event: string, details: Record<string, unknown> = {}) {
  if (!import.meta.env.DEV || typeof window === "undefined" || window.localStorage.getItem("atlasPerfLog") !== "1") return;
  console.debug("ATLAS_PERF", JSON.stringify({
    event,
    timestamp: new Date().toISOString(),
    monotonicMs: Math.round(performance.now() * 100) / 100,
    ...details,
  }));
}

const primaryNavigation: { label: Section; icon: string }[] = [
  { label: "Overview", icon: "grid" },
  { label: "Explorer", icon: "folder" },
  { label: "Storage map", icon: "map" },
  { label: "Intelligence", icon: "bars" },
  { label: "Assistant", icon: "message" },
];

const secondaryNavigation: { label: Section; icon: string }[] = [
  { label: "Activity", icon: "clock" },
  { label: "Settings", icon: "settings" },
];

const sectionDetails: Record<Exclude<Section, "Overview">, { eyebrow: string; title: string; description: string }> = {
  "Storage map": { eyebrow: "STORAGE", title: "Storage map", description: "Explore indexed storage." },
  Explorer: { eyebrow: "YOUR FILES", title: "File explorer", description: "Browse and search the locations you choose to index." },
  Intelligence: { eyebrow: "STORAGE INTELLIGENCE", title: "Understand your storage", description: "Find large files, duplicates, and useful cleanup opportunities with clear explanations." },
  Assistant: { eyebrow: "LOCAL AI", title: "Ask Atlas", description: "Explore your indexed files with a local assistant that keeps you in control." },
  Activity: { eyebrow: "AUDIT TRAIL", title: "Activity history", description: "Review file operations and their recovery status." },
  Settings: { eyebrow: "PREFERENCES", title: "Settings", description: "Choose indexed locations, privacy controls, and application preferences." },
};

function Icon({ name, size = 18 }: { name: string; size?: number }) {
  const common = { width: size, height: size, viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 1.7, strokeLinecap: "round" as const, strokeLinejoin: "round" as const, "aria-hidden": true as const };
  const paths: Record<string, ReactNode> = {
    map: <path d="M3 4H21V20H3ZM12 4V20M12 11H21M16 11V20"/>,
    bars: <path d="M4 20V13M10 20V5M16 20V9M21 20V3"/>,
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
  const [collapsed, setCollapsed] = useState(() => window.innerWidth < 960);
  const [locations, setLocations] = useState<SelectedRoot[]>([]);
  const [locationRevision, setLocationRevision] = useState(0);
  const onLocations = useCallback((roots: SelectedRoot[]) => {
    setLocations(roots.filter(root => root.isActive));
    setLocationRevision(previous => previous + 1);
  }, []);
  const [section, setSection] = useState<Section>("Overview");
  const [explorerVisited, setExplorerVisited] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const closeSearch = useCallback(() => setSearchOpen(false), []);
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [backendError, setBackendError] = useState(false);
  const activeScanRoots = useRef(new Set<number>());
  const isRootScanning = useCallback((rootId: number) => activeScanRoots.current.has(rootId), []);
  const [explorerTarget, setExplorerTarget] = useState<{ rootId: number; path: string; highlight?: string } | null>(null);
  const appStartedAt = useRef(performance.now());
  const shellLogged = useRef(false);
  const pendingTransition = useRef<{ from: Section; to: Section; startedAt: number } | null>(null);

  const navigateSection = useCallback((next: Section) => {
    if (next === "Explorer") setExplorerVisited(true);
    pendingTransition.current = { from: section, to: next, startedAt: performance.now() };
    traceBrowse("view.switch.request", {
      from: section,
      to: next,
      rootId: explorerTarget?.rootId ?? null,
      directory: explorerTarget?.path ?? null,
    });
    setSection(next);
  }, [section, explorerTarget?.rootId, explorerTarget?.path]);

  useLayoutEffect(() => {
    if (shellLogged.current) return;
    shellLogged.current = true;
    traceBrowse("startup.first-shell-commit", { elapsedMs: performance.now() - appStartedAt.current });
  }, []);

  useEffect(() => {
    const pending = pendingTransition.current;
    if (!pending || pending.to !== section) return;
    traceBrowse("view.switch.commit", {
      from: pending.from,
      to: pending.to,
      durationMs: performance.now() - pending.startedAt,
      rootId: explorerTarget?.rootId ?? null,
      directory: explorerTarget?.path ?? null,
    });
    pendingTransition.current = null;
  }, [section, explorerTarget?.rootId, explorerTarget?.path]);

  useEffect(() => {
    if (!isTauri()) return;
    const startedAt = performance.now();
    traceBrowse("startup.status.request", { elapsedSinceShellMs: startedAt - appStartedAt.current });
    invoke<AppStatus>("get_app_status").then((value) => {
      traceBrowse("startup.status.complete", { durationMs: performance.now() - startedAt, schemaVersion: value.schemaVersion });
      setStatus(value);
    }).catch(() => { traceBrowse("startup.status.failed", { durationMs: performance.now() - startedAt }); setBackendError(true); });
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<ScanStatus>("atlas://scan-progress", (event) => {
      const terminal = ["completed", "partial", "cancelled", "failed"].includes(event.payload.state);
      if (terminal) activeScanRoots.current.delete(event.payload.rootId);
      else activeScanRoots.current.add(event.payload.rootId);
    }).then((stop) => { if (disposed) stop(); else unlisten = stop; }).catch(() => {});
    return () => { disposed = true; unlisten?.(); };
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
    <div className={collapsed ? "app-frame is-collapsed" : "app-frame"}>
      <aside className="sidebar">
        <div className="brand-lockup">

          <svg className="dusk-brand" width="32" height="32" viewBox="0 0 30 30" aria-hidden="true">
            <path fill="#aecaff" d="M1 26 13 3h5L7 26z"/><path fill="#eef3ff" d="M12 26 20 10l9 16h-6l-3-6-3 6z"/>
          </svg><span className="brand-name">Atlas</span>
          <button className="rail-toggle" aria-label="Toggle sidebar" aria-expanded={!collapsed} onClick={() => setCollapsed(!collapsed)}>
            <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6"><path d="M3 4H21V20H3ZM9 4V20"/></svg>
          </button>
        </div>
        <nav className="nav-group" aria-label="Workspace">
          {[...primaryNavigation, secondaryNavigation[0]].map((item) => <NavItem key={item.label} {...item} active={section === item.label} onClick={() => navigateSection(item.label)} />)}
        </nav>
        <div className="nav-label">LOCATIONS</div>
        <nav className="nav-group dusk-locations" aria-label="Indexed locations">
          {locations.map(root => <button key={root.rootId} title={root.canonicalPath} className="nav-item" onClick={() => {
            setExplorerTarget({ rootId: root.rootId, path: root.canonicalPath }); navigateSection("Explorer");
          }}><Icon name="folder" size={17}/><span>{root.canonicalPath.split(/[\\/]/).filter(Boolean).pop() || root.canonicalPath}</span></button>)}
          {!locations.length && <button title="Choose folders" className="nav-item" onClick={() => navigateSection("Settings")}><Icon name="plus" size={17}/><span>Choose folders</span></button>}
        </nav>
        <Terrain />
        <nav className="nav-group" aria-label="Application">
          {secondaryNavigation.slice(1).map((item) => <NavItem key={item.label} {...item} active={section === item.label} onClick={() => navigateSection(item.label)} />)}
        </nav>
        <div className="sidebar-footer">
          <div className="local-status"><span className="status-dot" /><span>{backendError ? "Database unavailable" : status ? "Local database ready" : "Local-first by design"}</span></div>
        </div>
      </aside>

      <main className="main-panel">
        <header className="topbar">
          <h1 className="dusk-title">{section}</h1>
          <div className="topbar-tools">
            <button className="search-shell" onClick={() => setSearchOpen(true)} aria-label="Search indexed files">
              <Icon name="search" size={16} /><span>Search files</span><kbd>Ctrl K</kbd>
            </button>
            <button className="dusk-ask" onClick={() => navigateSection("Assistant")}><Icon name="sparkles" size={16}/>Ask Atlas</button>
          </div>
        </header>

        {searchOpen && <SearchPanel onClose={closeSearch} onOpenResult={(result) => { setExplorerTarget({ rootId: result.rootId, path: parentPath(result.canonicalPath), highlight: result.canonicalPath }); navigateSection("Explorer"); closeSearch(); }} />}
        <div hidden={section !== "Overview" && section !== "Storage map"}>
          <Overview active={section === "Overview" || section === "Storage map"} mapOnly={section === "Storage map"} onSearch={() => setSearchOpen(true)} onRoots={setLocations} locationRevision={locationRevision} isRootScanning={isRootScanning} status={status} backendError={backendError} browseTarget={explorerTarget} onBrowseTargetChange={setExplorerTarget} onOpenSettings={() => navigateSection("Settings")} onOpenExplorer={(rootId, path, highlight) => { setExplorerTarget({ rootId, path, highlight }); navigateSection("Explorer"); }} />
        </div>
        {explorerVisited && <div hidden={section !== "Explorer"}>
          <Explorer active={section === "Explorer"} isRootScanning={isRootScanning} target={explorerTarget} onTargetChange={setExplorerTarget} />
        </div>}
        {section === "Intelligence" ? <Intelligence onOpenExplorer={(rootId, path, highlight) => { setExplorerTarget({ rootId, path, highlight }); navigateSection("Explorer"); }} /> : section === "Assistant" ? <Assistant onOpenExplorer={(rootId, path, highlight) => { setExplorerTarget({ rootId, path, highlight }); navigateSection("Explorer"); }} renderAction={(entryId,name,rootId,rootPath,entryKind)=><OperationActions entryId={entryId} name={name} rootId={rootId} rootPath={rootPath} entryKind={entryKind} onComplete={()=>{}} />} /> : section === "Activity" ? <Activity /> : section === "Settings" ? <Settings onLocations={onLocations} /> : section === "Storage map" || section === "Overview" || section === "Explorer" ? null : <Placeholder section={section} />}
      </main>
    </div>
  );
}

function NavItem({ label, icon, active, onClick }: { label: Section; icon: string; active: boolean; onClick: () => void }) {
  return <button title={label} aria-label={label} className={`nav-item${active ? " active" : ""}`} onClick={onClick} aria-current={active ? "page" : undefined}>
    <Icon name={icon} size={17} /><span>{label}</span>{label === "Assistant" && <span className="nav-local-tag">LOCAL</span>}
  </button>;
}

function SearchPanel({ onClose, onOpenResult }: { onClose: () => void; onOpenResult: (result: SearchResult) => void }) {
  const [query, setQuery] = useState("");
  const [extension, setExtension] = useState("");
  const [kind, setKind] = useState("");
  const [sort, setSort] = useState("name");
  const [results, setResults] = useState<SearchResult[]>([]);
  const [selectedIds, setSelectedIds] = useState<number[]>([]);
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
      if (!append) setSelectedIds([]);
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
      {selectedIds.length>0&&<div className="search-bulk-actions"><span>{selectedIds.length} selected · up to 100 items per operation</span><OperationActions entryId={selectedIds[0]} entryIds={selectedIds} name={`${selectedIds.length} selected items`} rootId={results.find(item=>item.entryId===selectedIds[0])?.rootId??0} rootPath={results.find(item=>item.entryId===selectedIds[0])?.rootPath??""} onComplete={()=>void runSearch()} /><button className="quiet-button" onClick={()=>setSelectedIds([])}>Clear selection</button></div>}
      <div className="search-results" aria-live="polite">
        {!searched ? <div className="search-empty">Search runs only against indexed names and metadata. File contents are not included.</div> : results.length === 0 ? <div className="search-empty">No matching indexed items in the searched coverage.</div> : results.map((result) => <div className="search-result" key={`${result.rootId}:${result.entryId}`}>
          <div className={`search-result-kind${result.entryKind === "directory" ? " is-folder" : ""}`}>{result.entryKind === "directory" ? "DIR" : result.extension?.slice(0, 4).toUpperCase() || "FILE"}</div>
          <label className="search-select-item"><input type="checkbox" checked={selectedIds.includes(result.entryId)} onChange={()=>setSelectedIds(current=>current.includes(result.entryId)?current.filter(id=>id!==result.entryId):current.length<100?[...current,result.entryId]:current)} aria-label={`Select ${result.name} for a bulk operation`} /></label>
          <div className="search-result-main"><strong>{result.name}</strong><span>{result.rootPath}{result.relativePath ? `\\${result.relativePath}` : ""}</span></div>
          <div className="search-result-meta">{result.sizeBytes === null ? "—" : formatBytes(result.sizeBytes)}{result.modifiedAtNs ? ` · ${new Date(result.modifiedAtNs / 1_000_000).toLocaleDateString()}` : ""}</div>
          <button className="quiet-button search-open-action" onClick={() => onOpenResult(result)}>Show in Explorer</button>
          <OperationActions entryId={result.entryId} name={result.name} rootId={result.rootId} rootPath={result.rootPath} entryKind={result.entryKind} onComplete={() => void runSearch()} />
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

function useDelayedFlag(active: boolean, delayMs = 150) {
  const [visible, setVisible] = useState(false);
  useEffect(() => {
    if (!active) { setVisible(false); return; }
    const timer = window.setTimeout(() => setVisible(true), delayMs);
    return () => window.clearTimeout(timer);
  }, [active, delayMs]);
  return visible;
}

function Overview({ mapOnly, onRoots, onSearch, locationRevision, active, isRootScanning, status, backendError, browseTarget, onBrowseTargetChange, onOpenSettings, onOpenExplorer }: { mapOnly: boolean; onRoots: (roots: SelectedRoot[]) => void; onSearch: () => void; locationRevision: number; active: boolean; isRootScanning: (rootId: number) => boolean; status: AppStatus | null; backendError: boolean; browseTarget: { rootId: number; path: string; highlight?: string } | null; onBrowseTargetChange: (target: { rootId: number; path: string; highlight?: string }) => void; onOpenSettings: () => void; onOpenExplorer: (rootId: number, path: string, highlight?: string) => void }) {
  const [snapshot, setSnapshot] = useState<DashboardSnapshot | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const showRefreshing = useDelayedFlag(refreshing);
  const [error, setError] = useState<string | null>(null);
  const [mapRootId, setMapRootId] = useState<number | null>(browseTarget?.rootId ?? null);
  const [mapPath, setMapPath] = useState(browseTarget?.path ?? "");
  const [map, setMap] = useState<TreemapSummary | null>(null);
  const [mapScope, setMapScope] = useState<string | null>(null);
  const [mapRefreshing, setMapRefreshing] = useState(false);
  const [mapBuildInProgress, setMapBuildInProgress] = useState(false);
  const [mapRevision, setMapRevision] = useState(0);
  const initialSnapshot = useRef(true);
  const dashboardNeedsRefresh = useRef(false);
  const mapRequestId = useRef(0);
  const mapFetchedRevision = useRef<{ scope: string; revision: number } | null>(null);
  const refreshContext = useRef({ active, rootId: mapRootId, path: mapPath, aggregateState: snapshot?.aggregateState ?? "missing", hasSnapshot: snapshot !== null });
  refreshContext.current = { active, rootId: mapRootId, path: mapPath, aggregateState: snapshot?.aggregateState ?? "missing", hasSnapshot: snapshot !== null };

  const load = useCallback(async (reason = "refresh") => {
    if (!isTauri()) { setError("Indexed storage is available in the Atlas desktop app."); setLoading(false); return; }
    const startedAt = performance.now();
    const initial = initialSnapshot.current;
    if (initial) setLoading(true); else setRefreshing(true);
    traceBrowse("refresh.start", { subsystem: "overview-dashboard", reason, activeView: refreshContext.current.active ? "Overview" : "inactive", cacheState: refreshContext.current.aggregateState, clearedDisplayedData: false });
    try {
      const value = await invoke<DashboardSnapshot>("get_dashboard_snapshot");
      setSnapshot(value);
      onRoots(value.roots.filter(root => root.isActive));
      initialSnapshot.current = false;
      dashboardNeedsRefresh.current = false;
      setError(null);
      traceBrowse("refresh.complete", { subsystem: "overview-dashboard", reason, durationMs: performance.now() - startedAt, rootId: refreshContext.current.rootId, directory: refreshContext.current.path, cacheState: value.aggregateState, clearedDisplayedData: false });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      traceBrowse("refresh.failed", { subsystem: "overview-dashboard", reason, durationMs: performance.now() - startedAt, rootId: refreshContext.current.rootId, directory: refreshContext.current.path, cacheState: refreshContext.current.aggregateState, preservedDisplayedData: refreshContext.current.hasSnapshot });
    } finally { setLoading(false); setRefreshing(false); }
  }, []);
  useEffect(() => { traceBrowse("component.mount", { component: "Overview" }); return () => traceBrowse("component.unmount", { component: "Overview" }); }, []);
  useEffect(() => { if (locationRevision) dashboardNeedsRefresh.current = true; }, [locationRevision]);
  useEffect(() => { if (active && initialSnapshot.current) void load("initial-overview"); }, [active, load]);
  useEffect(() => {
    if (!active || !dashboardNeedsRefresh.current || initialSnapshot.current) return;
    void load("return-after-index-update");
    setMapRevision((revision) => revision + 1);
  }, [active, load]);
  useEffect(() => {
    if (!browseTarget) return;
    setMapRootId(browseTarget.rootId);
    setMapPath(browseTarget.path);
  }, [browseTarget?.rootId, browseTarget?.path]);
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ rootId: number; state: string }>("atlas://scan-progress", (event) => {
      if (["completed", "partial", "cancelled", "failed"].includes(event.payload.state)) {
        setMapRevision((revision) => revision + 1);
        dashboardNeedsRefresh.current = true;
        if (active) void load("scan-terminal-event");
      }
    }).then((stop) => { if (disposed) stop(); else unlisten = stop; }).catch(() => {});
    return () => { disposed = true; unlisten?.(); };
  }, [mapRootId, load, active]);
  const roots = snapshot?.roots.filter((root) => root.isActive) ?? [];
  const selectedRoot = roots.find((root) => root.rootId === mapRootId) ?? roots[0] ?? null;
  const rootPrefix = selectedRoot ? `${selectedRoot.canonicalPath.toLowerCase().replace(/[\\/]$/, "")}\\` : "";
  const normalizedMapPath = mapPath.toLowerCase().replace(/\//g, "\\");
  const directoryPath = selectedRoot && (!mapPath || (normalizedMapPath !== selectedRoot.canonicalPath.toLowerCase() && !normalizedMapPath.startsWith(rootPrefix))) ? selectedRoot.canonicalPath : mapPath;
  const pendingMapInvalidations = useRef<BrowseInvalidation[]>([]);
  const mapInvalidationTimer = useRef<number | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<BrowseInvalidation>("atlas://browse-invalidated", (event) => {
      const invalidation = event.payload;
      if (invalidation.rootId !== selectedRoot?.rootId) return;
      dashboardNeedsRefresh.current = true;
      pendingMapInvalidations.current.push(invalidation);
      if (mapInvalidationTimer.current !== null) return;
      mapInvalidationTimer.current = window.setTimeout(() => {
        mapInvalidationTimer.current = null;
        const events = pendingMapInvalidations.current.splice(0);
        if (events.some((item) => browseInvalidationAffectsPath(selectedRoot?.rootId ?? null, directoryPath, item))) {
          setMapRevision((revision) => revision + 1);
        }
        if (active) void load("watcher-invalidation");
      }, 250);
    }).then((stop) => { if (disposed) stop(); else unlisten = stop; }).catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
      if (mapInvalidationTimer.current !== null) window.clearTimeout(mapInvalidationTimer.current);
      mapInvalidationTimer.current = null;
      pendingMapInvalidations.current = [];
    };
  }, [active, selectedRoot?.rootId, directoryPath, load]);
  const currentMapScope = selectedRoot ? `${selectedRoot.rootId}:${directoryPath.toLowerCase().replace(/\//g, "\\")}` : "";
  const currentMapScopeRef = useRef(currentMapScope);
  currentMapScopeRef.current = currentMapScope;
  const visibleMap = mapScope === currentMapScope ? map : null;
  useEffect(() => {
    if (!active) return;
    if (!selectedRoot) {
      setMap(null);
      setMapScope(null);
      return;
    }
    if (mapFetchedRevision.current?.scope === currentMapScope && mapFetchedRevision.current.revision === mapRevision) return;
    const requestId = ++mapRequestId.current;
    const scope = currentMapScope;
    const startedAt = performance.now();
    setMapRefreshing(true);
    traceBrowse("refresh.start", { subsystem: "storage-map", reason: mapRevision ? "scan-or-building-poll" : "directory-or-view", rootId: selectedRoot.rootId, directory: directoryPath, activeView: "Overview", scanRunning: isRootScanning(selectedRoot.rootId), cacheState: visibleMap?.aggregateState ?? map?.aggregateState ?? "missing", clearedDisplayedData: false });
    void invoke<TreemapSummary>("get_treemap_summary", { rootId: selectedRoot.rootId, directoryPath }).then((value) => {
      if (!isLatestBrowseResponse(requestId, mapRequestId.current, scope, currentMapScopeRef.current)) {
        traceBrowse("refresh.discarded", { subsystem: "storage-map", reason: "outdated-response", rootId: selectedRoot.rootId, directory: directoryPath, durationMs: performance.now() - startedAt });
        return;
      }
      const keepCachedMap = visibleMap !== null && shouldRetainCachedBrowseResult(mapScope, scope, value.aggregateState);
      if (!keepCachedMap) {
        setMap(value);
        setMapScope(scope);
      }
      setMapBuildInProgress(value.aggregateState === "building");
      mapFetchedRevision.current = { scope, revision: mapRevision };
      setError(null);
      traceBrowse("refresh.complete", { subsystem: "storage-map", rootId: selectedRoot.rootId, directory: directoryPath, durationMs: performance.now() - startedAt, resultCount: value.items.length, cacheState: value.aggregateState, clearedDisplayedData: false });
      if (value.aggregateState === "ready" && refreshContext.current.aggregateState === "building") void load("aggregate-ready");
    }).catch((cause) => {
      if (!isLatestBrowseResponse(requestId, mapRequestId.current, scope, currentMapScopeRef.current)) return;
      setError(cause instanceof Error ? cause.message : String(cause));
      traceBrowse("refresh.failed", { subsystem: "storage-map", rootId: selectedRoot.rootId, directory: directoryPath, durationMs: performance.now() - startedAt, cacheState: visibleMap?.aggregateState ?? "missing", preservedDisplayedData: visibleMap !== null });
    }).finally(() => {
      if (requestId === mapRequestId.current) setMapRefreshing(false);
    });
  }, [active, isRootScanning, selectedRoot?.rootId, selectedRoot?.canonicalPath, currentMapScope, directoryPath, mapRevision]);
  useEffect(() => {
    if (!active || (!mapBuildInProgress && (!visibleMap || !shouldPollAggregate(visibleMap.aggregateState)))) return;
    const timer = window.setTimeout(() => setMapRevision((revision) => revision + 1), 1500);
    return () => window.clearTimeout(timer);
  }, [active, visibleMap?.aggregateState, currentMapScope, mapBuildInProgress]);
  const scanned = !!snapshot?.coverage.some((item) => item.lastScanState !== null);
  const coverageIncomplete = !!snapshot?.coverage.some((item) => item.lastScanState === null || item.lastScanState !== "completed" || !item.coverageComplete);
  const chooseMapRoot = (rootId: number) => { const root = roots.find((item) => item.rootId === rootId); if (root) { setMapRootId(rootId); setMapPath(root.canonicalPath); onBrowseTargetChange({ rootId, path: root.canonicalPath }); } };
  const drill = (item: TreemapItem) => {
    const root = roots.find((value) => value.rootId === selectedRoot?.rootId);
    if (!root) return;
    const target = treemapExplorerTarget(root.rootId, directoryPath, item);
    if (target.action === "drill") { setMapPath(target.path); onBrowseTargetChange({ rootId: target.rootId, path: target.path }); }
    else onOpenExplorer(target.rootId, target.path, target.highlight);
  };
  return <div className="page-content">
    <div className="page-heading-row dusk-coverage">
      <div className="page-heading-status">{showRefreshing && <span className="browse-refreshing" aria-live="polite">Refreshing overview…</span>}<div className={`scan-state${error || backendError ? " is-error" : coverageIncomplete ? " is-partial" : ""}`}><span className="scan-indicator" />{error || backendError ? "Database unavailable" : loading || !status ? "Connecting to local database" : roots.length === 0 ? "No locations selected" : scanned ? coverageIncomplete ? "Partial index coverage" : "Index coverage complete" : "Ready for first scan"}</div></div>
    </div>

    {snapshot?.aggregateState === "stale" && <div className="browse-freshness-note">Showing the last indexed totals. This selected location may need a scan to reconcile filesystem changes.</div>}

    {!mapOnly && <>
    <div className="stats-row" aria-label="Storage statistics">
      <Stat label="Indexed storage" value={loading || snapshot?.aggregateState === "building" ? "…" : scanned ? formatBytes(snapshot?.indexedBytes ?? 0) : "—"} note={scanned ? "Present indexed files" : "Available after your first scan"} />
      <Stat label="Files" value={loading || snapshot?.aggregateState === "building" ? "…" : scanned ? (snapshot?.fileCount ?? 0).toLocaleString() : "—"} note={`${(snapshot?.directoryCount ?? 0).toLocaleString()} indexed folders`} />
      <Stat label="Folders" value={loading || snapshot?.aggregateState === "building" ? "…" : scanned ? (snapshot?.directoryCount ?? 0).toLocaleString() : "—"} note="Indexed folders" />
      <Stat label="Largest file" value={loading ? "…" : scanned && snapshot?.largestFile ? formatBytes(snapshot.largestFile.sizeBytes ?? 0) : scanned ? "None" : "—"} note={snapshot?.largestFile?.name ?? (scanned ? "No files indexed" : "No file data yet")} />
    </div>
    <DuskDashboard revision={snapshot} format={formatBytes} hasRoots={roots.length > 0}
      settings={onOpenSettings} search={onSearch}
      explore={file => onOpenExplorer(file.rootId, parentPath(file.canonicalPath), file.canonicalPath)}
      actions={file => <OperationActions entryId={file.entryId} name={file.name} rootId={file.rootId} rootPath={file.rootPath} entryKind="file" onComplete={() => void load("recent-file-operation")} />} />
    <details className="dusk-details"><summary>Detailed storage history by location</summary><StorageHistorySummary /></details>
    </>}

    {error && <div className="dashboard-error" role="alert">{error}<button className="quiet-button" onClick={() => void load("retry")}>Retry</button></div>}

    {mapOnly && <section className="map-section" aria-labelledby="storage-map-title">
      <div className="section-heading"><div><h2 id="storage-map-title">Storage map</h2><p>Tile area reflects indexed file size. Select a folder tile to explore its contents.</p>{visibleMap?.aggregateState === "stale" && <p className="browse-freshness-note">Showing cached totals from the indexed filesystem state; Atlas will refresh them after reconciliation.</p>}{visibleMap?.aggregateState === "building" && <p className="browse-freshness-note">Folder totals are being prepared in the background; navigation remains available.</p>}{visibleMap && !visibleMap.coverageComplete && visibleMap.aggregateState !== "building" && <p className="browse-freshness-note">Indexed totals may omit inaccessible or not-yet-indexed files.</p>}</div>{roots.length > 1 ? <select className="root-select" value={selectedRoot?.rootId ?? ""} onChange={(event) => chooseMapRoot(Number(event.target.value))} aria-label="Storage map location">{roots.map((root) => <option key={root.rootId} value={root.rootId}>{root.canonicalPath}</option>)}</select> : <div className="map-note"><Icon name="drive" size={15} />{visibleMap ? `${visibleMap.fileCount.toLocaleString()} files · ${formatBytes(visibleMap.totalBytes)}` : mapRefreshing ? "Refreshing map" : "Loading index"}</div>}</div>
      <div className="treemap-panel">
        {visibleMap && visibleMap.aggregateState !== "building" && visibleMap.totalBytes > 0 ? <TreemapView map={visibleMap} rootPath={roots.find(root=>root.rootId===visibleMap.rootId)?.canonicalPath ?? ""} onChoose={drill} onOperationComplete={() => { setMapRevision((revision) => revision + 1); void load("operation-complete"); }} /> : <div className="empty-treemap" aria-label="No indexed file data">
          <div className="empty-map-overlay">
            <div className="map-empty-icon"><Icon name="drive" size={19} /></div>
            <div className="map-empty-title">{loading || !snapshot ? "Loading indexed storage" : roots.length === 0 ? "Choose locations to begin" : visibleMap?.aggregateState === "building" ? "Folder sizes are being prepared" : visibleMap?.fileCount && visibleMap.totalBytes === 0 ? "All indexed files are zero bytes" : scanned ? "No file data in this location" : "Your storage map starts here"}</div>
            <div className="map-empty-copy">{roots.length === 0 ? "Atlas only indexes folders you explicitly select." : visibleMap?.aggregateState === "building" ? "Atlas is preparing cached folder totals in the background. Browse names and metadata in Explorer while it works." : visibleMap?.fileCount && visibleMap.totalBytes === 0 ? "These files occupy no measurable indexed space. Browse their names and metadata in Explorer." : "Run a metadata scan in Settings. Atlas will map only files recorded in your local index."}</div>
            {!loading && roots.length === 0 && <button className="primary-button" onClick={onOpenSettings}>Choose folders <Icon name="arrow" size={15} /></button>}
            {!loading && visibleMap && visibleMap.fileCount > 0 && visibleMap.totalBytes === 0 && <button className="primary-button" onClick={() => { const root = roots.find((value) => value.rootId === selectedRoot?.rootId); if (root) onOpenExplorer(root.rootId, directoryPath); }}>Browse zero-byte files <Icon name="arrow" size={15} /></button>}
          </div>
        </div>}
        {visibleMap && visibleMap.totalBytes > 0 && <div className="map-legend"><span>{directoryPath}</span>{mapRefreshing && <span className="browse-refreshing" aria-live="polite">Refreshing map…</span>}<button className="quiet-button" onClick={() => { const root = roots.find((value) => value.rootId === selectedRoot?.rootId); if (root) { setMapPath(root.canonicalPath); onBrowseTargetChange({ rootId: root.rootId, path: root.canonicalPath }); } }}>Reset map</button><button className="quiet-button" onClick={() => { const root = roots.find((value) => value.rootId === selectedRoot?.rootId); if (root) onOpenExplorer(root.rootId, directoryPath); }}>Open in Explorer</button></div>}
      </div>
    </section>}

    <section className="locations-section" aria-labelledby="locations-title">
      <div className="locations-heading"><h2 id="locations-title">Indexed locations</h2><span className="location-count">{roots.length}</span></div>
      {roots.length === 0 ? <div className="locations-empty"><div className="locations-empty-copy"><div className="empty-folder-icon"><Icon name="folder" size={19} /></div><div><strong>No folders selected</strong><p>Choose specific locations to begin. Atlas never scans an entire drive without your say.</p></div></div><button className="text-action" onClick={onOpenSettings}><Icon name="plus" size={15} /> Set up locations</button></div> : <div className="dashboard-root-list">{roots.map((root) => { const coverage = snapshot?.coverage.find((item) => item.rootId === root.rootId); return <button key={root.rootId} className="dashboard-root" onClick={() => onOpenExplorer(root.rootId, root.canonicalPath)}><Icon name="folder" size={16} /><span>{root.canonicalPath}</span><small>{coverage?.lastScanState ?? "Never scanned"}{coverage && !coverage.coverageComplete ? " · partial" : ""}</small><Icon name="chevron" size={14} /></button>; })}</div>}
    </section>

    <div className="privacy-note"><Icon name="shield" size={16} /><span>Private by default</span><i />Your index stays on this computer. File contents are not read by default.</div>
    <footer className="page-footer"><span>{status ? `Database schema ${status.schemaVersion} · local storage ready` : "Local workspace · awaiting backend connection"}</span><span>Atlas storage workspace</span></footer>
  </div>;
}

function Stat({ label, value, note }: { label: string; value: string; note: string }) {
  return <div className="stat-item" title={note}><div className="stat-label"><Icon size={16} name={label === "Files" ? "file" : label === "Folders" ? "folder" : label === "Largest file" ? "bars" : "drive"}/>{label}</div><div className={`stat-value${value === "—" ? " pending" : ""}`}>{value}</div><div className="stat-note">{note}</div></div>;
}

function TreemapView({ map, rootPath, onChoose, onOperationComplete }: { map: TreemapSummary; rootPath:string; onChoose: (item: TreemapItem) => void; onOperationComplete: () => void }) {
  const colors: Record<string, string> = { Documents: "#71604f", Images: "#486b8a", Video: "#365d90", Audio: "#48668d", Archives: "#865933", Code: "#3e6685", "Other files": "#525e71", directory: "#385376", other: "#475467" };
  const tiles = layoutTreemapItems(map.items, 1000, 360);
  return <><div className="real-treemap" role="group" aria-label="Storage treemap. Tile area is proportional to indexed bytes.">
    {tiles.map(({ item, rect, compact }) => {
      const sizeText = formatBytes(item.sizeBytes);
      const accessibleLabel = treemapItemSizeLabel(item.name, sizeText);
      const itemCount = item.itemKind === "directory" ? ` · ${item.itemCount.toLocaleString()} files` : "";
      return <button key={item.key} className={`treemap-tile${item.itemKind === "directory" ? " is-directory" : ""}${compact ? " is-compact" : ""}`} style={{ left: `${rect.x / 10}%`, top: `${rect.y / 3.6}%`, width: `${rect.w / 10}%`, height: `${rect.h / 3.6}%`, background: colors[item.category] ?? colors.other }} title={`${accessibleLabel}${itemCount}`} aria-label={`${item.itemKind === "directory" ? "Folder" : "File"}: ${accessibleLabel}${itemCount}`} onClick={() => onChoose(item)}><strong>{item.name}</strong><span className="treemap-size">{sizeText}{itemCount}</span>{compact && <span className="treemap-tooltip" aria-hidden="true">{accessibleLabel}{itemCount}</span>}</button>;
    })}
  </div><div className="treemap-actions-list" aria-label="Accessible actions for visible storage map items">{map.items.filter(item=>item.entryId!==null&&item.itemKind!=="other").map(item=><div key={item.key}><span>{item.name} · {formatBytes(item.sizeBytes)}</span><OperationActions entryId={item.entryId!} name={item.name} rootId={map.rootId} rootPath={rootPath} entryKind={item.itemKind} onComplete={onOperationComplete} /></div>)}</div></>;
}

function Explorer({ active, isRootScanning, target, onTargetChange }: { active: boolean; isRootScanning: (rootId: number) => boolean; target: { rootId: number; path: string; highlight?: string } | null; onTargetChange: (target: { rootId: number; path: string; highlight?: string }) => void }) {
  const [roots, setRoots] = useState<SelectedRoot[]>([]);
  const [coverage, setCoverage] = useState<SearchCoverage[]>([]);
  const [rootId, setRootId] = useState<number | null>(target?.rootId ?? null);
  const [path, setPath] = useState(target?.path ?? "");
  const [page, setPage] = useState<DirectoryPage | null>(null);
  const [pageScope, setPageScope] = useState<string | null>(null);
  const [cursor, setCursor] = useState<ExplorerCursor | null>(null);
  const [previous, setPrevious] = useState<(ExplorerCursor | null)[]>([]);
  const [selectedIds,setSelectedIds]=useState<number[]>([]);
  const [extension, setExtension] = useState("");
  const [filter, setFilter] = useState("");
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const showRefreshing = useDelayedFlag(refreshing);
  const [pageBuildInProgress, setPageBuildInProgress] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pageRequestId = useRef(0);
  const pageCacheRef = useRef(new Map<string, ExplorerPageCacheEntry<DirectoryPage>>());
  const inFlightPageRequests = useRef(new Map<string, Promise<DirectoryPage>>());
  const inFlightRootRequests = useRef(new Map<string, Promise<SelectedRoot[]>>());
  const inFlightCoverageRequests = useRef(new Map<string, Promise<SearchCoverage[]>>());
  const pageScopeRef = useRef<string | null>(null);
  const currentPageScope = browseScopeKey(rootId, path, cursor?.name ?? null, cursor?.id ?? null, filter);
  const currentPageScopeRef = useRef(currentPageScope);
  currentPageScopeRef.current = currentPageScope;
  const visiblePage = canReuseBrowseResult(pageScope, currentPageScope) ? page : null;
  const pageNeedsRefresh = useRef(false);
  useEffect(() => { traceBrowse("component.mount", { component: "Explorer" }); return () => traceBrowse("component.unmount", { component: "Explorer" }); }, []);
  useEffect(() => {
    if (!isTauri()) { setError("Explorer is available in the Atlas desktop app."); setLoading(false); return; }
    let disposed = false;
    const startedAt = performance.now();
    traceBrowse("refresh.start", { subsystem: "explorer-roots", reason: "first-visit", activeView: active ? "Explorer" : "inactive", cacheState: "missing", clearedDisplayedData: false });
    const rootRequest = joinInFlightRequest(inFlightRootRequests.current, "selected-roots", () => invoke<SelectedRoot[]>("get_selected_roots"));
    const coverageRequest = joinInFlightRequest(inFlightCoverageRequests.current, "search-coverage", () => invoke<SearchCoverage[]>("get_search_coverage"));
    void Promise.all([rootRequest, coverageRequest]).then(([value, coverageValue]) => {
      if (disposed) return;
      const selected = value.filter((root) => root.isActive);
      setRoots(selected);
      setCoverage(coverageValue);
      if (!rootId && selected.length) { setRootId(selected[0].rootId); setPath(selected[0].canonicalPath); }
      traceBrowse("refresh.complete", { subsystem: "explorer-roots", reason: "first-visit", durationMs: performance.now() - startedAt, rootCount: selected.length, clearedDisplayedData: false });
    }).catch(() => { if (!disposed) setError("Atlas could not load indexed locations."); }).finally(() => { if (!disposed) setLoading(false); });
    return () => { disposed = true; };
  }, []);
  useEffect(() => {
    if (!target) return;
    if (target.rootId !== rootId || target.path.toLowerCase() !== path.toLowerCase()) {
      setRootId(target.rootId);
      setPath(target.path);
      setCursor(null);
      setPrevious([]);
    }
  }, [target?.rootId, target?.path, rootId, path]);
  const root = roots.find((item) => item.rootId === rootId);
  const loadPage = useCallback(async (next = cursor, reason = "manual-refresh") => {
    if (!root || !path) return;
    const scope = browseScopeKey(root.rootId, path, next?.name ?? null, next?.id ?? null, filter);
    const cachedPage = readExplorerPageCache(pageCacheRef.current, scope);
    if (reason === "navigation-or-cache-miss" && !pageNeedsRefresh.current && cachedPage?.page.aggregateState === "ready") {
      setPage(cachedPage.page);
      setPageScope(scope);
      pageScopeRef.current = scope;
      setPageBuildInProgress(false);
      setLoading(false);
      setRefreshing(false);
      traceBrowse("refresh.cache-hit", { subsystem: "explorer-page", rootId: root.rootId, directory: path, resultCount: cachedPage.page.results.length, cacheState: cachedPage.page.aggregateState });
      return;
    }
    const requestId = ++pageRequestId.current;
    const cachedForScope = canReuseBrowseResult(pageScopeRef.current, scope);
    if (cachedForScope) setRefreshing(true); else setLoading(true);
    setError(null);
    const startedAt = performance.now();
    traceBrowse("refresh.start", { subsystem: "explorer-page", reason, rootId: root.rootId, directory: path, activeView: active ? "Explorer" : "inactive", scanRunning: isRootScanning(root.rootId), cacheState: cachedForScope ? page?.aggregateState ?? "cached" : "missing", clearedDisplayedData: false });
    try {
      const requestKey = reason === "navigation-or-cache-miss" ? `${scope}:navigation` : `${scope}:refresh:${requestId}`;
      const result = await joinInFlightRequest(inFlightPageRequests.current, requestKey, () => invoke<DirectoryPage>("get_directory_page", { rootId: root.rootId, directoryPath: path, afterName: next?.name ?? null, afterEntryId: next?.id ?? null, limit: 100, extension: filter || null }));
      if (!isLatestBrowseResponse(requestId, pageRequestId.current, scope, currentPageScopeRef.current)) {
        traceBrowse("refresh.discarded", { subsystem: "explorer-page", reason: "outdated-response", rootId: root.rootId, directory: path, durationMs: performance.now() - startedAt });
        return;
      }
      const keepCachedPage = shouldRetainCachedBrowseResult(pageScopeRef.current, scope, result.aggregateState);
      if (result.aggregateState === "ready") writeExplorerPageCache(pageCacheRef.current, scope, { rootId: root.rootId, directoryPath: path, page: result });
      if (!keepCachedPage) {
        setPage(result);
        setPageScope(scope);
        pageScopeRef.current = scope;
      }
      setPageBuildInProgress(result.aggregateState === "building");
      pageNeedsRefresh.current = false;
      traceBrowse("refresh.complete", { subsystem: "explorer-page", reason, rootId: root.rootId, directory: path, durationMs: performance.now() - startedAt, resultCount: result.results.length, cacheState: result.aggregateState, clearedDisplayedData: false });
    } catch (cause) {
      if (requestId !== pageRequestId.current) return;
      setError(cause instanceof Error ? cause.message : String(cause));
      traceBrowse("refresh.failed", { subsystem: "explorer-page", reason, rootId: root.rootId, directory: path, durationMs: performance.now() - startedAt, cacheState: cachedForScope ? page?.aggregateState ?? "cached" : "missing", preservedDisplayedData: cachedForScope });
    } finally {
      if (requestId === pageRequestId.current) { setLoading(false); setRefreshing(false); }
    }
  }, [root, path, cursor, filter, active, isRootScanning, page]);
  const loadPageRef = useRef(loadPage);
  loadPageRef.current = loadPage;
  const refreshCurrentPage = () => {
    if (root) invalidateExplorerRootPages(pageCacheRef.current, root.rootId);
    pageNeedsRefresh.current = true;
    void loadPage(null, "operation-complete");
  };
  useEffect(() => {
    if (!active || !root || !path) return;
    const scope = browseScopeKey(root.rootId, path, cursor?.name ?? null, cursor?.id ?? null, filter);
    if (canReuseBrowseResult(pageScopeRef.current, scope) && !pageNeedsRefresh.current) return;
    void loadPageRef.current(cursor, "navigation-or-cache-miss");
  }, [active, root?.rootId, path, cursor?.name, cursor?.id, filter]);
  useEffect(() => {
    if (!active || (!pageBuildInProgress && (!visiblePage || !shouldPollAggregate(visiblePage.aggregateState)))) return;
    const timer = window.setTimeout(() => void loadPageRef.current(cursor, "aggregate-building-poll"), 1500);
    return () => window.clearTimeout(timer);
  }, [active, visiblePage?.aggregateState, cursor, currentPageScope, pageBuildInProgress]);
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<ScanStatus>("atlas://scan-progress", (event) => {
      if (event.payload.rootId !== rootId || !["completed", "partial", "cancelled", "failed"].includes(event.payload.state)) return;
      invalidateExplorerRootPages(pageCacheRef.current, event.payload.rootId);
      pageNeedsRefresh.current = true;
      if (active) void loadPageRef.current(cursor, "scan-terminal-event");
    }).then((stop) => { if (disposed) stop(); else unlisten = stop; }).catch(() => {});
    return () => { disposed = true; unlisten?.(); };
  }, [active, rootId, cursor?.name, cursor?.id]);
  const pendingPageInvalidations = useRef<BrowseInvalidation[]>([]);
  const pageInvalidationTimer = useRef<number | null>(null);
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<BrowseInvalidation>("atlas://browse-invalidated", (event) => {
      const invalidation = event.payload;
      if (invalidation.rootId !== rootId) return;
      invalidateExplorerPagesForScope(pageCacheRef.current, invalidation.rootId, invalidation.scopePath);
      pageNeedsRefresh.current = true;
      pendingPageInvalidations.current.push(invalidation);
      if (pageInvalidationTimer.current !== null) return;
      pageInvalidationTimer.current = window.setTimeout(() => {
        pageInvalidationTimer.current = null;
        const events = pendingPageInvalidations.current.splice(0);
        if (!active || !events.some((item) => browseInvalidationAffectsPath(rootId, path, item))) return;
        void loadPageRef.current(cursor, "watcher-invalidation");
      }, 250);
    }).then((stop) => { if (disposed) stop(); else unlisten = stop; }).catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
      if (pageInvalidationTimer.current !== null) window.clearTimeout(pageInvalidationTimer.current);
      pageInvalidationTimer.current = null;
      pendingPageInvalidations.current = [];
    };
  }, [active, rootId, path, cursor?.name, cursor?.id]);
  const navigate = (nextPath: string) => { setPath(nextPath); setCursor(null); setPrevious([]); onTargetChange({ rootId: rootId!, path: nextPath }); };
  const openFolder = (item: DirectoryChild) => {
    const destination = explorerFolderTarget(rootId, item.entryKind, item.canonicalPath);
    if (destination) navigate(destination.path);
  };
  const goNext = () => { const next = nextExplorerCursor(visiblePage); if (!next || loading) return; setPrevious((current) => [...current, cursor]); setCursor(next); };
  const goPrevious = () => { if (loading) return; const previousPage = popExplorerCursor(previous); if (!previousPage) return; setPrevious(previousPage.remaining); setCursor(previousPage.cursor); };
  const relative = root && path.toLowerCase().startsWith(root.canonicalPath.toLowerCase()) ? path.slice(root.canonicalPath.length).replace(/^[\\/]+/, "") : "";
  const crumbs = relative ? relative.split(/[\\/]/).filter(Boolean) : [];
  return <div className="page-content explorer-page">
    <div className="page-heading-row"><div><div className="eyebrow">YOUR FILES</div><h1>File explorer</h1><p className="page-intro">Browse the metadata Atlas has indexed in your selected locations.</p></div><div className="page-heading-status">{showRefreshing && <span className="browse-refreshing" aria-live="polite">Refreshing this folder…</span>}{roots.length > 0 && <select className="root-select" value={rootId ?? ""} aria-label="Indexed location" onChange={(event) => { const chosen = roots.find((item) => item.rootId === Number(event.target.value)); if (chosen) { setRootId(chosen.rootId); setPath(chosen.canonicalPath); setCursor(null); setPrevious([]); onTargetChange({ rootId: chosen.rootId, path: chosen.canonicalPath }); } }}>{roots.map((item) => <option key={item.rootId} value={item.rootId}>{item.canonicalPath}</option>)}</select>}</div></div>
    <div className="explorer-toolbar"><div className="explorer-breadcrumbs"><button onClick={() => root && navigate(root.canonicalPath)}>{root?.canonicalPath ?? "No selected locations"}</button>{crumbs.map((crumb, index) => { const parent = `${root!.canonicalPath.replace(/[\\/]$/, "")}\\${crumbs.slice(0, index + 1).join("\\")}`; return <span key={parent}><Icon name="chevron" size={13} /><button onClick={() => navigate(parent)}>{crumb}</button></span>; })}</div><label className="explorer-filter">Type<input value={extension} onChange={(event) => setExtension(event.target.value)} onKeyDown={(event) => { if (event.key === "Enter") { setFilter(extension.trim().replace(/^\./, "")); setCursor(null); setPrevious([]); } }} placeholder="e.g. pdf" aria-label="Filter by extension" /></label><button className="quiet-button" onClick={() => { setFilter(extension.trim().replace(/^\./, "")); setCursor(null); setPrevious([]); }}>Filter</button></div>
    {visiblePage?.aggregateState === "stale" && <div className="browse-freshness-note">Folder sizes show the last cached aggregate while this location is being reconciled.</div>}
    {visiblePage?.aggregateState === "building" && <div className="browse-freshness-note">Folder sizes are being prepared in the background. Browsing stays available while totals are built.</div>}
    {selectedIds.length>0&&root&&<div className="search-bulk-actions"><span>{selectedIds.length} selected · exact items shown in preview</span><OperationActions entryId={selectedIds[0]} entryIds={selectedIds} name={`${selectedIds.length} selected items`} rootId={root.rootId} rootPath={root.canonicalPath} onComplete={()=>{setSelectedIds([]);refreshCurrentPage();}}/><button className="quiet-button" onClick={()=>setSelectedIds([])}>Clear selection</button></div>}
    {error && <div className="dashboard-error" role="alert">{error}</div>}
    {root && coverage.some((item) => item.rootId === root.rootId && item.lastScanState !== null && (item.lastScanState !== "completed" || !item.coverageComplete)) && <div className="coverage-warning explorer-coverage">This location has partial scan coverage. Some folders or files may not appear.</div>}
    {!root && !loading ? <div className="explorer-empty"><strong>No indexed locations yet</strong><p>Add a location and run a scan in Settings. Atlas never scans folders automatically.</p></div> : coverage.find((item) => item.rootId === rootId)?.lastScanState === null ? <div className="explorer-empty"><strong>This location has not been scanned</strong><p>Run a metadata scan in Settings to browse its indexed folders and files.</p></div> : <><div className="explorer-table-head"><span>Name</span><span>Type</span><span>Size</span><span>Modified</span><span>Actions</span></div><div className="explorer-rows" aria-live="polite">{loading && !visiblePage ? <div className="explorer-empty">Loading indexed entries…</div> : error && !visiblePage ? <div className="explorer-empty"><strong>Could not load this folder</strong><p>Review the error above, then retry this page.</p><button className="quiet-button" onClick={() => void loadPage(cursor)}>Retry page</button></div> : visiblePage?.results.length ? visiblePage.results.map((item) => <div key={item.entryId} className={`explorer-row${item.entryKind === "directory" ? " is-folder" : ""}${target?.highlight === item.canonicalPath ? " is-highlighted" : ""}`} role={item.entryKind === "directory" ? "button" : undefined} tabIndex={item.entryKind === "directory" ? 0 : undefined} onClick={() => openFolder(item)} onKeyDown={(event) => { if (item.entryKind === "directory" && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); openFolder(item); } }} title={item.canonicalPath}><span onClick={(event)=>{event.stopPropagation();openFolder(item);}}><input type="checkbox" checked={selectedIds.includes(item.entryId)} onClick={(event)=>event.stopPropagation()} onChange={()=>setSelectedIds(current=>current.includes(item.entryId)?current.filter(id=>id!==item.entryId):current.length<100?[...current,item.entryId]:current)} aria-label={`Select ${item.name} for bulk operation`} /><Icon name={item.entryKind === "directory" ? "folder" : "file"} size={16} />{item.name}</span><span>{item.entryKind === "directory" ? "Folder" : item.extension ? `.${item.extension}` : "File"}</span><span>{item.entryKind === "directory" ? item.aggregateSizeBytes === null ? "—" : `${formatBytes(item.aggregateSizeBytes)}${item.aggregateFileCount === null ? "" : ` · ${item.aggregateFileCount.toLocaleString()} files`}` : item.sizeBytes === null ? "—" : formatBytes(item.sizeBytes)}</span><span>{item.modifiedAtNs ? new Date(item.modifiedAtNs / 1_000_000).toLocaleString() : "—"}</span><span onClick={(event) => event.stopPropagation()} onKeyDown={(event) => event.stopPropagation()}>{root && <OperationActions entryId={item.entryId} name={item.name} rootId={root.rootId} rootPath={root.canonicalPath} entryKind={item.entryKind} onComplete={refreshCurrentPage} />}</span></div>) : <div className="explorer-empty">{filter ? "No indexed entries match this extension in the folder." : "This indexed folder is empty."}</div>}</div><div className="explorer-pagination"><button className="quiet-button" onClick={goPrevious} disabled={!previous.length || loading}>Previous page</button><span>{loading && !visiblePage ? "Loading page…" : error && !visiblePage ? "Page unavailable" : visiblePage ? `${visiblePage.results.length} entries on this page · ${visiblePage.hasMore ? "more available" : "last page"}` : "Waiting for page"}</span><button className="quiet-button" onClick={goNext} disabled={!visiblePage || !visiblePage.hasMore || loading}>Next page</button></div></>}
  </div>;
}

function OperationActions({entryId,name,rootId,rootPath,entryKind,entryIds,onComplete}:{entryId:number;name:string;rootId:number;rootPath:string;entryKind?:string;entryIds?:number[];onComplete:()=>void}) {
  const ids=entryIds?.length?entryIds:[entryId]; const bulk=ids.length>1;
  const [open,setOpen]=useState(false);
  if(!hasIndexedActionTarget(entryId,rootId,rootPath)||ids.length>100||ids.some(id=>!Number.isSafeInteger(id)||id<=0))return null;
  return <><button className="quiet-button row-operation-button" aria-label={`Review file actions for ${bulk?`${ids.length} items`:name}`} onClick={()=>setOpen(true)}>Actions{bulk?` (${ids.length})`:''}</button>{open&&<OperationDialog entryId={entryId} name={name} rootId={rootId} rootPath={rootPath} entryKind={entryKind} ids={ids} bulk={bulk} onComplete={onComplete} onClose={()=>setOpen(false)} />}</>;
}

function OperationDialog({entryId,name,rootId,rootPath,entryKind,ids,bulk,onComplete,onClose}:{entryId:number;name:string;rootId:number;rootPath:string;entryKind?:string;ids:number[];bulk:boolean;onComplete:()=>void;onClose:()=>void}) {
  const [kind,setKind]=useState<OperationKind>('delete'); const [newName,setNewName]=useState(name); const [destinations,setDestinations]=useState<SearchResult[]>([]); const [destinationEntryId,setDestinationEntryId]=useState<number|null>(null); const [preview,setPreview]=useState<OperationPreview|null>(null); const [result,setResult]=useState<OperationResult|null>(null); const [busy,setBusy]=useState(false); const [error,setError]=useState<string|null>(null);
  const previewRequestRef=useRef<string|null>(null);
  useEffect(()=>()=>{const requestId=previewRequestRef.current;previewRequestRef.current=null;if(requestId&&isTauri())void invoke('cancel_file_operation_preview',{requestId}).catch(()=>{});},[]);
  async function openIndexed(command:'open_indexed_in_explorer'|'open_indexed_file'){setBusy(true);setError(null);try{await invoke(command,{entryId});}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}finally{setBusy(false);}}
  async function chooseKind(next:OperationKind){setKind(next);setPreview(null);setResult(null);setError(null);if(next==='delete'){await prepare(next);return;}if(next==='move'&&destinations.length===0){try{const page=await invoke<SearchPage>('search_entries',{query:null,rootId,extension:null,kind:'directory',minimumSize:null,maximumSize:null,modifiedAfterNs:null,modifiedBeforeNs:null,sort:'name',cursor:null,limit:100});const candidates=page.results.filter((item)=>item.canonicalPath.toLowerCase()!==rootPath.toLowerCase());setDestinations(candidates);setDestinationEntryId(candidates[0]?.entryId??null);}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}}}
  async function prepare(operationKind:OperationKind=kind){const requestId=crypto.randomUUID();previewRequestRef.current=requestId;setBusy(true);setError(null);try{const request={kind:operationKind,entryIds:ids,destinationEntryId:operationKind==='move'?destinationEntryId:null,newName:operationKind==='rename'?newName:null};const response=await withOperationPreviewTimeout(invoke<OperationPreview>('preview_file_operation',{requestId,request}),35_000,()=>{void invoke('cancel_file_operation_preview',{requestId}).catch(()=>{});});if(previewRequestRef.current===requestId)setPreview(response);}catch(cause){if(previewRequestRef.current===requestId)setError(cause instanceof Error?cause.message:String(cause));}finally{if(previewRequestRef.current===requestId){previewRequestRef.current=null;setBusy(false);}}}
  async function approve(){if(!preview)return;setBusy(true);setError(null);try{setResult(await invoke<OperationResult>('execute_file_operation',{planId:preview.planId,previewDigest:preview.previewDigest}));onComplete();}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}finally{setBusy(false);}}
  return <div className="operation-dialog-backdrop" role="presentation" onMouseDown={(event)=>{if(event.target===event.currentTarget&&!busy)onClose();}}><section className="operation-dialog" role="dialog" aria-modal="true" aria-labelledby={`operation-title-${entryId}`}><button className="operation-dialog-close" onClick={onClose} aria-label="Close operation review">×</button><div className="eyebrow">SAFE FILE OPERATION</div><h2 id={`operation-title-${entryId}`}>{preview?`Review ${preview.kind}`:`Choose an action`}</h2><p className="operation-path">{bulk?`${ids.length} selected indexed items`:name}</p>
    {!preview&&!result&&<><div className="operation-choice-row">{!bulk&&<button className="quiet-button" disabled={busy} onClick={()=>void openIndexed('open_indexed_in_explorer')}>Open in Explorer</button>}{!bulk&&entryKind!=='directory'&&<button className="quiet-button" disabled={busy} onClick={()=>void openIndexed('open_indexed_file')}>Open file</button>}</div><div className="operation-choice-row">{operationChoices(ids.length).map((option:OperationKind)=><button key={option} disabled={busy||(bulk&&option==='rename')} title={bulk&&option==='rename'?'Rename each item individually to avoid applying one name to a bulk set':option==='delete'?'Open an exact preview before the final approval':undefined} className={`quiet-button${kind===option?' is-selected':''}`} onClick={()=>void chooseKind(option)}>{option==='delete'?'Review Recycle Bin':option[0].toUpperCase()+option.slice(1)}</button>)}</div>{kind==='rename'&&!bulk&&<label className="operation-field">New name<input value={newName} onChange={(event)=>setNewName(event.target.value)} maxLength={240}/></label>}{kind==='move'&&<label className="operation-field">Indexed destination folder<select value={destinationEntryId??''} onChange={(event)=>setDestinationEntryId(Number(event.target.value)||null)}>{destinations.map((item)=><option key={item.entryId} value={item.entryId}>{item.canonicalPath}</option>)}</select></label>}{busy&&<p className="operation-path" role="status">Checking the selected folder and index. This can take up to 35 seconds.</p>}<div className="operation-dialog-actions"><button className="primary-button" disabled={busy||(kind==='move'&&!destinationEntryId)} onClick={()=>void prepare()}>{busy?'Preparing…':'Prepare exact preview'}</button></div></>}
    {preview&&<><div className="operation-summary">{preview.affectedFiles} files · {preview.affectedDirectories} folders · {formatBytes(preview.affectedBytes)}{preview.destinationPath?` · To ${preview.destinationPath}`:''}</div><div className="operation-warning">{preview.warning}</div><div className="operation-preview-list" aria-label="Exact affected items">{preview.items.map((item)=><div key={item.entryId}><span>{item.metadata.canonicalPath}</span>{item.destinationPath&&<small>→ {item.destinationPath}</small>}</div>)}</div><div className="operation-dialog-actions"><button className="quiet-button" disabled={busy} onClick={()=>setPreview(null)}>Back</button><button className={`primary-button${preview.kind==='delete'?' is-danger':''}`} disabled={busy} onClick={()=>void approve()}>{busy?'Applying…':preview.kind==='delete'?'Move listed items to Recycle Bin':`Confirm ${preview.kind}`}</button></div></>}
    {result&&<><div className={`operation-result is-${result.state}`}>Operation {result.state} · index {result.reconciliationState} · recovery {result.recoveryState}</div><div className="operation-preview-list">{result.items.map((item,index)=><div key={`${item.sourcePath}-${index}`}><span>{item.sourcePath}</span><small>{item.filesystemState} · index {item.indexState}{item.error?` · ${item.error}`:''}</small></div>)}</div><div className="operation-dialog-actions"><button className="primary-button" onClick={onClose}>Done</button></div></>}
    {error&&<div className="dashboard-error" role="alert">{error}</div>}</section></div>;
}

function Settings({ onLocations }: { onLocations: (roots: SelectedRoot[]) => void }) {
  const [roots, setRoots] = useState<SelectedRoot[]>([]);
  const [exclusions, setExclusions] = useState<Record<number, RootExclusion[]>>({});
  const [scanStatuses, setScanStatuses] = useState<Record<number, ScanStatus | null>>({});
  const scanStatusesRef = useRef(scanStatuses);
  scanStatusesRef.current = scanStatuses;
  const [monitorStatuses,setMonitorStatuses]=useState<Record<number,MonitorStatus>>({});
  const [monitorNotice, setMonitorNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function loadRoots() {
    const selected = await invoke<SelectedRoot[]>("get_selected_roots");
    setRoots(selected);
    onLocations(selected);
    const pairs = await Promise.all(selected.map(async (root) => [root.rootId, await invoke<RootExclusion[]>("get_root_exclusions", { rootId: root.rootId })] as const));
    setExclusions(Object.fromEntries(pairs));
    const statuses = await Promise.all(selected.map(async (root) => [root.rootId, await invoke<ScanStatus | null>("get_root_scan_status", { rootId: root.rootId })] as const));
    setScanStatuses((current) => mergeScanProgressBatch(current, statuses.flatMap(([rootId, status]) => status ? [{ ...status, rootId, entriesMoved: 0 } as ScanStatus] : [])));
    const monitors=await invoke<MonitorStatus[]>("get_monitor_status");setMonitorStatuses(Object.fromEntries(monitors.map((item)=>[item.rootId,item])));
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
      setScanStatuses((current) => mergeScanProgress(current, payload));
    }).then((stop) => {
      if (disposed) stop(); else unlisten = stop;
    }).catch(() => setError("Atlas could not subscribe to scan progress."));
    return () => { disposed = true; unlisten?.(); };
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    const timer = window.setInterval(() => {
      const active = Object.values(scanStatusesRef.current).filter((status): status is ScanStatus => !!status && ["running", "cancelling"].includes(status.state));
      if (!active.length) return;
      void Promise.all(active.map(async (status) => {
        const latest = await invoke<ScanStatus | null>("get_root_scan_status", { rootId: status.rootId }).catch(() => null);
        return latest ? { ...latest, rootId: status.rootId, entriesMoved: 0 } : null;
      })).then((items) => setScanStatuses((current) => mergeScanProgressBatch(current, items.filter((item): item is ScanStatus => !!item))));
    }, 1500);
    return () => window.clearInterval(timer);
  }, []);

  useEffect(()=>{if(!isTauri())return;const timer=window.setInterval(()=>{void invoke<MonitorStatus[]>('get_monitor_status').then((items)=>setMonitorStatuses(Object.fromEntries(items.map((item)=>[item.rootId,item])))).catch(()=>{});},3000);return()=>window.clearInterval(timer);},[]);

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

  function restartMonitor(root: SelectedRoot) {
    setMonitorNotice(null);
    void runAction(async () => {
      const message = await invoke<string>("restart_root_monitor", { rootId: root.rootId });
      setMonitorNotice(message);
    });
  }

  function addExclusion(root: SelectedRoot) {
    void runAction(async () => {
      const path = await invoke<string | null>("select_folder");
      if (path) await invoke("add_root_exclusion", { rootId: root.rootId, path });
    });
  }

  function startScan(root: SelectedRoot) {
    setBusy(true);
    setError(null);
    void invoke<number>("start_scan", { rootId: root.rootId }).then((scanId) => {
      const now = Math.floor(Date.now() / 1000);
      const initial: ScanStatus = { scanId, rootId: root.rootId, scanKind: "full", state: "running", phase: "starting", startedAtUnix: now, elapsedSeconds: 0, progressUpdatedAtUnix: now, directoriesDiscovered: 0, directoriesVisited: 0, filesVisited: 0, entriesSkipped: 0, accessErrors: 0, entriesAdded: 0, entriesModified: 0, entriesUnchanged: 0, entriesMoved: 0, entriesMissing: 0, errorSummary: null };
      setScanStatuses((current) => mergeScanProgress(current, initial));
    }).catch((cause) => setError(cause instanceof Error ? cause.message : String(cause))).finally(() => setBusy(false));
  }

  function cancelScan(root: SelectedRoot) {
    const status = scanStatuses[root.rootId];
    if (!status || status.scanKind !== "full" || status.state !== "running") return;
    setScanStatuses((current) => ({ ...current, [root.rootId]: { ...status, state: "cancelling", phase: "cancelling" } }));
    void invoke<boolean>("cancel_scan", { scanId: status.scanId }).then(async (accepted) => {
      if (!accepted) {
        const latest = await invoke<ScanStatus | null>("get_root_scan_status", { rootId: root.rootId });
        if (latest) setScanStatuses((current) => mergeScanProgress(current, { ...latest, rootId: root.rootId, entriesMoved: 0 }));
      }
    }).catch((cause) => setError(cause instanceof Error ? cause.message : String(cause)));
  }

  return <div className="page-content settings-page">
    <div className="eyebrow">PREFERENCES</div><h1>Settings</h1><p className="page-intro">Choose the locations Atlas may index and control local indexing preferences.</p>
    <section className="settings-section" aria-labelledby="locations-settings-title">
      <div className="settings-section-heading"><div><span className="eyebrow">INDEX SCOPE</span><h2 id="locations-settings-title">Selected locations</h2><p>Atlas only scans folders you add here. Start each metadata scan explicitly.</p></div><button className="primary-button" onClick={addRoot} disabled={busy}><Icon name="plus" size={15} /> Add folder</button></div>
      {error && <div className="settings-error" role="alert">{error}</div>}
      {monitorNotice && <div className="browse-freshness-note" role="status">{monitorNotice}</div>}
      {roots.length === 0 ? <div className="settings-empty"><div className="empty-folder-icon"><Icon name="folder" size={19} /></div><div><strong>No folders selected</strong><p>Select a specific folder to define Atlas's index scope. Whole drives are never added automatically.</p></div></div> : <div className="root-list">
        {roots.map((root) => <article className="root-item" key={root.rootId}>
          <div className="root-heading"><div className="root-icon"><Icon name="folder" size={17} /></div><div className="root-path"><strong>{root.canonicalPath}</strong><span>{root.isActive ? "Selected location" : "Paused"}</span></div><button className="quiet-button danger-button" onClick={() => removeRoot(root)} disabled={busy || scanStatuses[root.rootId]?.state === "running"}>Remove</button></div>
          <ScanStatusLine status={scanStatuses[root.rootId] ?? null} />
          <MonitorStatusLine status={monitorStatuses[root.rootId]??null} />
          {root.isActive && ["unavailable", "stopped"].includes(monitorStatuses[root.rootId]?.state ?? "unavailable") && <div className="root-scan-actions"><button className="quiet-button" onClick={() => restartMonitor(root)} disabled={busy}>Restart monitoring</button><span className="settings-hint">A restart does not reconcile missed changes. Scan this location afterward.</span></div>}
          <div className="root-scan-actions">{scanStatuses[root.rootId]?.state === "running" && scanStatuses[root.rootId]?.scanKind === "full" ? <button className="quiet-button cancel-scan" onClick={() => cancelScan(root)} disabled={busy}>Cancel scan</button> : scanStatuses[root.rootId]?.state === "cancelling" ? <button className="quiet-button cancel-scan" disabled>Cancelling…</button> : scanStatuses[root.rootId]?.state === "running" ? <button className="quiet-button scan-action" disabled>Monitor refresh running</button> : <button className="quiet-button scan-action" onClick={() => startScan(root)} disabled={busy || !root.isActive}>Scan metadata</button>}</div>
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

function MonitorStatusLine({status}:{status:MonitorStatus|null}){
  const retrying=status?.state==='dirty'&&/attempt|retry/i.test(status.errorSummary??'');
  const label=!status?'Starting':retrying?'Retrying · index needs reconciliation':status.state==='watching'?'Watching':status.state==='dirty'?'Dirty · changes may have been missed':status.state==='unavailable'?'Unavailable':status.state==='stopped'?'Stopped':'Starting';
  const explanation=retrying?'Atlas is retrying the watcher. A full scan is still required to reconcile index state.':status?.state==='dirty'?'Run a full metadata scan to restore index confidence. Restarting the watcher does not reconcile missed changes.':status?.state==='unavailable'?'Monitoring is unavailable. Run a full scan; restarting monitoring is available below.':status?.state==='watching'?'Filesystem notifications are advisory; a full scan remains the authoritative reconciliation.':'Monitoring is starting.';
  return <div className={`monitor-status is-${status?.state??'starting'}`}><span className="monitor-dot"/><div><strong>Monitor {label}</strong><small>{explanation}</small><small>{status?.lastReconcileAtUnix?`Last successful reconcile ${new Date(status.lastReconcileAtUnix*1000).toLocaleString()}`:'No successful watcher reconcile recorded'}{status?.lastEventAtUnix?` · Last event ${new Date(status.lastEventAtUnix*1000).toLocaleString()}`:''}</small>{status?.errorSummary&&!retrying&&<small>{status.errorSummary}</small>}</div></div>;
}

function ScanStatusLine({ status }: { status: ScanStatus | null }) {
  if (!status) return <div className="scan-status-line">Not scanned yet</div>;
  if (status.state === "running" || status.state === "cancelling") {
    const stalled = scanProgressIsStalled(status, Math.floor(Date.now() / 1000));
    const age = Math.max(0, Math.floor(Date.now() / 1000) - status.progressUpdatedAtUnix);
    const label = status.scanKind === "targeted" ? "Monitor subtree refresh" : status.state === "cancelling" ? "Cancelling metadata scan" : "Scanning metadata";
    return <div className={`scan-status-line is-running${stalled ? " is-stalled" : ""}`}><span className={`scan-indicator${stalled ? " is-stalled" : ""}`} />{label} · {status.directoriesVisited}/{status.directoriesDiscovered} folders · {status.filesVisited} files · {status.entriesAdded} new · {status.entriesModified} changed · {status.entriesSkipped} skipped · {status.accessErrors} access errors · {status.elapsedSeconds}s elapsed{stalled ? ` · no progress update for ${age}s` : ""}</div>;
  }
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
  useEffect(() => {
    if (tab !== "Folders" || !directoryCursor || directoryCursor.aggregateState === "ready") return;
    const timer = window.setTimeout(() => void loadDirectories(), 1500);
    return () => window.clearTimeout(timer);
  }, [tab, directoryCursor?.aggregateState, rootId, folderGiB]);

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
    {!loading && tab === "Files" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">LARGE FILES</div><h2>Files at least {largeGiB} GiB</h2></div><span>Largest first · first 30 results</span></div>{files.length === 0 ? <IntelligenceEmpty text="No indexed files meet this size threshold." /> : <div className="intelligence-list">{files.map((file) => <IntelligenceActionRow key={file.entryId} entryId={file.entryId} rootId={file.rootId} rootPath={file.rootPath} entryKind="file" name={file.name} path={file.canonicalPath} detail={`${formatBytes(file.sizeBytes ?? 0)} · ${file.modifiedAtNs ? new Date(file.modifiedAtNs / 1_000_000).toLocaleDateString() : "Date unknown"}`} onOpen={()=>openFile(file)} />)}</div>}{fileMore && <button className="load-more-button" disabled={loading} onClick={() => void loadFiles(false, fileCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Older" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">OLDER FILES</div><h2>At least {olderMiB} MiB · not modified since {cutoffDate}</h2></div><span>Review candidates · age does not mean unnecessary</span></div>{files.length === 0 ? <IntelligenceEmpty text="No files match these size and age thresholds, or modification dates are unavailable." /> : <div className="intelligence-list">{files.map((file) => <IntelligenceActionRow key={file.entryId} entryId={file.entryId} rootId={file.rootId} rootPath={file.rootPath} entryKind="file" name={file.name} path={file.canonicalPath} detail={`${formatBytes(file.sizeBytes ?? 0)} · ${file.modifiedAtNs ? new Date(file.modifiedAtNs / 1_000_000).toLocaleDateString() : "Date unknown"}`} onOpen={()=>openFile(file)} />)}</div>}{fileMore && <button className="load-more-button" disabled={loading} onClick={() => void loadFiles(true, fileCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Folders" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">LARGEST FOLDERS</div><h2>Recursive indexed size ≥ {folderGiB} GiB</h2></div><span>File sizes summed once from descendants</span></div>{directoryCursor?.aggregateState === "building" && <div className="browse-freshness-note">Folder totals are being prepared in the background.</div>}{directoryCursor?.aggregateState === "stale" && <div className="browse-freshness-note">Showing no ranked folders until stale totals are rebuilt.</div>}{directories.length === 0 ? <IntelligenceEmpty text={directoryCursor?.aggregateState === "ready" ? "No folders meet this threshold in the selected index." : "Folder ranking will appear when aggregate preparation finishes."} /> : <div className="intelligence-list">{directories.map((directory) => <IntelligenceActionRow key={directory.entryId} entryId={directory.entryId} rootId={directory.rootId} rootPath={directory.rootPath} entryKind="directory" name={directory.name} path={directory.canonicalPath} detail={`${formatBytes(directory.sizeBytes)} · ${directory.descendantFileCount.toLocaleString()} files · ${directory.coverageComplete ? "Indexed coverage" : "Partial coverage"}`} onOpen={()=>openDirectory(directory.rootId,directory.canonicalPath)} />)}</div>}{directoryMore && <button className="load-more-button" disabled={loading} onClick={() => void loadDirectories(directoryCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Empty" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">EMPTY FOLDERS</div><h2>No indexed direct children</h2></div><span>Only considered empty with complete root coverage</span></div>{emptyDirectories.length === 0 ? <IntelligenceEmpty text="No currently indexed empty folders were found." /> : <div className="intelligence-list">{emptyDirectories.map((directory) => <IntelligenceActionRow key={directory.entryId} entryId={directory.entryId} rootId={directory.rootId} rootPath={directory.rootPath} entryKind="directory" name={directory.name} path={directory.canonicalPath} detail={`${directory.coverageComplete ? "Empty · complete scan" : "Possible empty · partial scan"} · ${directory.lastScanAtUnix ? new Date(directory.lastScanAtUnix * 1000).toLocaleDateString() : "Never scanned"}`} onOpen={()=>openDirectory(directory.rootId,directory.canonicalPath)} />)}</div>}{emptyMore && <button className="load-more-button" disabled={loading} onClick={() => void loadEmpty(emptyCursor, true)}>Load next 30</button>}</section>}
    {!loading && tab === "Duplicates" && <section className="intelligence-section"><div className="intelligence-section-head"><div><div className="eyebrow">EXACT DUPLICATES</div><h2>Verified byte-identical files</h2></div><div className="intelligence-actions">{duplicateStatus?.state === "running" ? <button className="quiet-button cancel-scan" disabled={busy} onClick={() => void cancelDuplicates()}>Cancel analysis</button> : <button className="primary-button" disabled={busy || roots.length === 0} onClick={() => void startDuplicates()}>{duplicateStatus && ["cancelled", "failed", "incomplete"].includes(duplicateStatus.state) ? "Resume with cached hashes" : "Analyze selected roots"}</button>}</div></div><DuplicateStatusLine status={duplicateStatus} onRefresh={() => void loadDuplicates()} />{duplicateResultStatus && <div className="intelligence-result-time">Last completed results · verified as of {duplicateResultStatus.finishedAtUnix ? new Date(duplicateResultStatus.finishedAtUnix * 1000).toLocaleString() : new Date(duplicateResultStatus.startedAtUnix * 1000).toLocaleString()}</div>}{anyStaleGroups && <div className="intelligence-notice is-warning">Some results are stale because indexed file identity or metadata changed. Rescan the selected locations and reanalyze to verify them again.</div>}{duplicateGroups.length === 0 ? <IntelligenceEmpty text={duplicateStatus?.state === "completed" ? "The completed analysis found no exact duplicate groups." : "Start an analysis to compare candidate file contents. Ordinary scans never read file bytes."} /> : <div className="duplicate-group-list">{duplicateGroups.map((group) => <article className={`duplicate-group${group.stale ? " is-stale" : ""}`} key={group.groupId}><header><strong>{formatBytes(group.sizeBytes)} each</strong><span>{group.memberCount} files · up to {formatBytes(group.savingsBytes)} potential savings{group.stale ? " · stale" : ""}</span></header>{group.members.map((member) => <div className="duplicate-member-action" key={member.entryId}><button className="duplicate-member" onClick={() => onOpenExplorer(member.rootId, parentPath(member.canonicalPath), member.canonicalPath)}><span>{member.canonicalPath}</span><b>Open →</b></button><OperationActions entryId={member.entryId} name={member.name} rootId={member.rootId} rootPath={member.rootPath} entryKind="file" onComplete={()=>void loadDuplicates()} /></div>)}{group.memberCount > group.members.length && <small>{group.memberCount - group.members.length} additional locations in this group</small>}</article>)}</div>}{duplicateMore && <button className="load-more-button" disabled={loading} onClick={() => void loadDuplicates(duplicateCursor, true)}>Load next 20 groups</button>}</section>}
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
function IntelligenceActionRow({entryId,rootId,rootPath,entryKind,name,path,detail,onOpen}:{entryId:number;rootId:number;rootPath:string;entryKind:string;name:string;path:string;detail:string;onOpen:()=>void}) {
  return <div className="intelligence-entry-row"><button className="intelligence-row" onClick={onOpen}><span className="intelligence-name"><strong>{name}</strong><small>{path}</small></span><span>{detail}</span><span className="intelligence-link">Open in Explorer →</span></button><OperationActions entryId={entryId} name={name} rootId={rootId} rootPath={rootPath} entryKind={entryKind} onComplete={()=>{}} /></div>;
}

function Activity() {
  const [items,setItems]=useState<OperationResult[]>([]); const [loading,setLoading]=useState(true); const [error,setError]=useState<string|null>(null); const [next,setNext]=useState<number|null>(null); const [hasMore,setHasMore]=useState(false); const [undoPreview,setUndoPreview]=useState<OperationPreview|null>(null); const [undoBusy,setUndoBusy]=useState(false); const [undoResult,setUndoResult]=useState<OperationResult|null>(null);
  const load=async(after:number|null=null,append=false)=>{setLoading(true);try{const page=await invoke<{results:OperationResult[];nextOperationId:number|null;hasMore:boolean}>('get_operation_history',{afterOperationId:after,limit:25});setItems(current=>append?[...current,...page.results]:page.results);setNext(page.nextOperationId);setHasMore(page.hasMore);setError(null);}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}finally{setLoading(false);}};
  useEffect(()=>{if(isTauri())void load();else{setError('Activity is available in Atlas desktop.');setLoading(false);}},[]);
  async function reviewUndo(operationId:number){setUndoBusy(true);setError(null);try{setUndoPreview(await invoke<OperationPreview>('preview_operation_undo',{operationId}));setUndoResult(null);}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}finally{setUndoBusy(false);}}
  async function confirmUndo(){if(!undoPreview)return;setUndoBusy(true);setError(null);try{const result=await invoke<OperationResult>('execute_file_operation',{planId:undoPreview.planId,previewDigest:undoPreview.previewDigest});setUndoResult(result);setUndoPreview(null);await load();}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}finally{setUndoBusy(false);}}
  async function openRecycleBin(){try{await invoke('open_windows_recycle_bin');}catch(cause){setError(cause instanceof Error?cause.message:String(cause));}}
  return <div className="page-content"><div className="eyebrow">AUDIT TRAIL</div><h1>Activity history</h1><p className="page-intro">Review file operations, per-item results, and index reconciliation status.</p>
    {error&&<div className="dashboard-error" role="alert">{error}</div>}{undoResult&&<div className={`operation-result is-${undoResult.state}`} role="status">Undo operation {undoResult.state} · index {undoResult.reconciliationState} · recovery {undoResult.recoveryState}</div>}{loading&&items.length===0?<div className="intelligence-state">Loading operation history…</div>:items.length===0?<div className="coming-panel"><div><h2>No file operations yet</h2><p>Atlas records every approved operation here, including items that need review.</p></div></div>:<div className="operation-history-list">{items.map((operation)=><article key={operation.operationId} className="operation-history-card"><header><strong>{operation.kind[0]?.toUpperCase()+operation.kind.slice(1)} · Operation {operation.operationId}</strong><span className={`operation-status is-${operation.state}`}>{operation.state.replace('_',' ')}</span></header><div className="operation-history-meta">Started {new Date(operation.startedAtUnix*1000).toLocaleString()}{operation.finishedAtUnix?` · Finished ${new Date(operation.finishedAtUnix*1000).toLocaleString()}`:''} · Index {operation.reconciliationState} · Recovery {operation.recoveryState}</div>{operation.error&&<p className="operation-error">{operation.error}</p>}{operation.kind==='delete'&&operation.items.some(item=>item.filesystemState==='succeeded')&&<p className="operation-history-meta">Windows completed the requested Recycle Bin operation and the original path is absent. Atlas cannot verify restore availability; check the Recycle Bin.</p>}<ul>{operation.items.map((item,index)=><li key={`${item.sourcePath}-${index}`}><span>{item.sourcePath}{item.destinationPath?` → ${item.destinationPath}`:''}</span><small>Filesystem {item.filesystemState} · index {item.indexState}{item.error?` · ${item.error}`:''}</small></li>)}</ul><div className="operation-history-actions">{operation.canReviewUndo&&canReviewUndo(operation.kind,operation.state,operation.reconciliationState)&&<button className="quiet-button" disabled={undoBusy} onClick={()=>void reviewUndo(operation.operationId)}>Review undo…</button>}{operation.kind==='delete'&&operation.items.some(item=>item.filesystemState==='succeeded')&&<button className="quiet-button" onClick={()=>void openRecycleBin()}>Open Windows Recycle Bin</button>}</div></article>)}</div>}
    {hasMore&&<button className="load-more-button" disabled={loading} onClick={()=>void load(next,true)}>{loading?'Loading…':'Load more activity'}</button>}
    {undoPreview&&<div className="operation-dialog-backdrop"><section className="operation-dialog" role="dialog" aria-modal="true" aria-labelledby="undo-preview-title"><div className="eyebrow">REVIEW INVERSE OPERATION</div><h2 id="undo-preview-title">Confirm {undoPreview.kind}</h2><p>Undo is a new operation. Atlas will validate each indexed identity and reject conflicts.</p><div className="operation-preview-list">{undoPreview.items.map(item=><div key={item.entryId}><span>{item.metadata.canonicalPath}</span>{item.destinationPath&&<small>→ {item.destinationPath}</small>}</div>)}</div><div className="operation-dialog-actions"><button className="quiet-button" disabled={undoBusy} onClick={()=>setUndoPreview(null)}>Cancel</button><button className="primary-button" disabled={undoBusy} onClick={()=>void confirmUndo()}>{undoBusy?'Applying…':'Approve undo'}</button></div></section></div>}
  </div>;
}

function StorageHistorySummary(){
  const [snapshots,setSnapshots]=useState<StorageSnapshot[]>([]);
  const [roots,setRoots]=useState<StorageHistoryRoot[]>([]);
  const [rootId,setRootId]=useState<number|null>(null);
  const [rootSnapshots,setRootSnapshots]=useState<StorageSnapshot[]>([]);
  const [error,setError]=useState<string|null>(null);
  const [rootLoading,setRootLoading]=useState(false);
  useEffect(()=>{
    if(!isTauri())return;
    void Promise.all([
      invoke<StorageSnapshot[]>('get_storage_history',{rootId:null,limit:30}),
      invoke<StorageHistoryRoot[]>('get_storage_history_roots',{limit:100}),
    ]).then(([aggregate,locations])=>{
      setSnapshots(aggregate);
      setRoots(locations);
      setRootId(locations[0]?.rootId??null);
    }).catch((cause)=>setError(cause instanceof Error?cause.message:String(cause)));
  },[]);
  useEffect(()=>{
    if(!isTauri()||rootId===null)return;
    let current=true;
    setRootLoading(true);
    void invoke<StorageSnapshot[]>('get_storage_history',{rootId,limit:30})
      .then((items)=>{if(current)setRootSnapshots(items);})
      .catch((cause)=>{if(current)setError(cause instanceof Error?cause.message:String(cause));})
      .finally(()=>{if(current)setRootLoading(false);});
    return()=>{current=false;};
  },[rootId]);
  const aggregateMax=Math.max(1,...snapshots.map((sample)=>sample.indexedBytes));
  const rootMax=Math.max(1,...rootSnapshots.map((sample)=>sample.indexedBytes));
  const selectedRoot=roots.find((item)=>item.rootId===rootId)??null;
  const identityNote=!selectedRoot?"":!selectedRoot.currentPath
    ?`Root #${selectedRoot.rootId} was removed from Atlas; its saved path and history are retained.`
    :selectedRoot.currentPath.toLowerCase()!==selectedRoot.snapshotPath.toLowerCase()
      ?`Current path: ${selectedRoot.currentPath}. Older snapshots use the path recorded at that time: ${selectedRoot.snapshotPath}.`
      :['unavailable','dirty','stopped'].includes(selectedRoot.monitorState??'')?`Monitoring is ${selectedRoot.monitorState} for ${selectedRoot.currentPath}. Saved samples show indexed state at their timestamps and may be stale.`
      :selectedRoot.isActive?`Selected location · Root #${selectedRoot.rootId}`:`Paused location · Root #${selectedRoot.rootId}`;
  const sourceLabel=(source:string)=>source==='monitor_reconcile'?'Watcher reconciliation':source==='startup_sample'?'Startup sample':'Full scan';
  const coverageLabel=(coverage:string)=>coverage==='complete'?'Complete':coverage==='dirty'?'Dirty · changes unresolved':coverage==='never_scanned'?'Not scanned':'Partial';
  const renderChart=(items:StorageSnapshot[],max:number,label:string)=><div className="storage-history-chart" role="img" aria-label={`${items.length} ${label} storage snapshots`}>{[...items].reverse().map((sample)=><div className={`storage-history-bar is-${sample.coverageState}`} key={sample.snapshotId} title={`${new Date(sample.sampledAtUnix*1000).toLocaleString()} · ${formatBytes(sample.indexedBytes)} · ${coverageLabel(sample.coverageState)} · ${sourceLabel(sample.source)}`}><span style={{height:`${Math.max(4, sample.indexedBytes/max*100)}%`}}/><small>{new Date(sample.sampledAtUnix*1000).toLocaleDateString()}</small></div>)}</div>;
  const renderRows=(items:StorageSnapshot[])=><div className="storage-history-records">{items.map((sample)=><div className="storage-history-record" key={sample.snapshotId}><div><strong>{new Date(sample.sampledAtUnix*1000).toLocaleString()}</strong><small>{sourceLabel(sample.source)} · {coverageLabel(sample.coverageState)}</small></div><span>{formatBytes(sample.indexedBytes)}</span><small>{sample.fileCount.toLocaleString()} files · {sample.directoryCount.toLocaleString()} folders</small></div>)}</div>;
  return <section className="storage-history" aria-label="Indexed storage history">
    <div className="section-heading"><div><h2>Storage history</h2><p>Local indexed totals from full scans and successfully reconciled watcher changes. Incomplete samples are labeled and are not authoritative.</p></div></div>
    {error&&<div className="intelligence-notice" role="alert">{error}</div>}
    <div className="storage-history-subsection"><div className="storage-history-subheading"><strong>All selected locations</strong><span>Combined history</span></div>{snapshots.length?renderChart(snapshots,aggregateMax,'aggregate'):!error&&<div className="storage-history-empty">History starts after a scan finishes.</div>}</div>
    <div className="storage-history-subsection"><div className="storage-history-subheading"><strong>Per-location history</strong><select className="root-select" aria-label="Storage history location" value={rootId??''} onChange={(event)=>setRootId(Number(event.target.value)||null)} disabled={!roots.length}>{roots.map((item)=><option key={item.rootId} value={item.rootId}>Root #{item.rootId} · {item.currentPath??item.snapshotPath}{!item.currentPath?' · removed':''}</option>)}</select></div>
      {identityNote&&<p className="storage-history-root-note">{identityNote}</p>}
      {rootLoading?<div className="storage-history-empty">Loading this location's history…</div>:rootSnapshots.length? <>{renderChart(rootSnapshots,rootMax,'location')}{renderRows(rootSnapshots)}</>:<div className="storage-history-empty">{selectedRoot?`No snapshots are available for ${selectedRoot.snapshotPath}. Run a metadata scan to begin this location's history.`:'No selected or previously indexed locations have history.'}</div>}
    </div>
  </section>;
}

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
