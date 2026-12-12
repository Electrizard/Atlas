export type AggregateState = "ready" | "stale" | "building";

export type BrowseInvalidation = {
  rootId: number;
  scopePath: string | null;
  state: "refreshed" | "dirty";
};

export function browsePathsOverlap(first: string, second: string): boolean {
  const normalize = (value: string) => value.replace(/\//g, "\\").replace(/[\\]+$/, "").toLocaleLowerCase();
  const a = normalize(first);
  const b = normalize(second);
  return a === b || a.startsWith(`${b}\\`) || b.startsWith(`${a}\\`);
}

export function browseInvalidationAffectsPath(
  currentRootId: number | null,
  currentPath: string,
  invalidation: BrowseInvalidation,
): boolean {
  return currentRootId === invalidation.rootId
    && (invalidation.scopePath === null || browsePathsOverlap(currentPath, invalidation.scopePath));
}

export function browseScopeKey(
  rootId: number | null,
  directoryPath: string,
  cursorName: string | null,
  cursorId: number | null,
  extension: string,
): string {
  return JSON.stringify([
    rootId,
    directoryPath.toLowerCase().replace(/\//g, "\\"),
    cursorName?.toLocaleLowerCase() ?? null,
    cursorId,
    extension.toLocaleLowerCase(),
  ]);
}

export function isLatestBrowseResponse(
  requestId: number,
  latestRequestId: number,
  responseScope: string,
  currentScope: string,
): boolean {
  return requestId === latestRequestId && responseScope === currentScope;
}

export function canReuseBrowseResult(
  cachedScope: string | null,
  requestedScope: string,
): boolean {
  return cachedScope === requestedScope;
}

export function shouldRetainCachedBrowseResult(
  cachedScope: string | null,
  requestedScope: string,
  incomingState: AggregateState,
): boolean {
  return cachedScope === requestedScope && incomingState === "building";
}

export function shouldPollAggregate(state: AggregateState | null | undefined): boolean {
  // Stale means cached values still correspond to the last indexed state. It may remain stale
  // until the user starts a reconciliation scan. Only an active builder can become ready on its own.
  return state === "building";
}
