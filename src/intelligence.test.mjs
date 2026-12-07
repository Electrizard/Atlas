import test from "node:test";
import assert from "node:assert/strict";
import { olderFileCutoffNs, sizeThresholdBytes } from "./intelligence.ts";

test("Intelligence size thresholds use binary units and bounded inputs", () => {
  assert.equal(sizeThresholdBytes(1, "GiB", 1), 1024 ** 3);
  assert.equal(sizeThresholdBytes(100, "MiB", 100), 100 * 1024 ** 2);
  assert.equal(sizeThresholdBytes(-5, "MiB", 100), 0);
  assert.equal(sizeThresholdBytes(Number.NaN, "GiB", 1), 1024 ** 3);
});

test("older-file cutoff is whole-millisecond, adjustable, and safely bounded", () => {
  const now = 1_800_000_000_000;
  const oneMonth = olderFileCutoffNs(now, 1);
  assert.ok(Number.isInteger(oneMonth));
  assert.ok(oneMonth < now * 1_000_000);
  assert.equal(olderFileCutoffNs(now, Number.NaN), olderFileCutoffNs(now, 12));
  assert.equal(olderFileCutoffNs(now, 999), olderFileCutoffNs(now, 240));
});
