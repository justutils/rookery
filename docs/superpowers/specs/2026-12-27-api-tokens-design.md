# API tokens: design

This API stays as it is. The [design for replacing Proxmox Datacenter Manager](2026-12-30-pdm-parity-design.md) says when a call is added, and that it does not create or delete guests.

## Intent

The administrator creates a token in Rookery, gives it permissions, and calls Rookery as if it were one Proxmox VE server. Rookery passes the request to the right node. Scripts then need one token and one address for all the nodes, and the tokens of the nodes stay inside Rookery.

**Goals**
- **Transparent:** a client cannot tell it from a Proxmox cluster, for the calls that Rookery serves. Same addresses, port, header, field names, types, errors and status codes. Rookery adds no field, header or rule of its own.
- The same privilege names as Proxmox. Every privilege and call of Proxmox is known from the start, so later stages add calls without a new model.
- A token can be limited to one node or one guest, can expire, and can be revoked at once.

**Not goals**
- The whole Proxmox API. Only listed calls pass.
- Consoles, uploads, Proxmox logins and tickets.
- Powering on a node. Proxmox has no such call for a node on its own.

**It would be a failure if** a token could do more than it was given, or more than Rookery itself can do on the node.

## Approaches

| Approach | For | Against |
| --- | --- | --- |
| **A. One address, and the node's name chooses the node** (chosen) | Works like a Proxmox with several nodes. One address for everything | Two nodes can have the same VMID, so Rookery must make the IDs unique |
| B. One address for each node | No VMID is ever double | Many addresses. Some tools accept only a host name and a port |
| C. Only Rookery's own API | Simplest to build | Nothing written for Proxmox can use it |

A does not prevent adding B later.

## How it works

### Tokens
- The page **API tokens**, in the settings, lists them with name, permissions, expiry and last use.
- The full name is `rookery@pve!NAME`. The secret is a random UUID, as in Proxmox. It is shown once, and Rookery stores only its hash.
- Creating a token asks for the password of Rookery: an open page must not be enough to get access that lasts.
- Expiry is optional. Revoking works from the next request.

### Requests
- Port 8006, the one that clients of Proxmox try first, serves only `/api2`. The setting `api_listen` changes or closes it. The port of the pages, 8443, serves `/api2` too, for a reverse proxy.
- `https://ROOKERY/api2/json/...` with `Authorization: PVEAPIToken=rookery@pve!NAME=SECRET`.
- This header works only under `/api2`. The cookie of the pages never works there.
- Wrong tokens slow down their sender. This count is apart from the one of the login, so a broken script never locks out the administrator.
- Errors have the status, the text and the shape of Proxmox: 401 for a wrong token, 403 with `Permission check failed` and the privilege, 501 with `Method 'GET /...' not implemented` for a call that is not served. The errors of the nodes pass unchanged, except for names and IDs.
- A node that is off stays in the lists as `offline`, as in a cluster. Its guests stay in `/cluster/resources` with the status `unknown`. A request for it gives the same error that Proxmox gives for a node of the cluster that does not answer.

### Two checks
A request passes only if both allow it:
1. The token of Rookery has the privilege, for that node or guest.
2. The token of the node has it too. Proxmox checks this one.

The form shows when the node's token lacks a privilege that is being given.

### Permissions
- Each permission is a set of privileges with a place: every node, one node, or one guest of one node.
- A new token starts with `VM.Audit`, `Sys.Audit` and `Datastore.Audit` everywhere.
- A permission for one guest ends when the guest is deleted, or when another guest takes its VMID. Proxmox does the same when it destroys a guest.
- Lists show only what the token can read.
- Parameters are listed too, and the others are refused. Each option of a configuration needs its own privilege, as in Proxmox.

### IDs of the guests
Proxmox gives each guest an ID that is unique in its cluster. Rookery's nodes are independent, so two of them can both have a guest 100. Tools for Proxmox expect one number for one guest.

- Every node has a **prefix**, a number from 1 to 999. The ID in the API is the prefix followed by the real ID in six digits: guest 100 of node 2 is `2000100`. It is a valid Proxmox ID, because those go up to 999999999.
- Rookery gives the next free prefix when a node is added. The form of the node shows it and can change it, with a warning: scripts that use the old IDs stop working. The prefix of a removed node is not given to another one by itself.
- To clients this is the only ID. Every answer has it as a number: in the lists, in `id` such as `lxc/2000100`, and in the task IDs.
- Requests take only this ID. The prefix must be the one of the node in the address. Otherwise the answer is the one of Proxmox for a guest that does not exist, and a mistake never reaches another guest.
- The pages of Rookery keep showing the real ID, as in Proxmox. The page of each guest shows its ID for the API beside it.
- The names of the disks, such as `vm-100-disk-0`, keep the real ID, because that is their name on the node.
- A guest whose real ID is 1000000 or more is left out of the API, and its page says so.

