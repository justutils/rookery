import assert from "node:assert/strict";
import { test } from "node:test";

import { bytes, percent } from "../src/i18n.ts";
import { niceMax } from "../src/series.ts";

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
