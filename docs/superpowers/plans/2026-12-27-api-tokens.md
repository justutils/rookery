# API tokens: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** a client that knows Proxmox VE uses Rookery as one cluster made of all its nodes, with a token created in Rookery and limited by the privileges of Proxmox.

**Architecture:** a new module `gateway` answers under `/api2/json`. A table lists the served calls with their privilege, parameters and the fields that hold names and IDs. A request goes through five steps: token, call, translation to the real node and ID, permission, sending. Reads pass the JSON of the node on, changing only those fields. Actions on guests go through the present jobs.

**Tech Stack:** as before. No new library.

**Spec:** `docs/superpowers/specs/2026-12-27-api-tokens-design.md`

## Global Constraints

- All the constraints of `2026-12-27-stage-3-management.md` stay.
- Rookery adds no field, header or rule of its own to an answer under `/api2`.
- Only calls and parameters in the table pass. Nothing else reaches a node.
- A secret is shown once, stored as a SHA-256 hash, compared by its hash, and never logged. The secret of a node's token never appears in an answer.
- The cookie of the pages is ignored under `/api2`. The `PVEAPIToken` header is ignored under `/api`.
- API ID = prefix × 1,000,000 + real ID. Prefix: 1 to 999. Real ID: 100 to 999,999.
- Full token name: `rookery@pve!NAME`. `NAME` follows the rule of Proxmox: `[A-Za-z][A-Za-z0-9._-]+`.
- Closed privileges cannot be given, not even by a direct request.

## Facts about Proxmox VE, read in its source

| Case | Answer |
|---|---|
| Success | `{"data": ...}`, `application/json;charset=UTF-8`, header `Server: pve-api-daemon/3.0` |
| Error | The text is in the status line and in `message`; `data` is null. Wrong parameters are in `errors` |
| Wrong, expired or missing token | 401, always after 3 seconds |
| Missing privilege | 403, `Permission check failed (/vms/2000100, VM.PowerMgmt)` |
| Call that does not exist | 501, `Method 'GET /x' not implemented` |
| Node of the cluster that does not answer | 595 while connecting, 596 after that |
| Guest that is on already | 500, `CT 102 already running` or `VM 101 already running` |
| Node that is off, in `/nodes` and `/cluster/resources` | `id`, `node`, `type`, `status: "offline"` |
| Its guests, in `/cluster/resources` | `id`, `vmid`, `node`, `type`, `status: "unknown"` |
| `/cluster/status` | One entry `cluster` with `id`, `name`, `nodes`, `version`, `quorate`, and one `node` for each with `id`, `name`, `nodeid`, `local`, `online`, `ip`, `level` |
| Parameters | In the query, or in the body as a form or as JSON |

The text for a guest that does not exist comes from `pve-guest-common`, which was not read: Task 5 checks it there first. Not verified on a real node: the exact text of every error, and the behaviour of each client. Task 10 lists the trial.

## Review Focus

1. A guest is deleted and another takes its ID: a permission for the old one must not reach the new one.
2. An ID with the prefix of another node, a real ID, or a number that overflows: never another guest, always "does not exist".
3. A parameter that needs more than the call says, such as `skiplock`, `net0` or `delete=net0` in a configuration: refused before it reaches the node.
4. A token revoked or expired while a request is running, and two requests at once on the same guest.
5. Names and IDs left untranslated in an answer, or translated where a number only looks like an ID.

## Files

| File | Responsibility |
|---|---|
| `scripts/proxmox-calls.mjs`, `server/tests/fixtures/pve-calls.json` | The census and its extractor |
| `server/src/gateway/privileges.rs` | The 47 privileges, open or closed |
| `server/src/gateway/tokens.rs` | Tokens and permissions: storing and checking |
| `server/src/gateway/ids.rs` | Prefixes, names, task IDs |
| `server/src/gateway/calls.rs` | The table of served calls |
| `server/src/gateway/answer.rs` | Answers and errors in the shape of Proxmox |
| `server/src/gateway/mod.rs` | The five steps |
| `server/src/gateway/cluster.rs` | The calls that join all the nodes |
| `server/src/gateway/actions.rs` | Calls that change something, and their record |
| `server/src/api/tokens.rs` | What the page of the tokens needs |
| `web/src/tokens-page.ts`, `web/src/token-form.ts` | The page |

