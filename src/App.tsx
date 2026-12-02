import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { invoke } from "@tauri-apps/api/core";
import "./App.css";

type Section = "Overview" | "Explorer" | "Intelligence" | "Assistant" | "Activity" | "Settings";
type AppStatus = { appName: string; database: "ready"; schemaVersion: number };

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
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [backendError, setBackendError] = useState(false);

  useEffect(() => {
    if (!isTauri()) return;
    invoke<AppStatus>("get_app_status")
      .then(setStatus)
      .catch(() => setBackendError(true));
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
            <div className="search-shell" aria-label="Search is available after indexing is implemented">
              <Icon name="search" size={16} /><span>Global search</span><kbd>⌘ K</kbd>
            </div>
            <div className="profile-mark" aria-label="Atlas local workspace">A</div>
          </div>
        </header>

        {section === "Overview" ? <Overview status={status} onOpenSettings={() => setSection("Settings")} /> : <Placeholder section={section} />}
      </main>
    </div>
  );
}

function NavItem({ label, icon, active, onClick }: { label: Section; icon: string; active: boolean; onClick: () => void }) {
  return <button className={`nav-item${active ? " active" : ""}`} onClick={onClick} aria-current={active ? "page" : undefined}>
    <Icon name={icon} size={17} /><span>{label}</span>{label === "Assistant" && <span className="nav-local-tag">LOCAL</span>}
  </button>;
}

function Overview({ status, onOpenSettings }: { status: AppStatus | null; onOpenSettings: () => void }) {
  return <div className="page-content">
    <div className="page-heading-row">
      <div><div className="eyebrow">STORAGE OVERVIEW</div><h1>Your storage, at a glance.</h1><p className="page-intro">A clear picture of the files and folders you choose to index.</p></div>
      <div className="scan-state"><span className="scan-indicator" />{status ? "Ready for first scan" : "Index not configured"}</div>
    </div>

    <div className="welcome-panel">
      <div className="welcome-copy">
        <div className="welcome-icon"><Icon name="drive" size={19} /></div>
        <div className="eyebrow">GETTING STARTED</div>
        <h2>Choose what Atlas can see</h2>
        <p>Start with folders you know, like Downloads or Documents. Atlas only indexes locations you select, and you can change them at any time.</p>
        <button className="primary-button" onClick={onOpenSettings}>Review setup options <Icon name="arrow" size={16} /></button>
      </div>
      <div className="welcome-art" aria-hidden="true">
        <div className="orbit orbit-one" /><div className="orbit orbit-two" />
        <div className="disk-illustration"><div className="disk-light" /><div className="disk-line" /><div className="disk-foot" /></div>
        <div className="folder-chip chip-a"><span className="chip-square blue" />Documents</div>
        <div className="folder-chip chip-b"><span className="chip-square amber" />Downloads</div>
        <div className="folder-chip chip-c"><span className="chip-square violet" />Projects</div>
      </div>
    </div>

    <div className="section-heading"><div><h2>Workspace preview</h2><p>These panels will fill in as your selected locations are indexed.</p></div><span className="preview-badge">FOUNDATION</span></div>
    <div className="preview-grid">
      <section className="preview-panel treemap-panel">
        <div className="panel-heading"><div><span className="panel-kicker">SPACE DISTRIBUTION</span><h3>Storage map</h3></div><span className="panel-placeholder">No scan yet</span></div>
        <div className="empty-treemap">
          <div className="empty-tile tile-large"><span className="tile-sheen" /></div>
          <div className="empty-tile tile-medium"><span className="tile-sheen" /></div>
          <div className="empty-tile tile-small"><span className="tile-sheen" /></div>
          <div className="empty-tile tile-tiny"><span className="tile-sheen" /></div>
          <div className="empty-map-caption"><div className="map-symbol"><Icon name="drive" size={20} /></div><span>Storage map appears<br />after your first scan</span></div>
        </div>
        <div className="legend-row"><span><i className="legend-blue" />Documents</span><span><i className="legend-violet" />Media</span><span><i className="legend-amber" />Other files</span></div>
      </section>
      <section className="preview-panel locations-panel">
        <div className="panel-heading"><div><span className="panel-kicker">INDEXED LOCATIONS</span><h3>Selected folders</h3></div><span className="location-count">0</span></div>
        <div className="empty-locations"><div className="empty-folder-icon"><Icon name="folder" size={20} /></div><div><strong>No folders selected</strong><p>Choose specific locations to begin. Atlas will never scan an entire drive without your say.</p></div></div>
        <button className="text-action" onClick={onOpenSettings}><Icon name="plus" size={15} /> Set up locations</button>
      </section>
    </div>

    <div className="privacy-note"><Icon name="shield" size={16} /><span>Private by default</span><i />Your index stays on this computer. File contents are not read by default.</div>
    <footer className="page-footer"><span>{status ? `Database schema ${status.schemaVersion} · local storage ready` : "Local workspace · awaiting backend connection"}</span><span>Atlas desktop foundation</span></footer>
  </div>;
}

function Placeholder({ section }: { section: Exclude<Section, "Overview"> }) {
  const detail = sectionDetails[section];
  return <div className="page-content section-placeholder">
    <div className="eyebrow">{detail.eyebrow}</div><h1>{detail.title}</h1><p className="page-intro">{detail.description}</p>
    <section className="coming-panel"><div className="coming-mark"><Icon name="sparkles" size={19} /></div><div><div className="panel-kicker">FOUNDATION MILESTONE</div><h2>This section is being prepared</h2><p>Navigation and the visual system are in place. The feature will be implemented in its planned milestone, with its safety and privacy behavior verified before it becomes active.</p></div><span className="coming-number">01</span></section>
    <footer className="page-footer"><span>Atlas desktop foundation</span><span>Local-first workspace</span></footer>
  </div>;
}

export default App;
