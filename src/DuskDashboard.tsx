import { useEffect, useId, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";

type Sample = {
  snapshotId: number;
  sampledAtUnix: number;
  indexedBytes: number;
  coverageState: string;
};

type FileRow = {
  entryId: number;
  rootId: number;
  name: string;
  rootPath: string;
  canonicalPath: string;
  extension: string | null;
  modifiedAtNs: number | null;
  sizeBytes: number | null;
};

type Bytes = (bytes: number) => string;
const categories = [
  { label: "Videos", color: "#79b4ff", extensions: "mp4 mov mkv avi webm wmv" },
  { label: "Archives", color: "#ecac76", extensions: "zip 7z rar gz tar bz2" },
  { label: "Audio", color: "#638fc6", extensions: "mp3 wav flac aac m4a ogg" },
  { label: "Images", color: "#b4d9ff", extensions: "png jpg jpeg gif bmp svg webp tif tiff" },
  { label: "Documents", color: "#d3bfa9", extensions: "pdf doc docx txt rtf md xls xlsx ppt pptx csv" },
  { label: "Other", color: "#919fb2", extensions: "" },
];

function category(file: FileRow) {
  const ext = file.extension?.toLowerCase();
  return categories.find(group => ext && group.extensions.split(" ").includes(ext)) ?? categories[5];
}

const contours = Array.from({ length: 30 }, (_, i) => {
  let d = "";
  for (let x = 0; x <= 250; x += 2) {
    const y = 97 + i * 3.7 - 54 * Math.exp(-(((x - 188 + i * 2) / 51) ** 2))
      - 28 * Math.exp(-(((x - 20 - i * 1.4) / 45) ** 2)) + 6 * Math.sin(x / 21 + i / 5) + 3 * Math.sin(x / 10 - i / 7);
    d += (x ? "L" : "M") + x + " " + y.toFixed(1);
  }
  return <path key={i} d={d} stroke={i % 7 ? "#6599d4" : "#dda573"} opacity={i % 7 ? .35 : .46} />;
});

export function Terrain() {
  return <div className="dusk-terrain" aria-hidden="true">
    <svg viewBox="0 0 250 185" fill="none" strokeWidth=".85">{contours}</svg>
  </div>;
}

function History({ samples, format }: { samples: Sample[]; format: Bytes }) {
  const [days, setDays] = useState(7);
  const [cursor, setCursor] = useState<number | null>(null);
  const gradient = useId();
  const start = Date.now() / 1000 - days * 86400;
  const points = samples.filter(item => item.sampledAtUnix >= start).reverse();
  const last = points.length - 1;
  const selected = Math.max(0, Math.min(cursor ?? last, last));
  const item = points[selected];
  const values = points.map(p => p.indexedBytes);
  const bottom = Math.min(...values);
  const range = Math.max(1, Math.max(...values) - bottom);
  const x = (i: number) => last > 0 ? i / last * 100 : 50;
  const y = (i: number) => range === 1 ? 50 : 88 - 74 * (values[i] - bottom) / range;
  const path = points.map((_, i) => (i ? "L" : "M") + x(i) + " " + y(i)).join(" ");
  const description = item && new Date(item.sampledAtUnix * 1000).toLocaleString();
  const incomplete = points.some(p => p.coverageState !== "complete");
  return <section className="dusk-card dusk-history">
    <div className="dusk-head"><h2>Storage history</h2>
      <div className="dusk-period">{[7, 30, 180].map(d =>
        <button key={d} aria-pressed={d === days} onClick={() => { setDays(d); setCursor(null); }}>{d === 180 ? "6m" : d + "d"}</button>)}</div>
    </div>
    {!item ? <p className="dusk-empty">{samples.length ? "No samples in this period." : "History starts after a scan finishes."}</p> :
      <><div className="dusk-plot" role="slider" tabIndex={0} aria-label="Storage snapshots" aria-valuemin={0} aria-valuemax={last}
        aria-valuenow={selected} aria-valuetext={description + " · " + format(item.indexedBytes) + " · " + item.coverageState}
        onPointerMove={event => {
          const bounds = event.currentTarget.getBoundingClientRect();
          setCursor(Math.round((event.clientX - bounds.left) / bounds.width * last));
        }}
        onKeyDown={event => {
          const positions: Record<string, number> = { ArrowLeft: selected - 1, ArrowRight: selected + 1, Home: 0, End: last };
          if (event.key in positions) { event.preventDefault(); setCursor(positions[event.key]); }
        }}>
        <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
          <defs><linearGradient id={gradient} x2="0" y2="1"><stop stopColor="#589ffb" stopOpacity=".4"/><stop offset="1" stopColor="#498ff7" stopOpacity=".02"/></linearGradient></defs>
          {[14, 38, 62, 86].map(height => <path key={height} d={`M0 ${height}H100`} stroke="#ffffff20" strokeDasharray="3 6" vectorEffect="non-scaling-stroke"/>)}
          {last > 0 && <><path d={path + " L100 100H0Z"} fill={`url(#${gradient})`}/>
            <path d={path} fill="none" stroke="#84bcff" strokeWidth={2.3} vectorEffect="non-scaling-stroke"/></>}
        </svg>
        <div className="dusk-cursor" style={{ left: x(selected) + "%" }}><b style={{ top: y(selected) + "%" }}/></div>
        <div className="dusk-readout" style={{ left: Math.min(100, Math.max(0,x(selected))) + "%", transform: `translateX(-${x(selected)}%)` }}>
          {format(item.indexedBytes)}<small>{description} · {item.coverageState}</small>
        </div>
      </div>
      <div className="dusk-caption">{points.length} of the latest 30 samples{incomplete ? " · Includes incomplete coverage" : ""}</div></>}
  </section>;
}

function Breakdown({ files, format, choose }: { files: FileRow[]; format: Bytes; choose: (name: string) => void }) {
  const [hover, setHover] = useState("");
  const total = files.reduce((sum, file) => sum + (file.sizeBytes ?? 0), 0);
  const parts = categories.map(group => ({
    ...group, bytes: files.reduce((sum, file) => sum + (category(file) === group ? file.sizeBytes ?? 0 : 0), 0),
  })).filter(group => group.bytes > 0).sort((a, b) => b.bytes - a.bytes);
  const current = parts.find(part => part.label === hover);
  let offset = 0;
  return <section className="dusk-card dusk-breakdown">
    <div className="dusk-head"><h2>Recent files by size</h2></div>
    <div className="dusk-mix" onMouseLeave={() => setHover("")}>
      <div className="dusk-dial">
        <svg viewBox="0 0 220 220" fill="none" aria-hidden="true">
          <circle cx="110" cy="110" r="86" stroke="#2b3544" strokeWidth="22"/>
          {parts.map(part => {
            const start = offset;
            const share = part.bytes / total * 100;
            offset += share;
            return <circle key={part.label} cx="110" cy="110" r="86" pathLength="100" strokeWidth="22"
              stroke={part.color} strokeDasharray={`${share - Math.min(.65, share / 5)} 100`}
              transform={`rotate(${start * 3.6 - 90} 110 110)`} opacity={current && current !== part ? .35 : 1}
              onMouseEnter={() => setHover(part.label)} onClick={() => choose(part.label)} />;
          })}
          {Array.from({ length: 100 }, (_, i) => <path key={i} stroke="#a1bce0" strokeOpacity=".4" d={`M110 4v${i % 5 ? 2 : 5}`} transform={`rotate(${i * 3.6} 110 110)`}/>)}
        </svg>
        <div><strong>{format(current?.bytes ?? total)}</strong>{current?.label ?? files.length + " files"}</div>
      </div>
      <div className="dusk-key">{parts.length ? parts.map(part =>
        <button key={part.label} onFocus={() => setHover(part.label)} onBlur={() => setHover("")} onMouseEnter={() => setHover(part.label)} onClick={() => choose(part.label)}>
          <i style={{ background: part.color }}/>{part.label}<b>{part.bytes / total < .01 ? "<1" : Math.round(part.bytes / total * 100)}%</b>
        </button>) : "No measurable files"}</div>
    </div>
  </section>;
}

type Props = {
  revision: object | null;
  format: Bytes;
  explore: (file: FileRow) => void;
  actions: (file: FileRow) => ReactNode;
  search: () => void;
  settings: () => void;
  hasRoots: boolean;
};

export function DuskDashboard({ revision, format, explore, actions, search, settings, hasRoots }: Props) {
  const [files, setFiles] = useState<FileRow[]>([]);
  const [history, setHistory] = useState<Sample[]>([]);
  const [error, setError] = useState("");
  const [filter, setFilter] = useState("");
  const [limit, setLimit] = useState(6);
  useEffect(() => {
    if (!revision) return;
    let active = true;
    void Promise.all([
      invoke<Sample[]>("get_storage_history", { rootId: null, limit: 30 }),
      invoke<{ results: FileRow[] }>("search_entries", { kind: "file", sort: "recently_modified", limit: 30 }),
    ]).then(([samples, page]) => {
      if (active) { setFiles(page.results); setHistory(samples); setError(""); }
    }).catch(cause => {
      if (active) { setError(String(cause)); setFiles([]); setHistory([]); }
    });
    return () => { active = false; };
  }, [revision]);
  const visible = files.filter(f => !filter || category(f).label === filter);
  const choose = (name: string) => { setFilter(name); setLimit(6); };
  return <>
    {error && <div role="alert" className="dashboard-error">{error}</div>}
    <div className="dusk-graphs">
      <History samples={history} format={format}/>
      <Breakdown files={files} format={format} choose={choose}/>
    </div>
    <section className="dusk-card dusk-files">
      <div className="dusk-head"><h2>Recent files</h2>
        <select value={filter} onChange={event => choose(event.target.value)} aria-label="Filter recent files">
          <option value="">All types</option>{categories.map(group => <option key={group.label}>{group.label}</option>)}
        </select><button className="quiet-button" onClick={search}>Search all →</button>
      </div>
      {!visible.length ? <div className="dusk-empty">{filter ? "No recent files of this type." : !hasRoots ? "Choose a folder to start your local index." : "No indexed files yet."}
        {!filter && <button className="primary-button" onClick={settings}>{hasRoots ? "Manage scans" : "Choose folders"}</button>}</div> :
        <table><thead><tr><th>Name</th><th>Location</th><th>Type</th><th>Size</th><th>Modified ↓</th><th>Actions</th></tr></thead>
          <tbody>{visible.slice(0, limit).map(f => <tr key={f.rootId + ":" + f.entryId}>
            <td><button title={f.canonicalPath} onClick={() => explore(f)}>
              <svg width="22" height="27" viewBox="0 0 24 29" style={{ color: category(f).color }} aria-hidden="true">
                <path d="M4 1H15L22 8V25Q22 28 19 28H4Q1 28 1 25V4Q1 1 4 1" fill="currentColor" fillOpacity=".14" stroke="currentColor"/>
                <path d="M15 1V8H22M6 15H17M6 20H14" stroke="currentColor" fill="none"/>
              </svg><span>{f.name}</span></button></td>
            <td title={f.rootPath}>{f.rootPath.split(/[\\/]/).filter(Boolean).pop()}</td>
            <td>{f.extension?.toUpperCase() || "File"}</td><td>{f.sizeBytes === null ? "—" : format(f.sizeBytes)}</td>
            <td title={f.modifiedAtNs ? new Date(f.modifiedAtNs / 1e6).toLocaleString() : undefined}>{f.modifiedAtNs ? new Date(f.modifiedAtNs / 1e6).toLocaleDateString() : "—"}</td>
            <td>{actions(f)}</td>
          </tr>)}</tbody>
        </table>}
      {visible.length > limit && <button className="quiet-button" onClick={() => setLimit(30)}>Show all {visible.length} recent files</button>}
    </section>
  </>;
}
