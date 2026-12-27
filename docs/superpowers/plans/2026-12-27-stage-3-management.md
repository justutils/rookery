# Stage 3, Management: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** see every VM and container of every node in one list, and start, stop, configure, snapshot and open the console of each one from Rookery.

**Architecture:** a third loop per node reads its guests every 10 seconds and applies the same kind of status rules as the servers. What the user decides about a guest is stored by Rookery. Every action becomes a job: Rookery sends it once, follows the Proxmox task to its end and tells the open pages. The console is a separate page, connected through a WebSocket that Rookery relays.

**Tech Stack:** as before, plus `axum` feature `ws`, `tokio-tungstenite` 0.29 (the version axum 0.8.9 already uses) and `tokio-rustls` (already in the lock file). In the browser, only in the console page: `@xterm/xterm` 6.0.0, `@xterm/addon-fit` 0.11.0, both MIT, and `@novnc/novnc` 1.7.0, MPL-2.0.

**Spec:** `docs/superpowers/specs/2026-12-23-rookery-design.md`, sections "VMs and containers", "Web pages of guests", "Network services", "Logs", "Tasks and errors", "Security".

## Global Constraints

- Minimum Proxmox VE version: 9.1. Log levels and services: from 9.2.4.
- Idle memory with two nodes: under 64 MB, read from the cgroup.
- Never call an endpoint that needs `Sys.Modify`. Never use `root@pam`.
- Rookery never repeats by itself an action that changes something.
- A token secret, a console ticket and a VNC password never appear in logs or error messages. Secret and ticket never reach the browser.
- Every endpoint needs a session. Every one that changes something needs the CSRF header. The WebSocket checks the `Origin` too.
- The main pages have no third-party code and keep the policy `default-src 'self'`. Only `/console.html` has a wider one, in Task 11.
- Names, notes, tags, links and log messages are inserted as text, never as HTML.
- Public repository: no real IPs, names, MACs or tokens. Examples use only `192.0.2.0/24`, `node-a`, `node-b`, `02:00:00:00:00:01`.
- Usable at 360 px width, by touch and from the keyboard. A state is always written, never only a color.
- All documentation, code and commits in English. The interface is in English and Italian.
- Checks for every task: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test`, `npm test`, `npm run build`, and the browser tests with `--trace off`.

## Facts about Proxmox VE, read in its source

`{g}` is `/nodes/{node}/qemu/{vmid}` or `/nodes/{node}/lxc/{vmid}`.

| Call | Needs | Notes |
|---|---|---|
| `GET /nodes/{n}/qemu`, `/lxc` | `VM.Audit` | Also `uptime`, `cpu`, `cpus`, `mem`, `maxmem`, `tags`, `lock`, `template`. What the token cannot see is left out, with no error |
| `POST {g}/status/start`, `stop`, `shutdown`, `reboot` | `VM.PowerMgmt` | Answer: the task ID. `stop` with `overrule-shutdown=1` also ends a shutdown that is waiting |
| `GET {g}/config` | `VM.Audit` | Has `digest`. `net0`... with the MAC, `ipconfig0`... on VMs with cloud-init, `agent`, `vga` |
| `PUT {g}/config` | see below | `digest` refuses the change if the configuration is no longer the same |
| `GET {g}/pending` | `VM.Audit` | Entries with `pending` or `delete` wait for a restart |
| `GET /nodes/{n}/lxc/{id}/interfaces` | `VM.Audit` | Running containers. `name`, `hardware-address`, `ip-addresses[]` with `ip-address`, `ip-address-type`, `prefix` |
| `GET /nodes/{n}/qemu/{id}/agent/network-get-interfaces` | `VM.GuestAgent.Audit` | The same list inside `result`. It fails without a running agent |
| `GET`, `POST {g}/snapshot`, `DELETE {g}/snapshot/{name}` | `VM.Audit`, `VM.Snapshot` | The list has an extra entry `current`. `vmstate` only on VMs. Names up to 40 characters |
| `POST {g}/snapshot/{name}/rollback` | `VM.Snapshot` | A running container is killed first. With `start` different from the present state it also needs `VM.PowerMgmt` |
| `GET {g}/feature?feature=snapshot` | `VM.Audit` | `hasFeature` is false when the storage has no snapshots |
| `GET /nodes/{n}/tasks/{upid}/status`, `/log` | own task or `Sys.Audit` | `status` is `running` or `stopped`, then `exitstatus`. Log: `start`, `limit`, lines with `n` and `t` |
| `GET /nodes/{n}/tasks` | `Sys.Audit` | Also `vmid`, `start`, `since`, `until` |
| `GET /nodes/{n}/journal` | `Sys.Syslog` | `lastentries` cannot go with `since` and `until`. Older pages: `lastentries` with `endcursor`. `since` with `until` has **no limit** on the size of the answer. `service` and `priority` from 9.2.4 |
| `POST /nodes/{n}/lxc/{id}/termproxy`, `/qemu/{id}/termproxy`, `/qemu/{id}/vncproxy` with `websocket=1` | `VM.Console` | `user`, `ticket`, `port`, and `password` for VNC. Someone must connect within 10 seconds |
| `GET {g}/vncwebsocket?port=&vncticket=` | `VM.Console` | Same user as the ticket. Frames up to 128 KiB, masked, not fragmented |

Privileges of the fields that this stage changes:

| Field | VM | Container |
|---|---|---|
| Name | `name`: `VM.Config.Options` | `hostname`: `VM.Config.Network` |
| Cores | `cores`: `VM.Config.CPU` | the same. Without `cores` a container uses all of them |
| RAM, swap | `memory`: `VM.Config.Memory` | `memory`, `swap`: the same |
| Start at boot, notes, tags | `onboot`, `description`, `tags`: `VM.Config.Options` | the same |

- A Proxmox `reboot` turns the guest off by force if it does not stop in time. The confirmation says so.
- `startup`, the order at boot, needs `Sys.Modify`, so it stays out.
- The console protocol, already in `scripts/check-console-token.py`: the first message is `user:ticket\n`, the answer starts with `OK`. Then `0:LENGTH:TEXT` for the keyboard, `1:COLUMNS:ROWS:` for the size, `2` to keep it alive.
- **A token can open a console in the present source:** `vncwebsocket` compares the ticket with the authenticated user, which for a token is its ID, and `POST /access/vncticket` declares `authid` as "UserId or token". It has not been tried on a real node. Tasks 10 and 11 come last, so the rest of the stage does not depend on it.
- **Tried in Chromium:** xterm.js needs inline `<style>` elements and loses its colors with `default-src 'self'`. noVNC opens with it, but draws some frames from `data:` images. Both together are about 520 kB, 140 kB compressed, and are downloaded only by the console page.

## Decisions

1. **An ID can be used again.** Proxmox gives the ID of a deleted guest to a new one. If a guest comes back with another kind, or with another name and no MAC in common, its choices in Rookery start from zero.
2. **Alarm after 3 readings,** as for servers. A guest that restarts is off for a moment and must not raise an alarm.
3. **One job at a time per guest.** A second one is refused with "busy". The exception is a forced stop while a shutdown waits.
4. **Addresses are read every 5 minutes,** at the start of the guest and when its page opens, at most two guests of a node at once. Each reading starts a process on the node.
5. **The VNC password reaches the browser.** noVNC needs it to answer the VM. It works once, only for that port. Token and ticket stay on the server.
6. **Starting a guest on a node that is off follows a setting:** ask, automatic or never. It is one for all the nodes, and starts as "ask". The server applies it, not only the page.
7. **The interface stays as it is.** This stage adds pages with the present look. The new design comes after stage 5.

## Review Focus

1. The page or Rookery closes while an action runs: the outcome is found again, and nothing is sent twice. Task 4.
2. A token made for stage 2: everything that worked still works, and each new button says which privilege is missing. Tasks 1, 3 and 5.
3. The node goes off with guests "always on": they turn grey and raise no alarm. Task 2.
4. A link such as `javascript:alert(1)`: refused on the server and never put in the page. Task 7.
5. A log range with millions of lines: Rookery stops reading at the limit and says so, without growing in memory. Task 9.

## Files

```
server/src/guests.rs             types, status rules, no network
server/src/guest_store.rs        what the user decided and the last addresses
server/src/settings.rs           choices for the whole of Rookery
server/src/jobs.rs               actions: sending, following, storing
server/src/links.rs              addresses of web pages, suggestions
server/src/console.rs            tickets and relay
server/src/pve/{client,types}.rs new calls
server/src/api/{guests,jobs,logs,console,settings}.rs
web/src/guest-state.ts           words and tone of a status, no DOM
web/src/guest-actions.ts         buttons and confirmations, shared
web/src/{guests-page,guest-page,logs-page,settings-page,jobs}.ts
web/src/links.ts                 link to address, no DOM
web/src/widgets/links.ts
web/console.html, web/src/console/{main,terminal,screen}.ts
```

---

### Task 1: New calls, privileges and samples

**Files:** Modify `server/src/pve/{client,types,mod}.rs`, `server/tests/support/fake_pve.rs`, `scripts/{record-fixtures.pl,test-record-fixtures.sh,README.md}`, `docs/installation.md`. Create fixtures `{lxc,qemu}-config`, `{lxc,qemu}-pending`, `lxc-interfaces`, `agent-interfaces`, `{lxc,qemu}-snapshots`, `task-status`, `task-log`. Test: `server/tests/pve_client.rs`, `server/tests/nodes.rs`.

**Interfaces, Produces:**
```rust
#[derive(Clone, Copy)] pub struct GuestId { pub kind: GuestKind, pub vmid: u32 }
pub struct GuestStatus { pub vmid: u32, pub name: String, pub kind: GuestKind, pub running: bool, pub template: bool,
                         pub uptime: u64, pub cpu: f64, pub cores: f64, pub memory_used: u64, pub memory_total: u64,
                         pub tags: Vec<String>, pub lock: Option<String> }
