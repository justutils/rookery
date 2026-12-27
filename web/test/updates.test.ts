import assert from "node:assert/strict";
import { test } from "node:test";

import type { UpdateSummary } from "../src/types.ts";
import { checkIsOld, serversWithUpdates } from "../src/updates.ts";

const summary = (node_id: number, count: number): UpdateSummary => ({
  node_id, count, read_at: 0, checked_at: null, waiting_kernel: null,
});

test("badge counts servers, not packages", () => {
  assert.equal(serversWithUpdates([summary(1, 40), summary(2, 0), summary(3, 1)]), 2);
  assert.equal(serversWithUpdates([]), 0);
});

test("a check is old after 48 hours", () => {
  const now = 1_800_000_000;
  assert.equal(checkIsOld(now - 48 * 3600, now), false);
  assert.equal(checkIsOld(now - 48 * 3600 - 1, now), true);
});
