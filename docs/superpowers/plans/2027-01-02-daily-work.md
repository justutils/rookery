# 0.8, daily work: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** do the things of every day from one place: find a guest, act on many of them, pause and hibernate, see every task, and put nodes in groups.

**Architecture:** each function has one part in the core, which the pages and the two formats of the API share. The actions on guests stay jobs. An action on many guests is one task of Proxmox, followed by one reader, with one job for each guest. Groups and saved views are small data in the present database.

**Tech Stack:** as before, no new library.

**Spec:** `docs/superpowers/specs/2026-12-30-pdm-parity-design.md`, row 0.8 of "Versions".

## Global Constraints

- One core, thin faces. Each action is tested through both faces, with a token that may and with one that may not. Where a format does not serve a call, its test expects 501.
- An answer never invents a value. In the format of Proxmox VE a call is served only if its address says everything.
- Rookery never repeats an action by itself.
- The token of a node never gets `Sys.Modify`. No call that needs it is made with the token.
- The password of `root@pam` is used once and never stored or logged.
- No new privilege for the token of a node.
- New errors and texts in `en.ts` and `it.ts`. No real address or name in the repository.
- Work on a branch, then a pull request. Commands end in about a minute.

## Facts, checked on 2027-01-02

The sources are the API viewers of Proxmox VE and PDM 1.2.2, and the code on git.proxmox.com. Nothing was tried on a real node.

| Fact | Where |
|---|---|
| `reset`, `suspend` and `resume` of a VM need `VM.PowerMgmt`. With `todisk=1` also `VM.Config.Disk`, and `Datastore.AllocateSpace` on the storage of the state | API of Proxmox VE |
| Proxmox calls `suspend` of a container experimental. PDM offers these actions only for VMs | Both APIs |
| A VM with a PCI device or managed by HA cannot be hibernated | `vm_suspend` in `Qemu.pm` |
| The list of VMs says `running` for a paused one. With `full=1` it also has `qmpstatus`, which says `paused`, `suspended` or `prelaunch`. Proxmox asks the same of every VM every 10 seconds | `vmstatus` in `QemuServer.pm`, `pvestatd.pm` |
| A bulk action is one task: `/cluster/bulk-action/guest/{start,shutdown,suspend}` with `vms`. It calls its own node, so the code does not ask for a cluster. It follows the order and the delays of the startup, four guests at a time | `BulkAction/Guest.pm` |
| PDM asks for `pve-manager` 9.0.13 for it | Documentation of PDM |
| A bulk start resumes the paused VMs. A bulk shutdown forces the guests that do not stop, unless `force-stop=0`. Then it skips the paused ones | `BulkAction/Guest.pm` |
| If one guest fails, the whole task fails. The names are only in its text | `handle_task_foreach_guest` |
| The notes of a node are `description` in `/nodes/{node}/config`. Reading needs `Sys.Audit` on `/`, **writing needs `Sys.Modify`** | API of Proxmox VE |
| The tasks of a node have the filters `errors`, `since`, `until`, `typefilter`, `statusfilter`, `userfilter`, `vmid`, `source=active` | `Tasks.pm` |
| PDM has folders of remotes, `folder` in its lists, and a remote is in one folder at most | API of PDM |
| In a search of PDM the terms with `+` must all match, and at least one of the others. The documentation lists the categories, and which match by prefix, exactly or by a part | `pdm-search`, documentation |
| The rules of a view of PDM are joined with "or" | `check_rules` in `views/mod.rs` |
| The lists of the busiest of PDM hold 10 entries, ordered by the sum of the history | `top_entities.rs` |

## Review Focus

1. Ten guests are shut down together, and one does not stop: nine are good, one is failed with its reason, and none counts as an alarm because Rookery stopped it.
2. Rookery restarts, or the node goes off, in the middle of an action on many: each guest gets its outcome once and nothing is sent again.
3. A selected guest disappears, changes or leaves the filter before the click: it is not touched, and the dialog lists exactly what will be.
4. One of four nodes is off or slow: the list of all the tasks and the search still answer, and say which one is missing.
5. A paused or hibernated VM: it does not look stopped or healthy, offers what makes sense, and "always on" gives no alarm after a hibernation asked from Rookery.

## Files

| File | Responsibility |
|---|---|
| `server/src/pve/{client,types}.rs` | New commands, `full=1`, bulk actions, notes |
| `server/src/jobs.rs`, `server/src/jobs/many.rs` | New actions. The second is new: one task for many jobs |
| `server/src/tasks.rs` | New. Joins the tasks of many nodes |
| `server/src/search.rs` | New. The search of PDM, pure |
| `server/src/views.rs` | New. Saved views |
| `server/src/nodes.rs`, `db.rs` | The group of a node, the table of the views |
| `server/src/gateway/core/{calls,actions,cluster,top}.rs` | What both formats share. `top.rs` is new |
| `server/src/gateway/{pdm,pve}/` | The addresses and the shapes |
| `server/src/api/{many,tasks,views,notes}.rs` | New. What the pages call |
| `web/src/{guest-actions,guest-state,guests-page,logs-page,nodes,node-form}.ts` | Changed |
| `web/src/{many-dialog,views,finder,node-notes}.ts`, `widgets/busiest.ts` | New |

