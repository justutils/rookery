# Rookery

A light console for independent Proxmox VE nodes.

Rookery is for people who manage several Proxmox VE nodes that are not joined in a cluster, including nodes that are powered on only when needed. For such nodes it takes the place of Proxmox Datacenter Manager, PDM below, in stages: the [design](docs/superpowers/specs/2026-12-30-pdm-parity-design.md) says what each version brings, and what is left out.

**Status: early development.** Published versions are on the [releases](https://github.com/justutils/rookery/releases) page.

![The dashboard with two nodes, one of them off](docs/images/dashboard.png)

## What works today

- Add, edit and remove any number of nodes. Rookery trusts each node by its certificate's fingerprint.
- See which nodes are on, and since when.
- Decide per node whether being off is an error.
- Power nodes on with Wake-on-LAN, shut them down and reboot them. Before a shutdown you see which VMs and containers will stop.
- Arrange a dashboard of widgets. Each node has one with its state, CPU, RAM, network, disks, guests and updates together, and you choose what it shows. Others list VMs and containers, the busiest ones, updates, recent tasks and log. A node that is off stays there in grey, with its last values.
- See which packages each node can update and what changes in them, check for new ones and install them in a terminal, with the password of `root@pam`. The history shows what was installed.
- See the updates of Debian and Ubuntu guests, of Pi-hole and of your own programs, and install them after a snapshot. A small agent in each guest does it, only if you allow it there.
- See every VM and container with its MAC and IP addresses, and decide for each one whether being off is an error.
- Start, shut down, reboot, reset and stop guests, pause and hibernate VMs, and start, shut down or hibernate many guests at once. Starting one on a node that is off can power on the node first.
- Make, delete and roll back snapshots.
- Create containers and VMs from the templates and ISO images of a node, and delete guests.
- Change name, notes, tags, cores, RAM and start at boot, grow and add disks, change network cards.
- Create privileged containers and give devices to a container, with the password of `root@pam`, which is never kept.
- Show how a container can trust your private certificate authority.
- Open the console of a guest: a terminal or its screen.
- Save the links to the web pages of the guests.
- Read the tasks of all the nodes in one list, and the system log of each one, filtered by level, service and time.
- Put the nodes in groups, save the filters of a page with a name, and find a node or a guest from every page.
- Read the notes of a node, and change them with the password of `root@pam`.
- Create API tokens with the privileges of Proxmox, and call Rookery in the format of PDM, or in the one of Proxmox VE as if all your nodes were one cluster.
- English and Italian, light and dark, desktop and phone.

The [installation guide](docs/installation.md) covers the server and the permissions that it needs on each node. The [guide to guests](docs/guests.md) explains how to create, change and delete them. The [guide to their updates](docs/updates-of-guests.md) explains the agent. The [API guide](docs/api.md) lists the calls that programs can use.

## Planned

- Move guests from one node to another.
- Shell of a node, network and firewall.

Left out: migration inside a cluster, high availability, Ceph, automated installation of hosts and subscription keys. Creating and deleting guests is in the pages and not in the API.

The [design](docs/superpowers/specs/2026-12-23-rookery-design.md) explains the choices. The plans of [stage 1](docs/superpowers/plans/2026-12-27-stage-1-base.md), [stage 2](docs/superpowers/plans/2026-12-27-stage-2-dashboard.md), [stage 3](docs/superpowers/plans/2026-12-27-stage-3-management.md) and [stage 4](docs/superpowers/plans/2026-12-28-stage-4-creation.md) list the work. The API has its own [design](docs/superpowers/specs/2026-12-27-api-tokens-design.md).

## Development

You need Rust 1.97 or newer, a C compiler and Node.js 22 or newer.

```sh
npm --prefix web ci
npm --prefix web run build
cargo test
cargo run -- serve --config dev.toml
```

The browser tests use two simulated nodes:

```sh
cargo build --example dev_server
npm --prefix web run e2e -- --trace off
```

`packaging/build.sh` builds the Debian package. `packaging/test-install.sh` installs it in a container with systemd and needs Docker. After a change of dependencies, run `scripts/third-party-notices.py`.

A `dev.toml` for local use:

```toml
listen = "127.0.0.1:8443"
api_listen = "off"
data_dir = "target/dev-data"
```

Rookery creates its own certificate, so the browser shows a warning on the first visit.

### New version

1. Set the same number in `server/Cargo.toml` and `web/package.json`. `cargo build` updates `Cargo.lock`, and `npm --prefix web install --package-lock-only` updates `web/package-lock.json`.
2. Add its section to [CHANGELOG.md](CHANGELOG.md).
3. Merge into `main`. When the tests pass, the version is tagged and a draft release is made with the package, the executable and the checksums.
4. Try the package, then publish the draft.

## License

[AGPL-3.0-or-later](LICENSE).
