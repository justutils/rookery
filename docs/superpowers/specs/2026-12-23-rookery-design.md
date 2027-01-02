# Rookery: design

Date: 2026-12-23. Status: approved on 2026-12-27.

## Why

Rookery is for people who manage several independent Proxmox VE nodes that are not joined in a cluster: in an office, a lab, different sites or at home. Some nodes are always on, others are powered on only when needed. A cluster is often a poor fit there: with few nodes, the ones that are off cost the cluster its quorum.

Proxmox Datacenter Manager 1.2 connects separate servers, but it does not create VMs and containers. Its widgets cannot be bound to a single node. A server that is off on purpose shows as unreachable.

People need one place to see and manage everything, including nodes that are not always on. The project is open source.

## Goals

1. Manage N Proxmox servers: add, edit and remove them from the console.
2. A dashboard of widgets. Each widget covers one node or all of them.
3. Decide per server, and per VM or container, whether being off is an error.
4. Power servers on and off.
5. Create and manage VMs and containers.
6. Read logs.
7. See and install updates for nodes, VMs and containers.
8. Stay light.

## Non-goals

- Proxmox clusters, Ceph, SDN, firewall, storage management, Proxmox users. A link opens the node's own interface for those.
- Proxmox Backup Server.
- Several users with different permissions. There is one administrator.
- Configuration inside guests, apart from updates. That stays with tools such as Ansible.
- Backups, for now.
- External notifications. In the first version, errors show only in the console.

## What would make it fail

- Becoming a copy of the Proxmox interface.
- Reporting a server that is off on purpose as broken.
- Showing old data as if it were current.
- Letting a token leave the server.

## Constraints

- Runs in an unprivileged Debian LXC container on an always-on server, which may have few resources.
- Memory target: under 64 MB idle with two nodes connected. Measured from the cgroup, not with `free`.
- Used on a local network or VPN. Never exposed to the internet.
- Minimum supported version: Proxmox VE 9.1.
- The repository is public. No real IP addresses, server names, MAC addresses or tokens in code, examples or tests.
- All documentation is in English. The interface is in English and Italian.

## Approaches considered

| Approach | For | Against |
|---|---|---|
| **Rust server, TypeScript interface** | One executable, low memory | Slow builds |
| Go server, TypeScript interface | One executable, fast builds | One more language to maintain, slightly more memory |
| Desktop app | No server to install | No phone access, no monitoring while the computer is off |
| Fork of Proxmox Datacenter Manager | Console, snapshots and migration already there | About 130,000 lines, a Rust browser interface, no guest creation, every release to merge |

**Chosen:** our own version, with a Rust server and a TypeScript interface.

Proxmox Datacenter Manager stays a reference for the console, certificate fingerprints and migration between nodes. Any copied code credits its origin. Proxmox's `pve-api-types` library does not cover guest creation and is not on crates.io, so Rookery has a small client with only the calls it uses.

License: AGPL-3.0-or-later.

## Structure

```
browser  <->  Rookery  <->  API of each Proxmox node, port 8006
                 |
              SQLite
```

- One executable with the web pages embedded.
- The browser talks only to Rookery. Tokens never reach the browser.
- Each node has its own poller. A slow or stopped node does not delay the others.
- The browser receives updates in real time.

## Proxmox servers

Each server stores: display name, address, port, certificate fingerprint, API token, mode, and the MAC and broadcast addresses used to wake it.

**Add.** Rookery reads the certificate fingerprint and shows it. The user confirms it. Rookery then tests the token, lists missing permissions and saves.

**Edit.** Changing the address or fingerprint needs a new confirmation of the fingerprint.

**Remove.** Asks for confirmation. Removes the server and its widgets from Rookery. Changes nothing on Proxmox and reminds the user to revoke the token.

If an address belongs to a cluster, Rookery refuses it and says why. Only standalone nodes are supported.

### Status

