# 0.6, updates of nodes: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** from the page of the updates, check a node for updates, read what they change, install them in the terminal of Proxmox, and see what was installed before.

**Architecture:** the password of root opens a client that lives for one operation, as for privileged containers. A check is a background job. An installation is a terminal owned by the server: a task holds the connection to the node, keeps the latest output, and pages attach to it and leave it. The history uses the token of the node. The calls of the API are rows in the present tables.

**Tech Stack:** as before. No new library.

**Spec:** `docs/superpowers/specs/2026-12-23-rookery-design.md`, sections Updates and Privileged containers, and `docs/superpowers/specs/2026-12-30-pdm-parity-design.md`, version 0.6.

## Global Constraints

- The token of a node never gets `Sys.Modify`. No call that needs it is made with the token.
- Password, one-time code and ticket: only in memory, never in the database, logs, answers or errors. One proof serves one operation. The client of root is dropped at its end, and for an installation as soon as the terminal is connected.
- Nothing is installed or rebooted by itself. Rookery never repeats an operation, and never answers a question of `apt`.
- Rookery never closes a terminal while packages are being installed, apart from the limits written in Task 3.
- Two versions of Proxmox VE: 9.1 is the oldest supported. List with the token, history and changes start with 9.2.31.
- What a node sends is text: it is never put in a page as HTML. The output of the terminal is never written to a log or to the database.
- New errors have their texts in `en.ts` and `it.ts`. No real address, name or token in the repository.
- Work on a branch, then a pull request. Commands end in about a minute.

## Facts about Proxmox VE, read in its source

| Call | Needs | Notes |
|---|---|---|
| `GET /nodes/{n}/apt/update` | `Sys.Audit` from 9.2.31, `Sys.Modify` before | The pending packages |
| `POST /nodes/{n}/apt/update` | `Sys.Modify` | Downloads the lists. Answers a UPID, type `aptupdate` |
| `GET /nodes/{n}/apt/update-changelogs` | `Sys.Modify`, from 9.2.31 | List of `packages`, `source?`, `entries`, `error?` |
| `GET /nodes/{n}/apt/history` | `Sys.Audit`, from 9.2.31 | `limit`, `since`, `until`, `package`. Newest first: `start-time`, `start-index?`, `end-time?`, `running?`, `error?`, `command-line?`, `packages` |
| `GET /nodes/{n}/apt/transaction-changelogs` | `Sys.Audit`, from 9.2.31 | `start-time`, `start-index?` |
| `GET /nodes/{n}/apt/termlog` | `Sys.Syslog`, from 9.2.31 | `start-time`, `start-index?`, `format` = `plain` or `styled` |
| `GET /nodes/{n}/apt/installed-changelog`, `GET /nodes/{n}/apt/repositories` | `Sys.Audit` | Only for the API |
| `POST /nodes/{n}/termproxy` with `cmd=upgrade` | User `root@pam` | Runs `pveupgrade --shell` |

- `pveupgrade` stops at once if the lists are more than 3 days old, with `Your package database is out of date. Please update that first.`
- Otherwise it runs `apt-get dist-upgrade`, which asks before it installs. Then it writes `Your System is up-to-date` or `System not fully up to date (found N new packages)`, then `starting shell`, and opens a shell of root.
- `termproxy` ends when its connection closes. Its program loses its terminal, even during an installation. It also ends after a silence, so the pages of Proxmox send `2` every 30 seconds.
- `cmd` accepts only `login`, `upgrade` and `ceph_install`, so nothing starts inside `tmux` by a parameter. `login`, for `root@pam`, opens a shell of root, where a line can be typed.
- `pveupgrade` without `--shell` ends after its last sentence and opens no shell.
- Tried here with `tmux` 3.4, not on a node: a program in `tmux` goes on after its terminal is closed, and `new-session -A` with the same name finds it again.
- The terminal protocol is the one of the consoles of containers: `0:LENGTH:TEXT`, `1:COLUMNS:ROWS:`, `2`.

## Review Focus

1. The page closes, the login ends, or the browser loses the network during an installation: the terminal on the node stays open, and the work goes on.
2. A package writes `starting shell` or `Your System is up-to-date` among its own output: the terminal must not close early.
3. Another login of Rookery opens the terminal of an installation in progress: it is refused until it gives the root password again.
4. The node or Rookery loses the connection in the middle: the outcome is "unknown", never "done", and the page says how to look.
5. A package name, a changelog or an error of `apt` with HTML, control characters or megabytes of text: shown as text, within limits.

## Files

