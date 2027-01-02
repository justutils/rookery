# 0.7, updates of guests: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** see what waits in each VM and container, packages and Pi-hole alike, and install it with a snapshot first and a real outcome after.

**Architecture:** a shell script in the guest, run by a systemd timer every minute, calls Rookery over HTTPS. It sends what it found and asks whether there is something to do. Rookery keeps one key for each guest, the last report, and follows an update as a job like the others: snapshot, request, answer of the agent. The pages use the present list of jobs, the page of the updates and the page of the guest.

**Tech Stack:** as before, no new library. In the guest: `sh`, `curl`, `systemd`, and the `perl-base` that Debian and Ubuntu always have.

**Spec:** `docs/superpowers/specs/2026-12-23-rookery-design.md`, sections "VMs and containers" under Updates, "Update sources" and "Network services".

## Global Constraints

- Nothing updates by itself. An update starts only from a click, and only if the guest allowed it when the agent was installed.
- The agent does two things: it reports and it installs. Rookery sends it only `check`, or `update` with a number and the name of a source that the guest has declared. Never code, never options, never a package name.
- A request is given to the agent once. Rookery never sends it again, and the agent never repeats one that it began.
- Key of a guest: 32 random bytes, only its SHA-256 in the database. Code to join: 15 minutes, used once, only in memory. Neither is in logs, errors or events.
- What an agent sends is text from a machine that can be hostile: limits on size and number, never HTML, never a path or a command.
- The agent reads no file of another user as code. `/etc/pihole` belongs to the user `pihole`, so its files are parsed and never sourced.
- The outcome is good only if `verify` succeeds.
- Systems: Debian and Ubuntu with systemd. Others say "not supported".
- No new privilege for the token of a node. New errors in `en.ts` and `it.ts`. No real address or name in the repository.
- Work on a branch, then a pull request. Commands end in about a minute.

## Facts, checked on 2027-01-02

| Fact | How |
|---|---|
| `curl -k --pinnedpubkey 'sha256//…'` refuses another key with exit code 90 | Tried with curl 8.5 |
| `curl` is optional in Debian and Ubuntu, `perl-base` is essential and has `IO::Socket::INET` | Packages of Ubuntu 24.04. Debian to be confirmed in Task 2 |
| `apt-get -s --with-new-pkgs upgrade` writes `Inst NAME [OLD] (NEW ORIGIN/SUITE, ORIGIN/SUITE [ARCH]) …`, without `[OLD]` for a new package, and removes nothing | Tried on Ubuntu 24.04 |
| A security update has an origin that ends in `-security`, in any position of the list | Ubuntu tried. On Debian the origin is `Debian-Security:…/…-security`, to be confirmed in Task 2 |
| `/etc/pihole/versions` has `CORE_`, `WEB_` and `FTL_VERSION`, the same with `GITHUB_` in front, and `_BRANCH`. `DOCKER_VERSION` exists only in the official image. Cron refreshes it every day | Source of Pi-hole |
| `pihole -up` ends with 0 whatever happens, and its `update.sh` with 1 even after a good update of the core | `… \|\| echo … && exit 1` in `update.sh`. Only the versions tell |
| The `identity` of a guest changes when another one takes its place | `guest_store.rs` |
| The labels DNS and DHCP and their warnings already exist, chosen by hand | `guests.rs`, `power-dialog.ts` |

## The protocol

Every body is text, one fact on each line, fields separated by tabs. A shell writes and reads it without a library. All under `/agent/v1`, outside `/api`: no cookie is read there.

| Call | Body | Answer |
|---|---|---|
| `GET /agent/install` | | The script |
| `POST /agent/v1/join` | `code`, `mac` lines, `updates yes` or `no` | `key KEY` |
| `POST /agent/v1/ask` | `agent 1` | `nothing`, `check`, or `update NUMBER SOURCE` |
| `POST /agent/v1/report` | `mac`, `system`, `updates`, `service dns`, `source NAME TITLE can-update`, `item SOURCE NAME OLD NEW security`, `error SOURCE TEXT`, `reboot` | 204 |
| `POST /agent/v1/progress/{number}` | The output so far, its last 256 KiB | 204 |
| `POST /agent/v1/result/{number}` | `outcome good`, `bad` or `interrupted`, `reason`, `kept FILE`, an empty line, the output | 204 |

