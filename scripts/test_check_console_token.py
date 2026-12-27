#!/usr/bin/env python3
"""Tests check-console-token.py against a fake Proxmox node."""

import base64
import hashlib
import json
import os
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("check-console-token.py")
TOKEN = "user@pve!panel"
SECRET = "11111111-2222-3333-4444-555555555555"
TICKET = "PVEVNC:ABC::sig+/="


class FakeNode:
    def __init__(self, folder, termproxy=200, reply=b"OK"):
        self.termproxy, self.reply = termproxy, reply
        self.requests, self.login = [], None
        cert, key = folder / "cert.pem", folder / "key.pem"
        subprocess.run(
            ["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
             "-nodes", "-days", "1", "-subj", "/CN=node-a", "-keyout", key, "-out", cert],
            check=True, capture_output=True)
        self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.context.load_cert_chain(cert, key)
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        while True:
            try:
                raw, _ = self.listener.accept()
            except OSError:
                return
            try:
                with self.context.wrap_socket(raw, server_side=True) as client:
                    self.answer(client)
            except OSError:
                pass

    def answer(self, client):
        stream = client.makefile("rwb")
        line = stream.readline().decode()
        if not line:
            return
        headers = {}
        while (header := stream.readline().decode().strip()):
            name, value = header.split(":", 1)
            headers[name.lower()] = value.strip()
        self.requests.append((line.strip(), headers))
        if line.startswith("POST"):
            body = json.dumps({"data": {"user": TOKEN, "ticket": TICKET, "port": 5900, "upid": "x"}})
            reason = "OK" if self.termproxy == 200 else "Permission check failed"
            stream.write(f"HTTP/1.1 {self.termproxy} {reason}\r\nContent-Length: {len(body)}\r\n"
                         f"Connection: close\r\n\r\n{body}".encode())
            stream.flush()
            return
        accept = base64.b64encode(hashlib.sha1(
            (headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest())
        stream.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                     b"Sec-WebSocket-Accept: " + accept + b"\r\n\r\n")
        stream.flush()
        _, size = stream.read(2)
        size &= 0x7F
        if size == 126:
            size = int.from_bytes(stream.read(2), "big")
        mask = stream.read(4)
        self.login = bytes(b ^ mask[i % 4] for i, b in enumerate(stream.read(size)))
        if self.reply:
            stream.write(bytes([0x82, len(self.reply)]) + self.reply)
        else:
            stream.write(b"\x88\x00")
        stream.flush()


class CheckConsoleToken(unittest.TestCase):
    def run_script(self, node, confirm="yes", secret=SECRET):
        answers = [f"127.0.0.1:{node.port}", confirm, "node-a", "102", TOKEN]
        return subprocess.run(
            [sys.executable, SCRIPT], input="\n".join(answers) + "\n", text=True, capture_output=True,
            env={**os.environ, "PROXMOX_TOKEN_SECRET": secret}, timeout=20)

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def test_working_console(self):
        node = FakeNode(self.folder)
        result = self.run_script(node)
        self.assertIn("OK: console works with a token", result.stdout, result.stderr)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(node.login, f"{TOKEN}:{TICKET}\n".encode())
        post, upgrade = node.requests
        self.assertEqual(post[0], "POST /api2/json/nodes/node-a/lxc/102/termproxy HTTP/1.1")
        self.assertEqual(post[1]["authorization"], f"PVEAPIToken={TOKEN}={SECRET}")
        self.assertIn("vncticket=PVEVNC%3AABC%3A%3Asig%2B%2F%3D", upgrade[0])
        self.assertNotIn(SECRET, result.stdout + result.stderr)

    def test_ticket_refused_after_the_upgrade(self):
        result = self.run_script(FakeNode(self.folder, reply=b""))
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAILED", result.stdout)

    def test_missing_permission(self):
        result = self.run_script(FakeNode(self.folder, termproxy=403))
        self.assertEqual(result.returncode, 1)
        self.assertIn("403 Permission check failed", result.stdout)

    def test_unconfirmed_certificate_sends_nothing(self):
        node = FakeNode(self.folder)
        result = self.run_script(node, confirm="no")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(node.requests, [])


if __name__ == "__main__":
    unittest.main()
