import assert from "node:assert/strict";
import { test } from "node:test";

import { en } from "../src/i18n/en.ts";
import { it } from "../src/i18n/it.ts";
import { duration, format, moment, pickLanguage } from "../src/i18n.ts";

test("both languages have the same keys", () => {
  assert.deepEqual(Object.keys(it).sort(), Object.keys(en).sort());
});

test("both languages use the same placeholders", () => {
  const names = (text: string) => (text.match(/\{\w+\}/g) ?? []).sort();
  for (const key of Object.keys(en) as (keyof typeof en)[]) {
    assert.deepEqual(names(it[key]), names(en[key]), key);
  }
});

test("placeholders are filled once", () => {
  assert.equal(format("{a} and {b}", { a: "{b}", b: 2 }), "{b} and 2");
});

test("the first known language wins", () => {
  assert.equal(pickLanguage(["fr-FR", "it-IT", "en"]), "it");
  assert.equal(pickLanguage(["fr"]), "en");
});

test("durations use the largest unit", () => {
  assert.equal(duration(30, "en"), "less than a minute");
  assert.equal(duration(60, "en"), "1 minute");
  assert.equal(duration(7200, "en"), "2 hours");
  assert.equal(duration(1_036_800, "it"), "12 giorni");
});

test("a moment of another day has its date", () => {
  const now = new Date(2026, 11, 27, 23, 0);
  const today = moment(new Date(2026, 11, 27, 22, 14).getTime() / 1000, "it", now);
  const before = moment(new Date(2026, 11, 25, 22, 14).getTime() / 1000, "it", now);
  assert.equal(today, "22:14");
  assert.match(before, /25/);
  assert.match(before, /22:14/);
  assert.doesNotMatch(before, /2026/);
  assert.match(moment(new Date(2025, 11, 27, 22, 14).getTime() / 1000, "it", now), /2025/);
});
