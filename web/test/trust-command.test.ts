import assert from "node:assert/strict";
import { test } from "node:test";

import { trustCommand } from "../src/trust-command.ts";

const PEM = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";

test("command_by_system", () => {
  const debian = `cat > /usr/local/share/ca-certificates/rookery-authority.crt << 'END'
-----BEGIN CERTIFICATE-----
AAAA
-----END CERTIFICATE-----
END
update-ca-certificates
`;
  for (const system of ["debian", "ubuntu", "devuan", "alpine"]) assert.equal(trustCommand(system, PEM), debian);
  const fedora = `cat > /etc/pki/ca-trust/source/anchors/rookery-authority.crt << 'END'
-----BEGIN CERTIFICATE-----
AAAA
-----END CERTIFICATE-----
END
update-ca-trust
`;
  for (const system of ["fedora", "centos"]) assert.equal(trustCommand(system, PEM), fedora);
  for (const system of ["archlinux", "nixos", "unmanaged", "", null]) assert.equal(trustCommand(system, PEM), null);
});
