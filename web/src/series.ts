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
  // A server that never told its traffic is not one without traffic.
  const known = nodes.map((node) => (typeof node.readings?.slow?.[way] === "number" ? node : { ...node, readings: undefined }));
  return total(known, (r) => r.slow![way]!, () => 0);
}

/**
 * Adds up histories in slots of `slot` seconds. Each one is averaged over the slots first. A row
 * lasts until the next one, because servers can keep rows at different steps, even in one history.
 */
export function totalHistory(histories: Sample[][], pick: (sample: Sample) => number | null, slot: number): Point[] {
  const kept = histories.filter((history) => history.length > 0);
  if (kept.length === 0) return [];
  const start = (time: number) => Math.floor(time / slot) * slot;
  const spans = kept.map((history) => {
    const times = history.map((sample) => start(sample.time));
    const first = times[0]!;
    const last = times.at(-1)!;
    const second = times.find((time) => time > first) ?? first + slot;
    const before = times.findLast((time) => time < last) ?? last - slot;
    return { times, first, last, head: second - first, end: last + (last - before) };
  });
  // The servers were read at different moments. Where one has a row more, the sum would drop.
  const earliest = Math.min(...spans.map((span) => span.first));
  const latest = Math.max(...spans.map((span) => span.last)) + slot;
  const from = Math.max(...spans.filter((span) => span.first - earliest <= span.head).map((span) => span.first));
  const to = Math.min(...spans.filter((span) => latest - span.end <= 2 * slot).map((span) => span.end), latest);

  const totals = new Map<number, number | null>();
  kept.forEach((history, i) => {
    const { times, end } = spans[i]!;
    const slots = new Map<number, { sum: number; count: number }>();
    history.forEach((sample, j) => {
      const value = pick(sample);
      const next = times[j + 1] ?? end;
      for (let time = times[j]!; time < Math.max(next, times[j]! + slot); time += slot) {
        if (time < from || time >= to) continue;
        if (!totals.has(time)) totals.set(time, null);
        if (value === null) continue;
        const found = slots.get(time) ?? { sum: 0, count: 0 };
        slots.set(time, { sum: found.sum + value, count: found.count + 1 });
      }
    });
    for (const [time, { sum, count }] of slots) totals.set(time, (totals.get(time) ?? 0) + sum / count);
  });
  return [...totals].sort(([a], [b]) => a - b).map(([time, value]) => ({ time, value }));
}

/** The narrowest step among the histories. */
export function slotOf(histories: Sample[][]): number {
  let slot = Infinity;
  for (const history of histories) {
    history.slice(1).forEach((sample, i) => {
      const gap = sample.time - history[i]!.time;
      if (gap > 0) slot = Math.min(slot, gap);
    });
  }
  return Number.isFinite(slot) ? slot : 60;
}

/** The top of a scale without a natural end: 1, 2 or 5 times a power of ten, in KiB, MiB and so on. */
export function niceMax(value: number): number {
  for (let unit = 1024; ; unit *= 1024) {
    for (const step of [1, 2, 5, 10, 20, 50, 100, 200, 500]) {
      if (value <= step * unit) return step * unit;
    }
  }
}
