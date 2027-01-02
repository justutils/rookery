import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { agentCommand, hostText } from "../src/agent-command.ts";

const invitation = { code: "abc123", pin: "AA/+=", port: 8443 };

/** Runs the command with false programs, and gives back what they were asked. */
function run(command: string, { curl = true, works = true } = {}): string {
  const dir = mkdtempSync(join(tmpdir(), "agent-"));
  try {
    const program = (name: string, text: string) => {
      writeFileSync(join(dir, name), `#!/bin/sh\n${text}\n`);
      chmodSync(join(dir, name), 0o755);
    };
    const log = join(dir, "log");
    const download = `echo "curl $*" >> ${log}
${works ? "" : "exit 90"}
while [ "$1" != -o ]; do shift; done
echo 'echo "script $*" >> ${log}' > "$2"`;
    writeFileSync(join(dir, "curl-text"), `#!/bin/sh\n${download}\n`);
    program("apt-get", `echo "apt-get $*" >> ${log}
[ "$1" = update ] || { /bin/cp ${dir}/curl-text ${dir}/curl; /bin/chmod 755 ${dir}/curl; }`);
    if (curl) program("curl", download);
    for (const name of ["mktemp", "rm", "sh"]) program(name, `exec /bin/${name} "$@"`);
    try {
      execFileSync("/bin/sh", ["-c", command], { env: { PATH: dir, TMPDIR: dir }, stdio: "pipe" });
    } catch {}
    return existsSync(log) ? readFileSync(log, "utf8") : "";
  } finally {
    rmSync(dir, { recursive: true });
  }
}

test("the command downloads the script with the key and runs it", () => {
  const command = agentCommand(invitation, "192.0.2.5", true)!;
  assert.ok(!command.includes("\n"));
  const [curl, script] = run(command).trim().split("\n");
  assert.match(curl!, /--pinnedpubkey sha256\/\/AA\/\+= .*https:\/\/192\.0\.2\.5:8443\/agent\/install/);
  assert.equal(script, "script install 192.0.2.5:8443 AA/+= abc123 yes");
  assert.ok(run(agentCommand(invitation, "192.0.2.5", false)!).endsWith("abc123 no\n"));
});

test("curl is installed when it is missing", () => {
  const lines = run(agentCommand(invitation, "192.0.2.5", false)!, { curl: false }).trim().split("\n");
  assert.deepEqual(lines.slice(0, 2), ["apt-get update", "apt-get install -y curl"]);
  assert.match(lines.at(-1)!, /^script install/);
});

test("nothing runs when the download is refused", () => {
  assert.ok(!run(agentCommand(invitation, "192.0.2.5", false)!, { works: false }).includes("script"));
});

test("only an address makes a command", () => {
  assert.equal(hostText("2001:db8::5"), "[2001:db8::5]");
  assert.equal(hostText(" rookery.example "), "rookery.example");
  for (const text of ["", "a b", "a;reboot", "$(x)", "https://192.0.2.5", "192.0.2.5/x", "a'b", "-o"]) {
    assert.equal(agentCommand(invitation, text, false), null, text);
  }
});