pub enum GuestCommand { Start, Shutdown, Stop, Reboot }
pub struct Snapshot { pub name: String, pub description: String, pub time: Option<i64>, pub parent: Option<String>, pub memory: bool }
pub struct GuestConfig { pub digest: String, pub values: BTreeMap<String, String> }
pub struct Interface { pub name: String, pub mac: String, pub addresses: Vec<IpAddr> }
pub enum TaskState { Running, Ended { outcome: Outcome, message: String } }
impl PveClient {
    pub async fn guest_command(&self, node: &str, guest: GuestId, command: GuestCommand) -> Result<String, PveError>;
    pub async fn guest_config(&self, node: &str, guest: GuestId) -> Result<GuestConfig, PveError>;
    pub async fn save_guest_config(&self, node: &str, guest: GuestId, changes: &[(String, String)], delete: &[String], digest: &str) -> Result<(), PveError>;
    pub async fn pending(&self, node: &str, guest: GuestId) -> Result<Vec<String>, PveError>;          // names of the fields
    pub async fn interfaces(&self, node: &str, guest: GuestId) -> Result<Vec<Interface>, PveError>;
    pub async fn snapshots(&self, node: &str, guest: GuestId) -> Result<Vec<Snapshot>, PveError>;     // without "current"
    pub async fn can_snapshot(&self, node: &str, guest: GuestId) -> Result<bool, PveError>;
    pub async fn create_snapshot(&self, node: &str, guest: GuestId, name: &str, description: &str, memory: bool) -> Result<String, PveError>;
    pub async fn roll_back(&self, node: &str, guest: GuestId, name: &str, start: bool) -> Result<String, PveError>;
    pub async fn delete_snapshot(&self, node: &str, guest: GuestId, name: &str) -> Result<String, PveError>;
    pub async fn task_state(&self, node: &str, upid: &str) -> Result<TaskState, PveError>;
    pub async fn task_log(&self, node: &str, upid: &str, start: u32, limit: u32) -> Result<Vec<String>, PveError>;
}
```
- Optional privileges added to `missing_privileges`, all on `/vms`: `VM.PowerMgmt`, `VM.Console`, `VM.Snapshot`, `VM.GuestAgent.Audit`, `VM.Config.Options`, `VM.Config.CPU`, `VM.Config.Memory`, `VM.Config.Network`. The card shows one hint and one command for all of them.
- Every part put in a path is checked first: snapshot names with `^[A-Za-z][A-Za-z0-9_-]{1,39}$`, a `upid` with `^UPID:[A-Za-z0-9:@!._-]+$`.
- Power commands and snapshots have the 30-second limit.
- The script records the new samples from one container and one VM. Private: names, notes, tags, snapshot names and texts, addresses, MACs, cloud-init users and keys. The IDs stay.

- [ ] **Step 1: failing tests:** one per call against the fake node, with method, path and parameters. `snapshots_leave_out_current`, `task_warnings_are_not_failures`, `unsafe_snapshot_name_is_not_sent`: `../x` never reaches the node. `old_token_lists_what_it_lacks`: only the new privileges. The fake `pvesh` contains a private name, note, address and MAC, and the script test fails if one is in the output.
- [ ] **Step 2:** `cargo test --test pve_client --test nodes && bash scripts/test-record-fixtures.sh`. Expected: FAIL.
- [ ] **Step 3:** implement, and add the new privileges to the two `pveum` commands and the table of the guide.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: Proxmox calls to manage guests`.

