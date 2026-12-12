import test from "node:test";
import assert from "node:assert/strict";
import { mergeScanProgress, scanProgressIsStalled } from "./scanProgress.ts";

const status = (overrides = {}) => ({
  scanId: 10, rootId: 2, scanKind: "full", state: "running", phase: "enumerating",
  progressUpdatedAtUnix: 100, directoriesDiscovered: 20, directoriesVisited: 18,
  filesVisited: 80, entriesSkipped: 1, accessErrors: 1, entriesAdded: 3,
  entriesModified: 4, entriesUnchanged: 90, entriesMoved: 0, entriesMissing: 0,
  ...overrides,
});

test("scan status rejects late progress from an earlier scan ID", () => {
  const current = { 2: status({ scanId: 11, filesVisited: 50 }) };
  const merged = mergeScanProgress(current, status({ scanId: 10, filesVisited: 500 }));
  assert.equal(merged, current);
  assert.equal(merged[2].scanId, 11);
});

test("same-scan counters never regress and terminal cancellation ignores late running events", () => {
  const current = { 2: status({ state: "cancelled", filesVisited: 120, entriesModified: 12, progressUpdatedAtUnix: 105 }) };
  const merged = mergeScanProgress(current, status({ state: "running", filesVisited: 90, entriesModified: 8, progressUpdatedAtUnix: 106 }));
  assert.equal(merged[2].state, "cancelled");
  assert.equal(merged[2].filesVisited, 120);
  assert.equal(merged[2].entriesModified, 12);
});

test("stalled state is based on the last persisted progress time", () => {
  assert.equal(scanProgressIsStalled(status({ progressUpdatedAtUnix: 100 }), 114), false);
  assert.equal(scanProgressIsStalled(status({ progressUpdatedAtUnix: 100 }), 115), true);
  assert.equal(scanProgressIsStalled(status({ state: "cancelling", progressUpdatedAtUnix: 1 }), 100), false);
});
