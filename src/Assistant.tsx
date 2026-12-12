import { useEffect, useState, type FormEvent } from "react";
import type { ReactNode } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { clampContextTokens, conversationHistory, parentDirectory, proposalSuggestions, type AiSettings, type AiStatus, type AssistantResponse, type AssistantToolResult, type AssistantTurn } from "./assistantModel";

type Props = { onOpenExplorer: (rootId: number, path: string, highlight?: string) => void; renderAction?: (entryId: number, name: string, rootId: number, rootPath: string, entryKind?: string) => ReactNode };
const sizeLabel = (value: unknown) => typeof value === "number" ? formatBytes(value) : "Size unknown";
function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes; let unit = -1;
  do { value /= 1024; unit++; } while (value >= 1024 && unit < units.length - 1);
  return `${value.toFixed(1)} ${units[unit]}`;
}

export default function Assistant({ onOpenExplorer, renderAction }: Props) {
  const [status, setStatus] = useState<AiStatus | null>(null);
  const [settings, setSettings] = useState<AiSettings>({ model: "qwen3.5:4b", contextTokens: 8192 });
  const [turns, setTurns] = useState<AssistantTurn[]>([]);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [notice, setNotice] = useState("");

  const refresh = async () => {
    if (!isTauri()) { setStatus({ available: false, model: settings.model, contextTokens: settings.contextTokens, installedModels: [], error: "Open Atlas as a desktop app to connect to local Ollama." }); return; }
    try {
      const [aiStatus, saved] = await Promise.all([invoke<AiStatus>("get_ai_status"), invoke<AiSettings>("get_ai_settings")]);
      setStatus(aiStatus); setSettings(saved);
    } catch { setStatus({ available: false, model: settings.model, contextTokens: settings.contextTokens, installedModels: [], error: "Atlas could not check local Ollama. Restart the desktop app and try again." }); }
  };
  useEffect(() => { void refresh(); }, []);

  const send = async (event: FormEvent) => {
    event.preventDefault();
    const message = draft.trim();
    if (!message || busy) return;
    const history = conversationHistory(turns);
    setDraft(""); setNotice(""); setTurns((current) => [...current, { role: "user", text: message }]); setBusy(true);
    try {
      const response = await invoke<AssistantResponse>("ask_atlas", { request: { message, history } });
      setTurns((current) => [...current, { role: "assistant", text: response.answer, results: response.results }]);
    } catch (error) {
      setTurns((current) => [...current, { role: "assistant", text: String(error), error: true }]);
    } finally { setBusy(false); }
  };

  const cancel = async () => { try { await invoke("cancel_atlas_request"); } catch { /* request will settle with its original error */ } };
  const saveSettings = async () => {
    try {
      const saved = await invoke<AiSettings>("save_ai_settings", { settings: { ...settings, contextTokens: clampContextTokens(settings.contextTokens) } });
      setSettings(saved); setNotice("Local assistant settings saved."); await refresh();
    } catch (error) { setNotice(String(error)); }
  };

  return <div className="page-content assistant-page">
    <div className="eyebrow">LOCAL AI</div>
    <div className="page-heading-row assistant-heading"><div><h1>Ask Atlas</h1><p className="page-intro">Search and understand your indexed locations with a local assistant.</p></div>
      <div className={`assistant-status${status?.available ? " is-ready" : ""}`}><span className="status-dot" />{status?.available ? `${status.model} · local` : status?.error ?? "Checking local Ollama…"}<button className="assistant-check" onClick={() => void refresh()}>Check</button></div>
    </div>
    <div className="assistant-toolbar"><span>Atlas uses metadata from selected locations. Exact duplicate checks may read candidate bytes locally for hashing; file contents are never sent to Ollama.</span><button className="quiet-button" onClick={() => setSettingsOpen((open) => !open)}>{settingsOpen ? "Close settings" : "Model settings"}</button></div>
    {status?.available && status.error && <div className="assistant-notice" role="status">{status.error}</div>}
    {settingsOpen && <section className="assistant-settings">
      <label>Ollama model<input value={settings.model} onChange={(event) => setSettings({ ...settings, model: event.target.value })} maxLength={120} /></label>
      <label>Context budget<select value={settings.contextTokens} onChange={(event) => setSettings({ ...settings, contextTokens: Number(event.target.value) })}>{[4096, 8192, 12288, 16384].map((tokens) => <option value={tokens} key={tokens}>{tokens.toLocaleString()} tokens</option>)}</select></label>
      <span>Starts at 8,192 tokens. Atlas limits prompt context and results; Ollama's advertised maximum is not used by default.</span>
      <button className="quiet-button" onClick={() => void saveSettings()}>Save settings</button>
    </section>}
    {notice && <div className="assistant-notice">{notice}</div>}
    <section className="assistant-workspace" aria-label="Atlas assistant">
      <div className="assistant-thread" aria-live="polite">
        {turns.length === 0 && <div className="assistant-welcome"><div className="assistant-mark">A</div><h2>What would you like to find?</h2><p>Ask about indexed files, likely projects, or where storage is used. Atlas will show the index coverage behind its answer.</p><div className="assistant-examples"><button onClick={() => setDraft("Find my largest PDF files")}>Find my largest PDF files</button><button onClick={() => setDraft("Identify the programming projects in my indexed folders")}>Identify programming projects</button><button onClick={() => setDraft("Explain how storage is distributed in my indexed locations")}>Explain indexed storage</button></div></div>}
        {turns.map((turn, index) => <article className={`assistant-turn ${turn.role}${turn.error ? " is-error" : ""}`} key={index}><div className="assistant-turn-label">{turn.role === "user" ? "YOU" : "ATLAS"}</div><p>{turn.text}</p>{turn.results?.map((result, resultIndex) => <AssistantResult key={`${index}-${resultIndex}`} result={result} onOpenExplorer={onOpenExplorer} renderAction={renderAction} />)}</article>)}
        {busy && <div className="assistant-working"><span className="status-dot" />Searching indexed data and asking the local model…</div>}
      </div>
      <form className="assistant-composer" onSubmit={(event) => void send(event)}>
        <textarea aria-label="Ask Atlas" value={draft} onChange={(event) => setDraft(event.target.value)} maxLength={2000} placeholder="Ask about your indexed files…" onKeyDown={(event) => { if (event.key === "Enter" && !event.shiftKey) { event.preventDefault(); event.currentTarget.form?.requestSubmit(); } }} />
        <div><span>Enter to send · Shift+Enter for a new line</span>{busy ? <button className="quiet-button" type="button" onClick={() => void cancel()}>Stop</button> : <button className="primary-button" type="submit" disabled={!draft.trim() || !status?.available}>Ask Atlas <span>→</span></button>}</div>
      </form>
    </section>
    <div className="privacy-note"><span>LOCAL PROCESSING</span><i />Requests go to Ollama on this PC. Filesystem tools are restricted to Atlas's active selected locations.</div>
  </div>;
}