### Task 2: Guests, their status and what the user decides

**Files:** Create `server/src/{guests,guest_store}.rs`, `server/src/api/guests.rs`, `server/tests/guests.rs`. Modify `server/src/{db,poller,readings,config,lib}.rs`, `server/src/api/{mod,events}.rs`, `web/src/{types,store}.ts`, `web/src/widgets/guests.ts`.

**Interfaces, Produces:**
```rust
pub enum GuestMode { Always, OnDemand }                       // default OnDemand
pub enum GuestState { Running, Stopped, StoppedByUser, Alarm, Unknown }   // Unknown: the node is not on
pub enum Label { Dns, Dhcp }
pub struct Link { pub name: String, pub address: String }
pub struct Network { pub name: String, pub mac: Option<String>, pub addresses: Vec<Address>, pub inside: bool }
pub struct Address { pub ip: IpAddr, pub fixed: bool, pub seen: Option<i64> }
pub enum AddressProblem { NoAgent, AgentSilent, MissingPrivilege, NeverSeen }
pub struct GuestView { pub status: GuestStatus, pub state: GuestState, pub mode: GuestMode, pub labels: Vec<Label>,
                       pub links: Vec<Link>, pub networks: Vec<Network>, pub address_problem: Option<AddressProblem> }
pub struct NodeGuests { pub node_id: i64, pub at: Option<i64>, pub guests: Vec<GuestView> }   // at: None = never read
pub fn next_state(node_online: bool, running: bool, mode: GuestMode, stopped_by_user: bool, stopped_readings: u32) -> GuestState;
pub fn networks(config: &GuestConfig, live: Option<&[Interface]>, before: &[Network], now: i64) -> Vec<Network>;
```
```sql
CREATE TABLE guests (
  node_id INTEGER NOT NULL REFERENCES nodes (id) ON DELETE CASCADE, vmid INTEGER NOT NULL,
  mode TEXT NOT NULL DEFAULT 'on_demand' CHECK (mode IN ('always','on_demand')),
  stopped_by_user INTEGER NOT NULL DEFAULT 0,
  labels TEXT NOT NULL DEFAULT '[]', links TEXT NOT NULL DEFAULT '[]',
  last TEXT NOT NULL,          -- status and networks as last read, JSON
  PRIMARY KEY (node_id, vmid));
```
- Event `guests`: one `NodeGuests` for each node that changed. It replaces `slow.guests` in the readings, which is removed. Old saved readings still load.
- `PUT /api/nodes/{id}/guests/{vmid}` with `{mode, labels}`. `GET` of the same address reads the addresses now and answers the `GuestView`.
- Rules of `next_state`: node not on → `Unknown`. Running → `Running`, and `stopped_by_user` ends. Stopped by the user → `StoppedByUser`. `Always` with 3 readings in a row stopped → `Alarm`. Otherwise `Stopped`.
- A template has no mode and is never an alarm.
- `networks`: MAC and fixed address from `net*`, `ip=` and `ip6=`, or `ipconfig*`. Live addresses join by MAC. Loopback and link-local are dropped. A live card whose MAC is not in the configuration has `inside: true`. Without live data the addresses seen before stay, with `seen`.
- A guest missing from a complete list leaves the page, and its row stays for decision 1. A failed list changes nothing.