| Mode | Reachable | Unreachable |
|---|---|---|
| Always on | Green, "on" | Red, "error" |
| On demand | Green, "on" | Grey, "off" |

- One poll every 10 seconds. After 3 failed polls in a row the node counts as unreachable.
- If the node answers but the token or certificate is not valid, it is always an error, in both modes.
- An always-on server that was shut down from Rookery turns grey and reads "stopped by you". The normal rule returns as soon as it answers again. This intent is saved, so it survives a restart of Rookery.
- While a requested power-on or shutdown is running, the status is "starting" or "stopping".
- Power-on: if the node does not answer within 5 minutes it is an error, in both modes. The error clears on a retry, with a "dismiss" button, or by itself when the node answers. Shutdown: same limit, with a warning if the node still answers.

### VMs and containers

Each guest has the same choice as a server: "always on" or "on demand". New guests start as "on demand", so nothing raises an alarm until the user asks for it.

- An "always on" guest that is stopped is an error, in red.
- If its node is off, the guest is grey and raises no alarm of its own. The node already says what happened.
- A guest stopped from Rookery reads "stopped by you", as servers do.
- Templates have no choice and never raise alarms.

### Power on and off

- **Power on:** Rookery sends a Wake-on-LAN packet. The Proxmox API does this only between nodes of the same cluster, so it does not help here. The Rookery container must be on the same local network as the servers. This is the only supported method: no smart plugs or IPMI. Without a MAC address the power-on button is not shown.
- **Shutdown and reboot:** through the node's API, after confirmation. The confirmation lists the running VMs and containers.
- **The server that hosts Rookery:** the configuration says which node it is. The confirmation warns that Rookery will stop too and will not be able to power anything back on.

## Dashboard

- One dashboard with a free grid. Widgets can be added, moved, resized in width and height, renamed and removed.
- The layout is stored on the server and is the same on every device. On phones, widgets stack in one column in the same order.
- Each widget has a scope: **one node** or **all**. With "all", CPU, RAM and network offer a total or one value per node. The other widgets list every node.

| Widget | Content |
|---|---|
| Node status | Status, uptime, power buttons |
| CPU | Current value and chart |
| RAM | Current value and chart |
| Disk | Used space per storage. No total: two storages can share one pool, and the sum would be false |
| Network | Traffic in and out |
| VMs and containers | List with status and quick actions |
| Web pages | One button per saved link, grouped by node |
| Updates | Pending packages and required reboots, per node and per guest |
| Recent tasks | Latest tasks, with failures highlighted |
| Logs | Latest journal messages, filtered by level: info, warning, error |

**Updates in the top bar.** An icon with the number of machines that have updates is visible on every page. A click opens the full list. It turns red when a guest has security updates pending. Proxmox does not say which updates of a node are for security, so nodes only count. The widget is optional, for those who want the detail per node.

**Log levels.** The journal has eight priorities. "Error" covers 0 to 3, "warning" adds 4, "info" adds 5 and 6. Debug messages are never shown in the widget. Proxmox VE offers this filter from version 9.2.4. On older nodes the widget shows the messages without levels and says so. The widget covers the nodes: guests keep their own logs, which the Proxmox API does not offer.

Charts use the history Proxmox already keeps. Rookery stores no metrics of its own.

**Totals** add up only the nodes that are on, and say so: "1 of 2 nodes". Total CPU is weighted by core count.

**Stopped node.** The widget turns grey and reads "off". Below it, the last value stays in small text with its time. That value is stored in the database, so it survives a restart of Rookery.

```
+-- RAM: node-a --------+  +-- RAM: node-b --------+
|  2.1 / 8.0 GB         |  |  off                  |
|  ▁▂▂▃▂▂▃▃▂            |  |  last: 31 GB, 22:14   |
+-----------------------+  +-----------------------+
```

## VMs and containers

