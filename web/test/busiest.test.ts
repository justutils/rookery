import assert from "node:assert/strict";
import { test } from "node:test";

import { busiest } from "../src/busiest.ts";
import type { Row } from "../src/guest-state.ts";

function row(vmid: number, cpu: number, status: object = {}, node: object = {}): Row {
  return {
    node: { node: { id: 1, name: "node-a" }, view: { state: "online" }, ...node },
    guest: { identity: String(vmid), state: "running", status: { vmid, name: `guest-${vmid}`, running: true, template: false, cpu, memory_used: 100 - vmid, memory_total: 100, ...status } },
  } as unknown as Row;
}
const ids = (rows: Row[]) => rows.map(({ guest }) => guest.status.vmid);

test("the busiest comes first", () => {
  const rows = [row(11, 0.1), row(12, 0.9), row(13, 0.5)];
  assert.deepEqual(ids(busiest(rows, "cpu")), [12, 13, 11]);
  assert.deepEqual(ids(busiest(rows, "memory")), [11, 12, 13]);
});

test("the same use keeps the order of the names", () => {
  const rows = [row(13, 0.5), row(11, 0.5), row(12, 0.5)];
  assert.deepEqual(ids(busiest(rows, "cpu")), [11, 12, 13]);
  assert.deepEqual(ids(busiest([...rows].reverse(), "cpu")), [11, 12, 13]);
});

test("only what works now is there", () => {
  const off = { view: { state: "off" } };
  const rows = [row(11, 0.1), row(12, 0.9, { running: false }), row(13, 0.9, { template: true }), row(14, 0.9, {}, off)];
  assert.deepEqual(ids(busiest(rows, "cpu")), [11]);
});

test("ten are enough", () => {
  const rows = Array.from({ length: 30 }, (_, i) => row(i + 1, i / 100));
  assert.deepEqual(ids(busiest(rows, "cpu")), [30, 29, 28, 27, 26, 25, 24, 23, 22, 21]);
});

test("a guest without a size of its memory uses none of it", () => {
  const rows = [row(11, 0, { memory_total: 0 }), row(12, 0)];
  assert.deepEqual(ids(busiest(rows, "memory")), [12, 11]);
});
