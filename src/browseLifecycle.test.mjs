import test from "node:test";
import assert from "node:assert/strict";
import {
  browseScopeKey,
  browseInvalidationAffectsPath,
  browsePathsOverlap,
  canReuseBrowseResult,
  isLatestBrowseResponse,
  shouldPollAggregate,
  shouldRetainCachedBrowseResult,
} from "./browseLifecycle.ts";

test("watcher invalidations are scoped to overlapping folders in the same selected root", () => {
  const event = { rootId: 4, scopePath: "C:\\Data\\Course", state: "refreshed" };
  assert.equal(browseInvalidationAffectsPath(4, "C:\\Data\\Course\\Week1", event), true);
  assert.equal(browseInvalidationAffectsPath(4, "C:\\Data\\Other", event), false);
  assert.equal(browseInvalidationAffectsPath(5, "C:\\Data\\Course", event), false);
  assert.equal(browseInvalidationAffectsPath(4, "C:\\Data\\Other", { ...event, scopePath: null }), true);
  assert.equal(browsePathsOverlap("C:/Data/Unit", "c:\\data\\unit\\child"), true);
});

test("same directory refresh keeps the current cached scope", () => {
  const cached = browseScopeKey(4, "C:\\Data", null, null, "");
  const refresh = browseScopeKey(4, "c:/data", null, null, "");
  assert.equal(canReuseBrowseResult(cached, refresh), true);
});

test("a late response from an earlier directory or root cannot replace the current view", () => {
  const oldScope = browseScopeKey(4, "C:\\Data\\A", null, null, "");
  const newScope = browseScopeKey(4, "C:\\Data\\B", null, null, "");
  assert.equal(isLatestBrowseResponse(1, 2, oldScope, newScope), false);

  const otherRoot = browseScopeKey(5, "C:\\Data\\B", null, null, "");
  assert.equal(isLatestBrowseResponse(2, 2, newScope, otherRoot), false);
});

test("persistent stale aggregates do not cause a polling refresh loop", () => {
  assert.equal(shouldPollAggregate("stale"), false);
  assert.equal(shouldPollAggregate("ready"), false);
  assert.equal(shouldPollAggregate("building"), true);
});

test("a building response preserves same-scope cached data but never leaks it across navigation", () => {
  const current = browseScopeKey(4, "C:\\Data", null, null, "");
  const other = browseScopeKey(4, "C:\\Data\\Next", null, null, "");
  assert.equal(shouldRetainCachedBrowseResult(current, current, "building"), true);
  assert.equal(shouldRetainCachedBrowseResult(current, current, "ready"), false);
  assert.equal(shouldRetainCachedBrowseResult(current, other, "building"), false);
  assert.equal(shouldRetainCachedBrowseResult(null, current, "building"), false);
});
