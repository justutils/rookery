/** Where the widgets go. No DOM here. */

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

type Item = Rect & { id: string };

export const COLUMNS = 12;
const NARROWEST = 2;
const TALLEST = 12;

const between = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);

function fit(rect: Rect): Rect {
  const w = between(rect.w, NARROWEST, COLUMNS);
  return {
    w,
    h: between(rect.h, 1, TALLEST),
    x: between(rect.x, 0, COLUMNS - w),
    y: Math.max(rect.y, 0),
  };
}

function overlap(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
}

/** Lowers `item` from its row until it covers none of `placed`. */
function drop<T extends Item>(placed: T[], item: T): T {
  let y = item.y;
  for (;;) {
    const hit = placed.find((other) => overlap(other, { ...item, y }));
    if (!hit) return { ...item, y };
    y = hit.y + hit.h;
  }
}

/** Closes the empty rows. */
function rise<T extends Item>(items: T[]): T[] {
  const placed: T[] = [];
  for (const item of inOrder(items)) {
    // Only what is above can stop it, so it lands on the first row that is free all the way.
    let y = 0;
    for (const other of placed) {
      if (other.x < item.x + item.w && item.x < other.x + other.w) y = Math.max(y, other.y + other.h);
    }
    placed.push({ ...item, y });
  }
  return placed;
}

/** From top to bottom, then from left to right. */
export function inOrder<T extends Rect>(items: T[]): T[] {
  return [...items].sort((a, b) => a.y - b.y || a.x - b.x);
}

/** Gives a widget another place or size. What it covers moves down. */
export function put<T extends Item>(items: T[], id: string, rect: Rect): T[] {
  const moved = items.find((item) => item.id === id);
  if (!moved) return items;
  const placed: T[] = [{ ...moved, ...fit(rect) }];
  for (const item of inOrder(items)) {
    if (item.id !== id) placed.push(drop(placed, item));
  }
  return rise(placed);
}

export function remove<T extends Item>(items: T[], id: string): T[] {
  return rise(items.filter((item) => item.id !== id));
}

/** Adds a widget in the first place where it fits. */
export function append<T extends Item>(items: T[], item: T): T[] {
  const size = fit(item);
  for (let y = 0; ; y++) {
    for (let x = 0; x + size.w <= COLUMNS; x++) {
      const place = { ...item, ...size, x, y };
      if (!items.some((other) => overlap(other, place))) return [...items, place];
    }
  }
}

/** Exchanges two neighbours in the order of `inOrder`, which is the order on a phone. */
export function swap<T extends Item>(items: T[], first: string, second: string): T[] {
  const order = inOrder(items);
  const a = order.findIndex((item) => item.id === first);
  const b = order.findIndex((item) => item.id === second);
  if (a < 0 || b < 0) return items;
  const [one, two] = [order[a]!, order[b]!];
  order[a] = { ...two, ...fit({ ...two, x: one.x }) };
  order[b] = { ...one, ...fit({ ...one, x: two.x }) };
  const placed: T[] = [];
  let last = { x: -1, y: 0 };
  for (const item of order) {
    let next = { ...item, y: item.x > last.x ? last.y : last.y + 1 };
    next = drop(placed, next);
    placed.push(next);
    last = next;
  }
  return placed;
}
