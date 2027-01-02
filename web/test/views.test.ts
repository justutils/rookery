import assert from "node:assert/strict";
import { test } from "node:test";

import { isSame } from "../src/views.ts";

test("the order of the filters does not matter", () => {
  assert.ok(isSame("tag=a%20b&on=true", "on=true&tag=a+b"));
  assert.ok(!isSame("tag=a", "tag=b"));
  assert.ok(!isSame("tag=a", ""));
});
