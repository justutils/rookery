import assert from "node:assert/strict";
import { test } from "node:test";

import { en } from "../src/i18n/en.ts";
import { actions, describe, needsNewCertificate } from "../src/status.ts";
import type { NodeView, View } from "../src/types.ts";

function node(view: View, mac: string | null = "02:00:00:00:00:01"): NodeView {
  return {
    node: {
      id: 1, name: "node-a", host: "192.0.2.10", port: 8006, pve_node: "node-a",
      fingerprint: "AA", token_id: "user@pve!panel", mode: "always", mac,
      broadcast: null, hosts_panel: false,
    },
    view, last_seen: null, uptime: null, pve_version: null, missing_privileges: [],
  };
}

const cases: [View, keyof typeof en, string][] = [
  [{ state: "checking" }, "state.checking", "busy"],
  [{ state: "online", warning: null }, "state.online", "ok"],
  [{ state: "online", warning: "still_running" }, "state.online", "ok"],
  [{ state: "off" }, "state.off", "off"],
  [{ state: "stopped_by_user" }, "state.stopped_by_user", "off"],
  [{ state: "starting" }, "state.starting", "busy"],
  [{ state: "stopping" }, "state.stopping", "busy"],
  [{ state: "rebooting" }, "state.rebooting", "busy"],
  [{ state: "error", reason: "unreachable" }, "state.error", "error"],
];

test("every view has a label and a tone", () => {
  for (const [view, label, tone] of cases) {
    const found = describe(view);
    assert.equal(found.label, label);
    assert.equal(found.tone, tone);
    assert.ok(en[found.label]);
  }
});

test("every error and warning is explained", () => {
  const detail = (view: View) => describe(view).detail;
  assert.equal(detail({ state: "online", warning: "still_running" }), "detail.still_running");
  for (const reason of ["unreachable", "start_timeout", "reboot_timeout"] as const) {
    assert.equal(detail({ state: "error", reason }), `detail.${reason}`);
  }
  for (const problem of ["unauthorized", "forbidden", "fingerprint_changed", "other"] as const) {
    const view: View = { state: "error", reason: "problem", problem, message: "x" };
    assert.equal(detail(view), `detail.${problem}`);
  }
});

test("start is hidden without a MAC", () => {
  assert.deepEqual(actions(node({ state: "off" })), ["start"]);
  assert.deepEqual(actions(node({ state: "off" }, null)), []);
});

test("actions follow the state", () => {
  assert.deepEqual(actions(node({ state: "online", warning: null })), ["reboot", "shutdown"]);
  assert.deepEqual(
    actions(node({ state: "online", warning: "still_running" })),
    ["reboot", "shutdown", "dismiss"],
  );
  assert.deepEqual(actions(node({ state: "starting" })), []);
  assert.deepEqual(actions(node({ state: "error", reason: "unreachable" })), ["start"]);
  assert.deepEqual(actions(node({ state: "error", reason: "start_timeout" })), ["start", "dismiss"]);
  const refused: View = { state: "error", reason: "problem", problem: "unauthorized" };
  assert.deepEqual(actions(node(refused)), []);
});

test("a changed certificate can be confirmed", () => {
  const changed: View = {
    state: "error", reason: "problem", problem: "fingerprint_changed", message: "BB",
  };
  assert.equal(needsNewCertificate(node(changed)), true);
  assert.equal(needsNewCertificate(node({ state: "off" })), false);
});
