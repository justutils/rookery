#!/usr/bin/env python3
"""Compares the API of Rookery with the one of a Proxmox VE node.

It sends every call that only reads to both, and prints OK or the fields that differ.
It changes nothing. It asks for everything it needs.

The secrets are read without showing them. ROOKERY_TOKEN_SECRET and PROXMOX_TOKEN_SECRET
can hold them instead.
"""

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

TIMEOUT = 30
ID_SIZE = 1_000_000


class Failure(Exception):
    pass


class Api:
    """One server, trusted by the fingerprint of its certificate."""

    def __init__(self, name, default_port):
        address = input(f"Address of {name}, for example 192.0.2.10: ").strip()
        match = re.fullmatch(r"(?:https://)?(\[[^\]]+\]|[^:/]+)(?::(\d+))?/?", address)
        if not match:
            raise Failure("The address is not valid")
        self.name, self.host, self.port = name, match[1].strip("[]"), int(match[2] or default_port)
        connection, self.fingerprint = self.connect()
        connection.close()
        print(f"\nCertificate SHA-256 fingerprint of {name}:\n{self.fingerprint}")
        if input("Is it the right one? [yes/no] ").strip().lower() not in ("y", "yes"):
            raise Failure("Certificate not confirmed. No token was sent")

    def token(self, example, variable):
        token = input(f"Token ID for {self.name}, for example {example}: ").strip()
        secret = os.environ.get(variable) or getpass.getpass("Token secret: ").strip()
        self.header = f"PVEAPIToken={token}={secret}"

    def connect(self):
        context = ssl.create_default_context()
        context.check_hostname = False
        context.verify_mode = ssl.CERT_NONE  # The fingerprint is checked instead.
        raw = socket.create_connection((self.host, self.port), TIMEOUT)
        connection = context.wrap_socket(raw, server_hostname=self.host)
        digest = hashlib.sha256(connection.getpeercert(True)).hexdigest().upper()
        return connection, ":".join(re.findall("..", digest))

    def get(self, path):
        """The status and the data of an answer."""
        connection, found = self.connect()
        with connection:
            if found != self.fingerprint:
                raise Failure(f"The certificate of {self.name} changed during the check")
            lines = [f"GET /api2/json{path} HTTP/1.1", f"Host: {self.host}:{self.port}",
                     f"Authorization: {self.header}", "Connection: close"]
            connection.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
            response = http.client.HTTPResponse(connection, method="GET")
            response.begin()
            body = response.read()
            if response.getheader("Content-Encoding") == "gzip":
                import gzip
                body = gzip.decompress(body)
        try:
            return response.status, json.loads(body)["data"]
        except (ValueError, KeyError, TypeError):
            return response.status, None


def shape(value, place=""):
    """The fields of an answer with their types, and never their values."""
    if isinstance(value, dict):
        return {(f"{place}.{name}".lstrip("."), kind(inner)) for name, inner in value.items()}.union(
            *(shape(inner, f"{place}.{name}") for name, inner in value.items()))
    if isinstance(value, list):
        return set().union(*(shape(inner, f"{place}[]") for inner in value))
    return {(place or "the answer", kind(value))} if not place else set()


def kind(value):
    if isinstance(value, bool):
        return "boolean"
    if isinstance(value, (int, float)):
        return "number"
    return {str: "text", dict: "object", list: "list"}.get(type(value), "null")


def only(entries, node):
    """The entries of a list that are of this node and that Rookery serves.

    The API of Rookery has the other nodes too, and no privilege for networks and pools.
    """
    return [entry for entry in entries or [] if node in (entry.get("node"), entry.get("name"))
            and entry.get("type") not in ("sdn", "network", "pool")]


