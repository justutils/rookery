# Maintainer scripts

The first three run against a real Proxmox VE 9.1 or newer node. None changes any configuration.

## Record sample answers

`record-fixtures.pl` saves what the Proxmox API answers, for Rookery's tests. It removes names, addresses, tags, fingerprints and any text it does not recognize.

Copy the file to the node and run it there as root:

```bash
perl record-fixtures.pl
```

It writes up to 28 files to `./fixtures`. Some answers need Proxmox VE 9.2.4, a running container or a running VM with the guest agent, and the script says which ones are missing. Log messages, notes, tags, snapshot names, task errors, users and storage names are replaced. Read them before you share them. To record the permissions of a token instead of those of root, pass its ID:

```bash
perl record-fixtures.pl 'rookery@pve!panel'
```

## Check the console with a token

`check-console-token.py` answers one question: can an API token alone open a container console? Rookery's console depends on it.

You need a running container and a token with `VM.Console`. On the node, create a temporary user and token. Replace `102` with your container's ID:

```bash
pveum user add console-check@pve
pveum acl modify /vms/102 --users console-check@pve --roles PVEVMUser
pveum user token add console-check@pve test --privsep 0
```

The last command shows the secret once. To see the certificate fingerprint of the node:

```bash
pvenode cert info
```

Now run the check from a computer on the same network, or on the node itself:

```bash
python3 check-console-token.py
```

It prints `OK: console works with a token`, or `FAILED` and the reason. It opens the console and closes it without typing anything.

Then remove the temporary user and its token:

```bash
pveum user delete console-check@pve
```

## Check the API

`check-api.py` compares the API of Rookery with the one of a node. It sends every call that only reads to both, and prints the fields that differ. It never prints values.

You need a token of Rookery with `Datastore.Audit`, `Sys.Audit`, `Sys.Syslog`, `VM.Audit` and `VM.GuestAgent.Audit` on that node, and the token that Rookery uses there. Run it from a computer that reaches both:

```bash
python3 check-api.py
```

It shows the fingerprint of each certificate before it sends a token. A guest that starts or stops during the check can give a difference: run it again.

## List the calls of Proxmox

`proxmox-calls.mjs` writes `server/tests/fixtures/pve-calls.json`: the privileges of Proxmox VE and every call of its API with what it checks. The tests compare the calls that Rookery serves with it. Run it again after a new version of Proxmox, and read what changed.

It reads two files from the sources of Proxmox:

```bash
node scripts/proxmox-calls.mjs pve-docs/api-viewer/apidata.js pve-access-control/src/PVE/AccessControl.pm > server/tests/fixtures/pve-calls.json
```

## List the calls of PDM

`pdm-calls.mjs` writes `server/src/gateway/pdm-calls.json`: every call of Proxmox Datacenter Manager with its privilege, its parameters and the fields of its answer. Rookery reads from it the fields and the types of the answers in the format of PDM, and the tests compare the calls that it serves. Run it again after a new version of PDM, and read what changed.

```bash
curl -sSo apidoc.js https://pdm.proxmox.com/docs/api-viewer/apidoc.js
node scripts/pdm-calls.mjs apidoc.js > server/src/gateway/pdm-calls.json
```