One list, filtered by node, type, status, name and tag. Guests of a stopped node stay visible in grey.

Each row shows the MAC and IP addresses of the guest, one line per network card. Both can be searched and copied.

- **MAC:** read from the configuration, so it is there even when the guest is off.
- **Fixed IP:** an address written in the Proxmox configuration is always shown, even when the guest is off. This covers containers, and VMs set up with cloud-init.
- **Variable IP:** shown when it can be read from the running guest. When the guest is off, the last address seen stays in grey with its time. If none was ever seen, the row says "IP unknown".
- **How it is read:** directly for containers. A VM needs the QEMU guest agent running in it and the `VM.GuestAgent.Audit` privilege, otherwise the row says why the address is unknown.
- **Limit:** an address set only inside a VM is unknown to Proxmox, so it counts as variable.
- Loopback and link-local addresses are hidden. So are interfaces created inside the guest, for example by Docker, unless the user expands the row.

First version:

- **Power:** start, clean shutdown, forced stop, reboot.
- **Start on a stopped node:** Rookery powers the node on, waits for its API, then starts the guest. It shows every step. The same 5-minute limit applies. Before starting, it checks that the guest has not already started by itself. A setting, one for all the nodes, says what happens when the node is off:
  - **Ask,** the default: a confirmation says that the node will be turned on too.
  - **Automatic:** it goes on without asking.
  - **Never:** nothing is turned on. The message says that the node cannot be reached and must be turned on first.
- **Console:** a terminal for containers, a graphical console for VMs. Rookery relays the connection.
- **Configuration:** name, CPU, RAM, swap, start at boot, notes, tags. Disks: add and grow. Network: bridge, VLAN, container address. If a change applies only after a restart, Rookery says so.
- **Snapshots:** create, roll back, delete.
- **Deletion:** only when the guest is stopped. The user retypes its name.
- **Network services:** "DNS" and "DHCP" labels, set by hand. From stage 5 they are also detected.
- **Create a container:** from a template already on the node. Name, a suggested and editable ID, password or SSH key, storage, disk, CPU, RAM, network, start at boot, nesting.
- **Create a VM:** from an ISO already on the node, or by cloning an existing template. Name, ID, operating system, storage, disk, CPU, RAM, network, BIOS or UEFI. If the template uses cloud-init, the user also sets user name, SSH key and IP address. They are needed for the first login.
- **Windows VMs:** guided creation is not in the first version. It needs a TPM and a second ISO with drivers. Existing Windows VMs are managed like any other.

Downloading templates and ISOs stays in the Proxmox interface.

### Web pages of guests

Many guests have their own web page, for example to configure them. Each guest can have one or more links, and each link is a button that opens the page in a new tab.

- **Where:** in the list of VMs and containers, and in the "Web pages" widget, which gathers the buttons of every node.
- **What is saved:** a name and an optional address. The address can be complete, such as `https://app.example.com/admin`, or only the part that differs from the default, such as `:8123` or `/admin`.
- **Default:** whatever is missing comes from `http://`, the guest's current IP address and port 80. An empty address therefore opens `http://IP`. Without a fixed host, the button survives a change of IP address.
- **Only for guests that have one:** a guest gets its first button when the user adds it, even with an empty address. Otherwise every guest without a web page would have a button that opens nothing.
- **Suggestions:** Proxmox does not know which guests have a web page. On request, Rookery tries a short list of common ports on that guest and proposes what answers. It saves only what the user confirms, and never scans by itself.
- **When it cannot open:** the button is grey if the guest or its node is off, or if it needs the IP address and that is unknown. It says why.
- Rookery only opens the page. It does not relay it and does not fill in passwords.

The node's own page has a button on its card, "Open Proxmox".

### Privileged containers

They are created from Rookery, using the node's Proxmox password at creation time.

