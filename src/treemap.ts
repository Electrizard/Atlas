export type Rect = { x: number; y: number; w: number; h: number };
export type TreemapTile<T> = { item: T; rect: Rect; compact: boolean };
export type TreemapExplorerTarget = { rootId: number; path: string; highlight?: string };

export function treemapExplorerTarget(
  rootId: number,
  directoryPath: string,
  item: { itemKind: string; canonicalPath: string | null },
): TreemapExplorerTarget {
  return {
    rootId,
    path: directoryPath,
    ...(item.itemKind === "file" && item.canonicalPath ? { highlight: item.canonicalPath } : {}),
  };
}

/** Preserve every positive-size direct entry and compact labels when its tile is short. */
export function layoutTreemapItems<T extends { sizeBytes: number }>(items: T[], width: number, height: number): TreemapTile<T>[] {
  const visible = items.filter((item) => item.sizeBytes > 0);
  const total = visible.reduce((sum, item) => sum + item.sizeBytes, 0);
  const rects = squarify(visible.map((item) => item.sizeBytes / total), 0, 0, width, height);
  return visible.flatMap((item, index) => {
    const rect = rects[index];
    return rect ? [{ item, rect, compact: rect.h < 58 }] : [];
  });
}

/** Squarified treemap rectangles for a bounded set of positive weights. */
export function squarify(weights: number[], x: number, y: number, width: number, height: number): Rect[] {
  if (width <= 0 || height <= 0 || weights.some((weight) => !Number.isFinite(weight) || weight < 0)) return [];
  const positive = weights.map((weight, index) => ({ index, area: weight * width * height })).filter((item) => item.area > 0).sort((a, b) => b.area - a.area);
  const output: Rect[] = new Array(weights.length);
  if (!positive.length) return output;
  const ratio = positive.reduce((sum, item) => sum + item.area, 0) / (width * height);
  positive.forEach((item) => { item.area /= ratio; });
  const worst = (row: typeof positive, side: number) => { if (!row.length) return Infinity; const sum = row.reduce((total, item) => total + item.area, 0); const max = Math.max(...row.map((item) => item.area)); const min = Math.min(...row.map((item) => item.area)); return Math.max((side * side * max) / (sum * sum), (sum * sum) / (side * side * min)); };
  const layout = (row: typeof positive, horizontal: boolean) => {
    const area = row.reduce((sum, item) => sum + item.area, 0);
    if (horizontal) { const h = area / width; let cx = x; for (const item of row) { const w = item.area / h; output[item.index] = { x: cx, y, w, h }; cx += w; } y += h; height -= h; }
    else { const w = area / height; let cy = y; for (const item of row) { const h = item.area / w; output[item.index] = { x, y: cy, w, h }; cy += h; } x += w; width -= w; }
  };
  let row: typeof positive = [];
  while (positive.length) { const candidate = positive[0]; const side = Math.max(1, Math.min(width, height)); if (!row.length || worst([...row, candidate], side) <= worst(row, side)) row.push(positive.shift()!); else { layout(row, width >= height); row = []; } }
  if (row.length) layout(row, width >= height);
  return output;
}
