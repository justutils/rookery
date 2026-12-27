import assert from "node:assert/strict";
import { test } from "node:test";

import { addressOf, whyClosed } from "../src/links.ts";
import type { Network } from "../src/types.ts";

const card = (inside: boolean, ...ips: string[]): Network => ({
  name: "eth0", mac: null, inside, addresses: ips.map((ip) => ({ ip, fixed: true, seen: null })),
});
const NETWORKS = [card(true, "198.51.100.1"), card(false, "2001:db8::2", "192.0.2.20")];
const of = (address: string, networks = NETWORKS) => addressOf({ name: "a", address }, networks);

test("links take defaults", () => {
  assert.deepEqual(of(""), { url: "http://192.0.2.20" });
  assert.deepEqual(of(":8123"), { url: "http://192.0.2.20:8123" });
  assert.deepEqual(of("/admin"), { url: "http://192.0.2.20/admin" });
  assert.deepEqual(of(":8080/a?b#c"), { url: "http://192.0.2.20:8080/a?b#c" });
  assert.deepEqual(of("https://host.example/x"), { url: "https://host.example/x" });
  assert.deepEqual(of(":80", [card(false, "2001:db8::2")]), { url: "http://[2001:db8::2]:80" });
});

test("a link needs an address only when it has none", () => {
  assert.deepEqual(of(":80", [card(true, "198.51.100.1")]), { problem: "no_address" });
  assert.deepEqual(of("http://host.example", []), { url: "http://host.example" });
});

test("only web addresses", () => {
  for (const bad of [
    "javascript:alert(1)", "data:text/html,x", "//host.example", "http://user@host.example", "http://", ":80//x",
    "java\nscript:alert(1)", " /a", "\\\\host.example", "@host.example", ":80@host.example", "host.example",
  ]) {
    assert.deepEqual(of(bad), { problem: "invalid" }, bad);
  }
});

test("a closed link says why", () => {
  const why = (address: string, on = true) => whyClosed(of(address, []), on);
  assert.equal(why(":80"), "links.no_address");
  assert.equal(why("host.example"), "links.invalid");
  assert.equal(why("host.example", false), "links.invalid");
  assert.equal(why(":80", false), "links.off");
  assert.equal(why("http://host.example"), null);
});
