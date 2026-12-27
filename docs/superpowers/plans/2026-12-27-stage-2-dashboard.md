# Stage 2, Dashboard: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a dashboard of widgets that shows CPU, RAM, disk, network, guests, updates, tasks and logs of every node, with the last known values of the nodes that are off.

**Architecture:** the 10-second poll also keeps CPU and RAM. A second, slower task per node reads storage, guests, network and updates, so a slow storage never delays the status. Open pages receive all this through the existing event stream. History, tasks and logs are read only while a widget shows them, through a short server cache. The grid and the charts are our own TypeScript, with no library.

**Tech Stack:** as in stage 1. No new runtime dependency, in Rust or in the browser.

**Spec:** `docs/superpowers/specs/2026-12-23-rookery-design.md`, sections "Dashboard", "Logs", "Updates".

## Global Constraints

- Minimum Proxmox VE version: 9.1. Levels in the logs: from 9.2.4.
- Idle memory with two nodes: under 64 MB, read from the cgroup.
- Everything in this stage only reads from Proxmox. Never call an endpoint that needs `Sys.Modify`.
- Rookery stores no metrics. It stores only the last value of each node.
- Public repository: no real IPs, names, MACs or tokens. Examples use only `192.0.2.0/24`, `node-a`, `node-b`, `02:00:00:00:00:01`.
- A token secret never appears in API responses, logs or error messages.
- The interface has no third-party code. The page policy stays `default-src 'self'`: positions and sizes are set with `element.style.setProperty`, never with a `style` attribute.
- Names, package titles and log messages are inserted as text, never as HTML.
- Usable at 360 px width, by touch and from the keyboard. A state is always written, never only a color.
- All documentation, code and commits in English. The interface is in English and Italian.
- Checks for every task: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test`, `npm test`, `npm run build`.

## Facts about Proxmox VE, read in its source

| Call | Needs | Notes |
|---|---|---|
| `GET /nodes/{n}/status` | `Sys.Audit` | `cpu` from 0 to 1, `cpuinfo.cpus`, `memory.used`, `memory.total`, `rootfs.used`, `rootfs.total` |
| `GET /nodes/{n}/storage` | `Datastore.Audit` | Without it the entry is **left out, with no error**. `storage`, `type`, `active`, `enabled`, `shared`, `used`, `total` |
| `GET /nodes/{n}/rrddata` | `Sys.Audit` | `timeframe` is `hour`, `day`, `week`, `month` or `year`, `cf=AVERAGE`. Rows have `time`, `cpu`, `maxcpu`, `memused`, `memtotal`, `netin`, `netout`. A missing sample has no key. `netin` and `netout` are bytes per second. `day` and `month` have 1440 rows. After an upgrade, older rows have a different step |
| `GET /nodes/{n}/qemu`, `/lxc` | `VM.Audit` | Guests without the privilege are left out, with no error |
| `GET /nodes/{n}/tasks` | `Sys.Audit` | `source=all`, `limit`, `typefilter`, `statusfilter=ok`. `status` is `OK`, `RUNNING`, `WARNINGS: n` or an error text |
| `GET /nodes/{n}/journal` | `Sys.Syslog` | `lastentries`. From 9.2.4 also `structured=1` and `priority=N`, that level and more severe |
| `GET /nodes/{n}/apt/update` | `Sys.Audit` | `Package`, `Title`, `OldVersion`, `Version`, `Origin`. `OldVersion` is missing for a new package |
| `GET /nodes/{n}/apt/versions` | `Sys.Audit` | Installed kernels, and `RunningKernel` on the entry `proxmox-ve` |

Structured journal records are objects with a field `ty` for `cursor`, `host` and `reboot`. A record of another kind is a message: `t` in microseconds, `id`, `pid`, `p` from 0 to 7, `msg`. `p` can be missing and then counts as 6. Without `structured`, the answer is a list of strings whose first and last are cursors.

**Security updates cannot be told apart on nodes.** Proxmox reports only the origin, `Debian` or `Proxmox`, and Debian uses the same origin for both kinds. The changelogs need `Sys.Modify`. So this stage shows the number of updates, and the icon does not turn red for nodes.

## Review Focus

1. A network storage that hangs: the node stays "on", and CPU and RAM keep moving. Task 3.
2. A token made for stage 1, without the new privileges: the widget says which one is missing and shows the command, not "no storage" or "no messages". Tasks 2 and 9.
3. The dashboard open on two devices and edited on both: the second save is refused and nothing is lost in silence. Tasks 5 and 7.
4. A server removed while widgets still point at it: they say so and can be removed. The others keep working. Task 8.
5. The browser tab hidden for a night, or a node that restarts: no pile of requests, and the charts show a gap, not a line down to zero. Tasks 4 and 8.

## Files

```
server/src/readings.rs         last values: types, slow task, storing
server/src/updates.rs          updates per node: hourly task, storing
server/src/cache.rs            short cache, one request at a time per key
server/src/dashboard.rs        layout: types, validation, revision
server/src/pve/{client,types}  new calls
server/src/api/{dashboard,reads,updates}.rs
web/src/store.ts               live data shared by the pages
web/src/shell.ts               top bar, navigation, updates icon
web/src/node-card.ts           card taken out of nodes.ts
web/src/grid.ts                placement rules, no DOM
web/src/dashboard.ts           grid on screen, edit mode
web/src/widget-form.ts         add and edit a widget
web/src/widgets/*.ts           one file per kind
web/src/chart.ts               SVG line chart
web/src/series.ts              totals and series, no DOM
web/src/updates-page.ts        full list
```

---

### Task 1: Sample answers

The maintainer runs the scripts once, so they must already cover this stage.

**Files:** Modify `scripts/record-fixtures.pl`, `scripts/README.md`, `scripts/test-record-fixtures.sh`. Create `server/tests/fixtures/pve/{storage,rrddata-hour,tasks,journal,journal-structured,apt-update,apt-versions}.json`.

New files written by the script, all with `pvesh get`: `/nodes/{n}/storage`, `/nodes/{n}/rrddata --timeframe hour`, `/nodes/{n}/tasks --source all --limit 20`, `/nodes/{n}/journal --lastentries 20`, the same with `--structured 1`, `/nodes/{n}/apt/update`, `/nodes/{n}/apt/versions`.

What stays private:
- Storage names become `storage-1`, `storage-2`, except `local`, `local-lvm` and `local-zfs`.
- Users and tokens become `user@pve`. A `upid` is rebuilt from the cleaned fields.
- Every journal message becomes `message`, every cursor `cursor`. A plain journal line keeps only its date and becomes `<date> node-a service[1]: message`.
- `id` in a task becomes empty unless it is a number.
- Package names, versions, `Origin`, `CurrentState` and `RunningKernel` stay. `Title` and `Description` are removed.
- If a node refuses `--structured`, that file is skipped and the script says so.

- [ ] **Step 1:** extend the fake `pvesh` in the test with a known storage name, user, journal message, cursor and task id. The test fails if `grep -r` finds one in the output, or if one of the seven files is missing.
- [ ] **Step 2:** `bash scripts/test-record-fixtures.sh`. Expected: FAIL, files missing.
- [ ] **Step 3:** extend the script. Write the seven fixtures by hand from the table above, in the same form.
- [ ] **Step 4:** `bash scripts/test-record-fixtures.sh`. Expected: PASS.
- [ ] **Step 5:** commit `feat: record sample answers for the dashboard`.

### Task 2: New calls and privileges

**Files:** Modify `server/src/pve/{client,types,mod}.rs`, `server/src/api/nodes.rs`, `server/src/poller.rs`, `web/src/node-form.ts`, `web/src/types.ts`, `docs/installation.md`, `server/tests/fixtures/pve/permissions.json`, `server/tests/support/fake_pve.rs`. Test: `server/tests/pve_client.rs`, `server/tests/nodes.rs`, unit tests in `types.rs`.

**Interfaces, Produces:**
```rust
impl PveClient {
    pub async fn storages(&self, node: &str) -> Result<Vec<Storage>, PveError>;      // active and enabled only
    pub async fn guests(&self, node: &str) -> Result<Vec<GuestStatus>, PveError>;    // no templates, sorted by ID
    pub async fn history(&self, node: &str, range: Range) -> Result<Vec<Sample>, PveError>;
    pub async fn tasks(&self, node: &str, limit: u32) -> Result<Vec<Task>, PveError>;
    pub async fn last_update_check(&self, node: &str) -> Result<Option<i64>, PveError>;
    pub async fn journal(&self, node: &str, level: Option<Level>, limit: u32) -> Result<Vec<LogEntry>, PveError>;
    pub async fn pending_updates(&self, node: &str) -> Result<Vec<Package>, PveError>;
    pub async fn waiting_kernel(&self, node: &str) -> Result<Option<String>, PveError>;
}
pub struct Storage { pub name: String, pub kind: String, pub shared: bool, pub used: u64, pub total: u64 }
pub struct GuestStatus { pub vmid: u32, pub name: String, pub kind: GuestKind, pub running: bool }
pub enum Range { Hour, Day, Week, Month, Year }
pub struct Sample { pub time: i64, pub cpu: Option<f64>, pub cores: Option<f64>, pub memory_used: Option<f64>,
                    pub memory_total: Option<f64>, pub net_in: Option<f64>, pub net_out: Option<f64> }
pub struct Task { pub upid: String, pub kind: String, pub target: String, pub user: String,
                  pub started: i64, pub ended: Option<i64>, pub outcome: Outcome, pub message: String }
pub enum Outcome { Running, Ok, Warning, Failed }
pub enum Level { Error, Warning, Info }     // priority 3, 4, 6
pub struct LogEntry { pub time: Option<i64>, pub source: String, pub message: String, pub level: Option<Level> }
pub struct Package { pub name: String, pub title: String, pub old: Option<String>, pub new: String, pub origin: String }
impl Version { pub fn is_at_least(&self, minimum: &[u32]) -> bool }   // replaces the two-number form
```
- `NodeStatus` gains `cpu: f64`, `cores: u32`, `memory_used: u64`, `memory_total: u64`, `root_used: u64`, `root_total: u64`.
- `journal(.., None, ..)` is the form for nodes older than 9.2.4: no `structured`, both cursors dropped, the whole line in `message`, `level: None`. The caller chooses from the saved version.
- `last_update_check`: `endtime` of the newest task with `typefilter=aptupdate`, `statusfilter=ok`, `limit=1`.
- `waiting_kernel`: among packages with `CurrentState == "Installed"` named `(proxmox|pve)-kernel-A.B.C-D-pve`, with or without `-signed`, the highest by numbers. `Some` only if it is higher than `RunningKernel`.
- 30-second limit for `storages`, `guests`, `history`, `journal`, `pending_updates` and `waiting_kernel`. 5 seconds for the rest, as before.
- `running_guests` stays and is built on `guests`.
- `required_privileges(pve_node: &str) -> Vec<Missing>` in `pve/mod.rs`: `Sys.PowerMgmt` and `Sys.Syslog` on `/nodes/{node}`, `VM.Audit` on `/vms`, `Datastore.Audit` on `/storage`. Used by the check on save and by the poller.
- `NodeView` gains `missing_privileges: Vec<Missing>`, read when polling starts, after a node comes back, and every hour. A failed read keeps the previous list. A change of the list counts as news for the `nodes` event.

The token commands in the guide and in the form become:

```bash
pveum role add Rookery --privs "Sys.Audit Sys.PowerMgmt Sys.Syslog VM.Audit Datastore.Audit"
```

For those who already have the role:

```bash
pveum role modify Rookery --append 1 --privs "Sys.Syslog Datastore.Audit"
```

- [ ] **Step 1: failing tests**
  - `reads_storages`, `reads_history`, `reads_tasks`, `reads_updates`: from the fixtures of Task 1.
  - `inactive_storages_are_left_out`.
  - `history_keeps_gaps`: a row with only `time` gives `cpu: None`, not 0.
  - `journal_asks_for_levels`: request has `structured=1&priority=4` for `Level::Warning`.
  - `old_journal_has_no_levels`: no `structured` in the request, first and last lines dropped, `level: None`.
  - `message_without_priority_is_info`.
  - `task_outcomes`: `OK`, `RUNNING`, `WARNINGS: 2`, `unexpected status`.
  - `newer_kernel_is_waiting`: running `6.17.2-1-pve` with `6.17.10-1` installed gives `Some("6.17.10-1-pve")`. Same version gives `None`. An older installed one gives `None`.
  - `version_compares_three_numbers`: `9.2.4` and `9.2.10` pass `[9, 2, 4]`, `9.2.3` and `9.2` do not.
  - `new_privileges_are_listed`: a stage 1 role is saved with 201 and lists `Sys.Syslog` and `Datastore.Audit`.
- [ ] **Step 2:** `cargo test`. Expected: FAIL, functions missing.
- [ ] **Step 3:** implement. The guide's table of privileges gets the two new rows and the upgrade command.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: read storage, history, tasks, logs and updates`.

### Task 3: Last values

**Files:** Create `server/src/readings.rs`. Modify `server/src/{db,lib,poller,config}.rs`, `server/src/api/events.rs`. Test: `server/tests/readings.rs`.

**Interfaces, Consumes:** Task 2. **Produces:**
```rust
pub struct Readings { pub at: i64, pub cpu: f64, pub cores: u32, pub memory_used: u64, pub memory_total: u64,
                      pub root_used: u64, pub root_total: u64, pub slow: Option<Slow> }
pub struct Slow { pub at: i64, pub storages: Vec<Storage>, pub guests: Vec<GuestStatus>,
                  pub net_in: Option<f64>, pub net_out: Option<f64> }
impl Poller { pub fn readings(&self) -> Vec<(i64, u64, Readings)> }   // node, version, value
```
Migration 2:
```sql
CREATE TABLE readings (
  node_id INTEGER PRIMARY KEY REFERENCES nodes (id) ON DELETE CASCADE,
  data TEXT NOT NULL);
```

- `Timing` gains `slow: Duration`, 60 seconds, and `save: Duration`, 10 minutes.
- The slow task is separate from the poll and runs only while the node is `Online`. Its first run follows the first good poll. The network values are the last row of `history(Hour)` that has them.
- If one of the slow calls fails, its old value stays and `Slow.at` does not move.
- Saved to the database at the first failed poll, and every `save` while the node is on. Loaded at start, so a node that is off shows its value at once.
- A node moved to another address loses its readings.
- Event `readings`, one per node: `{node_id, readings}`. All of them when a page connects, then only the ones that changed. The page is told about a good poll even if the state did not change.

- [ ] **Step 1: failing tests**, with short intervals:
  - `readings_follow_the_poll`: the event has the CPU of the fixture.
  - `hanging_storage_does_not_delay_the_status`: `/storage` answers after 2 seconds, the node is `Online` and CPU readings arrive within 200 ms.
  - `last_values_survive_a_restart`: node on, node off, new `AppState` on the same folder, same readings with the same `at`.
  - `failed_storage_keeps_the_old_value`.
  - `removed_node_leaves_no_readings`.
  - `events_send_every_reading_first`: two nodes, two `readings` events after connecting.
  - `migrates_a_stage_1_database`: a database with only migration 1 and one node opens, and the node is still there.
- [ ] **Step 2:** `cargo test --test readings`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: keep the last values of every node`.

### Task 4: History, tasks and logs on request

**Files:** Create `server/src/cache.rs`, `server/src/api/reads.rs`. Test: `server/tests/reads.rs`, unit tests in `cache.rs`.

**Interfaces, Consumes:** Task 2. **Produces:**
- `Cache::get<T, F>(&self, key: Key, ttl: Duration, read: F) -> Result<Arc<T>, ApiError>`. Two requests for the same key make one call. Errors are not kept. Expired entries are dropped at each use. `Cache::forget(node_id: i64)` on edit and removal.
- `GET /api/nodes/{id}/history?range=hour|day|week|month|year` → `[Sample]`, at most 240 rows. Rows are averaged in equal time slots, and a slot with no value stays empty. Kept 30 seconds.
- `GET /api/nodes/{id}/tasks` → `[Task]`, newest first, 50. Kept 10 seconds.
- `GET /api/nodes/{id}/log?level=error|warning|info` → `{levels: bool, entries: [LogEntry]}`, newest first, 100. `levels` is false on nodes older than 9.2.4. Kept 10 seconds.

Rules: a node that is not `Online` gives 409 `node_off` without being contacted. A 403 from Proxmox gives 403 `missing_privilege` with its message. A log message is cut at 2000 characters.

- [ ] **Step 1: failing tests**
  - `two_pages_make_one_call`: two requests together, one request recorded by `FakePve`.
  - `errors_are_not_kept`: 500, then 200 on the next request.
  - `day_is_reduced_to_240_rows`: 1440 rows in, 240 out, the average of the first slot is exact, an empty hour stays empty.
  - `off_node_is_not_contacted`: 409 and no new request.
  - `reads_need_a_session`: 401 on all three.
  - `log_without_privilege_says_so`: 403 `missing_privilege`.
  - `old_node_has_no_levels`: version 9.1.2, `levels: false`.
  - `unknown_range_is_refused`: 400.
- [ ] **Step 2:** `cargo test --test reads`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: history, tasks and logs for the widgets`.

### Task 5: Layout on the server

**Files:** Create `server/src/dashboard.rs`, `server/src/api/dashboard.rs`. Modify `server/src/api/events.rs`. Test: `server/tests/dashboard.rs`.

**Interfaces, Produces:**
```rust
pub struct Dashboard { pub revision: u64, pub widgets: Option<Vec<Widget>> }   // None: never edited
pub struct Widget { pub id: String, pub kind: Kind, pub title: String, pub node: Option<i64>,  // None: all
                    pub total: bool, pub range: Range, pub level: Level, pub x: u8, pub y: u16, pub w: u8, pub h: u8 }
pub enum Kind { Status, Cpu, Memory, Disk, Network, Guests, Updates, Tasks, Log }
```
- `GET /api/dashboard` → `Dashboard`. `PUT /api/dashboard {revision, widgets}` → `Dashboard` with the next revision. Another revision: 409 `changed_elsewhere`.
- Stored as JSON in `settings`, key `dashboard`. An event `dashboard` carries it at connection and at every change.
- Checks: at most 60 widgets, unique `id` of 1 to 40 characters `[a-z0-9-]`, title up to 60 characters, `w` from 2 to 12, `x + w` up to 12, `h` from 1 to 12, `y` up to 1000, no two widgets on the same cell. Otherwise 422 `invalid_dashboard`.
- `total` is allowed only for `Cpu`, `Memory` and `Network`, with `node` empty.
- A `node` that no longer exists is accepted, or removing a server would block every later save.

- [ ] **Step 1: failing tests**
  - `first_dashboard_is_empty`: `widgets: null`, revision 0.
  - `layout_survives_a_restart`.
  - `second_editor_is_refused`: same revision twice, 200 then 409, the first one stays.
  - `overlap_is_refused`, `too_many_widgets_are_refused`, `total_of_disks_is_refused`: 422.
  - `removed_node_does_not_block_saving`: 200.
  - `other_pages_are_told`: a `dashboard` event with the new revision.
  - `saving_needs_csrf`: 403.
- [ ] **Step 2:** `cargo test --test dashboard`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: store the dashboard layout`.

### Task 6: Updates of the nodes

**Files:** Create `server/src/updates.rs`, `server/src/api/updates.rs`. Modify `server/src/{db,poller,config}.rs`, `server/src/api/events.rs`. Test: `server/tests/updates.rs`.

**Interfaces, Consumes:** Task 2. **Produces:**
- `NodeUpdates { node_id: i64, read_at: i64, checked_at: Option<i64>, packages: Vec<Package>, waiting_kernel: Option<String> }`.
- `GET /api/updates` → `[NodeUpdates]` with every package. Event `updates` → `[{node_id, read_at, checked_at, count, waiting_kernel}]`, at connection and on change.
- `Timing` gains `updates: Duration`, 1 hour. Read after the first good poll, each time the node comes back, and every hour. It runs in the slow task of Task 3.
- Migration 3: `CREATE TABLE updates (node_id INTEGER PRIMARY KEY REFERENCES nodes (id) ON DELETE CASCADE, data TEXT NOT NULL);`. Written only when the content changes.
- A failed read keeps the old data and its `read_at`.

- [ ] **Step 1: failing tests**
  - `lists_updates_with_versions`.
  - `off_node_keeps_its_updates`: node off, restart, same list.
  - `never_checked_is_not_zero`: no `aptupdate` task, `checked_at: null`.
  - `updates_are_read_again_after_a_reboot`.
  - `event_has_no_packages`: only the count.
  - `nothing_is_asked_to_refresh`: `FakePve` recorded no POST.
- [ ] **Step 2:** `cargo test --test updates`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** `cargo test`. Expected: PASS.
- [ ] **Step 5:** commit `feat: pending updates of every node`.

### Task 7: Grid

**Files:** Create `web/src/{store,shell,node-card,grid,dashboard,widget-form}.ts`. Modify `web/src/{main,nodes,events,types,style}.*`, `web/src/i18n/{en,it}.ts`, `server/examples/dev_server.rs`. Test: `web/test/grid.test.ts`, `web/e2e/dashboard.spec.ts`.

**Interfaces, Consumes:** Tasks 3, 5, 6. **Produces:**
```ts
// store.ts
export interface Store { nodes: NodeView[]; readings: Map<number, Readings>; updates: UpdateSummary[];
  dashboard: Dashboard; connected: boolean; onChange(run: () => void): () => void }
// grid.ts, no DOM
export interface Rect { x: number; y: number; w: number; h: number }
export const COLUMNS = 12;
export function put<T extends Rect & { id: string }>(items: T[], id: string, rect: Rect): T[];
export function remove<T extends Rect & { id: string }>(items: T[], id: string): T[];
export function append<T extends Rect & { id: string }>(items: T[], item: T): T[];   // first free place
export function inOrder<T extends Rect>(items: T[]): T[];                            // by y, then x
// widgets/index.ts
export interface WidgetView { element: HTMLElement; update(store: Store): void; close(): void }
export function createWidget(widget: Widget): WidgetView;
```

Pages by address: `#/` dashboard, `#/servers`, `#/updates`. With no servers, `#/` shows the empty state of the server list.

```
Rookery   Dashboard  Servers                    [↓ 3]  [Log out]
Dashboard                                               [Edit]
+-- node-a --------+ +-- CPU --------------------------------+
| on · 12 days     | | node-a  12%  ▁▂▂▃▂▂▃▃▂                |
| [Reboot] [...]   | | node-b  off  last: 40%, 22:14         |
+------------------+ +---------------------------------------+
```

- `put` clamps to the grid, moves the widgets it covers down, then closes the empty rows upward. The moved widget has precedence. The result never overlaps.
- **Edit** turns on edit mode: "Add widget", "Save" and "Cancel" replace the button. Nothing is saved before "Save". Leaving with changes asks first.
- Each widget in edit mode has four buttons: move, resize, settings, remove. Move and resize follow the pointer. With the keyboard, Enter takes hold, arrows move by one cell, Enter drops, Escape gives up. A live region reads the new position.
- Under 700 px there is one column in the order of `inOrder`. Move becomes "up" and "down", resize is not offered. Up and down swap the places of the two widgets.
- 409 on save: "The dashboard was changed on another device." with "Load that one" and "Keep mine", which saves over the newer revision.
- A `dashboard` event while not editing replaces the layout. While editing it shows only the notice.
- The form asks for kind, node or all, total or per node where allowed, range or level where it applies, title. An empty title gives an automatic one, such as "CPU: node-a".
- Without a saved layout the page shows: node status, CPU, RAM, disk, updates and recent tasks, all for every node. Rookery saves it only when the user does.
- This task has one real widget, `Status`: the card of the server list with its power buttons. The other kinds show their title only.
- `dev_server` gets the commands `cpu N value`, `hang N path` and `refuse N path`.

- [ ] **Step 1: failing tests**
  - `put_moves_the_others_down`, `put_never_overlaps`: 500 random moves on 20 widgets, with a fixed seed.
  - `put_stays_inside`: `x: 11, w: 4` ends at column 12.
  - `empty_rows_close`, `append_uses_the_first_free_place`.
  - `phone_order_is_top_to_bottom`.
  - e2e: add, move and resize with the pointer, the same with only the keyboard, rename, remove, cancel, reload keeps the layout. At 360 px one column, no sideways scrolling, "up" works. Two pages editing: the second sees the notice and both choices work.
- [ ] **Step 2:** `npm test && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS, with the stage 1 tests too.
- [ ] **Step 5:** show the maintainer the grid on desktop and phone, light and dark. Go on without waiting.
- [ ] **Step 6:** commit `feat: dashboard grid`.

### Task 8: CPU, RAM, disk, network and guests

**Files:** Create `web/src/{chart,series}.ts`, `web/src/widgets/{metric,disk,guests}.ts`. Modify `web/src/style.css`, `web/src/i18n/{en,it}.ts`. Test: `web/test/series.test.ts`, `web/e2e/widgets.spec.ts`.

**Interfaces, Consumes:** Tasks 3, 4, 7. **Produces:**
```ts
// series.ts, no DOM
export interface Total { value: number; max: number; on: number; all: number }
export function totalCpu(nodes: NodeReadings[]): Total;       // weighted by cores, max = cores
export function totalMemory(nodes: NodeReadings[]): Total;
export function totalHistory(histories: Sample[][], pick: (sample: Sample) => number | null, slot: number): Point[];
// chart.ts
export interface Line { name: string; points: Point[]; tone: 1 | 2 }
export interface Point { time: number; value: number | null }
export function lineChart(lines: Line[], options: { max?: number; format: (value: number) => string }): SVGElement;
```

- **CPU and RAM:** the current value in large text and a line of the range, from 0 to 100 percent or to the installed memory. Per node: one row for each, with its own small chart, so no color stands for a node.
- **Network:** two lines, in and out, with a legend and their current values. Bytes per second.
- **Disk:** per storage, a bar with used and total in text. From 90 percent it reads "almost full". With no storage because of a missing privilege, the root disk is shown with the hint. No total: two storages can share the same pool, and the sum would be false.
- **Guests:** name, ID, kind and "running" or "stopped", grouped by node. Quick actions arrive in stage 3.
- **Totals:** only nodes that are on, with "1 of 2 nodes". With none on: "off".
- **Node off:** grey, "off", then "last: 31 GB, 22:14". The date is added when it is not today. Without a last value: "no data yet".
- **Node removed:** "This server was removed", with a button that removes the widget.
- Charts are refreshed once a minute, only while the page is visible and the widget is on screen. When the page returns, one request, not the missed ones.
- A missing sample breaks the line. Lines are 2 px. Pointer, touch and arrow keys show time and values. A "Show as table" button gives the same numbers.
- Colors, checked with the palette validator on both surfaces: `--series-1: light-dark(#257de0, #338ced)`, `--series-2: light-dark(#f47230, #e76624)`. The light orange is under 3:1, so the two current values are always written.

- [ ] **Step 1: failing tests**
  - `total_cpu_is_weighted`: 4 cores at 50 percent and 12 at 10 percent give 20 percent.
  - `total_leaves_out_stopped_nodes`: `on: 1, all: 2`.
  - `history_total_keeps_gaps`: a slot is empty only if no node has it.
  - `history_total_aligns_steps`: rows every 60 and every 1800 seconds.
  - e2e: a value changes when `cpu` changes. A node that stops turns grey with its last value and time, also after a reload. With two nodes and one off, the total says "1 of 2 nodes". A removed server leaves the other widgets working. A hidden page sends no history requests. A guest named `<img src=x onerror=alert(1)>` appears as text. No sideways scrolling at 360 px.
- [ ] **Step 2:** `npm test && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: CPU, RAM, disk, network and guest widgets`.

### Task 9: Updates, tasks and logs

**Files:** Create `web/src/updates-page.ts`, `web/src/widgets/{updates,tasks,log}.ts`. Modify `web/src/{shell,node-card}.ts`, `web/src/style.css`, `web/src/i18n/{en,it}.ts`. Test: `web/test/updates.test.ts`, `web/e2e/lists.spec.ts`.

**Interfaces, Consumes:** Tasks 2, 4, 6, 7.

- **Icon in the top bar:** the number of servers with updates, on every page. Its name for screen readers is "Updates: 2 servers". At zero it has no number. It never turns red in this stage.
- **Updates page:** per server, number of packages, name, title, current and new version, origin. "Restart to use kernel X" when one is waiting. The time of the last check, "old" after 48 hours, "never checked" when unknown. A server that is off keeps its list in grey. A line explains that Proxmox does not say which updates are for security.
- **Updates widget:** one row per server with count and kernel notice. A click opens the page.
- **Tasks widget:** kind, target, user, start, outcome in words. Failed ones in red with the Proxmox message. Merged by time when the scope is all, with the server's name. Refreshed every 15 seconds under the same rules as the charts.
- **Log widget:** time, source, message, level in words. The filter "error", "warning", "info" is in the widget and changes only what this page shows. The saved one is in the settings. Refreshed every 15 seconds. New lines do not move the text under someone who has scrolled.
- On nodes older than 9.2.4: messages without levels, and "This server has no log levels before Proxmox VE 9.2.4".
- **Missing privilege:** the widget and the node card name it and show the `pveum role modify` command of Task 2.

- [ ] **Step 1: failing tests**
  - `badge_counts_servers_not_packages`. `check_is_old_after_48_hours`: 48 h exactly is not old.
  - e2e: the icon shows 1 and opens the page. A node that is off stays in the list, in grey. The level filter asks for `level=error`. An old node shows the note. With `/journal` refused, the command is shown. A message with HTML appears as text. A failed task shows its message.
- [ ] **Step 2:** `npm test && npm run e2e -- --trace off`. Expected: FAIL.
- [ ] **Step 3:** implement.
- [ ] **Step 4:** same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: updates, tasks and log widgets`.

### Task 10: Guide, memory and real trial

**Files:** Modify `docs/installation.md`, `README.md`, `THIRD-PARTY-NOTICES.md` if the check asks for it.

- [ ] **Step 1:** guide: what each widget needs, how to upgrade the role, why security updates are not marked, how often each value is read. README: what works now, one screenshot with invented names.
- [ ] **Step 2:** measure the memory with two fake nodes of 50 guests each, two open pages with every widget, for 10 minutes. Expected: under 64 MB.
- [ ] **Step 3:** every check in Global Constraints, `python3 scripts/third-party-notices.py --check`, the browser tests and the package test. Expected: PASS.
- [ ] **Step 4:** commit `docs: guide for the dashboard`.
- [ ] **Step 5, maintainer:** on the real nodes:
  - [ ] role upgraded with the command, no missing privilege on the cards
  - [ ] CPU, RAM, network and storage match the Proxmox interface
  - [ ] log levels on 9.2.4 or newer
  - [ ] number of updates and time of the last check match Proxmox
  - [ ] the on-demand server off: last values in grey
  - [ ] fixtures recorded with the script replace the handwritten ones
  - [ ] memory under 64 MB after one hour

---

## Left for later stages

Quick actions on guests, the alarm choice per guest, web page links with their widget, full logs and full task texts are in stage 3. Installing updates, updates of the guests and the red icon are in stage 5.
