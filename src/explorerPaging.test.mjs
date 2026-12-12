import test from "node:test";
import assert from "node:assert/strict";
import { EXPLORER_PAGE_CACHE_LIMIT, explorerFolderTarget, invalidateExplorerPagesForScope, invalidateExplorerRootPages, joinInFlightRequest, nextExplorerCursor, popExplorerCursor, readExplorerPageCache, writeExplorerPageCache } from "./explorerPaging.ts";

test("Explorer shares identical in-flight requests and allows a fresh request after completion", async () => {
  const requests = new Map();
  let starts = 0;
  let resolve;
  const start = () => { starts++; return new Promise((done) => { resolve = done; }); };
  const first = joinInFlightRequest(requests, "7:c:\\data", start);
  const duplicate = joinInFlightRequest(requests, "7:c:\\data", start);
  assert.equal(first, duplicate);
  assert.equal(starts, 1);
  resolve({ results: [] });
  assert.deepEqual(await first, { results: [] });
  assert.equal(requests.size, 0);
  const next = joinInFlightRequest(requests, "7:c:\\data", async () => { starts++; return { results: ["fresh"] }; });
  assert.deepEqual(await next, { results: ["fresh"] });
  assert.equal(starts, 2);
});

test("Explorer folder activation targets its indexed subdirectory without changing roots", () => {
  assert.deepEqual(explorerFolderTarget(7, "directory", "C:\\Data\\Course"), {
    rootId: 7,
    path: "C:\\Data\\Course",
  });
  assert.equal(explorerFolderTarget(7, "file", "C:\\Data\\Course\\notes.txt"), null);
  assert.equal(explorerFolderTarget(null, "directory", "C:\\Data\\Course"), null);
});

test("Explorer exposes a continuation only when the backend supplies a valid next cursor", () => {
  assert.deepEqual(nextExplorerCursor({ hasMore: true, nextName: "entry-100", nextEntryId: 100 }), { name: "entry-100", id: 100 });
  assert.equal(nextExplorerCursor({ hasMore: false, nextName: "entry-100", nextEntryId: 100 }), null);
  assert.equal(nextExplorerCursor({ hasMore: true, nextName: null, nextEntryId: 100 }), null);
  assert.equal(nextExplorerCursor({ hasMore: true, nextName: "entry-100", nextEntryId: null }), null);
});

test("Explorer previous-page stack returns to the first page and then empties", () => {
  const firstCursor = null;
  const secondCursor = { name: "entry-100", id: 100 };
  const stack = [firstCursor, secondCursor];
  const second = popExplorerCursor(stack);
  assert.deepEqual(second, { cursor: secondCursor, remaining: [firstCursor] });
  const first = popExplorerCursor(second.remaining);
  assert.deepEqual(first, { cursor: null, remaining: [] });
  assert.equal(popExplorerCursor(first.remaining), null);
});

test("Explorer reuses recently visited directory pages and keeps the cache bounded", () => {
  const cache = new Map();
  writeExplorerPageCache(cache, "7:c:\\data", { rootId: 7, page: { results: ["cached row"] } });
  assert.deepEqual(readExplorerPageCache(cache, "7:c:\\data"), { rootId: 7, page: { results: ["cached row"] } });

  for (let index = 0; index < EXPLORER_PAGE_CACHE_LIMIT + 4; index++) {
    writeExplorerPageCache(cache, `8:c:\\folder-${index}`, { rootId: 8, page: { results: [] } });
  }
  assert.equal(cache.size, EXPLORER_PAGE_CACHE_LIMIT);
  assert.equal(readExplorerPageCache(cache, "7:c:\\data"), null);
});

test("Explorer scan invalidation removes only cached pages for the affected root", () => {
  const cache = new Map();
  writeExplorerPageCache(cache, "7:c:\\data", { rootId: 7, page: { results: ["old"] } });
  writeExplorerPageCache(cache, "8:d:\\data", { rootId: 8, page: { results: ["keep"] } });
  invalidateExplorerRootPages(cache, 7);
  assert.equal(readExplorerPageCache(cache, "7:c:\\data"), null);
  assert.deepEqual(readExplorerPageCache(cache, "8:d:\\data"), { rootId: 8, page: { results: ["keep"] } });
});

test("watcher invalidation removes affected folder pages and ancestors while preserving unrelated cache entries", () => {
  const cache = new Map();
  writeExplorerPageCache(cache, "root", { rootId: 7, directoryPath: "C:\\Data", page: { results: ["parent"] } });
  writeExplorerPageCache(cache, "changed", { rootId: 7, directoryPath: "C:\\Data\\Course", page: { results: ["changed"] } });
  writeExplorerPageCache(cache, "descendant", { rootId: 7, directoryPath: "C:\\Data\\Course\\Week1", page: { results: ["descendant"] } });
  writeExplorerPageCache(cache, "other", { rootId: 7, directoryPath: "C:\\Data\\Other", page: { results: ["other"] } });
  writeExplorerPageCache(cache, "other-root", { rootId: 8, directoryPath: "C:\\Data\\Course", page: { results: ["other root"] } });
  invalidateExplorerPagesForScope(cache, 7, "c:/data/course");
  assert.equal(readExplorerPageCache(cache, "root"), null);
  assert.equal(readExplorerPageCache(cache, "changed"), null);
  assert.equal(readExplorerPageCache(cache, "descendant"), null);
  assert.notEqual(readExplorerPageCache(cache, "other"), null);
  assert.notEqual(readExplorerPageCache(cache, "other-root"), null);
});