function AssistantResult({ result, onOpenExplorer, renderAction }: { result: AssistantToolResult; onOpenExplorer: Props["onOpenExplorer"]; renderAction?: Props["renderAction"] }) {
  const data = result.data;
  if (typeof data.error === "string") return <section className="assistant-result assistant-result-error"><header><strong>{result.tool} could not complete</strong></header><p>{data.error}</p></section>;
  if (result.tool === "search_index") {
    const rows = Array.isArray(data.results) ? data.results as Record<string, unknown>[] : [];
    const coverage = Array.isArray(data.coverage) ? data.coverage as Record<string, unknown>[] : [];
    return <section className="assistant-result"><header><strong>Indexed search</strong><span>{rows.length} results · {coverage.filter((item) => item.coverageComplete === true).length}/{coverage.length} roots complete</span></header>
      {coverage.map((root, index) => <small className="assistant-coverage" key={index}>{String(root.canonicalPath)} · {root.coverageComplete ? "complete scan" : root.lastScanState ? `${String(root.lastScanState)} / partial coverage` : "not scanned"}</small>)}
      {rows.slice(0, 12).map((row, index) => <div className="assistant-result-action-row" key={String(row.entryId ?? index)}><button className="assistant-result-row" onClick={() => typeof row.rootId === "number" && typeof row.canonicalPath === "string" && onOpenExplorer(row.rootId, parentDirectory(row.canonicalPath), row.canonicalPath)}><span><b>{String(row.name)}</b><small>{String(row.canonicalPath)}</small></span><em>{sizeLabel(row.sizeBytes)}</em><span className="assistant-open">Open →</span></button>{typeof row.entryId === "number" && typeof row.rootId === "number" && typeof row.rootPath === "string" && renderAction?.(row.entryId, String(row.name), row.rootId, row.rootPath, String(row.entryKind ?? row.kind ?? "file"))}</div>)}
      {rows.length === 0 && <p className="assistant-result-empty">No matching indexed metadata. Content search is not available.</p>}
    </section>;
  }
  if (result.tool === "storage_summary") {
    const dirs = Array.isArray(data.largestDirectories) ? data.largestDirectories as Record<string, unknown>[] : [];
    return <section className="assistant-result"><header><strong>Indexed storage snapshot</strong><span>{String(data.fileCount ?? 0)} files · {String(data.directoryCount ?? 0)} folders · {sizeLabel(data.indexedBytes)}</span></header><p className="assistant-result-note">{String(data.meaning)}</p>{(Array.isArray(data.coverage) ? data.coverage as Record<string, unknown>[] : []).map((root, index) => <small className="assistant-coverage" key={index}>{String(root.canonicalPath)} · {root.coverageComplete ? "complete" : root.lastScanState ? `${String(root.lastScanState)} / partial` : "not scanned"}</small>)}{dirs.slice(0, 10).map((directory, index) => <div className="assistant-result-action-row" key={index}><div className="assistant-result-row is-static"><span><b>{String(directory.name)}</b><small>{String(directory.canonicalPath)}</small></span><em>{sizeLabel(directory.sizeBytes)}</em></div>{typeof directory.entryId === "number" && typeof directory.rootId === "number" && typeof directory.rootPath === "string" && renderAction?.(directory.entryId,String(directory.name),directory.rootId,directory.rootPath,"directory")}</div>)}</section>;
  }
  if (result.tool === "identify_projects") {
    const candidates = Array.isArray(data.candidates) ? data.candidates as Record<string, unknown>[] : [];
    return <section className="assistant-result"><header><strong>Project evidence</strong><span>Indexed marker and source metadata · heuristic</span></header>{candidates.slice(0, 12).map((candidate, index) => <div className="assistant-result-action-row" key={index}><button className="assistant-result-row" onClick={() => typeof candidate.rootId === "number" && typeof candidate.directoryPath === "string" && onOpenExplorer(candidate.rootId, candidate.directoryPath)}><span><b>{String(candidate.projectName)}</b><small>{String(candidate.directoryPath)} · {Array.isArray(candidate.markers) && candidate.markers.length ? `Markers: ${(candidate.markers as string[]).join(", ")}` : "Source files only"} · {String(candidate.sourceFileCount)} source files</small></span><em>{String(candidate.confidence)}</em></button>{typeof candidate.directoryEntryId === "number" && typeof candidate.rootId === "number" && typeof candidate.rootPath === "string" && renderAction?.(candidate.directoryEntryId,String(candidate.projectName),candidate.rootId,candidate.rootPath,"directory")}</div>)}{candidates.length === 0 && <p className="assistant-result-empty">No likely project markers or source groups were found in the current index.</p>}<p className="assistant-result-note">{String(data.method)}{data.truncated ? " · More candidates exist than this bounded result shows." : ""}</p>{(Array.isArray(data.coverage) ? data.coverage as Record<string, unknown>[] : []).map((root,index)=><small className="assistant-coverage" key={index}>{String(root.canonicalPath)} · {root.coverageComplete ? "complete scan" : root.lastScanState ? `${String(root.lastScanState)} / partial` : "not scanned"}</small>)}</section>;
  }
  if (result.tool === "inspect_directory") {
    const entries = Array.isArray(data.entries) ? data.entries as Record<string, unknown>[] : [];
    return <section className="assistant-result"><header><strong>Indexed directory</strong><span>{entries.length} direct children{data.truncated ? " · page capped" : ""} · {data.coverageComplete ? "complete scan" : "coverage may be partial"}</span></header>{entries.map((entry,index)=><div className="assistant-result-action-row" key={String(entry.entryId ?? index)}><button className="assistant-result-row" onClick={() => typeof data.rootId === "number" && typeof entry.path === "string" && onOpenExplorer(data.rootId,parentDirectory(entry.path),entry.path)}><span><b>{String(entry.name)}</b><small>{String(entry.path)}</small></span><em>{String(entry.kind)} · {sizeLabel(entry.sizeBytes)}</em></button>{typeof entry.entryId === "number" && typeof data.rootId === "number" && typeof data.rootPath === "string" && renderAction?.(entry.entryId,String(entry.name),data.rootId,data.rootPath,String(entry.kind))}</div>)}</section>;
  }
  if (result.tool === "find_exact_duplicates") {
    const groups = Array.isArray(data.groups) ? data.groups as Record<string, unknown>[] : [];
    const potential = Array.isArray(data.potentialDuplicates) ? data.potentialDuplicates as Record<string,unknown>[] : [];
    return <section className="assistant-result"><header><strong>Duplicate investigation · {String(data.state ?? "unknown")}</strong><span>{data.available ? `${String(data.totalGroups)} confirmed groups` : "No confirmed result"}</span></header><p className="assistant-result-note">{String(data.note ?? data.message)}</p>{groups.map((group,index)=><div className="assistant-duplicate" key={index}><div><b>{String(group.memberCount)} byte-identical files · {sizeLabel(group.sizeBytes)} each</b><small>Potential savings {sizeLabel(group.potentialSavingsBytes)}</small></div>{(Array.isArray(group.members) ? group.members as Record<string,unknown>[] : []).map((member,memberIndex)=><div className="assistant-result-action-row" key={memberIndex}><button className="assistant-coverage assistant-duplicate-path" onClick={() => typeof member.rootId === "number" && typeof member.path === "string" && onOpenExplorer(member.rootId,parentDirectory(member.path),member.path)}>{String(member.path)} · Open in Explorer →</button>{typeof member.entryId === "number" && typeof member.rootId === "number" && typeof member.rootPath === "string" && renderAction?.(member.entryId,String(member.name ?? member.path),member.rootId,member.rootPath,"file")}</div>)}</div>)}{potential.length>0 && <div className="assistant-potential-duplicates"><strong>Potential matches by filename only</strong>{potential.slice(0,10).map((candidate,index)=><div className="assistant-duplicate" key={index}><b>{String(candidate.name)} · {String(candidate.count)} files</b><small>{sizeLabel(candidate.minimumSizeBytes)}–{sizeLabel(candidate.maximumSizeBytes)} · Not verified identical or unnecessary</small>{(Array.isArray(candidate.members)?candidate.members as Record<string,unknown>[]:[]).map((member,memberIndex)=><div className="assistant-result-action-row" key={memberIndex}><button className="assistant-coverage assistant-duplicate-path" onClick={() => typeof member.rootId === "number" && typeof member.path === "string" && onOpenExplorer(member.rootId,parentDirectory(member.path),member.path)}>{String(member.path)} · Open in Explorer →</button>{typeof member.entryId === "number" && typeof member.rootId === "number" && typeof member.rootPath === "string" && renderAction?.(member.entryId,String(candidate.name),member.rootId,member.rootPath,"file")}</div>)}</div>)}</div>}</section>;
  }
  if (result.tool === "propose_organization") return <OrganizationProposal data={data} renderAction={renderAction} />;
  if (result.tool === "get_entry_metadata") return <section className="assistant-result"><header><strong>Indexed entry</strong><span>{String(data.kind)}</span></header><div className="assistant-result-action-row"><div className="assistant-metadata"><b>{String(data.name)}</b><span>{String(data.path)}</span><span>{sizeLabel(data.sizeBytes)} · {data.coverageComplete ? "complete scan coverage" : "coverage may be partial"}</span></div>{typeof data.entryId === "number" && typeof data.rootId === "number" && typeof data.rootPath === "string" && renderAction?.(data.entryId,String(data.name),data.rootId,data.rootPath,String(data.kind))}</div></section>;
  return null;
}