---

### Task 1: Census and privileges

**Files:** create `scripts/proxmox-calls.mjs`, `server/tests/fixtures/pve-calls.json`, `server/src/gateway/{mod,privileges}.rs`, `server/tests/gateway_calls.rs`; modify `server/src/lib.rs`, `scripts/README.md`.

**Produces:** `enum Privilege` with `name() -> &'static str`, `from_name(&str) -> Option<Privilege>`, `is_open() -> bool`, `ALL: [Privilege; 47]`. `pve-calls.json`: `[{"method","path","check"|"user"}]`, sorted by path and method.

- [ ] **Step 1:** test `privileges_are_those_of_proxmox`: the names in `pve-calls.json` and those of `ALL` are the same set of 47. Test `thirteen_are_open`: the 13 of the design, and `VM.Allocate`, `Sys.Modify`, `VM.Console` are closed.
- [ ] **Step 2:** run `cargo test --test gateway_calls`. Expected: it does not compile, `gateway` is missing.
- [ ] **Step 3:** write the extractor. It takes the path of `apidata.js`, reads the array after `const apiSchema`, and writes the file. Run it on `pve-docs`. Expected: `716 calls, 47 privileges`.
- [ ] **Step 4:** write the enum. Run the test. Expected: PASS.
- [ ] **Step 5:** commit `feat: census of the Proxmox privileges and calls`.

### Task 2: Prefixes and names of the nodes

**Files:** create `server/src/gateway/ids.rs`; modify `server/src/db.rs` (migration), `server/src/nodes.rs`, `server/src/api/nodes.rs`, `server/src/api/error.rs`; test `server/tests/nodes.rs`, unit tests in `ids.rs`.

**Produces:** `Node.api_prefix: u16`, `Node.api_name: Option<String>`. `struct Map` built from the nodes, with:
- `Map::new(&[Node]) -> Map`
- `node(&self, api_name: &str) -> Option<&Node>`, `name(&self, node_id: i64) -> Option<&str>`: none for a second node with a name already used
- `to_api(prefix: u16, vmid: u32) -> Option<u32>`, `to_real(node: &Node, api_id: &str) -> Option<u32>`
- `upid_to_api(&self, node: &Node, upid: &str) -> String`, `upid_to_real(&self, upid: &str) -> Option<(i64, String)>`

- [ ] **Step 1:** unit tests with these values: prefix 2 and `100` give `2000100`; prefix 999 and `999999` give `999999999`; `1000000` gives none. For the node with prefix 2, `"2000100"` gives 100, and each of `"100"`, `"1000100"`, `"02000100"`, `"+2000100"`, `"2000099"`, `"99999999999"` gives none. `UPID:node-b:0000000A:00000001:6B49D200:vzstart:100:user@pve!panel:` becomes the same with `2000100`, and back. In `UPID:node-b:...:srvreload:networking:...` the ID does not change. Two nodes called `pve`: the one with the lower `id` is served, the other is not, until it has an `api_name`.
- [ ] **Step 2:** tests in `nodes.rs`: `nodes_get_the_next_prefix` (1, 2; after removing the second, the next gets 3), `old_database_gets_prefixes` (from version 4, by order of `id`), `prefix_in_use_is_refused` (422 `prefix_taken`), `prefix_out_of_range_is_refused` (0 and 1000: 422 `invalid_prefix`), `api_name_in_use_is_refused` (422 `api_name_taken`).
- [ ] **Step 3:** run both. Expected: FAIL.
- [ ] **Step 4:** implement. The migration adds both columns, a unique index on `api_prefix`, and the setting `last_api_prefix`. After 999 the lowest free one is used. `NodeInput` takes `api_prefix: Option<u16>` and `api_name: Option<String>`; without them, nothing changes.
- [ ] **Step 5:** run. Expected: PASS. Commit `feat: a prefix and a name for each node in the API`.

### Task 3: Tokens and permissions

