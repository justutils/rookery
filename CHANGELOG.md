# Changelog

Versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.2] - 2026-12-29

First release.

### Added

- Any number of independent Proxmox VE nodes, each trusted by the fingerprint of its certificate.
- Power for nodes: Wake-on-LAN, shutdown and reboot, with the guests that will stop shown first.
- A dashboard of widgets for nodes, guests, updates, tasks and log. A node that is off keeps its last values.
- VMs and containers: addresses, start, shutdown, reboot, stop, snapshots, console and links to their web pages.
- Creation of containers and VMs from templates and ISO images, changes to their configuration, disks and networks, and deletion.
- Privileged containers and devices for containers, with the password of `root@pam`, which is never kept.
- Tasks and system log of each node, with filters.
- API tokens with the privileges of Proxmox: programs see all the nodes as one Proxmox.
- English and Italian, light and dark, desktop and phone.
- Debian package with a systemd service, and an executable for Linux x86-64.

[Unreleased]: https://github.com/justutils/rookery/compare/v0.3.2...HEAD
[0.3.2]: https://github.com/justutils/rookery/releases/tag/v0.3.2