- [ ] **Step 1: failing tests**
  - unit: each rule of `next_state`, and `restart_is_no_alarm`: stopped twice, then running. `networks_join_by_mac`, `docker_cards_are_inside`, `off_guest_keeps_its_last_address`, `fixed_address_needs_no_running_guest`, `loopback_is_dropped`.
  - `server/tests/guests.rs`: `node_off_raises_no_guest_alarm`, `choices_survive_a_restart`, `reused_id_starts_from_zero`, `renamed_guest_keeps_its_choices`: the MAC is the same. `lost_privilege_keeps_the_choices`. `addresses_are_read_two_at_a_time`. `hanging_agent_does_not_stop_the_list`. `old_readings_still_load`.
- [ ] **Step 2:** `cargo test --lib guests && cargo test --test guests`. Expected: FAIL.
- [ ] **Step 3:** implement. The guests widget reads the new event and looks the same.
- [ ] **Step 4:** the whole suite. Expected: PASS, with the tests of the guests widget too.
- [ ] **Step 5:** commit `feat: status, choices and addresses of the guests`.

### Task 3: List of VMs and containers

**Files:** Create `web/src/{guest-state,guests-page}.ts`, `web/test/guest-state.test.ts`, `web/e2e/guests.spec.ts`. Modify `web/src/{shell,style.css}`, `web/src/i18n/{en,it}.ts`, `web/src/widgets/guests.ts`, `server/examples/dev_server.rs`.

**Interfaces, Consumes:** Task 2. **Produces:**
```ts
export interface Row { node: NodeView; guest: GuestView }
export interface Filter { node: number | null; kind: "vm" | "container" | null; state: GuestState | null; tag: string | null; text: string }
export function matches(row: Row, filter: Filter): boolean;            // text: name, ID, MAC, address
export function describeGuest(guest: GuestView): { label: MessageKey; tone: Tone };
```
- Address `#/guests`, with "VMs and containers" in the top bar. The filter is in the address, so going back keeps it: `#/guests?node=1&text=proxy`. The router accepts a page with parameters.
- Each row: state in words, name, ID, kind, node, tags, one line per network card. Alarms first, then by node and ID. Each MAC and IP has a "Copy" button. Cards `inside` are hidden behind "2 more".
- No address: the reason in words. For `MissingPrivilege` the hint with the command.
- An alarm also marks the item in the top bar with the number of guests in alarm. Its name for screen readers says it in words.
- At 360 px each guest is a card, not a table row.

- [ ] **Step 1: failing tests:** `text_finds_mac_and_address`, `filters_add_up`. e2e: filter by state and tag, the filter after going back, a guest of an off node in grey with its last address and time, an alarm in the list and in the top bar, a tag and a name with HTML shown as text, no sideways scrolling at 360 px, copy from the keyboard.
- [ ] **Step 2:** `npm test && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: list of VMs and containers`.

### Task 4: Jobs and power of the guests

