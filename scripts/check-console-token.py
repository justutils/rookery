#!/usr/bin/env python3
"""Checks whether a Proxmox VE API token alone can open a container console.

It opens the console, waits for Proxmox to accept the ticket, and closes it.
It types nothing in the container. It asks for everything it needs.

The token secret is read without showing it. PROXMOX_TOKEN_SECRET can hold it instead.
"""

import base64
import getpass
import hashlib
import http.client
import json
import os
import re
import socket
import ssl
import sys
from urllib.parse import quote

TIMEOUT = 15


class Failure(Exception):
    pass


def connect(host, port, fingerprint=None):
    """Opens a TLS connection. With a fingerprint, any other certificate is refused."""
    context = ssl.create_default_context()
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE  # The fingerprint is checked below instead.
    raw = socket.create_connection((host, port), TIMEOUT)
    connection = context.wrap_socket(raw, server_hostname=host)
    digest = hashlib.sha256(connection.getpeercert(True)).hexdigest().upper()
    found = ":".join(re.findall("..", digest))
    if fingerprint is not None and found != fingerprint:
        connection.close()
        raise Failure("The certificate changed during the check")
    return connection, found


def request(host, port, fingerprint, method, path, headers):
    connection, _ = connect(host, port, fingerprint)
    lines = [f"{method} {path} HTTP/1.1", f"Host: {host}:{port}"]
    lines += [f"{name}: {value}" for name, value in headers.items()]
    connection.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
    response = http.client.HTTPResponse(connection, method=method)
    response.begin()
    return connection, response


def read_exactly(connection, size):
    data = b""
    while len(data) < size:
        part = connection.recv(size - len(data))
        if not part:
            raise Failure("Proxmox closed the connection before accepting the ticket")
        data += part
    return data


def read_frame(connection):
    first, size = read_exactly(connection, 2)
    size &= 0x7F
    if size == 126:
        size = int.from_bytes(read_exactly(connection, 2), "big")
    elif size == 127:
        size = int.from_bytes(read_exactly(connection, 8), "big")
    return first & 0x0F, read_exactly(connection, size)


def frame(payload):
    size = len(payload)
    head = bytes([0x82])
    head += bytes([0x80 | size]) if size < 126 else bytes([0xFE]) + size.to_bytes(2, "big")
    mask = os.urandom(4)
    return head + mask + bytes(byte ^ mask[i % 4] for i, byte in enumerate(payload))


def check(host, port, fingerprint, node, vmid, token, secret):
    auth = {"Authorization": f"PVEAPIToken={token}={secret}"}
    base = f"/api2/json/nodes/{quote(node, safe='')}/lxc/{vmid}"

    connection, response = request(
        host, port, fingerprint, "POST", f"{base}/termproxy",
        {**auth, "Content-Length": "0", "Connection": "close"})
    body = response.read()
    connection.close()
    if response.status != 200:
        raise Failure(f"termproxy answered {response.status} {response.reason}")
    data = json.loads(body)["data"]

    path = f"{base}/vncwebsocket?port={int(data['port'])}&vncticket={quote(data['ticket'], safe='')}"
    connection, response = request(host, port, fingerprint, "GET", path, {
        **auth,
        "Connection": "Upgrade",
        "Upgrade": "websocket",
        "Sec-WebSocket-Version": "13",
        "Sec-WebSocket-Protocol": "binary",
        "Sec-WebSocket-Key": base64.b64encode(os.urandom(16)).decode(),
    })
    if response.status != 101:
        raise Failure(f"vncwebsocket answered {response.status} {response.reason}")

    # The upgrade alone proves nothing: termproxy checks the ticket again.
    connection.sendall(frame(f"{data['user']}:{data['ticket']}\n".encode()))
    received = b""
    while len(received) < 2:
        kind, payload = read_frame(connection)
        if kind == 8:
            raise Failure("Proxmox refused the console ticket")
        if kind in (0, 1, 2):
            received += payload
    connection.close()
    if not received.startswith(b"OK"):
        raise Failure("Proxmox answered something other than OK")


def main():
    address = input("Node address, for example 192.0.2.10: ").strip()
    match = re.fullmatch(r"(?:https://)?(\[[^\]]+\]|[^:/]+)(?::(\d+))?/?", address)
    if not match:
        raise Failure("The address is not valid")
    host, port = match[1].strip("[]"), int(match[2] or 8006)

    connection, fingerprint = connect(host, port)
    connection.close()
    print(f"\nCertificate SHA-256 fingerprint:\n{fingerprint}")
    if input("Is it the one shown by the node? [yes/no] ").strip().lower() not in ("y", "yes"):
        raise Failure("Certificate not confirmed. Nothing was sent")

    node = input("Node name: ").strip()
    vmid = input("ID of a running container: ").strip()
    if not vmid.isdigit():
        raise Failure("The container ID must be a number")
    token = input("Token ID, for example user@pve!name: ").strip()
    secret = os.environ.get("PROXMOX_TOKEN_SECRET") or getpass.getpass("Token secret: ").strip()
    check(host, port, fingerprint, node, vmid, token, secret)
    print("\nOK: console works with a token")


if __name__ == "__main__":
    try:
        main()
    except (Failure, OSError, ValueError, KeyError, http.client.HTTPException) as error:
        print(f"\nFAILED: {error}")
        sys.exit(1)
    except (KeyboardInterrupt, EOFError):
        sys.exit(1)
