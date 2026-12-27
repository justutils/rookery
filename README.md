# Rookery

A light console for independent Proxmox VE nodes.

Rookery is for people who manage several Proxmox VE servers that are not joined in a cluster, including servers that are powered on only when needed.

**Status: early development.** There is no usable release yet.

## Planned for the first version

- Add, edit and remove any number of Proxmox VE nodes.
- A dashboard whose widgets cover one node or all of them.
- Decide per node whether being off is an error.
- Power nodes on with Wake-on-LAN, shut them down and reboot them.
- Create and manage VMs and containers, with console and snapshots.
- See and install updates for nodes and guests.

The [design](docs/superpowers/specs/2026-12-23-rookery-design.md) explains the choices. The [stage 1 plan](docs/superpowers/plans/2026-12-27-stage-1-base.md) lists the current work.

## Development

You need Rust 1.97 or newer, a C compiler and Node.js 22 or newer.

```sh
npm --prefix web ci
npm --prefix web run build
cargo test
cargo run -- serve --config dev.toml
```

A `dev.toml` for local use:

```toml
listen = "127.0.0.1:8443"
data_dir = "target/dev-data"
```

Rookery creates its own certificate, so the browser shows a warning on the first visit.

## License

[AGPL-3.0-or-later](LICENSE).