| File | Responsibility |
|---|---|
| `server/src/pve/{client,console,types}.rs` | The new calls, `open_upgrade` |
| `server/src/updates.rs` | Reading, checks in progress, the changes of the pending packages |
| `server/src/upgrade.rs` | New. The terminals of the installations |
| `server/src/api/updates.rs` | All the addresses of this plan |
| `server/src/{power,console,lib}.rs` | A node that updates is busy. Shared pieces of the relay |
| `server/src/gateway/core/calls.rs`, `gateway/pdm/{routes,shapes}.rs` | The calls of the API |
| `web/src/updates-page.ts`, `update-dialogs.ts`, `update-history.ts`, `changes.ts` | The page, the two confirmations, the history, the drawing of changes |
| `web/src/console/main.ts` | The terminal of an installation |
| `server/tests/{updates,upgrade}.rs`, `web/e2e/updates.spec.ts` | Tests |

---

### Task 1: History and changes

**Interfaces, produced:**
- `PveClient::{apt_history(node, limit) -> Vec<Transaction>, transaction_changes(node, start, index) -> Vec<Changes>, transaction_log(node, start, index) -> String}`
- `Transaction { start: i64, index: u32, end: Option<i64>, running: bool, error: Option<String>, command: Option<String>, packages: Vec<Changed> }`, `Changed { name, action, old: Option, new: Option }`, `Changes { source: Option<String>, packages: Vec<Changed>, entries: Vec<ChangeEntry>, error: Option<String> }`, `ChangeEntry { version, date: Option, urgency: Option, text }`
- `GET /api/nodes/{id}/update-history`, `GET /api/nodes/{id}/update-history/{start}/{index}/changes`, `GET .../log`
- `NodeUpdates.list_needs_root: bool`, also in `Summary`

- [ ] Tests in `server/tests/updates.rs`, first and failing:
  - `history_is_read`: two transactions, one with an error and one without `end-time`. Missing `start-index` is 0.
  - `changes_of_a_transaction`: a source with two packages and two entries, and one with `error` and no entries.
  - `old_node_has_no_history`: version 9.2.30 answers 409 `updates_too_old`, and no request reaches the node.
  - `old_node_does_not_tell_its_list`: on 9.2.30 the node refuses `/apt/update` with 403. `list_needs_root` is true, the kernel and the last check are still read. On 9.2.31 it is false.
  - `long_changes_are_cut`: more than 200 entries for a source, or a text of more than 64 KiB, are cut and marked `cut: true`.
- [ ] Code. The log is asked with `format=plain`, at most 1 MiB. Without `Sys.Syslog` the answer is the present `missing_privilege`.
- [ ] Commit `feat: history of the updates of a node`.

### Task 2: Check now

**Interfaces, produced:**
- `Checks` in `AppState`: at most one check for each node. `Checks::start(&state, node_id, client_of_root)`, `state(node_id) -> Option<CheckState>`
- `CheckState = Running | Failed { message }`, in `Summary.check`. It is an event like the counts
- `PveClient::{refresh_updates(node) -> Upid, pending_changes(node) -> Vec<Changes>}`, only for a client of root
- `POST /api/nodes/{id}/updates/check` with `{proof}` → 202. `GET /api/nodes/{id}/updates/changes` → `{packages_of: i64, list: [Changes]}`, or 404 `not_checked`

- [ ] Tests, first and failing:
  - `check_reads_everything`: login, one `POST /apt/update`, the task is followed to its end, then list and changes with the ticket. The page has the new list, also for a node with 9.2.30, where the changes are not asked.
  - `check_needs_the_password`: no proof, wrong password, code needed: the same answers as `save_devices`. Nothing else reaches the node.
  - `failed_check_says_why`: the task ends with an error, so `check` is `failed` with its text and the list of before stays.
  - `one_check_at_a_time`: the second answers 409 `updates_busy`, before the login.
  - `changes_go_with_their_list`: when the hourly reading finds another list, the changes are dropped.
  - `check_goes_on_without_the_page`, and `ticket_is_nowhere`: neither password nor ticket in the database, answers and errors.
- [ ] Code. The changes stay in memory. A check that lasts more than 10 minutes counts as failed, and the text says that the node can still be working.
- [ ] Commit `feat: check a node for updates with the password of root`.

### Task 3: The terminal on the server