1. The normal form has a "privileged" option, off by default, with an explanation of the risk.
2. Before creating, Rookery shows a summary and asks for the `root@pam` password of **that** node. If the node uses a second factor, it also asks for the one-time code.
3. Rookery logs in to Proxmox with it, as the Proxmox interface would, and gets a ticket.
4. It creates the container and attaches the chosen devices with that ticket. Then it drops the ticket from memory.

Rules:

- Password and ticket exist only in memory. Never in the database, logs or displayed errors.
- A ticket serves that one creation. Every new privileged container asks for the password again.
- The node's token keeps minimal permissions, without `Sys.Modify`.
- After 3 wrong passwords there is a growing delay, counted per node.
- Attaching devices, for example `/dev/dri`, uses the same confirmation, also on an existing container. So do container features other than nesting.
- Host folders are not supported. The Proxmox interface does not offer them either.
- The second factor supports one-time codes. Hardware keys and WebAuthn are not supported: use Proxmox in that case.
- If the container is created but attaching a device fails, Rookery says so and leaves the container stopped.

Remaining risk: someone who already controls Rookery could read the password while it is typed. A powerful stored token would be exposed all the time.

### Certificate of a private authority

Someone who signs the certificates of internal services needs every guest to trust that authority.

- The user pastes the **public** certificate of an authority they already have in Rookery's settings. Rookery shows its name, expiry and fingerprint. A private key is refused.
- When creating a container, an option offers to trust it. The Proxmox API cannot write files in a container, so Rookery shows a command to paste into its console.
- The agent does not install it. It would be a third action, and whoever controls Rookery could then make every guest trust a false site. The command to paste works on existing guests too.
- The authority that each Proxmox node creates for its own page is not offered: it signs only that node.
- Rookery does not create authorities in the first version. Whoever stole the private key could imitate any site for every device that trusts it.

## Logs

- **Tasks:** a list per node and per guest, with the full text and live updates.
- **System:** the node's journal, filtered by level, service and time range. It needs `Sys.Syslog` on the node.
- Logs inside guests are not covered. Read them from the console.
- Logs cannot be read while the node is off. Rookery says so.

## Updates

Nothing updates by itself. Rookery informs, the user decides.

For each machine: number of packages, a list with current and new versions, whether a reboot is needed, and the time of the last check. Data older than 48 hours is marked as old. If the machine is off, the last data stays in grey. Guests also show how many are security updates.

### Nodes

- **Read:** `GET /nodes/{node}/apt/update`, which needs only `Sys.Audit`. It shows the last list the node downloaded by itself. The time of the last check is the end of the node's last `aptupdate` task.
- **Security:** the API gives only the origin of a package, and Debian uses the same one for security and other updates. Rookery says so and does not guess.
- **Reboot:** needed when the newest installed kernel is newer than the running one. Other reasons are not visible from the API.
- **Older nodes:** before Proxmox VE 9.2.31 the list itself needs `Sys.Modify`, which the token never gets. There, Rookery says so, and shows the list only after a check with the password of root.
- **Check now:** downloads the lists of packages and the changes of each pending update. Proxmox asks `Sys.Modify` for both, so it needs the `root@pam` password. Without it, the page still shows what the node found by itself.
- **Install:** Proxmox reserves this for `root@pam`. It uses the same password confirmation as privileged containers, with the same rules. The Proxmox upgrade terminal opens and the user follows it.
- **The terminal stays on the server.** Proxmox ends the upgrade when its terminal closes, even in the middle of a package. So Rookery keeps it open when the page closes or the network of the browser drops, and the user finds it again.
- **With `tmux` on the node,** the installation belongs to the node. It goes on even if Rookery stops, and the user finds it again with the password of root. For this Rookery opens the login shell of root and types one fixed line. It never types anything else. Rookery does not install `tmux`: without it, everything works as above.
- **No shell after it.** The Proxmox terminal goes on with a shell of root. Rookery closes it there: the shell of a node is a later version, with its own design.
- Before starting, Rookery lists the running guests. The node never reboots automatically. While it updates, Rookery does not shut it down or reboot it.
- **History:** what was installed, when, whether it failed, and what changed. It needs Proxmox VE 9.2.31 and only the permissions that the token has.

