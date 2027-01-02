import assert from "node:assert/strict";
import { test } from "node:test";

import { wantsWidget, withServer } from "../src/server-widget.ts";
import type { Widget } from "../src/types.ts";

const widget = (id: string, more: Partial<Widget>): Widget => ({
  id, kind: "server", title: "", node: 1, group: null, range: "hour", level: "warning", style: "auto", metric: "cpu", hidden: [], x: 0, y: 0, w: 6, h: 4, ...more,
});

test("a widget is offered only where the new server would be missing", () => {
  assert.equal(wantsWidget(null), false);
  assert.equal(wantsWidget([]), false);
  assert.equal(wantsWidget([widget("a", { kind: "log" })]), false);
  assert.equal(wantsWidget([widget("a", {})]), true);
  assert.equal(wantsWidget([widget("a", {}), widget("b", { node: null, y: 4 })]), false);
  assert.equal(wantsWidget(Array.from({ length: 60 }, (_, i) => widget(`w${i}`, { y: i * 4 }))), false);
});

test("the new widget looks like the last one and covers nothing", () => {
  const old = [widget("a", { w: 6, h: 3, style: "rings", hidden: ["network"] }), widget("log", { kind: "log", y: 3, w: 12 })];
  const now = withServer(old, 7);
  assert.equal(now.length, 3);
  const { node, x, y, w, h, style, hidden } = now.at(-1)!;
  assert.deepEqual({ node, x, y, w, h, style, hidden }, { node: 7, x: 6, y: 0, w: 6, h: 3, style: "rings", hidden: ["network"] });
  assert.equal(withServer(now, 7), now);
});