**Interfaces, produced:**
- `PveClient::open_upgrade(node) -> Console`, the present path of `open_console` with `/nodes/{node}` and `cmd=upgrade`
- `Upgrades` in `AppState`: `start(node_id, session, console)`, `allow(node_id, session)`, `attach(node_id, session) -> Attached`, `is_running(node_id)`, `state(node_id) -> Option<UpgradeState>`
- `UpgradeState { started: i64, state: Running | Ended(Outcome) }`, in `Summary.upgrade`
- `Outcome = UpToDate | Remaining { count } | ListsTooOld | Unknown`
- `struct EndFinder`, `push(&mut self, bytes: &[u8]) -> Option<Outcome>`, pure, for the words of `pveupgrade`

- [ ] Unit tests of `EndFinder`, first and failing: the three endings, each also cut in two at every byte, with `\r\n` and colours. `starting shell` alone, or an ending without `starting shell` as the next line that is not empty, is no end. Text after the two lines in the same piece still counts. A line of a megabyte does not grow the memory.
- [ ] Tests in `server/tests/upgrade.rs` with the fake console, first and failing:
  - `page_can_leave_and_return`: the page closes, the fake writes more, the page returns and receives all the output from the start. The node has seen one connection.
  - `node_never_sees_silence`: without pages, the node receives `2` at every `keep_alive`.
  - `ends_before_the_shell`: after the ending the connection to the node closes, nothing typed later reaches it, and the page is told the outcome.
  - `lost_connection_is_unknown`: the node closes before the ending.
  - `last_size_wins`: two pages of one login attach. The size of the last one is sent, and both see the output.
- [ ] Code. The output kept is the last 1 MiB, cut at the start of a line. A terminal without pages and without output for 12 hours is closed, with outcome `Unknown`. When a page is slow, it is detached: the node is never slowed down. When Rookery stops it cannot keep the terminal, so on SIGTERM it waits up to 60 seconds for the installations, below the 90 that systemd gives by default, and writes a warning. Today it stops at once.
- [ ] After the end, the updates of the node are read again.
- [ ] Commit `feat: the terminal of an upgrade stays on the server`.

### Task 4: `tmux`, when the node has it

With `tmux` the installation belongs to the node: it survives a stop of Rookery, a lost network and the loss of the container of Rookery. A reboot of the node still ends it. Rookery never installs `tmux`: the guide gives the command.

**Interfaces, produced:**
- `PveClient::open_login(node) -> Console`, with `cmd=login`
- `upgrade::line(mark: &str) -> String`, the only text that Rookery types in a shell. It is fixed, apart from `mark`, 16 random hexadecimal characters. Nothing from a user or a node enters it
- `UpgradeState.kept: bool`, true with `tmux`. `Outcome` gains `Interrupted`: the connection is lost, but the node goes on

- [ ] The line, in order: without `tmux` it writes the mark with `none` and exits. Otherwise it runs `tmux -L rookery new-session -A -s upgrade /usr/bin/pveupgrade`. After it, if the session no longer exists, it writes the mark with `end`, and exits in every case. The mark is typed in two pieces, so the echo of the line is never taken for it.
- [ ] Tests, first and failing. Those of the line run it in a real `bash` with a small program in place of `pveupgrade`, and are skipped with a message where `tmux` is missing. CI installs it.
  - `line_survives_a_hangup`: the terminal closes, the program ends its work, a second terminal finds the same session.
  - `line_tells_the_end`, and leaving with the keys of `tmux` is not an end.
  - `without_tmux_it_falls_back`: `none` closes the shell, and Rookery opens `cmd=upgrade` as in Task 3, with `kept` false. If neither `none` nor `tmux` comes within 10 seconds, the connection closes, nothing else is typed, and the answer is 502 `upgrade_not_started`.
  - `typed_text_waits`: keys from a page reach the node only when `tmux` has started, never the shell.
  - `returns_after_a_restart`: a new Rookery, with the password of root again, finds the installation in progress. The check of the age of the lists is not asked for a return.
  - `end_comes_from_the_node`: after `end` the updates are read again, and the outcome is `UpToDate` or `Remaining` from that list.
- [ ] Rookery stores for each node only that an upgrade with `tmux` was started and has not been seen to end, so after a restart the page can offer to return. The mark is dropped on `end`, or when a new start finds no session.
- [ ] Commit `feat: an upgrade survives in tmux`.

### Task 5: Install

**Interfaces, consumed:** Tasks 2, 3 and 4. **Produced:**
- `POST /api/nodes/{id}/upgrade` with `{proof}` → 201 when it starts, 200 when it was running and this login is now allowed
- `GET /api/nodes/{id}/upgrade/terminal`, WebSocket, with the same checks as the console of a guest. 403 `upgrade_other_login` for a login that did not give the password
- `PowerError::Updating`, code `node_updating`