- The key travels in a header that `curl` reads from a file, so it is not in the list of processes.
- An unknown line is skipped, so a newer agent can speak to an older Rookery. An older agent works as long as `agent 1` is served.
- Limits: 512 KiB for a body, 2000 items, 20 sources, names of sources `[a-z0-9-]{1,32}`, other fields 200 characters.

## Review Focus

1. A guest was cloned with its agent: two machines have one key. The copy has other network cards, so it is refused and never shown as the first.
2. The answer to `ask` is lost after Rookery gave the update, or the guest restarts in the middle: the outcome is unknown or interrupted, and the update never runs twice.
3. The update is asked, the agent is silent, and it comes back an hour later: the request was withdrawn, and nothing starts.
4. A report with tabs, control characters, `<img onerror>` or a hundred thousand lines: text within limits, and the other guests are not slowed.
5. The guest that updates is the one with DNS, or the one that hosts Rookery: the agent uses an IP address, keeps the result in a file and delivers it when Rookery answers again.

## Files

| File | Responsibility |
|---|---|
| `agent/rookery-agent` | New. The script, embedded in the server |
| `server/src/agents.rs` | New. Codes, keys, reports, requests |
| `server/src/agents/protocol.rs` | New. Reads and writes the lines, pure |
| `server/src/api/agent.rs` | New. What the agents call |
| `server/src/api/guest_updates.rs` | New. What the pages call |
| `server/src/jobs.rs` | `Action::Update` and its steps |
| `server/src/{guests,guest_store}.rs` | Labels found by the agent |
| `web/src/{guest-updates,agent-dialog,update-guest-dialog}.ts` | New. The section of a guest and its two dialogs |
| `web/src/{updates-page,guest-page,guests-page}.ts`, `widgets/updates.ts` | Guests next to the nodes |
| `server/tests/{agent,agent_script,guest_updates}.rs`, `web/e2e/guest-updates.spec.ts` | Tests |

---

### Task 1: The guest joins

**Interfaces, produced:**
- `protocol::Report { macs, system, updates_allowed: bool, services: Vec<Label>, sources: Vec<Source>, reboot: bool }`, `Source { name, title, can_update, items: Vec<Item>, error: Option<String> }`, `Item { name, old: Option, new, security: bool }`, `read_report(&str) -> Report`
- `Agents` in `AppState`: `invite(node_id, vmid) -> Code`, `join(code, macs) -> Result<Key>`, `find(key) -> Result<AgentId>`, `remove(node_id, vmid)`
- Table `agents`: `node_id`, `vmid`, `identity`, `key_hash`, `joined_at`, `seen_at`, `report`. It goes with its node
- `tls::pin(certificate) -> String`, the SHA-256 of the public key, in Base64, of the certificate that Rookery serves
- `POST /api/nodes/{id}/guests/{vmid}/agent` → `{code, expires, pin, addresses, port}`. `DELETE` the same address

- [ ] Unit tests of `protocol`, first and failing: a whole report, every limit, tabs missing or in excess, control characters, an unknown line, an item of a source that was not declared.
- [ ] Tests in `server/tests/agent.rs`, first and failing:
  - `guest_joins_once`: the code gives a key. A second use, a code of 15 minutes and 1 second, and a wrong one answer 403 `agent_code`. Wrong ones slow their sender down like wrong passwords.
  - `copy_is_refused`: a report whose cards are none of those in the configuration of the guest answers 403 `agent_other_machine`. The page says that another machine uses the key.
  - `key_ends_with_its_guest`: after another guest took the place, after `DELETE`, and after the removal of the node, the answer is 401. While Rookery does not know the identity, because the node is off, it is 503 and the key stays.
  - `agent_sees_nothing_else`: with the key, every address under `/api` and `/api2` answers as without it. A cookie of the administrator is worth nothing under `/agent`.
  - `key_is_nowhere`: neither key nor code in the database, answers, events and logs.
- [ ] Code. `addresses` are those with which this server reaches the node: a UDP socket is connected, without sending, and its own address is read. With a `listen` on one address, only that. With `127.0.0.1` the list is empty, and the page says that agents cannot reach Rookery.
- [ ] Commit `feat: a guest joins with a code and has its own key`.

### Task 2: The script, and what waits

**Interfaces, consumed:** the protocol. **Produced:** `rookery-agent install|run|check|remove`, and the functions `SOURCE_detect`, `SOURCE_check`, `SOURCE_update`, `SOURCE_verify` for `apt` and `pihole`.

