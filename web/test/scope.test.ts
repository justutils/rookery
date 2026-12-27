import assert from "node:assert/strict";
import { test } from "node:test";

import type { NodeView, View } from "../src/types.ts";
import { staleText } from "../src/widgets/scope.ts";

const node = (view: View) => ({ view }) as NodeView;
const NOW = 1_800_000_000;

test("values of a server that is on are marked when they are old", () => {
  const on = node({ state: "online", warning: null });
  assert.equal(staleText(on, NOW - 300, NOW), null);
  assert.match(staleText(on, NOW - 301, NOW)!, /^values of /);
  assert.equal(staleText(on, undefined, NOW), null);
});

test("a server that is off always says when", () => {
  assert.match(staleText(node({ state: "off" }), NOW, NOW)!, /^off, values of /);
});
