import assert from "node:assert/strict";
import { test } from "node:test";

import { bytes, percent } from "../src/i18n.ts";
import { niceMax, type NodeReadings, type Sample, totalCpu, slotOf, totalHistory, totalMemory, totalNetwork } from "../src/series.ts";
import type { Readings } from "../src/types.ts";

function node(online: boolean, values: Partial<Readings>): NodeReadings {
  return {
    online,
    readings: {
      at: 0, cpu: 0, cores: 1, memory_used: 0, memory_total: 1, root_used: 0, root_total: 1, slow: null,
      ...values,
    },
  };
}

const sample = (time: number, cpu: number | null): Sample => ({
  time, cpu, cores: 1, memory_used: null, memory_total: null, net_in: null, net_out: null,
});

test("total cpu is weighted by cores", () => {
  const total = totalCpu([node(true, { cpu: 0.5, cores: 4 }), node(true, { cpu: 0.1, cores: 12 })]);
  assert.ok(Math.abs(total.value / total.max - 0.2) < 1e-9);
  assert.equal(total.max, 16);
});

test("total leaves out stopped nodes", () => {
  const nodes = [
    node(true, { memory_used: 3, memory_total: 8 }),
    node(false, { memory_used: 5, memory_total: 16 }),
  ];
  assert.deepEqual(totalMemory(nodes), { value: 3, max: 8, on: 1, all: 2 });
});

test("total waits for the first values of a node", () => {
  assert.deepEqual(totalMemory([{ online: true, readings: undefined }]), { value: 0, max: 0, on: 0, all: 1 });
});

test("network total leaves out servers without values", () => {
  const slow = { storages_at: null, guests_at: null, storages: null, guests: null };
  const nodes = [
    node(true, { slow: { ...slow, net_at: 0, net_in: 5, net_out: 2 } }),
    node(true, { slow: { ...slow, net_at: null, net_in: null, net_out: null } }),
    node(true, { slow: null }),
  ];
  assert.deepEqual(totalNetwork(nodes, "net_in"), { value: 5, max: 0, on: 1, all: 3 });
});

test("history total keeps gaps", () => {
  const one = [sample(0, 1), sample(60, null), sample(120, null)];
  const two = [sample(0, 2), sample(60, 4), sample(120, null)];
  assert.deepEqual(totalHistory([one, two], (row) => row.cpu, 60), [
    { time: 0, value: 3 }, { time: 60, value: 4 }, { time: 120, value: null },
  ]);
});

test("history total aligns steps", () => {
  const minutes = Array.from({ length: 60 }, (_, i) => sample(i * 60, i < 30 ? 1 : 3));
  const halves = [sample(0, 10), sample(1800, 20)];
  assert.deepEqual(totalHistory([minutes, halves], (row) => row.cpu, 1800), [
    { time: 0, value: 11 }, { time: 1800, value: 23 },
  ]);
});

/** The total of servers that always use 100 must be flat. */
function flat(histories: Sample[][]): void {
  const total = totalHistory(histories, (row) => row.cpu, slotOf(histories));
  assert.ok(total.length > 20, `${total.length} slots`);
  for (const { time, value } of total) assert.equal(value, histories.length * 100, `at ${time}`);
}

const every = (step: number, from: number, to: number) => {
  const rows: Sample[] = [];
  for (let time = from; time < to; time += step) rows.push(sample(time, 100));
  return rows;
};

test("history total is flat when a server changed its step", () => {
  const day = 86_400;
  const upgraded = [...every(8 * day, 0, 240 * day), ...every(2 * day, 240 * day, 360 * day)];
  flat([every(2 * day, 0, 360 * day), upgraded]);
  flat([every(2 * day, 0, 360 * day), every(8 * day, 0, 360 * day)]);
});

test("history total does not drop where one server has a row more", () => {
  flat([every(60, 0, 3600), every(60, 60, 3660)]);
  flat([every(60, 0, 3600), every(60, 0, 3540)]);
});

test("the top of a free scale is a round number", () => {
  assert.equal(niceMax(0), 1024);
  assert.equal(niceMax(1500), 2048);
  assert.equal(niceMax(5000), 5120);
  assert.equal(niceMax(900 * 1024 * 1024), 1024 ** 3);
});

test("sizes use the units of Proxmox", () => {
  assert.equal(bytes(0, "en"), "0 B");
  assert.equal(bytes(1536, "it"), "1,5 KiB");
  assert.equal(bytes(32 * 1024 ** 3, "en"), "32 GiB");
  assert.equal(bytes(1023.9 * 1024, "en"), "1 MiB");
  assert.equal(percent(0.126, "en"), "13%");
});