| Considered | Why not |
| --- | --- |
| Real IDs, with the node always required | Tools that search by ID alone could act on the wrong guest |
| A new ID only for the double ones | An ID could change when a guest is made on another node |
| A prefix with letters, or an extra field with a readable ID | Not transparent: in Proxmox the ID is a number, and that field does not exist |

### Names of the nodes
- The name in the address is the one that Proxmox gives to the node.
- When two nodes have the same one, for example `pve`, Rookery asks for a different API name. Until then the API does not serve the second node.
- Rookery changes the name in the answers and in the task IDs too, so an answer can be used in the next request.

### Actions
- Guest actions and snapshots go through the jobs of Rookery. The pages show them, two actions never cross, and a guest stopped by the API raises no alarm.
- The answer is the task ID of Proxmox. A token can follow the tasks that it started, and all of them with `Sys.Audit`.
- Every action is recorded with the name of the token: time, call, node, guest and result. The page shows the last 1,000.

## Calls served at first

| Call | Privilege |
| --- | --- |
| `GET /version`, `GET /nodes`, `GET /cluster/resources`, `GET /access/permissions` | None. The lists hold what the token can read |
| `GET /cluster/status` | `Sys.Audit` on every node |
| `GET /nodes/{node}/status`, `/rrddata`, `/tasks`, `/apt/update`, `/apt/versions` | `Sys.Audit` |
| `GET /nodes/{node}/tasks/{upid}/status`, `/log` | `Sys.Audit`, or its own task |
| `GET /nodes/{node}/journal` | `Sys.Syslog` |
| `POST /nodes/{node}/status` | `Sys.PowerMgmt` |
| `GET /nodes/{node}/storage` | `Datastore.Audit` |
| `GET /nodes/{node}/lxc`, `/qemu` | `VM.Audit` |
| `GET .../{vmid}/status/current`, `/config`, `/pending`, `/snapshot`, `/feature`, `/interfaces` (containers) | `VM.Audit` |
| `GET .../qemu/{vmid}/agent/network-get-interfaces` | `VM.GuestAgent.Audit` |
| `POST .../{vmid}/status/start`, `/shutdown`, `/stop`, `/reboot` | `VM.PowerMgmt` |
| `POST .../{vmid}/snapshot`, `DELETE .../snapshot/{name}` | `VM.Snapshot` |
| `POST .../snapshot/{name}/rollback` | `VM.Snapshot` or `VM.Snapshot.Rollback` |
| `PUT .../{vmid}/config`: name, notes, tags, start at boot, cores, RAM, swap | `VM.Config.Options`, `.CPU`, `.Memory`, `.Network`, by option |

`GET /version` gives the oldest version among the nodes, so a tool never expects more than all of them have.

The answers are compared with recorded answers of real nodes, field by field, in the tests.

## Census of the privileges

Source: `api-viewer/apidata.js` of `pve-docs` and `AccessControl.pm` of `pve-access-control` 9.2.6. They have 47 privileges and 716 calls. A script extracts them into a file of the repository. A test compares every served call with that file, so a wrong privilege does not pass. After a new version of Proxmox, running the script shows what changed.

The form lists all 47. Those with no served call yet are visible and closed. They cannot be given in advance: a token created today must not gain power with an update.

| Group | Used at first | Not served, for creation, disks and backup | Known, no plan |
| --- | --- | --- | --- |
| `VM` | `Audit`, `PowerMgmt`, `Snapshot`, `Snapshot.Rollback`, `Config.Options`, `Config.CPU`, `Config.Memory`, `Config.Network`, `GuestAgent.Audit` | `Allocate`, `Clone`, `Backup`, `Config.Disk`, `Config.CDROM`, `Config.HWType`, `Config.Cloudinit` | `Console`, `Migrate`, `Replicate`, `GuestAgent.Unrestricted`, `GuestAgent.FileRead`, `GuestAgent.FileWrite`, `GuestAgent.FileSystemMgmt` |
| `Sys` | `Audit`, `PowerMgmt`, `Syslog` | | `Modify`, `Console`, `Incoming`, `AccessNetwork` |
| `Datastore` | `Audit` | `AllocateSpace`, `AllocateTemplate` | `Allocate` |
| `SDN` | | `Use` | `Audit`, `Allocate` |
| `Pool` | | | `Audit`, `Allocate` |
| `Mapping` | | | `Audit`, `Use`, `Modify` |
| `User`, `Group`, `Realm`, `Permissions` | | | `User.Modify`, `Group.Allocate`, `Realm.Allocate`, `Realm.AllocateUser`, `Permissions.Modify` |

## Left to the builder

File layout, table layout, the format of the extracted file, and the look of the page within the present style.
