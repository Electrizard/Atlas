import assert from "node:assert/strict";
import test from "node:test";
import { layoutTreemapItems, squarify, treemapExplorerTarget, treemapItemSizeLabel } from "./treemap.ts";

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

test("exact root fixture renders all three entries and keeps tiny-file sizes accessible", () => {
  const items = [
    { key: "assets", name: "assets", itemKind: "directory", sizeBytes: 1_048_576 },
    { key: "pack.mcmeta", name: "pack.mcmeta", itemKind: "file", sizeBytes: 14 },
    { key: "pack.png", name: "pack.png", itemKind: "file", sizeBytes: 131_072 },
  ];
  const tiles = layoutTreemapItems(items, 1000, 360);
  const metadataTile = tiles.find(({ item }) => item.name === "pack.mcmeta");
  assert.ok(metadataTile, "the tiny direct file should receive a visible tile");
  assert.ok(metadataTile.rect.w > 0 && metadataTile.rect.h > 0);
  assert.equal(metadataTile.item.sizeBytes, 14);
  assert.equal(metadataTile.compact, true, "short tiles use the accessible size tooltip");
  assert.deepEqual(tiles.map(({ item }) => item.name), ["assets", "pack.mcmeta", "pack.png"]);
  assert.deepEqual(tiles.map(({ item }) => item.sizeBytes), [1_048_576, 14, 131_072]);
  const imageTile = tiles.find(({ item }) => item.name === "pack.png");
  assert.ok(imageTile);
  assert.equal(imageTile.compact, false, "pack.png has enough room for its inline size label");
  assert.equal(treemapItemSizeLabel(imageTile.item.name, "128.0 KB"), "pack.png, 128.0 KB");
  assert.equal(treemapItemSizeLabel(metadataTile.item.name, "14 B"), "pack.mcmeta, 14 B");
});

test("zero-byte direct entries still receive a discoverable tile", () => {
  const tiles = layoutTreemapItems([{ name: "empty.mcmeta", sizeBytes: 0 }], 1000, 360);
  assert.equal(tiles.length, 1);
  assert.ok(tiles[0].rect.w > 0 && tiles[0].rect.h > 0);
  assert.equal(treemapItemSizeLabel("empty.mcmeta", "0 B"), "empty.mcmeta, 0 B");
});

test("directory tiles drill down while file tiles open Explorer with that file selected", () => {
  assert.deepEqual(
    treemapExplorerTarget(7, "C:\\packs", { itemKind: "directory", name: "assets", canonicalPath: null }),
    { rootId: 7, path: "C:\\packs\\assets", action: "drill" },
  );
  assert.deepEqual(
    treemapExplorerTarget(7, "C:\\packs", { itemKind: "file", name: "pack.png", canonicalPath: "C:\\packs\\pack.png" }),
    { rootId: 7, path: "C:\\packs", action: "select", highlight: "C:\\packs\\pack.png" },
  );
  assert.deepEqual(
    treemapExplorerTarget(7, "C:\\packs", { itemKind: "other", name: "More entries", canonicalPath: null }),
    { rootId: 7, path: "C:\\packs", action: "select" },
  );
});
