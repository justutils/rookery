# Installation

Rookery runs on Debian 13 or newer, on x86-64. A small container on one of your Proxmox VE nodes is enough. Use a node that is always on.

## 1. Create the container

- Template: Debian 13, unprivileged, with **nesting** enabled. The service's protections need it.
- Resources: 1 core, 256 MB of memory, 2 GB of disk.
- Network: a fixed address, on the same network as the nodes to power on. Wake-on-LAN packets do not cross routers.
- Start at boot: yes.

Rookery must reach port 8006 of every node.

## 2. Install the package

Download the `.deb` file and `SHA256SUMS` from the [releases](https://github.com/justutils/rookery/releases) into the container. Then run there, as root:

```sh
sha256sum --check --ignore-missing SHA256SUMS
apt install ./rookery_*_amd64.deb
```

The service starts at once and at every boot.

## 3. Set the password

Read the code in the log:

```sh
journalctl -u rookery | grep code
```

Open `https://CONTAINER-ADDRESS:8443`. The browser warns about the certificate, because Rookery created it by itself. Enter the code and choose a password.

## 4. Create a token on each node

Run these commands on every node, as root:

```sh
pveum role add Rookery --privs "Sys.Audit Sys.PowerMgmt Sys.Syslog Datastore.Audit VM.Audit VM.PowerMgmt VM.Console VM.Snapshot VM.GuestAgent.Audit VM.Config.Options VM.Config.CPU VM.Config.Memory VM.Config.Network VM.Allocate VM.Clone VM.Config.Disk VM.Config.HWType VM.Config.Cloudinit Datastore.AllocateSpace Datastore.AllocateTemplate SDN.Use"
pveum user add rookery@pve
pveum acl modify / --users rookery@pve --roles Rookery
pveum user token add rookery@pve panel --privsep 1
pveum acl modify / --tokens 'rookery@pve!panel' --roles Rookery
```

The fourth command shows the token's secret. Proxmox does not show it again.

| Privilege | Used for |
| --- | --- |
| `Sys.Audit` | Reading the node's status, history, tasks and pending updates |
| `Sys.PowerMgmt` | Shutting down and rebooting |
| `Sys.Syslog` | Reading the node's log |
| `VM.Audit` | Listing the VMs and containers |
| `Datastore.Audit` | Reading the used space of each storage |
| `VM.PowerMgmt` | Starting, stopping and pausing guests |
| `VM.Snapshot` | Creating, deleting and rolling back snapshots |
| `VM.Console` | Opening the console of a guest |
| `VM.GuestAgent.Audit` | Reading the IP addresses of VMs, through their guest agent |
| `VM.Config.Options` | Changing the name of a VM, and notes, tags and start at boot of every guest |
| `VM.Config.CPU`, `VM.Config.Memory` | Changing cores, RAM and swap |
| `VM.Config.Network` | Changing the name of a container, and the network cards of every guest |
| `VM.Allocate` | Creating and deleting guests |
| `VM.Clone` | Creating a VM from a template |
| `VM.Config.Disk` | Adding and growing disks, and hibernating VMs |
| `VM.Config.HWType`, `VM.Config.Cloudinit` | Creating VMs, and setting the user, SSH key and address of a clone |
| `Datastore.AllocateSpace` | Making disks on the storages, and hibernating VMs |
| `Datastore.AllocateTemplate` | Downloading the official container templates |
| `SDN.Use` | Connecting guests to the bridges |

Every privilege after the first is optional. Without it Rookery says which one is missing where it needs it.

If you created the role with an older version of Rookery, add the new privileges to it:

```sh
pveum role modify Rookery --append 1 --privs "Sys.Syslog Datastore.Audit VM.PowerMgmt VM.Console VM.Snapshot VM.GuestAgent.Audit VM.Config.Options VM.Config.CPU VM.Config.Memory VM.Config.Network VM.Allocate VM.Clone VM.Config.Disk VM.Config.HWType VM.Config.Cloudinit Datastore.AllocateSpace Datastore.AllocateTemplate SDN.Use"
```

Rookery refuses tokens of `root@pam`.

## 5. Add the nodes

Choose **Add node** and enter the node's address. Rookery shows the fingerprint of its certificate. Compare it with the output of this command on the node:

```sh
pvenode cert info
```

From then on Rookery talks only to a node with that certificate. If you renew it, Rookery stops and asks you to confirm the new one.

For **When it is off**, choose whether a node that is off is an error or not.

A **Group** keeps nodes together, such as those of one place. Write its name in the form of each node. The pages and the widgets can then show only that group.

**Notes**, in the menu of a node, shows what Proxmox has in its own notes of the node. Proxmox lets only root change them, so Rookery asks for that password each time and does not keep it.

## 6. Arrange the dashboard

The first page has a widget for every node until you change it. Choose **Edit** to add, move, resize and remove widgets, then **Save**. There is one dashboard for all your devices. When you add a node later, the form offers to add its widget too. When you remove a node, its widgets go with it.

| Widget | Privileges | Read from the node |
| --- | --- | --- |
| Node: state, CPU, RAM | `Sys.Audit` | Every 10 seconds, the charts every minute |
| Node: network | `Sys.Audit` | Every minute |
| Node: disks | `Datastore.Audit` | Every minute |
| VMs and containers | `VM.Audit` | Every 10 seconds |
| Busiest VMs and containers | `VM.Audit` | Every 10 seconds |
| Links | None | Nothing: you write them in the page of each guest |
| Updates | `Sys.Audit` | Every hour, and when the node comes back on |
| Recent tasks | `Sys.Audit` | Every 15 seconds |
| Log | `Sys.Syslog` | Every 15 seconds |

Charts, tasks and logs are read only while someone looks at them. When a privilege is missing, the widget names it and shows the command to add it.

- **The dashboard only shows.** Turn a node on, off or restart it in **Nodes**: its name in the widget leads there. Start and stop a guest from its menu in **VMs and containers** or from its own page.
- **Details of a chart:** click CPU, RAM or network. A window shows the present value, and the history of the last hour, day, week, month or year with its values on both axes. It can also show them as a table. The history needs the node to be on.
- **The widget of a node** has a tile with a chart for each value. In its settings you can choose rings and one chart instead, and switch each part on or off: CPU, RAM, network, disks, VMs and containers, updates and the Proxmox version.
- **A dashboard saved with version 0.1.2 or older** had widgets for one measure, such as CPU or disks. A widget for each node takes their place. The other widgets stay.
- **A node that is off** keeps its last values, in grey and with their time. Rookery saves them every 10 minutes, and as soon as the node stops answering.
- **Totals** add up only the nodes that are on.
- **Log levels** need Proxmox VE 9.2.4 or newer. Older nodes show all their messages.
- **The busiest** are the ten guests that use the most CPU or RAM now, among those that run on nodes that are on.
- **Updates** are those that Proxmox found at its last check, which it does every day. The page of the updates can check and install, as in [Updates of the nodes](#updates-of-the-nodes). Proxmox does not tell which updates are for security, so Rookery does not either. For their security notes, see the node's **Updates** page in Proxmox and the [Debian security tracker](https://security-tracker.debian.org/).

## 7. Manage the guests

**VMs and containers** lists every guest of every node. The name opens its page.

- **Many at once:** choose **Select**, mark the guests, and start, shut down or hibernate them together. Rookery first lists who takes part and who does not. Each node needs Proxmox VE 9.0.13. Nothing is forced: a guest that does not shut down stays on and is named.
- **Hibernate** writes the RAM of a VM on a storage and turns it off. The next start goes on from there. **Pause** keeps it in the RAM, so it is lost if the node stops.
- **Views:** save the filters that you use often with a name. They are on the pages of the guests and of the logs.
- **Find:** the button at the top, or the key `/`, finds a node or a guest by name, ID, address or tag.

- **When it is off:** choose for each guest, in the **Options** tab of its page. At the start a stopped guest is not an alarm. If you switch the alarm on it is one, after three readings in a row. A guest that you stop from Rookery is not an alarm until it runs again.
- **Labels:** in the same tab, mark the guests that give DNS or DHCP to your network. Before you turn one off, Rookery says what stops working.
- **Addresses:** Rookery shows the MAC address of each card, and the IP addresses. A fixed address comes from the configuration. One given by DHCP is read inside a running container, or from the guest agent of a running VM. Install the agent and enable it in the options of the VM. Rookery reads the addresses every 5 minutes and when you open the page.
- **Start on a node that is off:** in **Settings**, choose whether Rookery asks first, powers on the node by itself, or refuses. The node needs its MAC address in Rookery.
- **Snapshots:** some storages cannot make them, and the page says so. Rolling back loses everything written after the snapshot.
- **Configuration:** some changes wait for a restart of the guest. The page names them and can cancel them.
- **Links:** save the web pages of a guest and open them from its page or from a widget. Rookery can look for one on the usual ports.
- **Logs:** the tasks of all the nodes in one list, and the system log of each node, with filters. The list of many nodes has the newest 1000 tasks. Choose one node to go further back.

An action that goes wrong stays on the page until you put it away. Rookery never repeats an action by itself.

To create, change and delete guests, see the [guide to guests](guests.md).

### Console

**Console** opens in a new tab. Containers, and VMs whose display is a serial port, have a terminal. The other VMs show their screen.

- Whoever is logged in to Rookery can open it. Log out of the guest when you finish: closing the tab leaves its login open.
- The traffic goes through Rookery, so the browser never needs to reach the node.
- At most 8 consoles can be open together. Logging out of Rookery closes them within 20 seconds.
- **Send Ctrl+Alt+Del** restarts many systems at once, so Rookery asks first.
- Text cannot be pasted into the screen of a VM. Use a terminal or SSH for that.
- Behind a reverse proxy, forward WebSocket connections and the original address, in the `Host` or `X-Forwarded-Host` header. The proxy must use HTTPS both with the browser and with Rookery.

## 8. Let programs in

Programs made for Proxmox VE can call Rookery with a token of its own. See [API](api.md). Rookery answers them on port 8006 too. Nothing passes until you create a token in **Settings**, **API tokens**.

## 9. Prepare Wake-on-LAN

Skip this for nodes that you never power on from Rookery.

1. In the node's BIOS, enable Wake-on-LAN. Its name varies: "Wake on LAN", "Power on by PCI-E", "Resume by LAN". Disable "ErP" or "Deep sleep" if present: they cut power to the network card.
2. On the node, find the physical network card and its MAC address with `ip link`. The card is not `vmbr0`.
3. Check the card with `ethtool CARD | grep Wake-on`. The second line must show `g`. If it shows `d`, run `ethtool -s CARD wol g`. To keep it after a reboot, add `post-up /usr/sbin/ethtool -s CARD wol g` under that card in `/etc/network/interfaces`.
4. Enter the MAC address in Rookery, shut the node down from Rookery and power it on again. Do this while you can reach the node's power button.

## Updates of the nodes

![The updates of a node, with the changes of a package](images/updates.png)

**Updates** lists what waits on each node. Only root can check for updates and install them, so Rookery asks for the password of `root@pam`, and for the one-time code if the login needs it. It uses them once and keeps neither.

- **Check for updates** downloads the lists of packages and what changes in them. It installs nothing.
- **Install** opens a terminal with the same program that Proxmox uses. It asks you before it installs, and Rookery never answers for you. The button is there only if the last check is not older than two days.
- You can close the page of the terminal and open it again from **Updates**. Another login needs the password, and looking again never starts a new installation.
- Until the end, Rookery does not shut down, reboot or remove that node. It never reboots by itself: when a new kernel waits, a button opens the usual question.
- **History** shows what was installed, how it ended and the output.

| Version of the node | What is missing |
| --- | --- |
| Older than 9.2.31 | The history, and what changes in the packages |
| Some older ones | The list for the token. The page says so, and a check with the password reads it |

### Keep an installation alive with tmux

Install `tmux` once on each node:

```sh
apt install tmux
```

With it, the installation runs inside the node and goes on when Rookery stops or the network drops. After 12 hours without a page and without output, Rookery leaves the terminal and the node goes on. **Open it again** finds it. Rookery does not install `tmux` by itself.

Without it, the terminal ends together with its connection, and an update can stop half way. On the node that hosts Rookery this is likely, because an update can restart the network. The terminal says at the start whether the node keeps the installation, so you can still answer no.

### When an installation stopped half way

This happens when the node loses power, or when the connection drops without `tmux`. Run this on the node as root, then check for updates and install again:

```sh
dpkg --configure -a
```

## Updates of the guests

A small agent in each VM or container finds its updates, and installs them if you allow it there. The [guide](updates-of-guests.md) explains how to install it, what it can do and how to add your own programs.

## Maintenance

### Configuration

The file is `/etc/rookery/config.toml`. It sets the address, the port, the port of the API and your own certificate. After a change:

```sh
systemctl restart rookery
```

### Another data folder

Rookery keeps its data in `/var/lib/rookery`, and the service cannot write anywhere else. To use another folder, for example `/srv/rookery`:

1. Stop the service and copy the data:

   ```sh
   systemctl stop rookery
   install -d -o rookery -g rookery -m 700 /srv/rookery
   cp -a /var/lib/rookery/. /srv/rookery/
   ```

2. Add `data_dir = "/srv/rookery"` to `/etc/rookery/config.toml`.
3. Run `systemctl edit rookery` and add:

   ```ini
   [Service]
   ReadWritePaths=/srv/rookery
   ```

4. Run `systemctl start rookery`.

Folders under `/home` and `/root` do not work. `apt purge` does not delete this folder.

### Update

Install the new package as in step 2. Configuration and data stay.

### Backup

Back up the whole container, or the folder `/var/lib/rookery` while the service is stopped. The folder holds the database and the key that decrypts the tokens in it. Whoever has both can use your tokens.

### Forgotten password

```sh
runuser -u rookery -- rookery reset-password
systemctl restart rookery
```

Then repeat step 3. The nodes stay.

### Removal

`apt remove rookery` keeps the data. `apt purge rookery` deletes it. In both cases, revoke the tokens on each node:

```sh
pveum user delete rookery@pve
pveum role delete Rookery
```

## Problems

| Symptom | Cause |
| --- | --- |
| The service does not start and the log shows `status=226/NAMESPACE` | Nesting is not enabled in the container |
| A node cannot be added because it is in a cluster | Rookery manages only independent nodes |
| "The token needs the Sys.Audit privilege on /" | The fifth command of step 4 is missing: the token needs the role too |
| A widget says that the token lacks a privilege | Run the command that it shows. Rookery notices within a minute |
| The console closes at once behind a reverse proxy | The proxy does not forward WebSocket connections, or sends the original address in neither `Host` nor `X-Forwarded-Host` |
| A VM shows no IP address | The guest agent is not installed, not enabled or not running, or the token lacks `VM.GuestAgent.Audit` |
| The log says that port 8006 is taken | Something else uses it on this machine. Set `api_listen` in the configuration, or `"off"` |
| "The shell of the node did not answer" when you install the updates of a node | The message shows what the shell wrote. Open the **Shell** of the node in Proxmox as root: it must reach its prompt without a question or a menu |
| A node does not power on | See step 9. Check also that the container is on the node's network |