def compare(name, ours, theirs):
    """Prints one line for a call, and more when it differs. Returns whether it is the same."""
    if ours[0] != theirs[0]:
        print(f"DIFFERENT  {name}: status {ours[0]}, and {theirs[0]} from the node")
        return False
    left, right = shape(ours[1]), shape(theirs[1])
    if left == right:
        print(f"OK         {name}" + ("" if ours[0] == 200 else f" (both answer {ours[0]})"))
        return True
    print(f"DIFFERENT  {name}")
    for sign, fields in (("missing", right - left), ("extra", left - right)):
        for field, what in sorted(fields):
            print(f"             {sign}: {field} ({what})")
    return False


def check(rookery, node):
    status, nodes = node.get("/nodes")
    if status != 200 or not nodes:
        raise Failure(f"The node answered {status} to /nodes")
    real = nodes[0]["node"]
    name = input(f"Name of the node in the API [{real}]: ").strip() or real
    status, nodes = rookery.get("/nodes")
    if status != 200:
        raise Failure(f"Rookery answered {status} to /nodes")
    if name not in [entry["node"] for entry in nodes]:
        raise Failure(f"Rookery has no node {name}")
    print()
    results = [compare("/version", rookery.get("/version"), node.get("/version"))]
    for path in ("/nodes", "/cluster/resources", "/cluster/status"):
        ours, theirs = rookery.get(path), node.get(path)
        results.append(compare(path, (ours[0], only(ours[1], name)), (theirs[0], only(theirs[1], real))))

    here, there = f"/nodes/{quote(name, safe='')}", f"/nodes/{quote(real, safe='')}"
    for path in ("/status", "/rrddata?timeframe=hour", "/apt/update", "/apt/versions",
                 "/journal?lastentries=20", "/storage", "/tasks?limit=50", "/lxc", "/qemu"):
        results.append(compare("/nodes/NODE" + path, rookery.get(here + path), node.get(there + path)))

    tasks = [task["upid"] for task in node.get(f"{there}/tasks?limit=1")[1] or []]
    ours = [task["upid"] for task in rookery.get(f"{here}/tasks?limit=1")[1] or []]
    for path in ("/status", "/log"):
        if tasks and ours:
            results.append(compare(f"/nodes/NODE/tasks/TASK{path}",
                                   rookery.get(f"{here}/tasks/{quote(ours[0], safe=':@!')}{path}"),
                                   node.get(f"{there}/tasks/{quote(tasks[0], safe=':@!')}{path}")))

    for guests, last in (("lxc", "/interfaces"), ("qemu", "/agent/network-get-interfaces")):
        found = node.get(f"{there}/{guests}")[1] or []
        # Proxmox writes some of these as text.
        served = {int(entry["vmid"]) % ID_SIZE: entry["vmid"] for entry in rookery.get(f"{here}/{guests}")[1] or []}
        found = [entry for entry in found if int(entry["vmid"]) in served]
        found.sort(key=lambda entry: entry.get("status") != "running")
        if not found:
            print(f"SKIPPED    /nodes/NODE/{guests}/ID: there is none")
            continue
        vmid = int(found[0]["vmid"])
        for path in ("/status/current", "/config", "/config?current=1", "/pending", "/snapshot",
                     "/feature?feature=snapshot", last):
            results.append(compare(f"/nodes/NODE/{guests}/ID{path}",
                                   rookery.get(f"{here}/{guests}/{served[vmid]}{path}"),
                                   node.get(f"{there}/{guests}/{vmid}{path}")))
    return results


def main():
    rookery = Api("Rookery", 8006)
    rookery.token("rookery@pve!reader", "ROOKERY_TOKEN_SECRET")
    print()
    node = Api("the node", 8006)
    node.token("rookery@pve!panel", "PROXMOX_TOKEN_SECRET")
    results = check(rookery, node)
    print(f"\n{results.count(True)} calls of {len(results)} have the same fields")
    return 0 if all(results) else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (Failure, OSError, http.client.HTTPException) as error:
        print(f"FAILED: {error}")
        sys.exit(2)
    except (EOFError, KeyboardInterrupt):
        print("\nStopped")
        sys.exit(2)