- [ ] Before the code: run `apt-get -s` and list `perl-base` in an official Debian 13 root, unpacked in the scratch directory, never installed on a real machine. Record the lines as fixtures. If the network does not give it, the plan says so and Debian stays "not tried".
- [ ] Tests in `server/tests/agent_script.rs`, first and failing. They run the real script with `dash` against the test server. Two lines at its top, `ROOT=` and `PATH=`, are replaced so it sees a small false system with programs that answer what was recorded:
  - `script_joins_and_reports`: packages with and without an old version, security in the first and in the second origin.
  - `other_key_gets_nothing`: a server with another certificate receives neither code nor key.
  - `pihole_is_a_source`: three parts, one old. Development branch or `DOCKER_VERSION`: `can_update` is no. Lines such as `CORE_VERSION=$(touch x)` run nothing.
  - `custom_source`: a program in `/etc/rookery/sources.d/` is used if it and its folder belong to root and nobody else can write them. Otherwise the report has an error for it. The name of a built-in source is refused.
  - `services_of_the_network`: port 53 and UDP 67 from `/proc/net/{tcp,udp}{,6}`, without loopback.
  - `one_source_fails`: its error is in the report and the other sources are still read. A failed `apt-get update` is an error, and not "no updates".
  - `not_a_known_system`: the installation stops before it writes anything.
  - `dash -n`, and `shellcheck` in CI.
- [ ] Code. `check` runs at joining, every 6 hours, and when asked. `curl` is always called with `-q`, `--noproxy '*'`, `--pinnedpubkey` and limits of time. Files: `/usr/local/sbin/rookery-agent`, `/etc/rookery/agent/` with mode 700, `rookery-agent.timer` and `rookery-agent.service` with `TimeoutStartSec=infinity`. `remove` deletes exactly these.
- [ ] Commit `feat: the agent reports packages and Pi-hole`.

### Task 3: The reports in the pages

**Interfaces, produced:**
- `GuestUpdates { node_id, vmid, state: NotSupported | Missing | Silent | OtherMachine | Ready, checked_at, updates_allowed, reboot, sources, count, security }`. Event `guest_updates` with the counts only. The items with `GET /api/nodes/{id}/guests/{vmid}/updates`
- `POST /api/nodes/{id}/guests/{vmid}/updates/check` → 202

- [ ] Tests, first and failing:
  - `silent_agent`: 10 minutes without a call from a guest that runs is `Silent`. A guest that is off keeps its data in grey and is not silent. More than 48 hours is old.
  - `check_is_given_once`, also when two pages ask for it.
  - `events_have_no_packages`, and a report that is the same as before makes no event.
  - `system_without_agent`: a container with Alpine is `NotSupported`, a VM or a Debian without the agent is `Missing`.
- [ ] Browser tests in `web/e2e/guest-updates.spec.ts`, first and failing, desktop and phone:
  - The dialog that installs the agent: the command, a copy button, the address, which can be changed, and the switch "Let Rookery install updates", off. The command changes with them. The page shows that the guest has joined without being opened again.
  - The section "Updates" of a guest: each source with its packages, security first, and the time of the check.
  - The page of the updates: under each node its guests with the agent, then one line with how many have none. The badge and the widget count guests too.
  - A package named `<img onerror>` is text.
- [ ] Code. The command is one line: it installs `curl` if it is missing, downloads the script with the pin, and runs it only if the download succeeded.
- [ ] Commit `feat: the updates of guests in the pages`.

### Task 4: DNS and DHCP, found by the agent

**Interfaces, produced:** `GuestView.labels` stays the effective list. New `found: Vec<Label>` and `chosen: Vec<(Label, bool)>`. What was chosen by hand wins, also "no".

- [ ] Tests, first and failing: `found_labels_warn`, `chosen_labels_win`, `old_labels_stay_chosen` for the migration, and `labels_of_a_silent_agent_stay`, because a guest that is off is still the DNS of the network. A browser test: the switch shows "found by the agent" and can go back to that.
- [ ] Code. All the present warnings use the effective list, so they need no change.
- [ ] Commit `feat: the agent finds who gives DNS and DHCP`.

### Task 5: The agent installs

**Interfaces, produced:** the parts `update`, `verify` and delivery of the script.

