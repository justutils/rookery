import assert from "node:assert/strict";
import { test } from "node:test";

import { apiId, grouped, lacking, leftOut, notInPdm, placeOf, readPlace } from "../src/token-rules.ts";
import type { NodeView, PveNode } from "../src/types.ts";

const node = (id: number, more: Partial<PveNode> = {}) =>
  ({ id, name: `Node ${id}`, pve_node: `node-${id}`, api_prefix: id, api_name: null, group: null, ...more }) as PveNode;

test("a guest has the prefix of its node", () => {
  assert.equal(apiId(node(2), 102), 2_000_102);
  assert.equal(apiId(node(2), 999_999), 2_999_999);
  assert.equal(apiId(node(2), 1_000_000), null);
});

test("the older of two nodes with one name stays", () => {
  const names = (nodes: PveNode[]) => leftOut(nodes).map(({ id }) => id);
  assert.deepEqual(names([node(3, { pve_node: "PVE" }), node(1, { pve_node: "pve" }), node(2)]), [3]);
  assert.deepEqual(names([node(1, { pve_node: "pve" }), node(2, { pve_node: "pve", api_name: "pve2" })]), []);
  assert.deepEqual(names([node(1, { api_name: "node-2" }), node(2)]), [2]);
});

test("PDM takes names of 2 to 32 characters", () => {
  const names = (nodes: PveNode[]) => notInPdm(nodes).map(({ id }) => id);
  const long = "a".repeat(33);
  assert.deepEqual(names([node(1), node(2, { pve_node: long }), node(3, { pve_node: long, api_name: "short" }), node(4, { pve_node: "b" })]), [2, 4]);
  assert.deepEqual(names([node(1, { pve_node: "a".repeat(32) }), node(2, { pve_node: "ab" })]), []);
  // One that the whole API leaves out has a notice already.
  assert.deepEqual(names([node(1, { pve_node: long }), node(2, { pve_node: long })]), [1]);
});

test("a place is read back as it was written", () => {
  for (const place of [{ node_id: null, vmid: null }, { node_id: 3, vmid: null }, { node_id: 3, vmid: 102 }]) {
    assert.deepEqual(readPlace(placeOf(place)), place);
  }
});

test("privileges are in the groups of Proxmox", () => {
  const all = ["VM.Audit", "Sys.Audit", "VM.Config.CPU"].map((name) => ({ name, open: true }));
  assert.deepEqual(grouped(all).map(([group, list]) => [group, list.length]), [["VM", 2], ["Sys", 1]]);
});

test("only what is given and missing is named, for the nodes it is for", () => {
  const view = (id: number, ...names: string[]) =>
    ({ node: node(id), missing_privileges: names.map((privilege) => ({ path: "/", privilege })) }) as unknown as NodeView;
  const nodes = [view(1, "VM.Snapshot", "Sys.Syslog"), view(2, "VM.PowerMgmt"), view(3)];
  const found = lacking(
    [{ node_id: null, privileges: ["VM.Snapshot.Rollback"] }, { node_id: 1, privileges: ["VM.PowerMgmt"] }],
    nodes,
  );
  assert.deepEqual(found.map(([{ node }, names]) => [node.id, names]), [[1, ["VM.Snapshot"]]]);
});