**Files:** create `server/src/gateway/tokens.rs`, `server/src/api/tokens.rs`, `server/tests/tokens.rs`; modify `server/src/db.rs`, `server/src/guest_store.rs`, `server/src/api/mod.rs`, `server/src/lib.rs`.

**Produces:**
- `struct Grant { place: Place, privileges: Vec<Privilege> }`, `enum Place { Everywhere, Node(i64), Guest { node_id: i64, vmid: u32, identity: i64 } }`
- `struct Token { id: i64, name: String, expires_at: Option<i64>, grants: Vec<Grant> }`
- `Tokens::create(name, expires_at, grants, now) -> Result<(Token, String)>`, `update`, `revoke(id)`, `list()`, `check(header: &str, now) -> Option<Token>`
- `Token::may(&self, privilege, target: Target, guests: &Guests) -> bool`, `enum Target { Everything, Node(i64), Guest(i64, u32) }`. `Everything` needs a permission everywhere.
- `Guests::identity(node_id, vmid) -> Option<i64>`: random, stored with the choices, new when another guest takes the ID

Calls of the page: `GET /api/tokens`, `POST /api/tokens` with `password`, `PUT /api/tokens/{id}` with `password`, `DELETE /api/tokens/{id}`. Changing the permissions asks for the password too, because it can give more power. Revoking does not.

- [ ] **Step 1:** tests: `secret_is_shown_once` (a UUID in the answer to the creation, never in the list, and not in the database file), `creation_needs_the_password` (wrong: 403 `wrong_password`, and it counts as a login attempt), `closed_privilege_is_refused` (422 `closed_privilege`), `bad_names_are_refused` (`1a`, `a`, `a b`, empty), `same_name_is_refused`, `revoked_token_stops_at_once`, `expired_token_stops` (with the test clock), `permission_does_not_pass_to_another_guest`: the guest 102 is replaced by one with another name and MAC, and `may` becomes false, `renamed_guest_keeps_its_permission`, `removed_node_takes_its_permissions`.
- [ ] **Step 2:** run `cargo test --test tokens`. Expected: FAIL.
- [ ] **Step 3:** implement. Tables `api_tokens`, `api_grants`, `api_actions`, with `ON DELETE CASCADE` on tokens and nodes. `last_used` is written at most once a minute. Tokens stay in memory, so a check does not read the database.
- [ ] **Step 4:** run. Expected: PASS. Commit `feat: API tokens with permissions`.

### Task 4: The door

**Files:** create `server/src/gateway/{answer,calls}.rs`, `server/tests/gateway.rs`; modify `server/src/gateway/mod.rs`, `server/src/api/mod.rs`, `server/src/pve/client.rs`, `server/tests/gateway_calls.rs`.

**Produces:**
- `struct Call { method: Method, path: &'static str, privileges: Need, params: &'static [&'static str], fields: Fields, handler: Handler }`, `const CALLS: &[Call]`
- `Need`: `Any(&[Privilege])` with its place in the path, `OwnTask`, `Filtered`, `ByOption`
- `answer::ok(Value)`, `answer::error(status: u16, message, errors: Option<Value>)`
- `PveClient::raw(&self, method: Method, path: &str, params: &[(String, String)]) -> Result<Raw, PveError>`, `struct Raw { status: u16, reason: String, body: Value }`, at most 16 MiB, 30 seconds

- [ ] **Step 1:** test `calls_have_the_privilege_of_proxmox` in `gateway_calls.rs`: each entry of `CALLS` exists in `pve-calls.json`. Where that file has a `check`, the privileges are the same. The others are in a list in the test, each with its reason.
- [ ] **Step 2:** tests in `gateway.rs`: `wrong_token_waits_three_seconds` (401, for: no header, wrong secret, unknown name, expired; no request reaches the node), `cookie_does_not_open_the_api`, `token_does_not_open_the_pages`, `unknown_call_is_not_implemented` (501 and the exact text), `missing_privilege_is_named` (403 and the exact text, with the API ID), `unknown_parameter_is_refused` (400, `errors` names it, no request reaches the node), `node_that_is_off_gives_595`, `error_of_the_node_passes_on` (status, text, `errors`), `path_tricks_are_refused` (`..`, `%2e%2e`, `%2f`, a double slash).
- [ ] **Step 3:** run. Expected: FAIL.
- [ ] **Step 4:** implement, with one call to start: `GET /nodes/{node}/status`. The wait uses the clock of tokio, so the test can be quick. At most 100 answers wait together; the next ones are answered at once.
- [ ] **Step 5:** run. Expected: PASS. Commit `feat: requests with a token, in the shape of Proxmox`.