**Files:** Create `server/src/{jobs,settings}.rs`, `server/src/api/{jobs,settings}.rs`, `server/tests/jobs.rs`. Modify `server/src/{db,lib,poller}.rs`, `server/src/api/{mod,events,guests,power}.rs`, `web/src/{types,store}.ts`.

**Interfaces, Produces:**
```rust
pub enum Action { Start, Shutdown, Stop, Reboot, SnapshotCreate, SnapshotRollback, SnapshotDelete }
pub enum Step { WaitingForNode, Sending, Running, Done }
pub struct Job { pub id: i64, pub node_id: i64, pub vmid: u32, pub guest_name: String, pub action: Action, pub detail: String,
                 pub step: Step, pub upid: Option<String>, pub started: i64, pub ended: Option<i64>,
                 pub outcome: Option<JobOutcome>, pub message: String }
pub enum JobOutcome { Ok, Warning, Failed, Unknown }
pub enum NodeOff { Ask, Automatic, Never }                    // default Ask
pub struct Settings { pub node_off: NodeOff }                 // key "settings" of the settings table, JSON
impl Jobs {
    pub async fn power(&self, node_id: i64, vmid: u32, command: GuestCommand, turn_on_node: bool) -> anyhow::Result<Job>;
    pub fn snapshot(&self) -> Vec<Job>;                // running, and those ended in the last 24 hours
    pub fn subscribe(&self) -> watch::Receiver<u64>;
    pub async fn resume(&self) -> anyhow::Result<()>;  // at start
}
```
- `POST /api/nodes/{id}/guests/{vmid}/{start|shutdown|stop|reboot}` answers 202 with the `Job`. `start` accepts `{turn_on_node}`, false when missing. `GET /api/jobs/{id}/log` gives the text of its task. Event `jobs`: the whole list.
- `GET` and `PUT /api/settings`. Event `settings`, so an open page never follows an old choice.
- Table `jobs` with the fields of `Job`. It is written **before** the request, as `Sending`, and again with the `upid`.
- A task is followed every second for 30 seconds, then every 5. A node that does not answer pauses it. It ends as `Unknown` if the node no longer knows the task.
- `resume`: `Running` is followed again. `Sending` becomes `Unknown`, because nobody knows if Proxmox got it, and is never sent again. `WaitingForNode` goes on within its limit.
- After a job ends, the guest list of that node is read at once.
- `Shutdown` and `Stop` that end well set `stopped_by_user`. A failed one does not.
- **Start with the node off:** the job powers the node on as in stage 1, waits for it, reads the guest list again, and starts the guest only if it is not already running. After 5 minutes it fails with "The server did not turn on in time". Without a MAC it is refused at once.
- **Before turning on the node,** the setting decides. `Ask`: only with `turn_on_node: true`, otherwise 409 `node_off`. `Automatic`: always. `Never`: 409 `node_off` even with `turn_on_node: true`. When it refuses, no wake-up packet is sent.
- Errors: `node_off`, `busy`, `already_running`, `not_running`, `guest_not_found`, `no_mac`, or the Proxmox message.

- [ ] **Step 1: failing tests:** `action_is_followed_to_the_end`, `failed_task_shows_the_proxmox_message`, `second_action_is_busy`, `forced_stop_overrules_a_shutdown`, `restart_follows_the_same_task`, `restart_never_sends_twice`: the fake node counts one `POST`. `start_wakes_the_node_first`, `asking_needs_a_yes`, `never_sends_no_wake_up_packet`, `automatic_needs_no_yes`, `guest_that_started_by_itself_is_not_started`, `node_that_stays_off_fails_after_5_minutes`, `rookery_restart_keeps_waiting_for_the_node`, `failed_shutdown_is_not_stopped_by_user`, `forgotten_task_is_unknown`.
- [ ] **Step 2:** `cargo test --test jobs`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: start and stop guests, and follow every action`.

### Task 5: Buttons and guest page

**Files:** Create `web/src/{guest-actions,guest-page,settings-page,jobs}.ts`, `web/e2e/actions.spec.ts`. Modify `web/src/{guests-page,power-dialog,shell,style.css}`, `web/src/widgets/guests.ts`, `web/src/i18n/{en,it}.ts`, `server/src/api/power.rs`, `server/examples/dev_server.rs`.

**Interfaces, Consumes:** Tasks 2 to 4. **Produces:**
```ts
export function guestActions(row: Row, store: Store, options: { compact: boolean }): HTMLElement;
export function guestPage(store: Store, node: number, vmid: number): Page;      // #/guests/{node}/{vmid}
```
- **Quick actions,** in the widget and in the list: "Start" when off, "Shut down" when on. The others are on the page: reboot, forced stop.
- **Confirmation** for everything except start. With the "DNS" or "DHCP" label: "This guest provides DNS to the network. The network may not work during this operation." The same line when shutting down or rebooting the node that hosts it: `shutdown-preview` gains `labels` for each guest. Forced stop warns about lost data. If Rookery runs on that node, the confirmation of a guest says that it could be Rookery itself.
- **Node off,** by the setting:
  - Ask: "Start" opens a confirmation, "node-b is off. Turn it on and start proxy?".
  - Automatic: the button reads "Turn on node-b and start" and asks nothing.
  - Never: the button is disabled, with "node-b cannot be reached. Turn it on first".
  - Without a MAC address the last form applies, and says that the address is missing.
- **Settings page,** `#/settings`, from the top bar: the three choices, each with one line that explains it.
- The steps are shown as they happen: "Turning on node-b", "Starting", "Running".
- While a job runs, its button is replaced by the step in words. An outcome that is not good stays on the row until it is closed, with the Proxmox message and "Show the full text".
- **Page:** state, uptime, CPU, RAM, network cards, "Always on" or "On demand" with an explanation, the two labels, actions, latest tasks of that guest. Snapshots, links, configuration and console join in the next tasks.
- A missing privilege hides no button: it is disabled and the reason is next to it, with the command once per page.

