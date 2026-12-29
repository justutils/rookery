/** The history of a node. No DOM here. */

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

/** Where a scale from nothing to `max` has its marks. A `round` top, from `niceMax`, has round ones. */
export function scaleTicks(max: number, round = false): number[] {
  let digits = max;
  while (round && digits >= 1024) digits /= 1024;
  while (round && digits >= 10) digits /= 10;
  const parts = round && (digits === 5 || (digits === 1 && max % 5 === 0)) ? 5 : 4;
  return Array.from({ length: parts + 1 }, (_, i) => (max * i) / parts);
}

const MOST_TIMES = 5;

export interface TimeTicks {
  unit: "time" | "day" | "month";
  times: number[];
}

/** Round moments between two times, by the clock and the calendar of who looks. */
export function timeTicks(first: number, last: number): TimeTicks {
  const collect = (from: Date, next: (date: Date) => void): number[] => {
    const times: number[] = [];
    for (const date = from; date.getTime() / 1000 <= last && times.length <= MOST_TIMES; next(date)) {
      if (date.getTime() / 1000 >= first) times.push(date.getTime() / 1000);
    }
    return times;
  };
  const start = () => new Date(first * 1000);
  const tries: [TimeTicks["unit"], () => number[]][] = [
    ...[1, 5, 10, 15, 30].map((step): [TimeTicks["unit"], () => number[]] => ["time", () => {
      const from = start();
      from.setMinutes(Math.floor(from.getMinutes() / step) * step, 0, 0);
      // Not with the clock: when it goes back an hour, it would never get past it.
      return collect(from, (date) => date.setTime(date.getTime() + step * 60_000));
    }]),
    ...[1, 2, 3, 6, 12].map((step): [TimeTicks["unit"], () => number[]] => ["time", () => {
      const from = start();
      from.setHours(Math.floor(from.getHours() / step) * step, 0, 0, 0);
      return collect(from, (date) => date.setHours(date.getHours() + step));
    }]),
    ...[1, 2, 7, 14].map((step): [TimeTicks["unit"], () => number[]] => ["day", () => {
      const from = start();
      from.setHours(0, 0, 0, 0);
      return collect(from, (date) => date.setDate(date.getDate() + step));
    }]),
  ];
  for (const [unit, make] of tries) {
    // A long span would go through thousands of minutes to find that they are too many.
    const times = make();
    if (times.length <= MOST_TIMES) return { unit, times };
  }
  for (let step = 1; ; step = step === 1 ? 3 : step * 2) {
    const from = start();
    const month = from.getFullYear() * 12 + from.getMonth();
    from.setHours(0, 0, 0, 0);
    from.setFullYear(0, Math.floor(month / step) * step, 1);
    const times = collect(from, (date) => date.setMonth(date.getMonth() + step));
    if (times.length <= MOST_TIMES) return { unit: "month", times };
  }
}
