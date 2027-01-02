# API

Programs can read and drive your nodes through Rookery. A script needs one address and one token. Rookery passes each request to the right node, and the tokens of the nodes never leave it.

There are two formats, so programs that already know one of them can work without changes:

| | Format of Proxmox VE | Format of PDM |
| --- | --- | --- |
| For programs made for | Proxmox VE | Proxmox Datacenter Manager, PDM below |
| Your nodes are | One cluster | One remote each |
| IDs of the guests | With the prefix of the node, such as 1000102 | The real ones, such as 102 |
| First word of the header | `PVEAPIToken` | `PDMAPIToken` |
| Ports | 8006 and 8443 | 8443 |
| Example | `/nodes/node-a/lxc/1000102/status/start` | `/pve/remotes/node-a/lxc/102/start` |

For a new script, the format of PDM is the simpler one: each node has its own guests, and their IDs are those that you see in Proxmox. Both do the same things in the same way, with the same tokens.

Only the calls listed here are served. Rookery adds no fields of its own to the answers.

## Create a token

1. Open **Settings**, then **API tokens**, and choose **New token**.
2. Give it a name. It becomes `rookery@pve!NAME` in one format and `rookery@pdm!NAME` in the other.
3. Choose what it can do, and where: on every node, on one node or on one guest. The privileges are those of Proxmox. A new token starts with the three that only read.
4. Enter the password of Rookery.

The secret is shown once. Rookery keeps only its hash. To replace a secret, revoke the token and create another.

A request passes only if the token of Rookery allows it and the token of the node allows it too. The form says what the token of a node lacks.

A permission for one guest ends when the guest is deleted. A new guest with the same ID does not get it, even with the same name: before each call, Rookery asks the node when the guest was made. Older containers do not say it, and for them the network cards tell. So the permission also ends when you restore a guest from a backup, or when you replace all the network cards of an older container. Then edit the token and give it again.

## Call it

The API answers at two addresses:

| Address | For |
| --- | --- |
| `https://ROOKERY:8443/api2/json` | Both formats. It is the port of the pages, and also the one that PDM uses |
| `https://ROOKERY:8006/api2/json` | Programs that expect the port of Proxmox VE. Only its format answers there |

The first word of the header chooses the format. In both, a space can take the place of the first `=`. Take care of what stands before the secret: `=` for Proxmox VE, `:` for PDM.

```sh
curl -H 'Authorization: PDMAPIToken=rookery@pdm!reader:SECRET' \
  https://ROOKERY:8443/api2/json/resources/list

curl -H 'Authorization: PVEAPIToken=rookery@pve!reader=SECRET' \
  https://ROOKERY:8006/api2/json/cluster/resources
```

Programs check the certificate, and they do not know the one that Rookery makes for itself. Choose one of these:

- Give Rookery a certificate that your computers trust, with `tls_cert` and `tls_key` in `/etc/rookery/config.toml`.
- Call the address of your reverse proxy, if it has such a certificate.
- In a program that asks for a fingerprint, as many do for Proxmox, enter the one of the certificate of Rookery. The browser shows it.

With `curl`, the option `-k` skips the check. Then someone between the two computers can take the token, so use it only for a trial on your own network.

## Actions

The actions of a token appear in the pages of Rookery like yours, and two actions on one guest never cross. A guest that a token stops raises no alarm. The page of the tokens lists the last 1,000 changes that tokens asked for, also the refused ones. It keeps the names of the parameters and not their values.

Rookery never repeats an action. When the connection breaks before the answer, nobody knows if the node did it, so look before you ask again. The error is 596 in the format of Proxmox VE. In the one of PDM it is 400, and the text says `the node may have done it`.

## Behind a reverse proxy

Forward `/api2` to port 8443 with HTTPS, and leave the header `Authorization` as it is. With Caddy, for a site that already leads to Rookery there is nothing to add.

## Close it