- [ ] **Step 1: failing tests:** e2e: start and stop from the widget. Shutdown needs the confirmation and Escape cancels it. The DNS warning on the guest and on its node. The three choices with the node off, changed in the settings. The steps, then the guest on. A failed start keeps its message after a reload. A guest set to "always on" that stops turns into an alarm, and reads "stopped by you" when Rookery stopped it. An old token disables the button and names `VM.PowerMgmt`. The page of a guest that no longer exists says so. The keyboard focus stays in place when a row changes.
- [ ] **Step 2:** `npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: guest page and quick actions`.

### Task 6: Snapshots

**Files:** Modify `server/src/jobs.rs`, `server/src/api/guests.rs`, `web/src/guest-page.ts`, `web/src/i18n/{en,it}.ts`. Test: `server/tests/jobs.rs`, `web/e2e/actions.spec.ts`.

**Interfaces, Produces:** `GET /api/nodes/{id}/guests/{vmid}/snapshots` → `{ supported: boolean, snapshots: Snapshot[] }`. `POST` with `{name, description, memory}`. `POST .../snapshots/{name}/rollback`. `DELETE .../snapshots/{name}`. The last three answer 202 with a `Job`.

- Newest first, with date, text and whether it holds the RAM. The suggested name is `before-YYYYMMDD-HHMM`. The RAM choice exists only for a running VM.
- **Roll back:** the confirmation says from when the data comes back, that everything later is lost, and that a running guest is stopped at once. It starts again if it was running. The network warning applies.
- Storage without snapshots: "The storage of this guest does not support snapshots".
- The list is read again when a job of that guest ends.

- [ ] **Step 1: failing tests:** `rollback_restarts_what_was_running`, `bad_snapshot_name_is_refused`. e2e: create, roll back with confirmation, delete. A storage without support. A text with HTML shown as text.
- [ ] **Step 2:** `cargo test --test jobs && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: snapshots`.

### Task 7: Web pages of the guests

**Files:** Create `server/src/links.rs`, `web/src/{links.ts,widgets/links.ts}`, `web/test/links.test.ts`, `web/e2e/links.spec.ts`. Modify `server/src/{dashboard,guest_store}.rs`, `server/src/api/guests.rs`, `web/src/{guest-page,guests-page,widget-form,types}.ts`, `web/src/widgets/index.ts`, `web/src/i18n/{en,it}.ts`.

**Interfaces, Produces:**
```rust
pub fn check_link(link: &Link) -> Result<(), &'static str>;
pub async fn suggest(address: IpAddr) -> Vec<Link>;       // ports 80, 443, 3000, 5000, 8000, 8080, 8081, 8096, 8123, 8443, 9000, 9090
```
```ts
export function addressOf(link: Link, networks: Network[]): { url: string } | { problem: "no_address" };
```
- `PUT /api/nodes/{id}/guests/{vmid}/links` with the whole list. Up to 10, name 1 to 40 characters, address up to 200.
- The address is empty, `:PORT`, `/PATH`, `:PORT/PATH`, or complete with `http://` or `https://`. Anything else is refused, on the server and again in `addressOf`.
- What is missing comes from `http://`, the first address of the guest, IPv4 before IPv6, never one of a card `inside`, and port 80. An IPv6 address goes in brackets.
- The link opens a new tab with `rel="noopener noreferrer"`. It is disabled, with the reason, when the guest or its node is off, or when the address is needed and unknown.
- **"Look for web pages":** `POST .../links/suggest`. It tries only that guest, only with the button, 2 seconds for each port, with plain requests that carry no data and follow no redirect. It proposes, and the user chooses.
- Widget "Web pages": the buttons of every node or of one, grouped by node.

