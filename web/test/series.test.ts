import assert from "node:assert/strict";
import { test } from "node:test";

import { bytes, percent } from "../src/i18n.ts";
import { niceMax, scaleTicks, timeTicks } from "../src/series.ts";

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

test("the marks of a scale go from nothing to its top", () => {
  assert.deepEqual(scaleTicks(1), [0, 0.25, 0.5, 0.75, 1]);
  assert.deepEqual(scaleTicks(2048), [0, 512, 1024, 1536, 2048]);
  // A quarter of five is not a round number.
  assert.deepEqual(scaleTicks(5120, true), [0, 1024, 2048, 3072, 4096, 5120]);
  assert.deepEqual(scaleTicks(10240, true), [0, 2048, 4096, 6144, 8192, 10240]);
});

test("the marks of the time are round, few, and inside the chart", () => {
  const at = (...parts: [number, number, number, number?, number?]) => new Date(...parts).getTime() / 1000;
  const end = at(2026, 5, 17, 11, 52);
  const hour = timeTicks(end - 3600, end);
  assert.equal(hour.unit, "time");
  assert.deepEqual(hour.times, [at(2026, 5, 17, 11, 0), at(2026, 5, 17, 11, 15), at(2026, 5, 17, 11, 30), at(2026, 5, 17, 11, 45)]);
  const day = timeTicks(end - 86_400, end);
  assert.equal(day.unit, "time");
  assert.deepEqual(day.times, [at(2026, 5, 16, 12), at(2026, 5, 16, 18), at(2026, 5, 17), at(2026, 5, 17, 6)]);
  const week = timeTicks(end - 7 * 86_400, end);
  assert.equal(week.unit, "day");
  for (const time of week.times) assert.equal(new Date(time * 1000).getHours(), 0);
  const year = timeTicks(end - 365 * 86_400, end);
  assert.equal(year.unit, "month");
  assert.deepEqual(year.times, [at(2025, 6, 1), at(2025, 9, 1), at(2026, 0, 1), at(2026, 3, 1)]);
  for (const span of [0, 60, 1800, 3600, 7200, 86_400, 7 * 86_400, 31 * 86_400, 366 * 86_400, 4000 * 86_400]) {
    const { times } = timeTicks(end - span, end);
    assert.ok(times.length <= 5, `${span}: ${times.length}`);
    assert.ok(times.every((time) => time >= end - span && time <= end));
  }
});