### Task 5: Reading from one node

**Files:** modify `server/src/gateway/{calls,mod}.rs`; test `server/tests/gateway.rs`.

**Consumes:** `Map`, `Token::may`, `PveClient::raw`.

- [ ] **Step 1:** test `answers_change_only_names_and_ids`: for each read of the design with a file in `fixtures/pve`, the answer is that file with only the expected fields different: `vmid`, `node`, `id`, `upid`. The numbers `pid`, `uptime` and `maxmem` stay, even when they look like an ID.
- [ ] **Step 2:** tests: `lists_hold_what_the_token_reads` (permission for guest 102 only: `/lxc` has one entry, `/qemu` none), `real_id_does_not_exist` (500, `Configuration file 'nodes/node-b/lxc/100.conf' does not exist`), `id_of_another_node_does_not_exist`, `wrong_kind_does_not_exist` (a VM under `/lxc`), `task_list_can_be_filtered_by_api_id` (`vmid=2000102` reaches the node as 102), `own_task_needs_no_audit`, `guest_config_keeps_the_disk_names`.
- [ ] **Step 3:** run. Expected: FAIL. Implement the reads of the design. Run. Expected: PASS.
- [ ] **Step 4:** commit `feat: the API reads nodes and guests`.

### Task 6: One cluster from many nodes

**Files:** create `server/src/gateway/cluster.rs`; test `server/tests/gateway_cluster.rs`.

**Serves:** `/version`, `/nodes`, `/cluster/resources`, `/cluster/status`, `/access/permissions`.

- [ ] **Step 1:** tests with two fake nodes that both have guest 102: `resources_have_no_double_id` (`lxc/1000102` and `lxc/2000102`, each with its own `node`), `node_that_is_off_stays_offline` (its entry and its guests have exactly the fields of the table above), `slow_node_does_not_stop_the_others` (one node answers after 20 seconds: the answer comes within 6, and that node is `offline`), `resources_can_be_filtered` (`type=vm`), `sdn_entries_are_left_out`, `version_is_the_lowest`, `status_is_a_cluster` (one `local`, `quorate` 1, `nodes` 2), `permissions_are_told_like_proxmox` (`{"/": {...: 1}, "/vms/2000102": {...: 1}}`).
- [ ] **Step 2:** run. Expected: FAIL. Implement: ask all the nodes that are on together, at most 5 seconds each, and join. Permissions for a node appear on `/nodes/NAME` and on `/vms/ID` of each of its guests.
- [ ] **Step 3:** run. Expected: PASS. Commit `feat: the nodes look like one cluster`.

### Task 7: Actions

**Files:** create `server/src/gateway/actions.rs`; modify `server/src/jobs.rs`; test `server/tests/gateway_actions.rs`.

**Produces:** `Jobs::sent(&self, id: i64) -> Result<String, Job>`: waits for the task ID of a job, or gives the job that ended without one. `power()` and `SnapshotRequest::RollBack` take the options of the request.

- [ ] **Step 1:** tests: `start_gives_the_task_id` (translated, and usable in `/tasks/{upid}/status`), `action_is_seen_in_the_pages` (a job with the same task ID), `guest_stopped_by_the_api_is_no_alarm`, `busy_guest_is_locked` (500, `CT is locked (snapshot)`), `running_guest_does_not_start` (500, the exact text), `shutdown_options_pass` (`timeout`, `forceStop`), `rollback_starts_only_when_asked`, `each_option_needs_its_privilege` (`cores` with only `VM.Config.Memory`: 403), `other_options_are_refused` (`net0`, `skiplock`, `delete=net0`, `revert=mp0`: 400, nothing reaches the node), `action_never_repeats` (the connection drops: 596, one request at the node), `every_change_is_recorded` (token, call, node, guest, result; refused ones too), `record_keeps_a_thousand`, `node_shuts_down_with_sys_powermgmt`.
- [ ] **Step 2:** run. Expected: FAIL. Implement. Guest actions, snapshots and node commands use the jobs and `power::stop`. `PUT .../config`, and `POST` for VMs, go straight to the node after the check of each option.
- [ ] **Step 3:** run, together with `jobs` and `power`. Expected: PASS. Commit `feat: actions through the API`.

