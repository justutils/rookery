import assert from "node:assert/strict";
import { test } from "node:test";

import type { Row } from "../src/guest-state.ts";
import { plan, whyNot } from "../src/together.ts";
import type { Job } from "../src/types.ts";

function row(vmid: number, status = {}, node = {}): Row {
  const view = { node: { id: 1, name: "node-a" }, view: { state: "online" }, pve_version: "9.1.2", missing_privileges: [], ...node };
  const guest = {
    identity: String(vmid), state: "running", labels: [],
    status: { vmid, name: `guest-${vmid}`, kind: "vm", running: true, paused: false, template: false, tags: [], ...status },
  };
  return { node: view, guest } as unknown as Row;
}

test("who cannot take part has a reason", () => {
  const why = (action: "start" | "shutdown" | "hibernate", one: Row, jobs: Partial<Job>[] = []) => whyNot(one, action, jobs as Job[])?.key ?? null;
  assert.equal(why("shutdown", row(101)), null);
  assert.equal(why("start", row(101)), "many.already_on");
  assert.equal(why("start", row(101, { paused: true })), null);
  assert.equal(why("shutdown", row(101, { paused: true })), "many.paused");
  assert.equal(why("hibernate", row(101, { kind: "container" })), "many.not_a_vm");
  assert.equal(why("shutdown", row(101, { running: false })), "many.already_off");
  assert.equal(why("start", row(101, { template: true, running: false })), "many.template");
  assert.equal(why("shutdown", row(101, {}, { view: { state: "off" } })), "many.node_off");
  for (const [version, wanted] of [["9.0.11", "many.old_node"], ["8.4.1", "many.old_node"], ["9.0.13", null], ["10.0", null], [null, null]]) {
    assert.equal(why("shutdown", row(101, {}, { pve_version: version })), wanted, String(version));
  }
  const missing = [{ path: "/vms", privilege: "VM.Config.Disk" }];
  assert.equal(why("hibernate", row(101, {}, { missing_privileges: missing })), "action.lacks");
  assert.equal(why("shutdown", row(101, {}, { missing_privileges: missing })), null);
  const job = { node_id: 1, vmid: 101, step: "running" } as const;
  assert.equal(why("shutdown", row(101), [job]), "many.busy");
  assert.equal(why("shutdown", row(101), [{ ...job, step: "done" }]), null);
  assert.equal(why("shutdown", row(101), [{ ...job, node_id: 2 }]), null);
});

test("the plan has the guests of each node", () => {
  const other = { node: { id: 2, name: "node-b" } };
  const { nodes, left } = plan([row(101), row(102, { running: false }), row(103, {}, other)], "shutdown", []);
  assert.deepEqual(nodes.map(({ node, rows }) => [node.node.id, rows.map(({ guest }) => guest.status.vmid)]), [[1, [101]], [2, [103]]]);
  assert.deepEqual(left.map(({ row: { guest }, why }) => [guest.status.vmid, why.key]), [[102, "many.already_off"]]);
});