- [ ] Tests, first and failing:
  - `upgrade_starts_once`: two requests at the same time open one terminal.
  - `other_login_gives_the_password_again`, and the page of another site is refused.
  - `old_lists_are_refused`: a last check older than 2 days, or unknown, answers 409 `updates_old` before the login, and says to check first.
  - `updating_node_is_not_shut_down`: from the pages and from both formats of the API. The API answers as for a node that is already shutting down. Another node, and the guests of this one, work as before.
  - `removed_node_with_upgrade`: removing a node that updates is refused with `node_updating`.
  - `ticket_goes_with_the_connection`: after the start no client of root is left in memory. This is checked on the owner of the client, dropped before `start` returns.
- [ ] Code. A check and an installation exclude each other.
- [ ] Commit `feat: install the updates of a node`.

### Task 6: The pages

- [ ] Browser tests in `web/e2e/updates.spec.ts`, first and failing, desktop and phone:
  - Check: the password, the waiting, then the changes under each package, grouped by source. A changelog with `<img onerror>` is text.
  - Install: the dialog shows how many packages, whether there is a new kernel, the guests that run, and that they stay on. It says that `apt` asks before it installs. For the node that hosts Rookery, it says that without `tmux` a lost connection can stop the update half way.
  - The terminal opens in its page, `console.html?node=1&upgrade`. Closing it and opening it again from the page of the updates shows the same output. At the end it says the outcome, with a link to the updates.
  - The terminal says whether the installation is kept by the node. Without `tmux` it says so before `apt` asks for its confirmation, so the user can still answer no.
  - After a lost connection with `tmux`: "The node goes on. Open it again", with the password.
  - With a new kernel waiting, a button opens the present dialog for the reboot.
  - History: the transactions with outcome, their packages, changes and output. An interrupted one is not shown as done.
  - A node older than 9.2.31 says what is missing and why. A node that is off keeps its list in grey, without buttons.
  - With the keyboard only, and with a screen that is 360 pixels wide.
- [ ] Code. The dashboard and the widget of a node show "updating" while it lasts. The dialog of the installation asks for the password with `askRoot`, whose texts about containers become parameters.
- [ ] Commit `feat: check, install and history on the page of the updates`.

### Task 7: The API

| PDM, after `/pve/remotes/{remote}/nodes/{node}` | Proxmox VE, after `/nodes/{node}` | Privilege |
|---|---|---|
| `GET /apt/history` | the same | `Sys.Audit` |
| `GET /apt/transaction-changelogs` | the same | `Sys.Audit` |
| `GET /apt/installed-changelog` | the same | `Sys.Audit` |
| `GET /apt/termlog` | the same | `Sys.Syslog` |
| `GET /apt/repositories` | the same | `Sys.Audit` |

Only in the format of PDM: `GET /remotes/updates/summary` and `GET /pve/remotes/{remote}/updates`, with `Sys.Audit`, from what Rookery knows. For each node: `number-of-updates`, `last-refresh`, `status`. `repository-status` is left out, because Rookery does not know it. A remote that was never read has `status` `unknown` and no nodes.

Not served, 501: `POST apt/update`, `GET apt/changelog`, `GET apt/update-changelogs` and `POST /remotes/updates/refresh`. They need `Sys.Modify` on the node, or a task that Rookery does not have.

- [ ] Tests, first and failing: the present tests that compare tables, privileges and guide with the descriptions cover the new rows. New: `summary_of_updates` (a node read, one off, one never read, one that the token cannot see), and `read_routes_need_their_privilege`, for every `GET` of PDM, which was left over from 0.5.
- [ ] Code: rows in `CALLS` and `ROUTES`, one new shape.
- [ ] `docs/api.md`. Commit `feat: history and summary of the updates in the API`.

### Task 8: Guide and version

- [ ] `docs/installation.md`: what needs the password of root, what an older node lacks, what happens if Rookery or the node stops during an installation and how to finish it with `dpkg --configure -a`. `tmux`: why, and `apt install tmux`, once for each node. Without it on the node that hosts Rookery, an update that stops the network or the container ends the terminal too.
- [ ] `README.md`, `CHANGELOG.md`, version 0.6.0, screenshot of the page in `docs/images`.
- [ ] All tests, clippy, notices, `scripts/check-api.py` against the simulated node.
- [ ] Fresh review of the whole branch, with the Review Focus. Important findings are fixed with a test that failed first.
- [ ] Pull request. It says what was not tried on a real node.
