# Maintainer scripts

The first two run once against a real Proxmox VE 9.1 or newer node. Neither changes any configuration.

## Record sample answers

`record-fixtures.pl` saves what the Proxmox API answers, for Rookery's tests. It removes names, addresses, tags, fingerprints and any text it does not recognize.

Copy the file to the node and run it there as root:

```bash
perl record-fixtures.pl
```

It writes up to 24 files to `./fixtures`. Some answers need Proxmox VE 9.2.4, a running container or a running VM with the guest agent, and the script says which ones are missing. Log messages, notes, tags, snapshot names, task errors, users and storage names are replaced. Read them before you share them. To record the permissions of a token instead of those of root, pass its ID:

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

## List the calls of Proxmox

`proxmox-calls.mjs` writes `server/tests/fixtures/pve-calls.json`: the privileges of Proxmox VE and every call of its API with what it checks. The tests compare the calls that Rookery serves with it. Run it again after a new version of Proxmox, and read what changed.

It reads two files from the sources of Proxmox:

```bash
node scripts/proxmox-calls.mjs pve-docs/api-viewer/apidata.js pve-access-control/src/PVE/AccessControl.pm > server/tests/fixtures/pve-calls.json
```
