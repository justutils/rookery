/** Sums over the servers. No DOM here. */

import type { Readings } from "./types.ts";

/** One row of the history that Proxmox keeps. */
export interface Sample {
  time: number;
  cpu: number | null;
  cores: number | null;
  memory_used: number | null;
  memory_total: number | null;
  /** Bytes per second. */
  net_in: number | null;
  net_out: number | null;
}

export interface Point {
  time: number;
  /** Null breaks the line. */
  value: number | null;
}

export interface NodeReadings {
  online: boolean;
  readings: Readings | undefined;
}

export interface Total {
  value: number;
  max: number;
  /** How many servers are in the sum, out of how many. */
  on: number;
  all: number;
}

function total(nodes: NodeReadings[], value: (r: Readings) => number, max: (r: Readings) => number): Total {
  const sum = { value: 0, max: 0, on: 0, all: nodes.length };
  for (const { online, readings } of nodes) {
    if (!online || !readings) continue;
    sum.value += value(readings);
    sum.max += max(readings);
    sum.on++;
  }
  return sum;
}

/** In busy cores, so a server with more cores counts more. */
export function totalCpu(nodes: NodeReadings[]): Total {
  return total(nodes, (r) => r.cpu * r.cores, (r) => r.cores);
}

export function totalMemory(nodes: NodeReadings[]): Total {
  return total(nodes, (r) => r.memory_used, (r) => r.memory_total);
}

export function totalNetwork(nodes: NodeReadings[], way: "net_in" | "net_out"): Total {
  return total(nodes, (r) => r.slow?.[way] ?? 0, () => 0);
}

/**
 * Adds up histories. Each one is averaged over slots of `slot` seconds first,
 * because servers can keep rows at different steps.
 */
export function totalHistory(histories: Sample[][], pick: (sample: Sample) => number | null, slot: number): Point[] {
  const totals = new Map<number, number | null>();
  for (const history of histories) {
    const slots = new Map<number, { sum: number; count: number }>();
    for (const sample of history) {
      const time = Math.floor(sample.time / slot) * slot;
      if (!totals.has(time)) totals.set(time, null);
      const value = pick(sample);
      if (value === null) continue;
      const found = slots.get(time) ?? { sum: 0, count: 0 };
      slots.set(time, { sum: found.sum + value, count: found.count + 1 });
    }
    for (const [time, { sum, count }] of slots) totals.set(time, (totals.get(time) ?? 0) + sum / count);
  }
  return [...totals].sort(([a], [b]) => a - b).map(([time, value]) => ({ time, value }));
}

/** The widest step among the histories, so that no slot is empty only for being narrow. */
export function slotOf(histories: Sample[][]): number {
  const steps = histories.map((history) => {
    const gaps = history.slice(1).map((sample, i) => sample.time - history[i]!.time);
    return Math.min(...gaps.filter((gap) => gap > 0));
  });
  return Math.max(60, ...steps.filter(Number.isFinite));
}

/** The top of a scale without a natural end: 1, 2 or 5 times a power of ten, in KiB, MiB and so on. */
export function niceMax(value: number): number {
  for (let unit = 1024; ; unit *= 1024) {
    for (const step of [1, 2, 5, 10, 20, 50, 100, 200, 500]) {
      if (value <= step * unit) return step * unit;
    }
  }
}
