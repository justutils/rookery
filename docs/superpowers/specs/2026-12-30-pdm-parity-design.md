# In place of Proxmox Datacenter Manager: design

Status: waiting for approval, 2026-12-30.

## Why

Rookery began as a replacement for Proxmox Datacenter Manager, PDM below. The API that imitates Proxmox VE then started to pull it in another direction. This document sets the direction again:

- **Rookery replaces PDM.** Whoever uses PDM for independent Proxmox VE nodes finds the same functions here, and an API with the same addresses and answers.
- **Rookery also speaks as Proxmox VE** where that fits without tricks, so programs written for Proxmox work with it too.
- **It keeps what PDM does not have:** nodes that are off on purpose, creating and deleting guests, links to web pages.

It would be a failure if the same function were written once for each API, or if a program got a success for something that did not happen.

## Approaches

| Approach | For | Against |
| --- | --- | --- |
| **A. One core with thin faces**: the format of PDM first, the one of Proxmox VE as an extra (chosen) | A function is written once. Each face stays small | The present API must first move onto the core |
| B. Only the format of Proxmox VE | Already there | The IDs need a prefix, and creating or asking for a free ID has no clear node |
| C. An API of our own, besides the one of Proxmox VE | Free to choose everything | A third format that nobody knows |

## One core, no copies

This rule binds every stage.

```
pages of Rookery ─┐
format of PDM    ─┼─>  core actions  ─>  API of each node
format of PVE    ─┘
```

- **A core action** takes a node, a guest with its real ID, and typed options. It checks the permission, calls the node and returns the result with real names and IDs. It knows no format.
- **A face** is a table: address, core action, accepted parameters. Around it there are only the translation of names and IDs, and the shape of answers and errors.
- **Shared by the faces:** tokens, permissions, expiry, delay after a wrong token, record of the changes, limits on size, reading of the parameters.
- **Permissions are stored once,** with the names of Proxmox VE, as today. The privileges of PDM are a translation of them, not a second list.
- The pages keep what only they have, such as turning on the node first or asking for a confirmation. Below that they use the same core actions.
- One set of tests runs every action through both faces, for allowed and refused tokens. A new action without them does not pass.

The present gateway moves onto the core first, with no change that a client can see. Its tests must pass as they are.

## The format of PDM

Source: the API description of PDM 1.2.2, `api-viewer/apidoc.js` of its documentation. Without the indexes it has 324 calls. A script extracts names, parameters and answers into a file of the repository, and a test compares every served call with it, as is done for Proxmox VE.

### Addresses and names
- `https://ROOKERY:8443/api2/json/...`. PDM uses the same port.
- Each node of Rookery is a **remote** with one node. Example: `POST /pve/remotes/node-a/lxc/102/start`.
- The name of the remote is the **name in the API** that the node has already, so there is one name to choose for both formats. PDM accepts 2 to 32 characters. A node with a longer name is left out of this format until it gets a shorter one, and the page of the tokens says so.
- Guests keep their real ID. No prefix.
- `node` is optional, as in PDM. If given, it must be the name of that node.
- `cluster-nextid` answers with the first free ID of that node.

### Which format answers
Both formats live under `/api2/json`, and some addresses are in both with different answers, such as `/version`, `/nodes` and `/access/permissions`. The word in the `Authorization` header decides: `PDMAPIToken` for PDM, `PVEAPIToken` for Proxmox VE. The present programs change nothing. Port 8006 keeps serving only the format of Proxmox VE.

### Tokens
- One token works with both formats. In this one its name is `rookery@pdm!NAME`, and the secret is the same.
- No login with a user and a password, so no tickets.
- The exact form of the header is checked in the source of PDM before it is written, because its guide leaves a doubt.

### Privileges

| PDM | Proxmox VE, as stored |
| --- | --- |
| `Resource.Audit` | `VM.Audit` on a guest, `Sys.Audit` on a node, `Datastore.Audit` on a storage |
| `Resource.PowerManagement` | `VM.PowerMgmt` |
| `Sys.PowerManagement` | `Sys.PowerMgmt` |
| `Resource.Manage` | `VM.Snapshot` for snapshots, `VM.PowerMgmt` for reset, pause and resume |
| `Resource.Modify` | The one of each option, as today |
| `Resource.Migrate` | `VM.Migrate` |
| `Sys.Console` | `VM.Console` on a guest, `Sys.Console` on a node |

A served call that needs a privilege outside this table is a mistake of the plan, not a reason to let it pass.

### Calls that are not served
They answer 501 and say so. The guide lists what is served, version by version. An answer never invents a value: a field that Rookery does not know is left out if PDM marks it as optional. If it is required and unknown, the call is not served.

## The format of Proxmox VE

- It stays as it is, with the prefix in the IDs.
- A new action is added here only if the address, the parameters and the answer of Proxmox VE say everything that is needed. If something must be guessed, it is left out.
- So it does not create or delete guests, and does not serve `/cluster/nextid`: that call does not say for which node.

## Creating and deleting guests

PDM 1.2.2 has the privileges but no call for either. In Rookery they stay in the pages. An API for them needs its own decision.

## Versions

Each version can be used on its own. Pages and API of a function come together. The numbers can change, the order matters.

| Version | Pages | API in the format of PDM |
| --- | --- | --- |
| **0.5: the API** | Name in the API and served formats on the page of the tokens | What Rookery does today: remotes, resources, nodes, guests, power, snapshots, configuration, storages, history, tasks, list of node updates, free ID |
| **0.6: updates of nodes** | Install them, with changelog and history | The calls about packages of nodes |
| **0.7: updates of guests** | The agent, as in the first design | None, PDM has no such function |
| **0.8: daily work** | Search with filters, actions on many guests, reset, pause and hibernate, all tasks in one list, groups of nodes, saved views, lists of the busiest guests, notes of nodes | The same |
| **0.9: moving guests** | From one node to another, without a cluster | Remote migration, and the list of those that run |
| **0.10: consoles and network** | Shell of a node. Network, firewall and SDN: read, then the options that PDM changes | Consoles, firewall, network, SDN |
| **Later, each with its own decision** | Several users with roles, Proxmox Backup Server, status of subscriptions | The same |

The numbered stage 5 of the first design becomes versions 0.6 and 0.7.

Two versions need their own design before the code:
- **0.9.** To move a guest, the source node receives a token of the target node. Today a token never leaves Rookery, so this needs a careful choice.
- **0.10.** A console opened by a program gives full control of a guest.

### Left out

| Function of PDM | Reason |
| --- | --- |
| Migration inside a cluster, high availability, EVPN across clusters | They need a cluster. Rookery is for nodes without one |
| Ceph | It needs several nodes that work together |
| Automated installation of new hosts, register of subscription keys | They are products of their own |
| Management of the machine of PDM: its network, time, certificates, packages | PDM is an operating system. Rookery is a package on yours |

A program that uses only these calls cannot move to Rookery.

## How it is checked

- Every served call is compared with the description of PDM: parameters, required fields, types.
- The same tests of permission for both formats, including tokens limited to one guest.
- The command `proxmox-datacenter-manager-client`, if it accepts a token, is tried against Rookery in the development environment.
- The plugin Noctalia Workloads and `scripts/check-api.py` must keep working without changes.
- Nothing is called compatible with a real node until someone has tried it there.

## Left to the builder

Names of the modules, form of the tables, format of the extracted file, order of the calls inside a version.
