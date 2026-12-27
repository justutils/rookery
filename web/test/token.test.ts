import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { TOKEN_COMMANDS } from "../src/token-commands.ts";

test("the commands for the token are those of the guide", () => {
  const guide = readFileSync(new URL("../../docs/installation.md", import.meta.url), "utf8");
  assert.ok(guide.includes(`\n${TOKEN_COMMANDS}\n`));
});
