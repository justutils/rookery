# Creating and changing guests

The token of each node needs some more privileges for this. The table and the command that upgrades the role are in the [installation guide](installation.md#4-create-a-token-on-each-node). Without a privilege, Rookery names the missing one and the rest keeps working.

## Create one

Open **VMs and containers** and choose **New**. The node must be on. Its templates, ISO images, storages and bridges fill the form. Files of other nodes are not offered, because these nodes are independent.

- **Container:** choose a template that is on the node, or download an official one of Proxmox. A new container needs a password for root or an SSH key. Rookery hands the password to Proxmox and keeps it nowhere.
- **VM from an ISO image:** Rookery makes the VM and you install the system from its console. For Windows, use Proxmox: it needs more disks and drivers.
- **VM from a template:** Rookery clones it. If the template has a cloud-init drive, you can set the user, the SSH keys and the address.

The page of the new guest says how it goes, and shows the log of Proxmox if something goes wrong. The creation goes on if you close the page. If it fails, the list of guests says so too.

If Proxmox does not answer, or Rookery stops halfway, the outcome is unknown. Rookery says so and does not try again. Look at the list of guests before you repeat it.

Rookery never overwrites a guest: an ID that is in use is refused.

## Disks and networks

The **Configuration** tab of a guest lists its disks and network cards.

- A disk can only grow. Proxmox cannot shrink one. In a VM, grow the partition from its own system too.
- A new disk of a container is included in the backups only if you choose it, as in Proxmox. A new disk of a VM is included unless you exclude it.
- Changing a network card keeps the options that Rookery does not show, such as the firewall and the rate limit.
- Some changes wait for a restart. The page marks them.

Removing a disk, and adding or removing a card, stay in Proxmox.

## Delete one

Open the **Options** tab of the guest. It must be stopped, and you type its name. Its disks and snapshots go with it. Backups stay. The option to remove it from the backup jobs and from replication starts off.

If another guest took the same ID while the dialog was open, Rookery refuses.

## What asks for the password of root

Proxmox gives some choices only to `root@pam`, and never to a token:

- a privileged container
- devices of the node in a container, such as `/dev/ttyUSB0`
- the features `keyctl`, `fuse` and `mknod`

Rookery then asks for the password of `root@pam` on that node, and for the one-time code if the login needs it. It is the same as doing it from the page of Proxmox.

- Rookery uses them for that request only. It never writes them to the database or to the log.
- Your browser may offer to save the password. Say no.
- After three wrong answers Rookery makes you wait, longer each time. After five wrong codes in a row it stops, because Proxmox blocks the codes of a user after eight. Log in to the page of Proxmox with a code, then tick the box in Rookery. The count starts again when Rookery restarts.
- A code works once. If you just used it, wait for the next one.
- Security keys and recovery keys do not work here. Use the page of Proxmox.

In an unprivileged container, root has no rights on the node. In a privileged one it has many more ways to get them. Choose it only for software that you trust and that needs it.

## Certificate of your authority

If you sign the certificates of your own services, your guests must trust your authority.

1. In **Settings**, paste its **public** certificate. Rookery shows its name, expiry and fingerprint, and refuses a private key.
2. When you create a container, tick the option to trust it.
3. Open the **Configuration** tab of the container, copy the command and paste it in the console.

The API of Proxmox cannot write files in a container, so the last step is yours. The command is also on the page of every other container. Rookery knows it for Debian, Ubuntu, Devuan, Alpine, Fedora and CentOS. For other systems it shows the certificate.