Without tokens the API answers 401 to every request. To close port 8006 too, set this in `/etc/rookery/config.toml` and restart the service:

```toml
api_listen = "off"
```

An address there, such as `"192.0.2.5:8006"`, moves it.

## Limits

- No logins with name and password, as in Proxmox and PDM: only tokens. So `proxmox-datacenter-manager-client`, which always signs in with a password, does not work.
- No consoles, uploads, backups, or creating and deleting guests. Their privileges are in the form, closed.
- Every wrong token waits before its answer, so guessing is slow.
- In the format of Proxmox VE, names of disks in task logs and lines that repeat a command keep the real IDs.
- Without `Sys.Audit`, a token sees its own last 10,000 tasks.
- Rookery passes tags as they are. Give its token on the nodes only the privileges of the [installation guide](installation.md#4-create-a-token-on-each-node): with `Sys.Modify` there, a program could also set the tags that Proxmox reserves.
- A program that asks for more than these calls may work in part. If you use one, compare the calls that it makes with this page.

To compare the answers of Rookery with those of your node, see [Check the API](../scripts/README.md#check-the-api).

# The format of Proxmox VE

This starts container 102 on the node with prefix 1:

```sh
curl -X POST \
  -H 'Authorization: PVEAPIToken=rookery@pve!power=SECRET' \
  https://ROOKERY:8006/api2/json/nodes/node-a/lxc/1000102/status/start
```

The answer is the ID of the task, as in Proxmox. Ask `/nodes/node-a/tasks/ID/status` for its result.

## IDs of the guests

In Proxmox an ID belongs to one guest in the whole cluster. Your nodes are independent, so two of them can have a guest 102. In the API each node has a prefix from 1 to 999, and the ID is the prefix followed by the real ID in six digits:

| Node | Prefix | Guest | ID in the API |
| --- | --- | --- | --- |
| `node-a` | 1 | 102 | 1000102 |
| `node-b` | 2 | 102 | 2000102 |

- The page of each guest shows its ID in the API.
- Requests take only this ID. With the real one, or with the prefix of another node, the guest does not exist.
- Rookery gives the prefix when you add a node. You can change it in **Advanced**, in the form of the node. The scripts that use the old IDs then stop working.
- Names of disks, such as `vm-102-disk-0`, keep the real ID.
- A guest whose real ID is 1000000 or more is not in the API.

## Names of the nodes

The name in the address is the one that the node has in Proxmox. When two nodes have the same one, the API leaves out the one added later, and the page of the tokens says so. Give it a **Name in the API**, in **Advanced**. The same name is the one of the remote in the format of PDM.

A node that is off stays in the lists as `offline`, and its guests as `unknown`. A request for it fails with status 595. The API cannot power on a node, because Proxmox has no such call.

## Served calls

`TYPE` is `lxc` for containers and `qemu` for VMs. Any other call answers 501.

### Read

| Call | Privilege |
| --- | --- |
| `GET /version` | None. It is the oldest version among the nodes |
| `GET /nodes` | None |
| `GET /access/permissions` | None |
| `GET /cluster/resources` | None. The list holds what the token can read |
| `GET /cluster/status` | `Sys.Audit` on every node |
| `GET /nodes/{node}/status` | `Sys.Audit` |
| `GET /nodes/{node}/config` | `Sys.Audit`. The notes of the node are its `description` |
| `GET /nodes/{node}/rrddata` | `Sys.Audit` |
| `GET /nodes/{node}/apt/update` | `Sys.Audit` |
| `GET /nodes/{node}/apt/versions` | `Sys.Audit` |
| `GET /nodes/{node}/apt/history` | `Sys.Audit`. This and the next three need Proxmox VE 9.2.31 |
| `GET /nodes/{node}/apt/transaction-changelogs` | `Sys.Audit` |
| `GET /nodes/{node}/apt/installed-changelog` | `Sys.Audit` |
| `GET /nodes/{node}/apt/termlog` | `Sys.Syslog` |
| `GET /nodes/{node}/apt/repositories` | `Sys.Audit` |
| `GET /nodes/{node}/journal` | `Sys.Syslog` |
| `GET /nodes/{node}/storage` | `Datastore.Audit` |
| `GET /nodes/{node}/tasks` | `Sys.Audit`. Without it, only the tasks that the token started |
| `GET /nodes/{node}/tasks/{upid}/status` | `Sys.Audit`, or the token started it |
| `GET /nodes/{node}/tasks/{upid}/log` | `Sys.Audit`, or the token started it |
| `GET /nodes/{node}/TYPE` | `VM.Audit` |
| `GET /nodes/{node}/TYPE/{vmid}/status/current` | `VM.Audit` |
| `GET /nodes/{node}/TYPE/{vmid}/config` | `VM.Audit` |
| `GET /nodes/{node}/TYPE/{vmid}/pending` | `VM.Audit` |
| `GET /nodes/{node}/TYPE/{vmid}/rrddata` | `VM.Audit` |
| `GET /nodes/{node}/TYPE/{vmid}/snapshot` | `VM.Audit` |
| `GET /nodes/{node}/TYPE/{vmid}/feature` | `VM.Audit` |
| `GET /nodes/{node}/lxc/{vmid}/interfaces` | `VM.Audit` |
| `GET /nodes/{node}/qemu/{vmid}/agent/network-get-interfaces` | `VM.GuestAgent.Audit` |

### Change

| Call | Privilege |
| --- | --- |
| `POST /nodes/{node}/status` | `Sys.PowerMgmt`. Shuts down or reboots the node |
| `POST /nodes/{node}/TYPE/{vmid}/status/start` | `VM.PowerMgmt` |
| `POST /nodes/{node}/TYPE/{vmid}/status/shutdown` | `VM.PowerMgmt` |
| `POST /nodes/{node}/TYPE/{vmid}/status/stop` | `VM.PowerMgmt` |
| `POST /nodes/{node}/TYPE/{vmid}/status/reboot` | `VM.PowerMgmt` |
| `POST /nodes/{node}/qemu/{vmid}/status/reset` | `VM.PowerMgmt` |
| `POST /nodes/{node}/qemu/{vmid}/status/suspend` | `VM.PowerMgmt`. With `todisk` also `VM.Config.Disk` and `Datastore.AllocateSpace` |
| `POST /nodes/{node}/qemu/{vmid}/status/resume` | `VM.PowerMgmt` |
| `POST /nodes/{node}/TYPE/{vmid}/snapshot` | `VM.Snapshot` |
| `DELETE /nodes/{node}/TYPE/{vmid}/snapshot/{snapname}` | `VM.Snapshot` |
| `POST /nodes/{node}/TYPE/{vmid}/snapshot/{snapname}/rollback` | `VM.Snapshot` or `VM.Snapshot.Rollback`. Also `VM.PowerMgmt` when it stops or starts the guest |
| `PUT /nodes/{node}/TYPE/{vmid}/config` | One for each option, as below |
| `POST /nodes/{node}/qemu/{vmid}/config` | One for each option, as below |

| Options of the configuration | Privilege |
| --- | --- |
| `cores`, `sockets` | `VM.Config.CPU` |
| `memory`, `swap` | `VM.Config.Memory` |
| `hostname` of a container | `VM.Config.Network` |
| `name` of a VM, `description`, `tags`, `onboot` | `VM.Config.Options` |

Other options are refused, and so are parameters that these calls do not serve, such as `skiplock`.

# The format of PDM

This starts container 102 of the remote `node-a`:

```sh
curl -X POST \
  -H 'Authorization: PDMAPIToken=rookery@pdm!power:SECRET' \
  https://ROOKERY:8443/api2/json/pve/remotes/node-a/lxc/102/start
```

The answer is `pve:node-a!UPID:...`. Ask `/pve/remotes/node-a/tasks/pve:node-a!UPID:.../status` for its result. With `wait=1`, the answer comes when the task ends.

- The remote has the **Name in the API** of the node. PDM takes names of 2 to 32 characters, so a node with another name is not in this format, and the page of the tokens says so.
- Inside a remote, `node` is the name that the node has in Proxmox. Where it is optional you can leave it out, because a remote has one node.
- A node that is off stays in the lists of remotes. In `/resources/list` it has an `error` in place of its resources, and any other request for it fails.
- An error is a line of text. Almost all have status 400, as in PDM: 401 is for a wrong token, 403 for a missing permission, 404 for a remote or an address that does not exist.
- When a node does not send a field that PDM always gives, the answer is an error that names the field.
- `/access/permissions` names a privilege of PDM only if the token has all those of Proxmox VE that it stands for.
- The summary of the updates is what Rookery last read, so it asks nothing to the nodes. It has no `repository-status`, and a node that lists its updates only to root is an `error` until somebody checks it from the page of the updates.
- The folders are the groups of the nodes. PDM has a narrower rule for their names: letters, digits, `.`, `-` and `_`, with no space. A node in a group with another name has no folder in this format. The folders change only from the pages of Rookery.
- `search` of `/resources/list` has the terms of PDM, such as `+type:lxc +tag:web`, without `view:`. A node that is off stays in the answer with its `error`, unless the search asks for another remote.
- `/resources/top-entities` orders ten entries by their history, and the busiest is the last one, as in PDM. Rookery keeps the history for a minute. What has none is left out. The lists of network, disks and storages answer 400.
- No call changes the notes of a node, because only root can.
- No call checks for updates or installs them. The node lets only root do it, and Rookery asks for that password on its pages.
- `/remotes/tasks/list` has the newest 1000 tasks of the nodes together. Beyond that it answers 400, and `limit=0` stops there. A node that does not answer is left out. `vmid` needs `remote`, as in PDM.
- The saved views of Rookery are only for its pages. They join their filters with "and" and can have a text and a state, while PDM joins its rules with "or", so some would show other guests there. For this reason `/config/views` answers 501 and the parameter `view` answers 400.
- Of the parameters, these are not served: `view` of every call, `folder` and `include-kernel` of `/remotes/updates/summary`, `path` and `auth-id` of `/access/permissions`.

## Calls in the format of PDM

`TYPE` is `lxc` for containers and `qemu` for VMs. The privileges have the names that you choose in the form. Any other call of PDM answers 501.

### Read

| Call | Privilege |
| --- | --- |
| `GET /ping` | None |
| `GET /version` | None. It is the version of PDM that Rookery follows |
| `GET /access/permissions` | None |
| `GET /config/folders` | None. The list holds the groups with a node that the token reaches |
| `GET /remotes/remote` | None. The list holds the nodes with `Sys.Audit` |
| `GET /remotes/remote/{id}/config` | `Sys.Audit` |
| `GET /remotes/remote/{id}/version` | `Sys.Audit`. It is the version of the node |
| `GET /resources/list` | None. The list holds what the token can read |
| `GET /pve/remotes` | None. The list holds the nodes where the token can do something |
| `GET /pve/remotes/{remote}/resources` | None. The list holds what the token can read |
| `GET /pve/remotes/{remote}/cluster-nextid` | `VM.Audit`. The first free ID of that node |
| `GET /pve/remotes/{remote}/cluster-status` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/nodes` | None |
| `GET /pve/remotes/{remote}/nodes/{node}/status` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/nodes/{node}/config` | `Sys.Audit`. The notes of the node are its `description` |
| `GET /pve/remotes/{remote}/nodes/{node}/rrddata` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/nodes/{node}/storage` | `Datastore.Audit` |
| `GET /pve/remotes/{remote}/nodes/{node}/apt/update` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/nodes/{node}/apt/history` | `Sys.Audit`. This and the next three need Proxmox VE 9.2.31 |
| `GET /pve/remotes/{remote}/nodes/{node}/apt/transaction-changelogs` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/nodes/{node}/apt/installed-changelog` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/nodes/{node}/apt/termlog` | `Sys.Syslog` |
| `GET /pve/remotes/{remote}/nodes/{node}/apt/repositories` | `Sys.Audit` |
| `GET /pve/remotes/{remote}/updates` | `Sys.Audit` |
| `GET /remotes/updates/summary` | None. The list holds the nodes with `Sys.Audit` |
| `GET /resources/top-entities` | None. The lists hold what the token can read. Only those of CPU and memory |
| `GET /remotes/tasks/list` | `Sys.Audit` on each node. Without it, only the tasks that the token started there |
| `GET /pve/remotes/{remote}/tasks` | `Sys.Audit`. Without it, only the tasks that the token started |
| `GET /pve/remotes/{remote}/tasks/{upid}/status` | `Sys.Audit`, or the token started it |
| `GET /pve/remotes/{remote}/tasks/{upid}/log` | `Sys.Audit`, or the token started it |
| `GET /pve/remotes/{remote}/TYPE` | `VM.Audit` |
| `GET /pve/remotes/{remote}/TYPE/{vmid}/status` | `VM.Audit` |
| `GET /pve/remotes/{remote}/TYPE/{vmid}/config` | `VM.Audit` |
| `GET /pve/remotes/{remote}/TYPE/{vmid}/pending` | `VM.Audit` |
| `GET /pve/remotes/{remote}/TYPE/{vmid}/rrddata` | `VM.Audit` |
| `GET /pve/remotes/{remote}/TYPE/{vmid}/snapshot` | `VM.Audit` |

### Change

| Call | Privilege |
| --- | --- |
| `POST /pve/remotes/{remote}/nodes/{node}/status` | `Sys.PowerMgmt`. Shuts down or reboots the node |
| `POST /pve/remotes/{remote}/TYPE/{vmid}/start` | `VM.PowerMgmt` |
| `POST /pve/remotes/{remote}/TYPE/{vmid}/shutdown` | `VM.PowerMgmt` |
| `POST /pve/remotes/{remote}/TYPE/{vmid}/stop` | `VM.PowerMgmt` |
| `POST /pve/remotes/{remote}/TYPE/{vmid}/reboot` | `VM.PowerMgmt` |
| `POST /pve/remotes/{remote}/qemu/{vmid}/reset` | `VM.PowerMgmt` |
| `POST /pve/remotes/{remote}/qemu/{vmid}/suspend` | `VM.PowerMgmt`. With `todisk` also `VM.Config.Disk` and `Datastore.AllocateSpace` |
| `POST /pve/remotes/{remote}/qemu/{vmid}/resume` | `VM.PowerMgmt` |
| `POST /pve/remotes/{remote}/TYPE/{vmid}/snapshot` | `VM.Snapshot` |
| `DELETE /pve/remotes/{remote}/TYPE/{vmid}/snapshot/{snapname}` | `VM.Snapshot` |
| `POST /pve/remotes/{remote}/TYPE/{vmid}/snapshot/{snapname}/rollback` | As in the other format |
| `POST /pve/remotes/{remote}/bulk-action/guest/start` | `VM.PowerMgmt` on each guest in `vms` |
| `POST /pve/remotes/{remote}/bulk-action/guest/shutdown` | `VM.PowerMgmt` on each guest in `vms` |
| `POST /pve/remotes/{remote}/bulk-action/guest/hibernate` | `VM.PowerMgmt`, `VM.Config.Disk` and `Datastore.AllocateSpace` on each guest in `vms` |
| `PUT /pve/remotes/{remote}/TYPE/{vmid}/config` | One for each option, as in the other format |