### Task 8: Port 8006

**Files:** modify `server/src/{config,lib,main,tls}.rs`, `packaging/config.toml`, `packaging/test-install.sh`, `server/tests/serve.rs`.

**Produces:** `Config.api_listen: Option<SocketAddr>`, default `0.0.0.0:8006`. In the file, `api_listen = "off"` closes it.

- [ ] **Step 1:** tests: `api_port_serves_only_the_api` (`/`, `/api/health`: 404; `/api2/json/version`: 401 without a token), `errors_are_in_the_status_line` (HTTP/1.1 only on this port), `pages_port_serves_the_api_too`, `busy_api_port_does_not_stop_rookery` (a warning in the log, the pages work), `api_port_can_be_off`.
- [ ] **Step 2:** run `cargo test --test serve`. Expected: FAIL. Implement. The certificate is the same. Run. Expected: PASS.
- [ ] **Step 3:** the package test asks `https://127.0.0.1:8006/api2/json/version` and expects 401.
- [ ] **Step 4:** commit `feat: the API answers on the port of Proxmox`.

### Task 9: The page

**Files:** create `web/src/{tokens-page,token-form}.ts`, `web/e2e/tokens.spec.ts`; modify `web/src/{settings-page,main,shell,types,node-form,guest-page,style}.ts/css`, `web/src/i18n/{en,it}.ts`.

What people see:

```
API tokens                                   [ New token ]
backup-script     Reads everything           Used 5 minutes ago   [Edit] [Revoke]
power-script      VM.PowerMgmt on node-a     Expires 1 March      [Edit] [Revoke]

Latest actions
12:04  power-script  Start container 102 on node-a      OK
```

The form: name, expiry, then one or more permissions. Each has a place (everything, a node, a guest) and the privileges in groups, with a sentence for each. The closed ones are visible, disabled and marked "not available yet". Below, what the token of the node lacks. Last, the password. After saving: the secret once, the full header to copy, and an example with `curl`.

- [ ] **Step 1:** browser tests: `a token is created and shown once`, `closed privileges cannot be chosen`, `what the node's token lacks is named`, `a token is revoked after a question`, `an action of the API appears`, `the prefix of a node changes after a warning`, `a double name asks for another`, `the page of a guest shows its ID for the API`, each usable from the keyboard, and no overflow at 360 px.
- [ ] **Step 2:** run them. Expected: FAIL. Implement. Run the whole suite. Expected: PASS.
- [ ] **Step 3:** commit `feat: page of the API tokens`.

### Task 10: Guide and trial

**Files:** modify `docs/installation.md`, `README.md`, `scripts/README.md`; create `docs/api.md`, `scripts/check-api.py`.

- [ ] **Step 1:** `docs/api.md`: create a token, the served calls, IDs and prefixes, the limits, a reverse proxy, examples with `curl`. The table of the calls is compared with `CALLS` by a test, `guide_lists_every_call`.
- [ ] **Step 2:** `check-api.py`: with the address and a token that only reads, it asks each read to Rookery and prints OK or the difference in fields from the node itself. It changes nothing. Its own test runs against the development server.
- [ ] **Step 3:** measure the memory with two nodes, two pages and one client that asks `/cluster/resources` every 10 seconds. Expected: under 64 MB.
- [ ] **Step 4:** all the checks of the constraints. Version 0.2.0. Commit `docs: guide of the API`.
- [ ] **Step 5:** for the maintainer, on real nodes: `check-api.py`, start and stop of a test guest, a snapshot, and one client that they already use with Proxmox.
