import assert from "node:assert/strict";
import test from "node:test";
import { squarify, treemapExplorerTarget } from "./treemap.ts";

test("treemap areas conserve the canvas and follow their input weights", () => {
  const weights = [50, 30, 15, 5];
  const rects = squarify(weights, 0, 0, 1000, 360);
  assert.equal(rects.length, weights.length);
  const areas = rects.map(({ w, h }) => w * h);
  const totalArea = areas.reduce((sum, area) => sum + area, 0);
  assert.ok(Math.abs(totalArea - 360_000) < 0.01);
  for (let index = 0; index < weights.length; index += 1) {
    assert.ok(Math.abs(areas[index] / totalArea - weights[index] / 100) < 1e-10);
  }
  for (const rect of rects) {
    assert.ok(rect.x >= 0 && rect.y >= 0 && rect.w > 0 && rect.h > 0);
    assert.ok(rect.x + rect.w <= 1000.001 && rect.y + rect.h <= 360.001);
  }
});

test("zero weight entries reserve no tile and invalid geometry is rejected", () => {
  const rects = squarify([1, 0, 3], 0, 0, 200, 100);
  assert.equal(rects[1], undefined);
  assert.equal(rects.length, 3);
  assert.deepEqual(squarify([1], 0, 0, 0, 100), []);
  assert.deepEqual(squarify([NaN], 0, 0, 100, 100), []);
});

test("a direct file tile opens its containing folder with that exact file selected", () => {
  assert.deepEqual(
    treemapExplorerTarget(7, "C:\\packs", { itemKind: "file", canonicalPath: "C:\\packs\\pack.png" }),
    { rootId: 7, path: "C:\\packs", highlight: "C:\\packs\\pack.png" },
  );
  assert.deepEqual(
    treemapExplorerTarget(7, "C:\\packs", { itemKind: "other", canonicalPath: null }),
    { rootId: 7, path: "C:\\packs" },
  );
});