### VMs and containers

The Proxmox API does not know the packages inside guests, and it has no command to run programs in containers. Rookery therefore uses a small agent script inside the guest, the same for VMs and containers.

- **Install the agent:** Rookery shows a command to paste into the guest's console, with a single-use code valid for 15 minutes.
- **Communication:** the agent always contacts Rookery, over HTTPS, and checks the public key of its certificate. No open port on the guest.
- **Identity:** each guest has its own revocable key. It can only report its own data and read its own requests.
- **What it can do:** two actions, the same for every source. Report updates and install them. It accepts no commands or parameters from Rookery.
- **Frequency:** a full check every 6 hours, pending requests every minute.
- **Installing updates:** off by default. It is enabled on the guest when the agent is installed. Rookery alone cannot enable it.
- **Snapshot before updating:** offered and on by default when the storage allows it. If it fails, the update does not start. Rookery never deletes these snapshots by itself, but it shows them.
- **Result:** full text and the real outcome. If the guest does not answer within 30 minutes, the outcome is "unknown", not "succeeded".
- **Changed configuration files:** the existing version is kept and reported.
- **Copies:** a cloned guest has the key of the first one. Rookery compares the network cards and refuses the copy.
- **Nothing later:** if the agent does not take a request within 5 minutes, Rookery withdraws it.
- **Supported systems:** Debian and Ubuntu. Others show "not supported", not "up to date". For systems that update themselves, such as Home Assistant OS, the user can save the guest's own web page as a link.
- **Stated limit:** only what a source checks is visible. Rookery lists the active sources of each guest.
- Without the agent, a guest shows "not checked".

Rejected: SSH access from Rookery. It would give Rookery root on every guest. The VM guest agent does not cover containers.

### Update sources

A guest can have several things to update: system packages and some separately installed applications. Each one is a **source**. Rookery treats them all alike: same row, same button, same snapshot, same outcome.

A source is a small program in the guest with four commands:

| Command | What it does |
|---|---|
| `detect` | Says whether the source is present in the guest |
| `check` | Lists name, installed version, available version, and whether it is a security update |
| `update` | Installs the updates |
| `verify` | Checks that everything works after the update |

A source also declares its name and whether `update` is available, so a source can be read-only.

Sources in the first version:

| Source | `detect` | `check` | `update` | `verify` |
|---|---|---|---|---|
| `apt` | Debian or Ubuntu system | Pending packages | Package upgrade | No half-installed packages |
| `pihole` | `pihole` command and `/etc/pihole/versions` exist | The versions file, which Pi-hole refreshes daily | `pihole -up` | Versions read again and equal to the expected ones. The exit code of `pihole -up` says nothing |

Common rules:

- The outcome is positive only if `verify` succeeds. The exit code of `update` is not enough.
- If `verify` fails, Rookery highlights it and offers to roll back the snapshot. The rollback is not automatic.
- Rookery can request only sources the guest has declared, by name. It never sends code or parameters.
- A guest updates one source at a time.
- The agent and Rookery talk by IP address, so they work even when DNS is down.
- Pi-hole in Docker and development builds are read-only.

**Custom sources.** Users can add one by placing a program in `/etc/rookery/sources.d/` inside the guest. It must belong to root. Rookery cannot install it.

### Network services

Some guests provide DNS or DHCP to the whole network. Stopping or updating them has effects beyond the guest, whatever program they use.