- [ ] Tests in `agent_script.rs`, first and failing:
  - `update_is_told_while_it_runs`, then the result with the whole output.
  - `apt_keeps_the_configuration`: options `--force-confdef` and `--force-confold`, no question, no package removed. New files `*.dpkg-dist` and `*.ucf-dist` are in `kept`.
  - `apt_is_verified`: packages half installed, or the same packages still waiting, are `bad` even with exit code 0.
  - `pihole_is_verified`: exit code 0 and old versions are `bad`. Exit code 1 and the expected versions are `good`. The expected versions are those of before the update.
  - `service_must_come_back`: a guest with DNS that no longer listens, or does not answer a question on its own address, is `bad`, after 60 seconds of patience. The question is a small packet sent by `perl`.
  - `never_twice`: the agent is killed in the middle. The next run says `interrupted` and starts nothing.
  - `result_waits_for_rookery`: Rookery does not answer, the result stays in its file and arrives later.
  - `updates_not_allowed`: an `update` for an agent installed without the switch is refused by the agent itself. The same for a source that it does not have.
- [ ] Code. The number of the request is written to the disk before the update begins.
- [ ] Commit `feat: the agent installs and verifies`.

### Task 6: The update as a job

**Interfaces, consumed:** `Jobs`, `create_snapshot`, `can_snapshot`. **Produced:**
- `Action::Update`, `Step::WaitingForAgent`, `Job.update: Option<UpdateOf { source, snapshot: Option<String>, given_at, heard_at }>`, `Reason::{SnapshotFailed, AgentSilent, NotVerified, ServiceMissing, Interrupted}`
- `POST /api/nodes/{id}/guests/{vmid}/updates/install` with `{source, snapshot: bool}` → 202. `GET /api/jobs/{id}/output`

- [ ] Tests in `server/tests/guest_updates.rs`, first and failing:
  - `snapshot_comes_first`: its task ends, then the agent gets the request. If it fails, the agent gets nothing and the reason is `snapshot_failed`. The name is `rookery-` with date and time, and the description says why.
  - `silent_agent_gets_nothing_later`: not taken within 5 minutes, the job fails, and a later `ask` answers `nothing`.
  - `silence_is_unknown`: 30 minutes after the last word the outcome is unknown. A late result still corrects it.
  - `restart_goes_on`: Rookery restarts while the agent works, or before the request is taken. Nothing is given twice.
  - `guest_is_busy`: no other action from pages and API while it lasts, and no second source. Its node is not shut down or rebooted from Rookery.
  - `not_allowed`: 409 if the guest did not allow updates, the source is read only, or the guest is off.
  - `kept_files_are_a_warning`: good, with the list of the files.
- [ ] Code. After the result, the agent is asked for a new check.
- [ ] Commit `feat: install the updates of a guest`.

### Task 7: Install from the pages

- [ ] Browser tests, first and failing, desktop and phone:
  - The dialog: source, number of packages, the snapshot switched on where the storage can make it, and the reason where it cannot. The warnings for DNS and DHCP. For the guest that hosts Rookery, that the page can stop answering for a while.
  - While it runs: step by step, with the output. The page can be closed.
  - After: good, a warning with the files that were kept, bad with "Roll back to the snapshot", which opens the present dialog, or unknown, with what to look at.
  - An agent installed without the switch: how to allow updates, with the command again.
  - The snapshots made for updates are listed with the others, and nothing deletes them.
- [ ] Code. Commit `feat: install the updates of a guest from the pages`.

### Task 8: Guide and version

- [ ] New `docs/updates-of-guests.md`: how to install the agent, what it can do, the switch, how to remove it, how to write a source with a whole example, what happens when the certificate of Rookery changes or the address changes, the limits. Links from `README.md` and `docs/installation.md`.
- [ ] `CHANGELOG.md`, version 0.7.0, a screenshot, `README.md` moves the line from "Planned".
- [ ] All tests, clippy, notices, the script in a real Debian or Ubuntu root if the machine can run one, without touching a real guest.
- [ ] Fresh review of the whole branch, with the Review Focus. Important findings are fixed with a test that failed first.
- [ ] Pull request. It says what was not tried on a real guest.

## Decisions of this plan

- **A shell script and `curl`, not a program.** A user can read it before running it, and it works on every processor. The cost is `curl` in each guest.
- **The public key is pinned, not the whole certificate.** A certificate renewed with the same key goes on working.
- **No package is removed by an update.** An upgrade that needs it stays in the list, and is done by hand.
- **Rookery cannot update the agent.** That would be sending code. A newer script is installed with the same command, and the page says when one exists.
- **The certificate of a private authority stays as it is.** The first design gave it to the agent, but it would be a third action, and it would let whoever controls Rookery make every guest trust a false site. The command to paste stays.
- **Guests outside Debian and Ubuntu stay out**, and say so.