function OrganizationProposal({ data, renderAction }: { data: Record<string, unknown>; renderAction?: Props["renderAction"] }) {
  const suggestions = proposalSuggestions(data);
  const [excluded, setExcluded] = useState<number[]>([]);
  const [destinations, setDestinations] = useState<Record<number, string>>({});
  return <section className="assistant-result assistant-proposal"><header><strong>Organization proposal · read only</strong><span>{suggestions.length} suggestions{data.truncated ? " · list capped" : ""}</span></header><p className="assistant-result-note">{String(data.notice)} Review or edit suggestions below. These controls only change this view; no folders or files are changed.</p>
    {suggestions.map((item, index) => {
      const id = Number(item.entryId); const destination = destinations[id] ?? String(item.destinationPath);
      return <div className={`proposal-row${excluded.includes(id) ? " is-excluded" : ""}`} key={`${id}-${index}`}>
        <label className="proposal-include"><input type="checkbox" checked={!excluded.includes(id)} onChange={() => setExcluded((items) => items.includes(id) ? items.filter((itemId) => itemId !== id) : [...items, id])} /><span className="proposal-path"><b>{String(item.sourcePath)}</b><small>{String(item.reason)}</small></span></label>
        <label className="proposal-destination">Suggestion<input value={destination} onChange={(event) => setDestinations((current) => ({ ...current, [id]: event.target.value }))} /></label>
        <small>{sizeLabel(item.sizeBytes)} · {String(item.destinationConflict)}</small>{typeof item.entryId === "number" && typeof data.rootId === "number" && typeof data.rootPath === "string" && renderAction?.(item.entryId,String(item.sourcePath).split(/[\\/]/).pop() ?? "Indexed item",data.rootId,data.rootPath,"file")}
      </div>;
    })}
    <footer className="proposal-footer"><span>{suggestions.length - excluded.length} included for review · {excluded.length} excluded</span><b>Suggestions only · no execute action</b></footer>
  </section>;
}

