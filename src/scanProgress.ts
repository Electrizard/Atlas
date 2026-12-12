export type ScanProgressState = {
  scanId: number;
  rootId: number;
  scanKind: string;
  state: string;
  phase?: unknown;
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
  [key: string]: unknown;
};

const terminalStates = new Set(["completed", "partial", "cancelled", "failed"]);
const counters = [
  "directoriesDiscovered", "directoriesVisited", "filesVisited", "entriesSkipped",
  "accessErrors", "entriesAdded", "entriesModified", "entriesUnchanged", "entriesMoved", "entriesMissing",
] as const;

export function mergeScanProgress<T extends ScanProgressState>(
  current: Record<number, T | null>,
  incoming: T,
): Record<number, T | null> {
  const existing = current[incoming.rootId];
  if (!existing || incoming.scanId > existing.scanId) return { ...current, [incoming.rootId]: incoming };
  if (incoming.scanId < existing.scanId) return current;

  const incomingIsStaleState = (terminalStates.has(existing.state) && !terminalStates.has(incoming.state))
    || (existing.state === "cancelling" && incoming.state === "running");
  const preferredProgress = incoming.progressUpdatedAtUnix >= existing.progressUpdatedAtUnix ? incoming : existing;
  const merged = { ...existing, ...incoming } as T;
  for (const key of counters) {
    merged[key] = Math.max(existing[key] ?? 0, incoming[key] ?? 0) as T[typeof key];
  }
  merged.state = incomingIsStaleState ? existing.state : incoming.state;
  merged.phase = preferredProgress.phase;
  merged.progressUpdatedAtUnix = Math.max(existing.progressUpdatedAtUnix, incoming.progressUpdatedAtUnix);
  return { ...current, [incoming.rootId]: merged };
}

export function mergeScanProgressBatch<T extends ScanProgressState>(
  current: Record<number, T | null>,
  incoming: T[],
): Record<number, T | null> {
  return incoming.reduce((state, item) => mergeScanProgress(state, item), current);
}

export function scanProgressIsStalled(
  scan: Pick<ScanProgressState, "state" | "progressUpdatedAtUnix">,
  nowUnix: number,
  thresholdSeconds = 15,
): boolean {
  return scan.state === "running" && nowUnix - scan.progressUpdatedAtUnix >= thresholdSeconds;
}
