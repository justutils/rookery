import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

import { en } from "../src/i18n/en.ts";

// The first opens the login, and only the agents see the others.
const SILENT = ["login_required", "agent_key", "agent_code"];

test("every error of the server is translated", () => {
  const folder = new URL("../../server/src/api/", import.meta.url);
  const source = readdirSync(folder).map((name) => readFileSync(new URL(name, folder), "utf8")).join("\n");
  const patterns = [
    /StatusCode::\w+,\s*"([a-z_]+)"/g,
    /(?:refused|invalid|bad_request)\(\s*"([a-z_]+)"/g,
  ];
  const codes = new Set(patterns.flatMap((pattern) => [...source.matchAll(pattern)].map((m) => m[1]!)));
  assert.ok(codes.size > 25, `found only ${codes.size} codes`);
  const missing = [...codes].filter((code) => !SILENT.includes(code) && !(`error.${code}` in en));
  assert.deepEqual(missing, []);
});
