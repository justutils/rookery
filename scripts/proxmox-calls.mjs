// Lists the privileges of Proxmox VE and the calls of its API, with what each one checks.
// Usage: node scripts/proxmox-calls.mjs APIDATA ACCESSCONTROL > server/tests/fixtures/pve-calls.json
// APIDATA is api-viewer/apidata.js of pve-docs, ACCESSCONTROL is src/PVE/AccessControl.pm of pve-access-control.
import { readFileSync } from "node:fs";

const text = readFileSync(process.argv[2], "utf8");
const start = text.indexOf("[", text.indexOf("const apiSchema"));
// The array ends at the first line with only a closing bracket.
const schema = JSON.parse(text.slice(start, text.indexOf("\n]", start) + 2));

const access = readFileSync(process.argv[3], "utf8");
const groups = access.slice(access.indexOf("my $privgroups = {"), access.indexOf("sub ", access.indexOf("my $valid_privs = {")));
const privileges = [...new Set(groups.match(/(?<=')[A-Z][A-Za-z]*\.[A-Za-z.]+(?=')/g))].sort();

const calls = [];
(function walk(nodes) {
  for (const node of nodes) {
    for (const [method, info] of Object.entries(node.info ?? {})) {
      const { check, user } = info.permissions ?? {};
      const call = { method, path: node.path };
      if (check) call.check = check;
      if (user) call.user = user;
      calls.push(call);
    }
    walk(node.children ?? []);
  }
})(schema);
const key = (call) => `${call.path} ${call.method}`;
calls.sort((a, b) => (key(a) < key(b) ? -1 : 1));
const lines = (items) => `[\n${items.map((item) => JSON.stringify(item)).join(",\n")}\n]`;
console.log(`{"privileges": ${lines(privileges)},\n"calls": ${lines(calls)}}`);
console.error(`${calls.length} calls, ${privileges.length} privileges`);
