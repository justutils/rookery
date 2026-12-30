# The Calm look: design

Status: approved on 2026-12-30, from a clickable draft of every page.

## Why

Rookery works, but it looks unfinished. Every part has the same border and the same weight, links are underlined text, and the actions of a row push its content around. The look must be careful without becoming heavy, and nothing that works today may disappear.

## Approaches

- **Calm**, chosen: white space, soft boxes without borders, large numbers, charts that reach the edge of their tile, navigation at the side.
- **Dense**: tables and thin lines. More on one screen, but less pleasant and poor on a phone.
- **Nests**: a dark header and round cards. The most decorated, and the one that ages first.

A UI framework was not considered: the page stays small and has no dependency at run time.

## The look

| Token | Light | Dark |
| --- | --- | --- |
| page | `#ffffff` | `#111719` |
| side | `#f4f6f5` | `#0c1112` |
| box | `#f7f8f8` | `#192124` |
| text | `#152022` | `#e8eeee` |
| soft text | `#5f6e70` | `#94a4a6` |
| accent | `#007a84` | `#2aa7b0` |
| on the accent | `#ffffff` | `#06191b` |
| chart 1 | `#0098a3` | `#2aa7b0` |
| chart 2 | `#e0662b` | `#e0733a` |

The draft had one teal for text and charts. Here they are two: the one for charts has enough colour to be told apart, the one for text has enough contrast. Both pairs pass the checks for colour blindness and contrast in light and dark.

- Font: Hanken Grotesk, variable, Latin. It is inside the executable, 36 KB, and nothing is downloaded from other sites. Its licence is in the notices.
- Corners from 9 to 16 px. No borders on boxes. Links have no underline outside running text.
- Colour never says something alone: a word or an icon goes with it.

## Navigation

A bar at the left, 216 px: Dashboard, Nodes, VMs and containers. At its bottom: Updates with a count, Logs, Settings, Log out. Up to 820 px it becomes a bar at the bottom with the first three and "More", which opens the others.

## Menus

One menu component for the three dots. It lives outside the row that opened it, so a row that is drawn again does not close it. It works with the arrows, Escape gives the focus back, and what cannot be done now stays in the list with its reason.

## Pages

- **Dashboard.** Above the widgets, short facts that lead to their page: nodes on, guests running, disks almost full, updates. A node is a title line and four tiles: CPU, RAM, network, disks. A tile opens the details. A node that is off has outlined tiles without charts. Guests have an icon by kind, thin bars for CPU and RAM, and a menu with Console and Details only: nothing is powered from the dashboard. While editing, the bar with the buttons stays in sight.
- **Drawing of a node.** Tiles at every width, or rings with one chart by choice. The automatic choice by width goes away, because tiles adapt by themselves. What is saved as automatic or as charts is drawn as tiles.
- **Nodes.** A card with address, version, guests, updates and what a node that is off means. Power and Proxmox are buttons, edit and remove are in the menu.
- **VMs and containers.** Search, All / Running / Stopped, and the other filters behind a button. Grouped by node, with the nodes that have an alarm first. A row keeps MAC, addresses, tags and web pages. Console is a button, the rest is in the menu.
- **A guest.** Name, state and main buttons at the top, then tabs: Overview, Configuration, Snapshots, Tasks, Options. The tab is in the address. What someone is typing survives a change of tab. Options has switches, and the deletion at its bottom.
- **Creation.** Three kinds to choose from, fields in groups, and a summary beside them with the button.
- **Updates, logs, settings, tokens, login, setup, console.** Same tokens and controls.
- **Details of a chart.** The present value at the left, period and chart at the right.

## Not in this change

New data, new endpoints, a theme switch, other fonts, a disk use inside guests, which Proxmox gives only for containers.
