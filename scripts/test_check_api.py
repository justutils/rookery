#!/usr/bin/env python3
"""Tests check-api.py against the development server.

First run `cargo build --example dev_server`.
"""

import http.client
import json
import os
import ssl
import subprocess
import sys
import unittest
from pathlib import Path
from urllib.parse import urlsplit

SCRIPTS = Path(__file__).parent
SERVER = SCRIPTS.parent / "target/debug/examples/dev_server"
PASSWORD = "correct horse battery"
READS = ["Datastore.Audit", "Sys.Audit", "Sys.Syslog", "VM.Audit", "VM.GuestAgent.Audit"]


class Rookery:
    """The development server, with its first node and a token that reads."""

    def __init__(self, privileges):
        self.process = subprocess.Popen([SERVER], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.info = json.loads(self.process.stdout.readline())
        self.headers = {"Origin": self.info["url"], "Content-Type": "application/json"}
        self.ask("POST", "/setup", {"code": self.info["code"], "password": PASSWORD})
        self.headers["X-CSRF-Token"] = self.ask("GET", "/session")["csrf"]
        self.node = self.info["nodes"][0]
        self.ask("POST", "/nodes", {
            "name": "First", "host": self.node["host"], "fingerprint": self.node["fingerprint"],
            "token_id": "user@pve!panel", "token_secret": self.info["token_secret"], "mode": "always"})
        self.secret = self.ask("POST", "/tokens", {
            "name": "reader", "expires_at": None, "grants": [{"privileges": privileges}], "password": PASSWORD})["secret"]

    def ask(self, method, path, body=None):
        context = ssl.create_default_context()
        context.check_hostname, context.verify_mode = False, ssl.CERT_NONE  # A test on this computer.
        connection = http.client.HTTPSConnection(urlsplit(self.info["url"]).netloc, context=context)
        connection.request(method, f"/api{path}", body and json.dumps(body), self.headers)
        answer = connection.getresponse()
        text = answer.read()
        connection.close()
        if answer.status >= 400:
            raise AssertionError(f"{path}: {answer.status} {text}")
        if cookie := answer.getheader("Set-Cookie"):
            self.headers["Cookie"] = cookie.split(";")[0]
        return json.loads(text) if text else None

    def command(self, text):
        self.process.stdin.write(text + "\n")
        self.process.stdin.flush()
        assert self.process.stdout.readline() == "ok\n"

    def check(self, secret=None, confirm="yes"):
        answers = [urlsplit(self.info["url"]).netloc, confirm, "rookery@pve!reader",
                   self.node["host"], "yes", "user@pve!panel", ""]
        env = {**os.environ, "ROOKERY_TOKEN_SECRET": secret or self.secret,
               "PROXMOX_TOKEN_SECRET": self.info["token_secret"]}
        return subprocess.run([sys.executable, SCRIPTS / "check-api.py"], input="\n".join(answers) + "\n",
                              env=env, capture_output=True, text=True, timeout=60)

    def close(self):
        self.process.kill()
        self.process.communicate()


class CheckApi(unittest.TestCase):
    def start(self, privileges=READS):
        self.rookery = Rookery(privileges)
        self.addCleanup(self.rookery.close)

    def test_every_read_is_the_same(self):
        self.start()
        tasks = json.loads((SCRIPTS.parent / "server/tests/fixtures/pve/tasks.json").read_text())
        upid = tasks[0]["upid"]
        self.rookery.command(f'answer 0 /tasks/{upid}/status {json.dumps({**tasks[0], "exitstatus": "OK"})}')
        self.rookery.command(f'answer 0 /tasks/{upid}/log [{{"n":1,"t":"done"}}]')
        result = self.rookery.check()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("DIFFERENT", result.stdout)
        self.assertNotIn("SKIPPED", result.stdout)
        self.assertNotIn(self.rookery.secret, result.stdout + result.stderr)
        self.assertNotIn(self.rookery.info["token_secret"], result.stdout + result.stderr)

    def test_what_differs_is_named(self):
        self.start([name for name in READS if name != "Sys.Audit"])
        result = self.rookery.check()
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("DIFFERENT  /nodes\n             missing: [].cpu (number)", result.stdout)
        self.assertIn("DIFFERENT  /nodes/NODE/status: status 403, and 200 from the node", result.stdout)

    def test_a_wrong_token_and_a_wrong_certificate_stop_it(self):
        self.start()
        result = self.rookery.check(secret="00000000-0000-0000-0000-000000000000")
        self.assertEqual(result.returncode, 2)
        self.assertIn("Rookery answered 401", result.stdout)
        result = self.rookery.check(confirm="no")
        self.assertIn("No token was sent", result.stdout)


if __name__ == "__main__":
    unittest.main()
