import assert from "node:assert/strict";
import { test } from "node:test";

import { raw, typed } from "../src/console/input.ts";

const decoder = new TextDecoder("utf-8", { fatal: true });

test("the length counts bytes", () => {
  assert.deepEqual(typed("è").map((part) => decoder.decode(part)), ["0:2:è"]);
  assert.deepEqual(typed(""), []);
});

test("a long text is split between characters", () => {
  // The length of three bytes does not divide the size of a part.
  const text = "a€".repeat(30_000);
  const parts = typed(text).map((part) => decoder.decode(part));
  assert.ok(parts.length > 2);
  assert.equal(parts.map((part) => part.replace(/^0:\d+:/, "")).join(""), text);
});

test("raw text has one byte for each character", () => {
  assert.deepEqual([...raw("\x1b\xff")], [...new TextEncoder().encode("0:2:"), 0x1b, 0xff]);
});