- **Detection:** the agent checks whether the guest listens on port 53 (DNS) or UDP 67 (DHCP). It ignores loopback addresses, which serve only the guest itself.
- **By hand:** the user can set or remove "DNS" and "DHCP" on any guest. This covers guests without the agent. The manual choice wins.
- **Warning:** "This guest provides DNS to the network. The network may not work during this operation." It appears for updates, shutdown, reboot and snapshot rollback, and when shutting down the node that hosts the guest.
- **Check:** after an update the agent verifies that the service found before is listening again and, for DNS, that it answers. Otherwise the outcome is negative even if the source is fine.

## Tasks and errors

- Proxmox runs actions asynchronously. Rookery follows each one to the end and shows the real outcome, not only that the request was sent.
- Every error shows the original Proxmox message.
- Rookery never repeats an action that changes something by itself.
- After a restart, Rookery resumes following running tasks.
- If a configuration was changed elsewhere in the meantime, saving is refused and the page must be reloaded.

## Security

- **Login:** one administrator password, set on first start with a code printed in the service log. Argon2id hash, limited attempts, session in an HttpOnly cookie.
- **HTTPS:** always on. Rookery creates its own certificate on first start. Another one can be configured.
- **Proxmox tokens:** a dedicated user and token per node, with separated privileges. Never a `root@pam` token. The `root@pam` password is used only for privileged containers, devices and node updates, and is not stored. The guide lists the commands and permissions.
- **Stored tokens:** encrypted in the database, with the key in a separate file readable only by the service. This protects a copy of the database alone, not full access to the container.
- **Node certificates:** checked against the saved fingerprint. If it changes, the node is in error until the user confirms.
- **Browser requests:** CSRF protection, and origin checks on real-time connections too.

## Distribution

- A Linux x86-64 executable and a Debian package with a systemd service, published as GitHub releases.
- One data file and one key file. A backup is those two files.

## Verification

- Automated tests of the client against a fake Proxmox server, with recorded responses stripped of personal data.
- Sample responses are collected at the start of stage 1. A read-only script, run by the maintainer on a node, saves them and strips personal data. The maintainer checks them before publishing.
- **First technical check:** open a console with only a token. The Proxmox guide says it is not possible, while recent code and Proxmox Datacenter Manager suggest it is. If it fails, console access needs a new decision.
- Version 9.1 is documented as "untested" until someone tries it on a real node.
- Tests of the status rules, the totals and the start on a stopped node.
- A final trial on real nodes with test guests: power on, shutdown, creation and deletion.
- Wake-on-LAN is tried on a real, fully powered-off server before stage 1 ends.

## Stages

1. **Base:** login, server management, status, power on and off.
2. **Dashboard:** grid, widgets, a guest list without actions, logs with levels, last value of stopped nodes, read-only node updates with the icon in the top bar.
3. **Management:** guest page, quick actions in the widget, alarm choice per guest, links to web pages with their widget, actions, start on a stopped node, full logs, snapshots, console.
4. **Creation:** disk and network changes, creation and deletion, privileged containers, certificate of a private authority.
5. **Updates:** installation on nodes, agent for VMs and containers, `apt` and `pihole` sources, DNS and DHCP detection.

Together the five stages are the first version. Each one is usable on its own.

From 2026-12-30 the [design for replacing Proxmox Datacenter Manager](2026-12-30-pdm-parity-design.md) sets what comes after stage 4. Where the two differ, that one counts.

**New design of the interface,** after stage 5 and before the first stable version. The maintainer chooses among drafts first. Known problems of the dashboard: every node is repeated in every widget, nodes that are off take as much room as the others, alarms do not stand out, some lists are cut in the middle of a row. Ideas: one summary widget per node, which switches between a radar of the present values, CPU, RAM, system disk and fullest storage in percent, and their course over time.

**Second version:** moving VMs and containers between nodes without a cluster. Until then, use a manual export and restore.

## Left to the builder

- Rust and interface libraries. Prefer few dependencies, and no interface framework.
- A library or own code for the grid.
- Database schema and internal API.
- Visual design, to be shown to the maintainer before stage 2.
