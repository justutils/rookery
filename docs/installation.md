# Installation

Rookery runs on Debian 13 or newer, on x86-64. A small container on one of your Proxmox VE nodes is enough. Use a node that is always on.

## 1. Create the container

- Template: Debian 13, unprivileged, with **nesting** enabled. The service's protections need it.
- Resources: 1 core, 256 MB of memory, 2 GB of disk.
- Network: a fixed address, on the same network as the servers to power on. Wake-on-LAN packets do not cross routers.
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
pveum role add Rookery --privs "Sys.Audit Sys.PowerMgmt Sys.Syslog VM.Audit Datastore.Audit"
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

If you created the role with an older version of Rookery, add the new privileges to it:

```sh
pveum role modify Rookery --append 1 --privs "Sys.Syslog Datastore.Audit"
```

Rookery refuses tokens of `root@pam`.

## 5. Add the nodes

Choose **Add server** and enter the node's address. Rookery shows the fingerprint of its certificate. Compare it with the output of this command on the node:

```sh
pvenode cert info
```

From then on Rookery talks only to a server with that certificate. If you renew it, Rookery stops and asks you to confirm the new one.

For **When it is off**, choose whether a node that is off is an error or not.

## 6. Prepare Wake-on-LAN

Skip this for nodes that you never power on from Rookery.

1. In the server's BIOS, enable Wake-on-LAN. Its name varies: "Wake on LAN", "Power on by PCI-E", "Resume by LAN". Disable "ErP" or "Deep sleep" if present: they cut power to the network card.
2. On the node, find the physical network card and its MAC address with `ip link`. The card is not `vmbr0`.
3. Check the card with `ethtool CARD | grep Wake-on`. The second line must show `g`. If it shows `d`, run `ethtool -s CARD wol g`. To keep it after a reboot, add `post-up /usr/sbin/ethtool -s CARD wol g` under that card in `/etc/network/interfaces`.
4. Enter the MAC address in Rookery, shut the node down from Rookery and power it on again. Do this while you can reach the server's power button.

## Maintenance

### Configuration

The file is `/etc/rookery/config.toml`. It sets the address, the port and your own certificate. After a change:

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
| A node does not power on | See step 6. Check also that the container is on the node's network |