- [ ] **Step 1: failing tests:** `links_take_defaults`: empty gives `http://192.0.2.20`, `:8123` gives `http://192.0.2.20:8123`, `/admin` gives `http://192.0.2.20/admin`. `only_web_addresses`: `javascript:alert(1)`, `data:`, `//host`, `http://` with a user name are refused. `suggest_knows_https`. e2e: add, open, disabled when off, the widget, the suggestions confirmed one by one.
- [ ] **Step 2:** `cargo test && npm test && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: links to the web pages of the guests`.

### Task 8: Configuration

**Files:** Modify `server/src/api/guests.rs`, `server/src/guests.rs`, `web/src/guest-page.ts`, `web/src/i18n/{en,it}.ts`. Create `web/src/guest-form.ts`, `web/e2e/config.spec.ts`. Test: `server/tests/guests.rs`.

**Interfaces, Produces:**
```rust
pub struct Settings { pub name: String, pub cores: Option<u32>, pub memory: u32, pub swap: Option<u32>,
                      pub start_at_boot: bool, pub notes: String, pub tags: Vec<String> }   // MiB. swap: containers only
pub fn settings(guest: GuestId, config: &GuestConfig) -> Settings;
pub fn changes(guest: GuestId, before: &Settings, after: &Settings) -> (Vec<(String, String)>, Vec<String>);
```
- `GET /api/nodes/{id}/guests/{vmid}/config` → `{ digest, settings, pending: string[], sockets }`. `PUT` with `{ digest, settings }`.
- Only what changed is sent, so a field without its privilege does not stop the others. `cores: null` on a container deletes the limit.
- `sockets` is shown and not changed: "2 sockets with 4 cores: 8 in all".
- Changed elsewhere: 409 `config_changed`, "This configuration was changed elsewhere. Reload the page". What was typed stays visible.
- After saving, the fields in `pending` read "after a restart".
- Limits as in Proxmox: container RAM from 16 MiB, name valid as a host name. The rest is refused by Proxmox, and its message is shown.
- Disks and network are in stage 4: the page shows them and does not change them.

- [ ] **Step 1: failing tests:** `only_changes_are_sent`, `hostname_for_containers`, `no_limit_deletes_cores`, `changed_elsewhere_is_refused`. e2e: change the RAM and read "after a restart". A refused field shows the Proxmox message. Notes with HTML shown as text.
- [ ] **Step 2:** `cargo test --test guests && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: change the configuration of a guest`.

### Task 9: Full logs

**Files:** Create `server/src/api/logs.rs`, `server/tests/logs.rs`, `web/src/logs-page.ts`, `web/e2e/logs.spec.ts`. Modify `server/src/pve/{client,types}.rs`, `web/src/{shell,guest-page}.ts`, `web/src/widgets/{log,tasks}.ts`, `web/src/i18n/{en,it}.ts`.

**Interfaces, Produces:**
```rust
pub struct LogQuery { pub level: Option<Level>, pub service: Option<String>, pub range: Option<(i64, i64)>, pub before: Option<String> }
pub struct LogPage { pub levels: bool, pub entries: Vec<LogEntry>, pub before: Option<String>, pub cut: bool }
```
- `#/logs`, with one tab for tasks and one for the system log, reached from the top bar and from the two widgets.
- **Tasks:** `GET /api/nodes/{id}/task-list?vmid=&start=`, 50 at a time. A row opens the full text, which grows while the task runs: `GET /api/nodes/{id}/task-log?upid=&start=`, 500 lines at a time, every 2 seconds.
- **System:** `GET /api/nodes/{id}/journal` with the fields of `LogQuery`. Without a range, 500 lines and "Older" with the cursor. With a range, at most 7 days.
- The answer of a range is read as it comes and stops at 8 MiB or 5,000 entries: `cut: true` and "Too many messages. Only the first 5,000 are shown: choose a shorter range or a level".
- Level and service only from 9.2.4. The service field accepts what Proxmox accepts: `[A-Za-z0-9_.@:*?!\[\]/-]`, 128 characters.
- Node off: "The log cannot be read while the server is off".

- [ ] **Step 1: failing tests:** `range_stops_at_the_limit`: a fake answer of 50 MiB, and the server reads less than 9. `older_page_uses_the_cursor`, `service_needs_9_2_4`, `foreign_upid_is_refused`. e2e: tasks of one guest, the text of a running task that grows, the filters, "Older", the off node.
- [ ] **Step 2:** `cargo test --test logs && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: full task list and system log`.

### Task 10: Console relay

**Files:** Create `server/src/console.rs`, `server/src/api/console.rs`, `server/tests/console.rs`. Modify `server/Cargo.toml`, `server/src/pve/{client,fingerprint}.rs`, `server/src/api/mod.rs`, `server/tests/support/fake_pve.rs`, `THIRD-PARTY-NOTICES.md`.

