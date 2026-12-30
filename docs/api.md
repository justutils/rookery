# API

Rookery answers to programs made for Proxmox VE as if it were one Proxmox with all your nodes. A script needs one address and one token. Rookery passes each request to the right node, and the tokens of the nodes never leave it.

Only the calls listed here are served. Rookery adds no fields of its own to the answers.

## Create a token

1. Open **Settings**, then **API tokens**, and choose **New token**.
2. Give it a name. It becomes `rookery@pve!NAME`.
3. Choose what it can do, and where: on every node, on one node or on one guest. The privileges are those of Proxmox. A new token starts with the three that only read.
4. Enter the password of Rookery.

The secret is shown once. Rookery keeps only its hash. To replace a secret, revoke the token and create another.

A request passes only if the token of Rookery allows it and the token of the node allows it too. The form says what the token of a node lacks.

A permission for one guest ends when the guest is deleted. A new guest with the same ID does not get it, even with the same name: before each call, Rookery asks the node when the guest was made. Older containers do not say it, and for them the network cards tell. So the permission also ends when you restore a guest from a backup, or when you replace all the network cards of an older container. Then edit the token and give it again.

## Call it

The API answers at two addresses:

| Address | For |
| --- | --- |
| `https://ROOKERY:8006/api2/json` | Programs that expect the port of Proxmox. Nothing else answers there |
| `https://ROOKERY:8443/api2/json` | The port of the pages, for example behind a reverse proxy |

The header is the one of Proxmox:

```sh
curl -H 'Authorization: PVEAPIToken=rookery@pve!reader=SECRET' \
  https://ROOKERY:8006/api2/json/cluster/resources
```

Programs check the certificate, and they do not know the one that Rookery makes for itself. Choose one of these:

- Give Rookery a certificate that your computers trust, with `tls_cert` and `tls_key` in `/etc/rookery/config.toml`.
- Call the address of your reverse proxy, if it has such a certificate.
- In a program that asks for a fingerprint, as many do for Proxmox, enter the one of the certificate of Rookery. The browser shows it.

With `curl`, the option `-k` skips the check. Then someone between the two computers can take the token, so use it only for a trial on your own network.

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

The name in the address is the one that the node has in Proxmox. When two nodes have the same one, the API leaves out the one added later, and the page of the tokens says so. Give it a **Name in the API**, in **Advanced**.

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
| `GET /nodes/{node}/rrddata` | `Sys.Audit` |
| `GET /nodes/{node}/apt/update` | `Sys.Audit` |
| `GET /nodes/{node}/apt/versions` | `Sys.Audit` |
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

## Actions

The actions of a token appear in the pages of Rookery like yours, and two actions on one guest never cross. A guest that a token stops raises no alarm. The page of the tokens lists the last 1,000 changes that tokens asked for, also the refused ones. It keeps the names of the parameters and not their values.

Rookery never repeats an action. When the connection breaks before the answer, the error is 596: the node may have done it, so look before you ask again.

## Behind a reverse proxy

Forward `/api2` to port 8443 with HTTPS, and leave the header `Authorization` as it is. With Caddy, for a site that already leads to Rookery there is nothing to add.

## Close it

Without tokens the API answers 401 to every request. To close port 8006 too, set this in `/etc/rookery/config.toml` and restart the service:

```toml
api_listen = "off"
```

An address there, such as `"192.0.2.5:8006"`, moves it.

## Limits

- No Proxmox logins and tickets, consoles, uploads, backups, or creating and deleting guests. Their privileges are in the form, closed.
- Every wrong token waits before its answer, so guessing is slow.
- In task logs, names of disks and lines that repeat a command keep the real IDs.
- Without `Sys.Audit`, a token sees its own last 10,000 tasks.
- Rookery passes tags as they are. Give its token on the nodes only the privileges of the [installation guide](installation.md#4-create-a-token-on-each-node): with `Sys.Modify` there, a program could also set the tags that Proxmox reserves.
- A program that asks for more than these calls may work in part. If you use one, compare the calls that it makes with this page.

To compare the answers of Rookery with those of your node, see [Check the API](../scripts/README.md#check-the-api).