---

### Task 1: Reset, pause, resume, hibernate

**Interfaces, produced:**
- `GuestCommand::{Reset, Pause, Resume, Hibernate}` and the same in `Action`
- `GuestStatus.paused: bool`, true for `paused`, `suspended` and `prelaunch`. `hibernated()` is a VM that is off with the lock `suspended`
- `POST /api/nodes/{id}/guests/{vmid}/{reset,pause,resume,hibernate}` → 202 with the job
- Format of Proxmox: `POST /nodes/{node}/qemu/{vmid}/status/{reset,suspend,resume}`. Format of PDM: `POST /pve/remotes/{remote}/qemu/{vmid}/{reset,suspend,resume}`. Only `todisk` and the present `node` pass as parameters

- [ ] Tests in `server/tests/jobs.rs`, first and failing:
  - `vm_is_paused_and_resumed`: the list shows `paused`, and a second pause answers 409 `guest_paused`. Resume of one that is not paused is 409 `guest_not_paused`.
  - `hibernated_vm_is_no_alarm`: mode `always`, hibernated from Rookery, no alarm. Start brings it back.
  - `containers_have_no_pause`: 422 `only_for_vms`, and nothing is sent.
  - `missing_disk_privilege`: hibernate says which privilege is missing before it asks Proxmox.
- [ ] Tests in `gateway_actions.rs` and `pdm_actions.rs`, first and failing, each call allowed and refused. With `todisk=1` a token without `VM.Config.Disk` or `Datastore.AllocateSpace` is refused. `suspend` of a container is 501.
- [ ] `/access/permissions` of PDM gives `Resource.Manage` only with both `VM.Snapshot` and `VM.PowerMgmt`, because it now opens both.
- [ ] Browser tests in `actions.spec.ts`, first and failing: a VM that runs has Pause, Hibernate and Reset in its menu. A paused one has Resume as its main button, and the word "Paused". A hibernated one says so, and its button is Start. Reset and hibernate ask for a confirmation with the warnings of DNS, DHCP and Rookery. So does pause, because a paused DNS does not answer.
- [ ] Code. `guests()` asks for the VMs with `full=1`.
- [ ] Commit `feat: reset, pause and hibernate a VM`.

### Task 2: Actions on many guests

**Interfaces, consumed:** `Job`, `follow`, `paused`. **Produced:**
- `Many::{Start, Shutdown, Hibernate}`, `jobs::many(state, node_id, Many, vmids: &[u32], params) -> Result<Accepted { jobs: Vec<Job>, left_out: Vec<(u32, LeftOut)> }>`, `LeftOut::{Busy, NotFound, AlreadySo, Template, NotAVm}`
- `Job.together: bool`. The jobs of one action have the same `upid` and one reader
- `POST /api/nodes/{id}/many` with `{action, guests: [{vmid, identity}]}` → 202
- PDM: `POST /pve/remotes/{remote}/bulk-action/guest/{start,shutdown,hibernate}` with `vms`, `max-workers`, `force-stop`, `timeout`. The format of Proxmox answers 501: guests of two nodes would need two tasks, and the answer has room for one

- [ ] Tests in `server/tests/many.rs`, first and failing:
  - `one_task_many_outcomes`: the task fails, and each guest is judged by its state read after it. The ones that arrived are good. The others are failed with the message of the task.
  - `stopped_ones_are_no_alarm`, also when the task failed for another guest.
  - `busy_ones_are_left_out`, and the others go on. If nobody is left, nothing is sent.
  - `another_guest_took_the_id`: the identity is another one, so it is left out as not found.
  - `restart_goes_on` with one reader and no second request. `silence_is_unknown` for every guest.
  - `shutdown_does_not_force`: the pages send `force-stop=0`. A program that says nothing gets the default of Proxmox.
  - `old_node`: below 9.0.13 the answer is 409 `bulk_needs_9_0_13`.
  - `stop_passes`: one guest that hangs in the shutdown can still be stopped by force.
- [ ] Test in `pdm_actions.rs`, first and failing: a token needs the privilege on every guest of `vms`, and with one missing nothing is sent. Hibernate asks for the same three privileges as Task 1.
- [ ] Browser tests in `web/e2e/many.spec.ts`, first and failing, desktop and phone:
  - "Select" shows a box on each row and a bar with the count and the three actions. "All" selects only what the filter shows. A guest that leaves the filter leaves the selection.
  - The dialog lists the guests of each node, those that will be skipped and why, and the warnings of DNS, DHCP and Rookery once each. A node that is off is a reason to skip: many guests never turn on a node.
  - After the click each row shows its own work and its own outcome. If one node refuses, the dialog says which and the others go on.
