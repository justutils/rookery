import assert from "node:assert/strict";
import { test } from "node:test";

import { addressOf, fieldOf, fileName, filled, gatewayOutside, tooLarge } from "../src/create-rules.ts";
import type { Storage } from "../src/types.ts";

test("an address has its gateway only when it is typed", () => {
  const typed = { address: " 192.0.2.21/24 ", gateway: "" };
  assert.deepEqual(addressOf("static", typed), { type: "static", address: "192.0.2.21/24", gateway: null });
  assert.deepEqual(addressOf("static", { ...typed, gateway: "192.0.2.1 " }), {
    type: "static", address: "192.0.2.21/24", gateway: "192.0.2.1",
  });
  assert.deepEqual(addressOf("dhcp", typed), { type: "dhcp" });
});

test("a gateway of another network is noticed", () => {
  const outside = (address: string, gateway: string) => gatewayOutside({ address, gateway });
  assert.equal(outside("192.0.2.21/24", "192.0.2.1"), false);
  assert.equal(outside("192.0.2.21/24", "198.51.100.1"), true);
  assert.equal(outside("192.0.2.21/28", "192.0.2.1"), true);
  assert.equal(outside("192.0.2.21/0", "198.51.100.1"), false);
  // The server says what is wrong with these.
  for (const address of ["", "192.0.2.21", "192.0.2.300/24", "2001:db8::2/64", "192.0.2.21/99"]) {
    assert.equal(outside(address, "198.51.100.1"), false, address);
  }
});

test("a disk larger than the free space is noticed", () => {
  const storage = { total: 10 * 1024 ** 3, used: 4 * 1024 ** 3 } as Storage;
  assert.equal(tooLarge(6, storage), false);
  assert.equal(tooLarge(7, storage), true);
  assert.equal(tooLarge(7, undefined), false);
  assert.equal(tooLarge(7, { ...storage, total: 0, used: 0 }), false);
});

test("an error leads to its field", () => {
  assert.equal(fieldOf("create_gateway"), "gateway");
  assert.equal(fieldOf("id_taken"), "id");
  assert.equal(fieldOf("node_off"), null);
});

test("what is empty is not sent", () => {
  assert.deepEqual(filled({ cores: NaN, memory: 512, iso: null, name: "", start: false }), { memory: 512, name: "", start: false });
  assert.equal(fileName("local:iso/debian.iso"), "debian.iso");
});
