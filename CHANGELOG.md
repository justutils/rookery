# Changelog

Versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.8.1] - 2027-01-02

### Fixed

- In a narrow or short widget of a node, the last line no longer covers the charts, and the texts stay inside their tile.
- Many disks scroll in their own tile and no longer make the others taller.

## [0.8.0] - 2027-01-02

### Added

- Choose many guests in the list, and start, shut down or hibernate them together. Before it happens you see which ones take part and why the others do not. Proxmox does it in the order of their startup, so the node needs Proxmox VE 9.0.13.
- Reset, pause, resume and hibernate a VM. A paused or hibernated VM says so.
- Groups of nodes. The pages and the widgets can show one group.
- Save the filters of the guests and of the logs with a name.
- Find a node or a guest from every page, with the button at the top or the key `/`.
- The tasks of all the nodes in one list, with only the errors or only what is running.
- A widget with the guests that use the most CPU or RAM.
- The notes of a node. They are those of Proxmox, so changing them asks for the password of `root@pam`.
- In the API, reset, pause and hibernate in both formats, and the configuration of a node. In the one of PDM also the actions on many guests, the folders, the search, the tasks of every node and the lists of the busiest.

### Changed

- The text filter of the guests finds tags too.
- The page of the logs opens with the tasks of all the nodes.

## [0.7.0] - 2027-01-02

### Added

- The updates of VMs and containers with Debian and Ubuntu. A small agent in the guest finds them, and you install it with one command that the page of the guest gives.
- Install these updates from Rookery, after a snapshot if you want one. It works only if you allow it in the guest. The output is in the page, and at the end the agent checks that the packages are installed and that DNS and DHCP are back.
- Pi-hole is found by itself, and your own programs can have a source too. The [guide](docs/updates-of-guests.md) has an example.
- The agent also tells which guests provide DNS and DHCP, for the warnings. A choice made by hand wins.
- The page of the updates, the number in the menu and the widget count the guests too.

### Fixed

- The installation of updates waits up to 40 seconds for the shell of a slow node. Before, it gave up after 10 and what it typed too early could be lost. If the shell still does not answer, the message shows what it wrote.

## [0.6.1] - 2027-01-01

### Fixed

- A node cannot be shut down, rebooted or removed from the moment when its installation of updates opens. Before, there were a few seconds in which it could.
- Long names, versions and errors that a node sends about its packages are cut.
- On the page of the updates, the keyboard and the place in an open changelog stay where they are when something else changes.
- After a restart without `tmux`, the page of the terminal says how to look at an installation that stopped half way.
- An installation that ended with a reboot of the node does not come back as interrupted when Rookery starts again.
- In the format of PDM, the repositories of a node are read even if one has no components.

## [0.6.0] - 2026-12-31

### Added

- Check a node for updates and install them, with the password of `root@pam`, which is never kept. The installation runs in a terminal that stays on the server, so its page can be closed and opened again.
- With `tmux` on the node, the installation goes on even if Rookery stops. Without it, the terminal says so before anything is installed.
- What changes in each package, and the history of the installations with their output. These need Proxmox VE 9.2.31.
- In the API, the history, the changes, the output and the repositories in both formats, and the summary of the updates in the one of PDM.

### Changed

- A node that lists its updates only to root says that they are unknown, and no longer looks up to date.
- While a node installs updates, Rookery and its API refuse to shut it down, reboot it or remove it.

## [0.5.0] - 2026-12-30

### Added

- The API also speaks the format of Proxmox Datacenter Manager. Each node is a remote, and guests keep their real ID. The present tokens work in both formats, and nothing changes for programs that use the one of Proxmox VE.
- The history of a guest, `rrddata`, in both formats.
- The page of the tokens shows the header of each format, and which nodes are missing from the one of PDM.

## [0.4.0] - 2026-12-30

### Changed

- A new look, light and dark. The navigation is at the side, and at the bottom on a phone.
- The dashboard starts with the state of everything in short: nodes, guests, disks almost full and updates.
- The widget of a node shows a tile for each value, whatever its width. Rings are still a choice in its settings.
- The actions of a node or a guest that are used less are in a menu. From the dashboard this menu powers nothing.
- The list of guests is grouped by node, shows CPU and RAM, and has a quick choice between running and stopped.
- The page of a guest has tabs, and the page that creates one shows a summary.

### Fixed

- Two web pages of a guest that were added quickly, one after the other, could leave only the second.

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

[Unreleased]: https://github.com/justutils/rookery/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/justutils/rookery/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/justutils/rookery/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/justutils/rookery/releases/tag/v0.3.2