- [ ] Code. One request for each node, at the same time.
- [ ] Commit `feat: act on many guests at once`.

### Task 3: Groups of nodes

**Interfaces, produced:**
- Column `nodes.grouped TEXT`, `Node.group: Option<String>`: up to 60 characters, no `/`, no control characters, spaces at the ends removed. A group exists as long as a node has it
- `Filter.group`, `Widget.group: Option<String>` with a default for the saved dashboards, and `nodesOf` that follows it. A widget has a node or a group, never both
- PDM: `GET /config/folders` with `folder`, the field `folder` in `GET /remotes/remote`, and the parameter `folder` in `/remotes/remote` and `/resources/list`

- [ ] Tests, first and failing: `group_is_saved_and_checked` in `nodes.rs`, `old_dashboard_has_no_group` in `dashboard.rs`. In `pdm_remotes.rs`, `folders_are_the_groups`: a token sees only those of the nodes that it reaches, and an unknown folder answers as a missing one without saying whether it exists. Writing folders is 501.
- [ ] Browser tests in `web/e2e/groups.spec.ts`, first and failing: the field in the form of a node suggests the present groups. The page of the nodes has a title for each group and "Without a group" last, and no titles if there are no groups. The filters of guests and of logs, and the scope of a widget, offer them.
- [ ] Commit `feat: groups of nodes`.

### Task 4: Saved views

**Interfaces, produced:**
- Table `views`: `id`, `name` unique, `page` (`guests` or `logs`), `query`. `GET`, `POST /api/views`, `PUT`, `DELETE /api/views/{id}`. Event `views`
- Limits: 50 views, names of 1 to 40 characters, queries of 500

- [ ] Tests in `server/tests/views.rs`, first and failing: `view_is_saved_on_every_device` with its event, `name_is_unique` with 409 `view_exists`, and the limits.
- [ ] Browser tests in `web/e2e/views.spec.ts`, first and failing: with a filter active, "Save this view" asks for a name. The views are above the list, the present one is marked, and its menu has rename, update and delete. A view of a node or a group that is gone shows that filter, so it can be taken away. A query written by hand in the database is never HTML.
- [ ] Code. The query is the one that the page already keeps in its address.
- [ ] `/config/views` of PDM and its parameter `view` stay 501 and 400, and the guide says why.
- [ ] Commit `feat: save the filters of a page as a view`.

### Task 5: Search

**Interfaces, produced:**
- `search::Search::read(&str)`, `matches(&self, &Entry) -> bool`, with the categories of PDM. `Entry` holds the remote and one resource as PDM shows it
- PDM: the parameter `search` of `/resources/list`

- [ ] Unit tests of `search`, first and failing, with the examples of the documentation: `+tag:prod +status:running`, `tag:prod status:running`, `+`, `:x`, `cat:`, capital letters, and for each category whether it matches by prefix, exactly or by a part. An unknown category matches nothing.
- [ ] Test in `pdm_remotes.rs`, first and failing: `search_shows_only_what_the_token_sees`. `view:` is 400. A node that is off stays in the answer with its error, as now, when the search can match it.
- [ ] Browser tests in `web/e2e/finder.spec.ts`, first and failing: a button in the navigation, and the key `/` outside a field, open one search field. It finds nodes by name and address, and guests by name, ID, IP, MAC and tag. Arrows and Enter open the result. On a phone it is in the menu "More". The last line opens the page of the guests with the same text.
- [ ] Code. The pages search what the browser already has, so nothing is asked of the nodes. They use `matches` of `guest-state.ts`, as the page of the guests does.
- [ ] Commit `feat: find a node or a guest from every page`.

### Task 6: All the tasks in one list

**Interfaces, produced:**
- `TaskFilter { vmid, errors, running, since, until, kind, user, status }`, `tasks::join(lists: Vec<(i64, Vec<T>)>, start, limit) -> Vec<(i64, T)>`, from the newest. At the same second the order is by node, so the pages do not overlap
- `GET /api/tasks?node&group&vmid&errors&running&start` → `{tasks, missing: [node_id], more: bool}`
- PDM: `GET /remotes/tasks/list` with `remote`, `folder`, `node`, `vmid`, `errors`, `running`, `since`, `until`, `typefilter`, `statusfilter`, `userfilter`, `start`, `limit`

