import assert from "node:assert/strict";
import { test } from "node:test";

import { append, COLUMNS, inOrder, put, type Rect, remove, swap } from "../src/grid.ts";

type Item = Rect & { id: string };

const item = (id: string, x: number, y: number, w: number, h: number): Item => ({ id, x, y, w, h });
const at = (items: Item[], id: string) => {
  const { x, y, w, h } = items.find((found) => found.id === id)!;
  return [x, y, w, h];
};
const ids = (items: Item[]) => inOrder(items).map(({ id }) => id).join("");

/** The same numbers at every run. */
function random(seed: number): (below: number) => number {
  let state = seed;
  return (below) => {
    state = (state * 48271) % 2147483647;
    return state % below;
  };
}

function checkValid(items: Item[]): void {
  const cells = new Set<string>();
  for (const { x, y, w, h } of items) {
    assert.ok(x >= 0 && y >= 0 && w >= 2 && h >= 1 && x + w <= COLUMNS && h <= 12);
    for (let i = x; i < x + w; i++) {
      for (let j = y; j < y + h; j++) {
        assert.ok(!cells.has(`${i},${j}`), "overlap");
        cells.add(`${i},${j}`);
      }
    }
  }
}

function manyItems(next: (below: number) => number): Item[] {
  let items: Item[] = [];
  for (let i = 0; i < 20; i++) {
    items = append(items, item(`w${i}`, 0, 0, 2 + next(11), 1 + next(5)));
  }
  return items;
}

test("put moves the others down", () => {
  const items = [item("a", 0, 0, 6, 2), item("b", 6, 0, 6, 2)];
  const moved = put(items, "b", { x: 0, y: 0, w: 6, h: 2 });
  assert.deepEqual(at(moved, "b"), [0, 0, 6, 2]);
  assert.deepEqual(at(moved, "a"), [0, 2, 6, 2]);
  assert.deepEqual(at(items, "b"), [6, 0, 6, 2], "the original stays");
});

test("put never overlaps", () => {
  const next = random(7);
  let items = manyItems(next);
  checkValid(items);
  for (let i = 0; i < 500; i++) {
    const rect = { x: next(14), y: next(30), w: next(14), h: next(14) };
    items = put(items, `w${next(20)}`, rect);
    assert.equal(items.length, 20);
    checkValid(items);
  }
});

test("put stays inside", () => {
  const items = [item("a", 0, 0, 4, 2)];
  assert.deepEqual(at(put(items, "a", { x: 11, y: 0, w: 4, h: 2 }), "a"), [8, 0, 4, 2]);
  assert.deepEqual(at(put(items, "a", { x: -3, y: -1, w: 40, h: 0 }), "a"), [0, 0, 12, 1]);
});

test("a widget can pass below another", () => {
  const items = [item("a", 0, 0, 12, 2), item("b", 0, 2, 12, 2)];
  assert.equal(ids(put(items, "a", { x: 0, y: 1, w: 12, h: 2 })), "ab");
  assert.equal(ids(put(items, "a", { x: 0, y: 4, w: 12, h: 2 })), "ba");
});

test("empty rows close", () => {
  const items = [item("a", 0, 0, 12, 2), item("b", 0, 2, 6, 2), item("c", 6, 4, 6, 2)];
  const left = remove(items, "a");
  assert.deepEqual(at(left, "b"), [0, 0, 6, 2]);
  assert.deepEqual(at(left, "c"), [6, 0, 6, 2]);
});

test("append uses the first free place", () => {
  const items = [item("a", 0, 0, 4, 2), item("b", 8, 0, 4, 2)];
  assert.deepEqual(at(append(items, item("c", 0, 0, 4, 2)), "c"), [4, 0, 4, 2]);
  assert.deepEqual(at(append(items, item("c", 0, 0, 6, 2)), "c"), [0, 2, 6, 2]);
});

test("phone order is top to bottom", () => {
  assert.equal(ids([item("c", 0, 2, 4, 2), item("b", 4, 0, 4, 2), item("a", 0, 0, 4, 2)]), "abc");
});

test("swap exchanges two neighbours and nothing else", () => {
  const next = random(3);
  let items = manyItems(next);
  for (let i = 0; i < 300; i++) {
    const before = inOrder(items).map(({ id }) => id);
    const index = next(19);
    const wanted = [...before];
    [wanted[index], wanted[index + 1]] = [wanted[index + 1]!, wanted[index]!];
    items = swap(items, before[index]!, before[index + 1]!);
    checkValid(items);
    assert.deepEqual(inOrder(items).map(({ id }) => id), wanted);
  }
});
