/** The history of a server. No DOM here. */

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

/** The top of a scale without a natural end: 1, 2 or 5 times a power of ten, in KiB, MiB and so on. */
export function niceMax(value: number): number {
  for (let unit = 1024; ; unit *= 1024) {
    for (const step of [1, 2, 5, 10, 20, 50, 100, 200, 500]) {
      if (value <= step * unit) return step * unit;
    }
  }
}
