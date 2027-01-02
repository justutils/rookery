import assert from "node:assert/strict";
import { test } from "node:test";

import { addressNote, describeGuest, filterOf, grouped, matches, type Row, sorted, textOf } from "../src/guest-state.ts";
import type { Address, GuestView, NodeView } from "../src/types.ts";

const ALL = filterOf("");

function row(changes: Partial<GuestView> = {}, status = {}, node = 1): Row {
  const base = {
    status: { vmid: 102, name: "proxy", kind: "container", running: true, template: false, tags: ["web"], ...status },
    state: "running",
    networks: [
      {
        name: "eth0", mac: "02:00:00:00:00:01", inside: false,
        addresses: [{ ip: "192.0.2.20", fixed: true, seen: null }],
      },
    ],
    ...changes,
  };
  return { node: { node: { id: node, name: "node-a" }, view: { state: "online" } } as NodeView, guest: base as GuestView };
}

test("text finds name, ID, MAC and address", () => {
  for (const text of ["PROX", "102", "02:00:00:00:00:01", "02-00-00-00-00-01", "192.0.2.2", " proxy "]) {
    assert.ok(matches(row(), { ...ALL, text }), text);
  }
  assert.ok(!matches(row(), { ...ALL, text: "192.0.2.3" }));
});

test("filters add up", () => {
  assert.ok(matches(row(), { node: 1, group: null, kind: "container", state: "running", on: true, tag: "web", text: "prox" }));
  for (const wrong of [{ node: 2 }, { kind: "vm" }, { state: "alarm" }, { tag: "db" }] as const) {
    assert.ok(!matches(row(), { ...ALL, ...wrong }), JSON.stringify(wrong));
  }
});

test("a group has its nodes", () => {
  const own = row();
  own.node.node.group = "home";
  assert.ok(matches(own, { ...ALL, group: "home" }));
  assert.ok(!matches(own, { ...ALL, group: "attic" }));
  assert.deepEqual(filterOf("group=g%26h"), { ...ALL, group: "g&h" });
  // Never both.
  assert.deepEqual(filterOf("group=home&node=3"), { ...ALL, node: 3 });
});

test("what is not running is everything else", () => {
  assert.ok(matches(row(), { ...ALL, on: true }));
  assert.ok(!matches(row(), { ...ALL, on: false }));
  for (const state of ["stopped", "stopped_by_user", "alarm", "unknown"] as const) {
    assert.ok(matches(row({ state }), { ...ALL, on: false }), state);
    assert.ok(!matches(row({ state }), { ...ALL, on: true }), state);
  }
});

test("rows are grouped by server, and one with an alarm comes first", () => {
  const rows = sorted([row({}, { vmid: 1 }, 1), row({}, { vmid: 2 }, 2), row({ state: "alarm" }, { vmid: 9 }, 2)]);
  assert.deepEqual(grouped(rows).map((group) => group.map(({ node, guest }) => [node.node.id, guest.status.vmid])), [[[2, 9], [2, 2]], [[1, 1]]]);
});

test("a filter goes in the address and comes back", () => {
  const filter = { node: 3, group: null, kind: "vm", state: "stopped_by_user", on: false, tag: "a&b", text: "x y" } as const;
  assert.deepEqual(filterOf(textOf(filter)), filter);
  assert.equal(textOf(ALL), "");
  assert.deepEqual(filterOf("node=x&kind=dog&state=?&on=maybe"), ALL);
});

test("alarms come first, then servers and IDs", () => {
  const rows = [row({}, { vmid: 300 }), row({}, { vmid: 9 }), row({ state: "alarm" }, { vmid: 500 })];
  assert.deepEqual(sorted(rows).map(({ guest }) => guest.status.vmid), [500, 9, 300]);
});

test("a state is words and a tone", () => {
  assert.deepEqual(describeGuest(row({ state: "alarm" }).guest), { label: "guest.alarm", tone: "error" });
  assert.deepEqual(describeGuest(row({ state: "unknown" }).guest), { label: "guest.was_running", tone: "off" });
  assert.deepEqual(describeGuest(row({}, { template: true }).guest), { label: "guest.template", tone: "off" });
});

test("an address says when it is not the present one", () => {
  const seen = (seen: number | null, fixed = false): Address => ({ ip: "192.0.2.20", fixed, seen });
  assert.equal(addressNote(row().guest, seen(1000), 1100), "variable");
  assert.equal(addressNote(row().guest, seen(1000, true), 9000), "fixed");
  assert.match(addressNote(row().guest, seen(1000), 9000), /^variable, last seen /);
  assert.match(addressNote(row({ state: "unknown" }).guest, seen(1000), 1100), /^variable, last seen /);
});

test("a VM can be paused or hibernated", () => {
  const label = (state: GuestView["state"], status: object) => describeGuest(row({ state }, { kind: "vm", ...status }).guest).label;
  assert.equal(label("running", { paused: true }), "guest.paused");
  for (const state of ["stopped", "stopped_by_user"] as const) assert.equal(label(state, { running: false, lock: "suspended" }), "guest.hibernated");
  // An alarm says more.
  assert.equal(label("alarm", { running: false, lock: "suspended" }), "guest.alarm");
  assert.equal(label("stopped", { kind: "container", running: false, lock: "suspended" }), "guests.stopped");
});
