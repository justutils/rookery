import assert from "node:assert/strict";
import { test } from "node:test";

import { disksOf, summaryOf } from "../src/summary.ts";
import type { GuestUpdates, GuestView, NodeGuests, NodeView, Readings, Storage, UpdateSummary } from "../src/types.ts";

const node = (id: number, state = "online") =>
  ({ node: { id, name: `node-${"ab"[id - 1]}` }, view: { state } }) as NodeView;
const guests = (...states: string[]) =>
  ({ at: 1, guests: states.map((state) => ({ state, status: { template: state === "template" } }) as unknown as GuestView) }) as NodeGuests;
const storage = (name: string, used: number, total = 100) => ({ name, used, total }) as Storage;
const readings = (root: number, storages: Storage[] | null = null) =>
  ({ root_used: root, root_total: 50, slow: storages && { storages } }) as unknown as Readings;
const updates = (node_id: number, count: number) => ({ node_id, count }) as UpdateSummary;

const base = { nodes: [node(1), node(2, "off")], guests: new Map(), readings: new Map(), updates: [], guestUpdates: [] };
const texts = (part: object) => summaryOf({ ...base, ...part }).map(({ text }) => text);

test("nodes and guests are counted, without templates", () => {
  assert.deepEqual(texts({}), ["1 of 2 nodes on"]);
  assert.deepEqual(texts({ nodes: [node(1)] }), ["1 of 1 node on"]);
  const known = new Map([[1, guests("running", "stopped", "template")], [2, guests("unknown")]]);
  assert.deepEqual(texts({ guests: known }), ["1 of 2 nodes on", "1 of 3 running"]);
});

test("a list that never came is not an empty one", () => {
  assert.deepEqual(texts({ guests: new Map([[1, { at: null, guests: [] }]]) }), ["1 of 2 nodes on"]);
});

test("a disk that is almost full is named with its node", () => {
  const known = new Map([[1, readings(45)], [2, readings(1, [storage("local", 89), storage("tank", 90)])]]);
  assert.deepEqual(texts({ readings: known }), ["1 of 2 nodes on", "System disk of node-a at 90%", "tank of node-b at 90%"]);
});

test("the disk of the system is not counted twice", () => {
  assert.deepEqual(disksOf(readings(45, [storage("local", 45, 50)])).map(({ name }) => name), ["local"]);
  assert.deepEqual(disksOf(readings(45)).map(({ name }) => name), [null]);
  assert.deepEqual(disksOf(undefined), []);
});

test("alarms and updates come only when there are some", () => {
  assert.deepEqual(texts({ updates: [updates(1, 0)] }), ["1 of 2 nodes on"]);
  assert.deepEqual(texts({ updates: [updates(1, 2), updates(2, 3)] }), ["1 of 2 nodes on", "5 packages to update"]);
  assert.deepEqual(texts({ guests: new Map([[1, guests("alarm")]]) }), ["1 of 2 nodes on", "0 of 1 running", "1 alarm"]);
});

test("updates of guests count with those of their nodes", () => {
  const agents = [{ node_id: 1, vmid: 5, count: 3 }, { node_id: 9, vmid: 5, count: 50 }] as GuestUpdates[];
  assert.deepEqual(texts({ updates: [updates(1, 2)], guestUpdates: agents }).at(-1), "5 packages to update");
});