**Interfaces, Produces:**
```rust
pub enum Screen { Terminal, Vnc }
impl PveClient { pub async fn open_console(&self, node: &str, guest: GuestId) -> Result<Console, PveError>; }
pub struct Console { pub screen: Screen, pub password: Option<String>, /* the connected socket */ }
```
- `GET /api/nodes/{id}/guests/{vmid}/console` upgrades to a WebSocket. First message from the server, as text: `{"screen":"terminal"}` or `{"screen":"vnc","password":"..."}`. Then binary in both directions.
- **Before the upgrade:** session valid, `Origin` equal to the `Host` of the request, guest running, `VM.Console` present. Otherwise the usual JSON error.
- A VM whose `vga` is `serialN` opens a terminal. The others open VNC.
- Rookery connects with the pinned certificate, sends `user:ticket\n` for terminals, waits for `OK` and drops it. Only then does the browser get the first message.
- Browser frames over 128 KiB are split. A slow side slows the other: nothing is kept in memory beyond one frame per direction.
- The session is checked every 20 seconds: a logout closes the console. At most 8 consoles. No answer from the node within 10 seconds is an error. Both sides are closed when either one ends.

- [ ] **Step 1: failing tests:** the fake node speaks `termproxy`, `vncproxy` and `vncwebsocket`. `console_relays_both_ways`, `other_origin_is_refused`, `no_session_no_console`, `logout_closes_the_console`, `changed_certificate_gets_nothing`: no ticket is sent. `serial_vm_opens_a_terminal`, `ticket_never_reaches_the_browser`: it is in no message. `large_paste_is_split`, `ninth_console_is_refused`, `closed_page_closes_the_node_side`.
- [ ] **Step 2:** `cargo test --test console`. Expected: FAIL.
- [ ] **Step 3:** implement, then `python3 scripts/third-party-notices.py`.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: relay the console of the guests`.

### Task 11: Console page

**Files:** Create `web/console.html`, `web/vite.config.ts`, `web/src/console/{main,terminal,screen}.ts`, `web/e2e/console.spec.ts`. Modify `web/package.json`, `web/src/{guest-actions,guest-page}.ts`, `web/src/i18n/{en,it}.ts`, `server/src/api/{mod,assets}.rs`, `scripts/third-party-notices.py`, `THIRD-PARTY-NOTICES.md`.

- "Console" opens `/console.html?node=1&guest=101` in a new tab.
- Only for `/console.html`: `default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`. The scripts stay `'self'` only. Every other page keeps the present policy.
- **Terminal:** the size follows the window. Copy and paste as in the browser. Text goes out as UTF-8, and LENGTH counts bytes. `2` every 30 seconds.
- **Screen:** scales to the window. A button sends Ctrl+Alt+Del. Another gives full screen.
- States in words: "Connecting", "Connected", "Disconnected" with the reason and "Connect again". It never connects again by itself, because a login could be left open on the screen.
- The first line of a container's terminal is empty until a key is pressed: the page says "Press Enter if nothing appears".
- Leaving the page with a connected console asks nothing, as in Proxmox.
- The notices also list the browser libraries, with their licences and the address of the noVNC source, as MPL-2.0 asks.

- [ ] **Step 1: failing tests:** e2e: the text of the fake terminal with its color, a typed `è` arriving whole, the size sent, the VNC handshake of the fake node reaching "Connected", "Disconnected" when the node closes, the main page still without console code: no request for it. Header tests: the two policies.
- [ ] **Step 2:** `npm run e2e -- --trace off && cargo test --test serve`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command, then `python3 scripts/third-party-notices.py --check`. Expected: PASS.
- [ ] **Step 5:** commit `feat: console page`.

### Task 12: Guide, memory and real trial

**Files:** Modify `docs/installation.md`, `README.md`, `scripts/README.md`.

- [ ] **Step 1:** guide: what each privilege is for, the command that upgrades the role, "always on" and "on demand" for guests, how addresses are found, the console and its limits. README: what works now, and a screenshot that includes the RAM widget.
- [ ] **Step 2:** measure the memory with two fake nodes of 50 guests each, two open pages and two consoles, for 10 minutes. Expected: under 64 MB.
- [ ] **Step 3:** every check in Global Constraints, the notices, the script tests and the package test. Expected: PASS.
- [ ] **Step 4:** commit `docs: guide for managing guests`.
- [ ] **Step 5, maintainer:** on the real nodes, with a test container and a test VM:
  - [ ] role upgraded with the command, no missing privilege on the cards
  - [ ] MAC and IP match Proxmox, for a container and for a VM with the agent
  - [ ] start, shutdown, reboot and forced stop
  - [ ] start of a guest on a node that is off
  - [ ] snapshot, roll back, delete
  - [ ] a changed RAM reads "after a restart"
  - [ ] console of the container and of the VM, with the token
  - [ ] samples recorded with the script replace the handwritten ones

---

## Left for later stages

Disk and network changes, creation, deletion, devices and the certificate of a private authority are in stage 4. Updates of guests and the detection of DNS and DHCP are in stage 5. The new design of the interface, with a summary per node, comes after stage 5.