- [ ] Unit tests of `join`, first and failing: two pages without holes or doubles, same seconds, one empty list.
- [ ] Tests in `logs.rs` and `pdm_remotes.rs`, first and failing:
  - `one_node_is_off`: the others answer, `missing` has it. A node that does not answer in 5 seconds counts as off.
  - `own_tasks_only`: a token without `Sys.Audit` on one node sees there only its own tasks, and the pages still have the right size.
  - `deep_page_is_refused`: `start + limit` above 1000 is 400. The page then asks to choose a node.
  - `vmid` without `remote` is 400, because two nodes can have the same ID.
- [ ] Browser tests in `logs.spec.ts`, first and failing: the tasks open with "All", each row has its node, and there are the filters "Only errors" and "Running". The log of the system still asks for one node.
- [ ] Code. Each node is asked for `start + limit` tasks from its newest.
- [ ] `/remotes/tasks/statistics` stays 501: the description does not say what its answer contains.
- [ ] Commit `feat: the tasks of all the nodes in one list`.

### Task 7: The busiest guests

**Interfaces, produced:**
- Widget `busiest` with `metric: cpu | memory`, default `cpu`: ten guests of its node, group or all, by the values of now
- PDM: `GET /resources/top-entities` with `timeframe` and `leaderboard-type`, for `guest-cpu`, `guest-memory`, `node-cpu` and `node-memory`. The other names are 400

- [ ] Unit test in `web/test/busiest.test.ts`, first and failing: the order, equal values, guests that are off, templates, and nodes that are off left out.
- [ ] Browser test in `widgets.spec.ts`, first and failing: the bars have their value in text, and a click opens the guest.
- [ ] Tests in `server/tests/pdm_top.rs`, first and failing: `order_is_by_history`, a guest without history is not in the list, `holes_stay_empty` in `rrd-data`, a token sees only its guests, and two questions within a minute ask the nodes once.
- [ ] Code of `top.rs`. It needs the history of every guest, so at most four requests at a time for each node, kept for a minute. The cache holds the history and never the answer to one token.
- [ ] Commit `feat: the busiest guests`.

### Task 8: The notes of a node

**Interfaces, produced:**
- `GET /api/nodes/{id}/notes` → `{text, digest}`. `PUT` with `{text, digest, proof}`, where `proof` is the one of the privileged containers
- Format of Proxmox: `GET /nodes/{node}/config` with `property`. Format of PDM: `GET /pve/remotes/{remote}/nodes/{node}/config`. Both with `Sys.Audit`. Their `PUT` is 501: it needs the password of root

- [ ] Tests in `server/tests/notes.rs`, first and failing: `notes_are_those_of_proxmox`, `changed_elsewhere` with 409 when the digest is another, `token_never_writes`: without a proof nothing is sent, and the request that writes has the ticket of root and not the token. More than 64 KiB is 422. The password is in no log, error or answer.
- [ ] Tests of the two faces, allowed and refused.
- [ ] Browser test in `web/e2e/notes.spec.ts`, first and failing: the menu of a node has "Notes". The dialog shows the text and says that Proxmox has the same. Saving asks for the password, and a wrong one keeps what was written. HTML in the notes is text.
- [ ] Code. The notes are shown as plain text, also when they contain Markdown.
- [ ] Commit `feat: read and write the notes of a node`.

### Task 9: Guide and version

- [ ] `docs/api.md`: the new calls, what stays 501 and why. `docs/installation.md`: what `VM.Config.Disk` and `Datastore.AllocateSpace` are also used for. `README.md`: the line leaves "Planned". `CHANGELOG.md`. Version 0.8.0.
- [ ] All the checks: Rust, clippy, unit and browser tests, notices. Screenshots of the changed pages, desktop and phone, light and dark, looked at one by one.
- [ ] A fresh review of the whole branch, one pass of corrections, then the pull request. It says what was not tried on a real node: bulk actions, `qmpstatus`, hibernation and notes.

## Decisions of this plan

| Decision | Reason | If it is wrong |
|---|---|---|
| The notes are those of Proxmox, and writing them asks for the password of root | One place for the notes, and the token stays without `Sys.Modify` | Notes kept by Rookery, without a password, that Proxmox does not show |
| On many guests: start, shut down, hibernate | They are those of PDM. Stop and reset on many are easy to regret | One more row in `Many` |
| One task of Proxmox for many guests, so a node needs 9.0.13 | It follows the order and the delays of the startup. Rookery does not copy that logic | One request for each guest, with a queue in Rookery |
| A node has one group at most | It is the folder of PDM, and the page has each node once | Tags of nodes, a larger change |
| The views are not in the API | A view here joins its filters with "and", and has text and state. In PDM the rules are joined with "or", so some views would say something else | Serve only those that can be translated |
| The list of the page is of now, the one of the API is of the history | The page asks nothing of the nodes. PDM promises the history | A choice in the widget |
| The network and the disks are not in the lists of the busiest | The values of now are not in what Rookery reads | More reading, in a later version |
