export type ExplorerCursor = { name: string; id: number };

export const EXPLORER_PAGE_CACHE_LIMIT = 32;

export function joinInFlightRequest<T>(requests: Map<string, Promise<T>>, key: string, start: () => Promise<T>): Promise<T> {
  const existing = requests.get(key);
  if (existing) return existing;
  const request = start().finally(() => {
    if (requests.get(key) === request) requests.delete(key);
  });
  requests.set(key, request);
  return request;
}

export type ExplorerPageCacheEntry<T> = { rootId: number; directoryPath: string; page: T };

export function readExplorerPageCache<T>(cache: Map<string, ExplorerPageCacheEntry<T>>, scope: string): ExplorerPageCacheEntry<T> | null {
  const entry = cache.get(scope);
  if (!entry) return null;
  cache.delete(scope);
  cache.set(scope, entry);
  return entry;
}

export function writeExplorerPageCache<T>(cache: Map<string, ExplorerPageCacheEntry<T>>, scope: string, entry: ExplorerPageCacheEntry<T>, limit = EXPLORER_PAGE_CACHE_LIMIT): void {
  cache.delete(scope);
  cache.set(scope, entry);
  while (cache.size > Math.max(1, limit)) cache.delete(cache.keys().next().value!);
}

export function invalidateExplorerRootPages<T>(cache: Map<string, ExplorerPageCacheEntry<T>>, rootId: number): void {
  for (const [scope, entry] of cache) if (entry.rootId === rootId) cache.delete(scope);
}

export function invalidateExplorerPagesForScope<T>(
  cache: Map<string, ExplorerPageCacheEntry<T>>,
  rootId: number,
  scopePath: string | null,
): void {
  const normalize = (value: string) => value.replace(/\//g, "\\").replace(/[\\]+$/, "").toLocaleLowerCase();
  const overlaps = (first: string, second: string) => {
    const a = normalize(first);
    const b = normalize(second);
    return a === b || a.startsWith(`${b}\\`) || b.startsWith(`${a}\\`);
  };
  for (const [scope, entry] of cache) {
    if (entry.rootId === rootId && (scopePath === null || overlaps(entry.directoryPath, scopePath))) cache.delete(scope);
  }
}

export function explorerFolderTarget(
  rootId: number | null,
  entryKind: "file" | "directory",
  canonicalPath: string,
): { rootId: number; path: string } | null {
  if (entryKind !== "directory" || !Number.isSafeInteger(rootId) || rootId === null || rootId <= 0 || !canonicalPath) {
    return null;
  }
  return { rootId, path: canonicalPath };
}

export type ExplorerPageCursor = {
  nextName: string | null;
  nextEntryId: number | null;
  hasMore: boolean;
};

export function nextExplorerCursor(page: ExplorerPageCursor | null): ExplorerCursor | null {
  if (!page?.hasMore || !page.nextName || !Number.isSafeInteger(page.nextEntryId) || page.nextEntryId === null || page.nextEntryId <= 0) {
    return null;
  }
  return { name: page.nextName, id: page.nextEntryId };
}

export function popExplorerCursor(stack: (ExplorerCursor | null)[]): {
  cursor: ExplorerCursor | null;
  remaining: (ExplorerCursor | null)[];
} | null {
  if (stack.length === 0) return null;
  return { cursor: stack[stack.length - 1], remaining: stack.slice(0, -1) };
}
