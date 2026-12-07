const UNITS: Record<"MiB" | "GiB", number> = {
  MiB: 1024 ** 2,
  GiB: 1024 ** 3,
};

export function sizeThresholdBytes(value: number, unit: "MiB" | "GiB", fallback: number): number {
  const normalized = Number.isFinite(value) ? Math.min(100_000, Math.max(0, value)) : fallback;
  return Math.floor(normalized * UNITS[unit]);
}

export function olderFileCutoffNs(nowMs: number, months: number): number {
  const safeMonths = Number.isFinite(months) ? Math.min(240, Math.max(1, Math.floor(months))) : 12;
  const cutoffMs = Math.floor(Math.max(0, nowMs - safeMonths * 30.4375 * 86_400_000));
  return cutoffMs * 1_000_000;
}
