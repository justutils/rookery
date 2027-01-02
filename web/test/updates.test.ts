import assert from "node:assert/strict";
import { test } from "node:test";

import type { GuestUpdates, UpdateSummary } from "../src/types.ts";
import { bringsKernel, checkIsOld, countText, hasHistory, runState, waiting } from "../src/updates.ts";

const summary = (node_id: number, count: number): UpdateSummary => ({
  node_id, count, read_at: 0, checked_at: null, waiting_kernel: null, list_needs_root: false, listed_at: null, check: null, upgrade: null,
});

const agent = (vmid: number, count: number) => ({ node_id: 1, vmid, count }) as GuestUpdates;

test("badge counts nodes and guests, not packages", () => {
  assert.equal(waiting([summary(1, 40), summary(2, 0), summary(3, 1)], [agent(1, 5), agent(2, 0)]), 3);
  assert.equal(waiting([], []), 0);
});

test("a check is old after 48 hours", () => {
  const now = 1_800_000_000;
  assert.equal(checkIsOld(now - 48 * 3600, now), false);
  assert.equal(checkIsOld(now - 48 * 3600 - 1, now), true);
});

test("an unreadable list is not the same as no updates", () => {
  const list = { count: 0, list_needs_root: true, listed_at: null };
  assert.equal(countText(list), "updates unknown");
  assert.equal(countText({ ...list, listed_at: 5 }), "no updates");
  assert.equal(countText({ ...list, list_needs_root: false }), "no updates");
});

test("only from 9.2.31 the node tells its history", () => {
  for (const version of ["9.2.31", "9.2.31-1", "9.2.40", "9.3", "10.0.1"]) assert.ok(hasHistory(version), version);
  for (const version of [null, "", "9.2", "9.2.4", "9.1.40", "8.4.31"]) assert.ok(!hasHistory(version), String(version));
});

test("a kernel is a new package, and its headers are not one", () => {
  const list = (name: string, old: string | null = null) => [{ name, old, title: "", new: "1", origin: "" }];
  assert.ok(bringsKernel(list("proxmox-kernel-6.17.10-1-pve-signed")));
  assert.ok(!bringsKernel(list("proxmox-kernel-6.17", "6.17.9")));
  assert.ok(!bringsKernel(list("proxmox-kernel-helper")));
});

test("a run without an end was interrupted", () => {
  const run = { start: 1, index: 0, end: 2, running: false, error: null, command: null, packages: [] };
  assert.equal(runState(run), "done");
  assert.equal(runState({ ...run, end: null }), "interrupted");
  assert.equal(runState({ ...run, end: null, running: true }), "running");
  assert.equal(runState({ ...run, error: "dpkg" }), "failed");
});
