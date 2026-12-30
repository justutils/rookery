// Lists the calls of Proxmox Datacenter Manager, with their privilege, parameters and answers.
// Usage: node scripts/pdm-calls.mjs APIDOC > server/src/gateway/pdm-calls.json
// APIDOC is https://pdm.proxmox.com/docs/api-viewer/apidoc.js
import { readFileSync } from "node:fs";

const text = readFileSync(process.argv[2], "utf8");
const start = text.indexOf("[", text.indexOf("apiSchema"));
// The array ends at the first line with only a closing bracket.
const schema = JSON.parse(text.slice(start, text.indexOf("\n]", start) + 2));

const SIMPLE = { boolean: "b", integer: "i", number: "n", string: "s", null: "0" };
const NUMBERED = /^(audio|dev|efidisk|hostpci|ide|ipconfig|mp|net|numa|parallel|sata|scsi|serial|tpmstate|unused|usb|virtio|virtiofs)\d+$/;

/** A type in few letters. An object that says nothing of its fields is "?". */
function kind(type) {
  if (!type) return "?";
  if (type.allOf) return Object.assign({}, ...type.allOf.map(kind).filter((one) => typeof one === "object"));
  if (type.oneOf) return { "|": type.oneOf.map(kind) };
  if (type.type === "array") return [kind(type.items)];
  const fields = Object.entries(type.properties ?? {});
  if (fields.length === 0) return SIMPLE[type.type] ?? "?";
  const found = {};
  for (const [name, field] of fields) found[name.replace(NUMBERED, "$1#") + (field.optional ? "?" : "")] = kind(field);
  return found;
}

const calls = [];
(function walk(nodes) {
  for (const node of nodes) {
    for (const [method, info] of Object.entries(node.info ?? {})) {
      if (info.description?.startsWith("Directory index")) continue;
      const { check, user } = info.permissions ?? {};
      const perm = check ? { path: `/${check.path.join("/")}`, privs: check.privs } : (user ?? null);
      calls.push({ method, path: node.path, perm, params: kind(info.parameters), returns: kind(info.returns) });
    }
    walk(node.children ?? []);
  }
})(schema);
const key = (call) => `${call.path} ${call.method}`;
calls.sort((a, b) => (key(a) < key(b) ? -1 : 1));
console.log(`[\n${calls.map((call) => JSON.stringify(call)).join(",\n")}\n]`);
console.error(`${calls.length} calls`);
