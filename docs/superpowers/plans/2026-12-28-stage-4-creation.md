# Stage 4, Creation: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** create, clone and delete containers and VMs, grow and add disks, change networks, and make privileged containers with the password of the node.

**Architecture:** creation, cloning, deletion and disk changes are jobs, like the actions of stage 3: Rookery sends once, follows the task of Proxmox and shows the real outcome. A clone has steps after its task, so the job keeps what is left to do. What only `root@pam` may do goes through a separate client that lives for one request and holds the ticket in memory. The rest uses the node's token.

**Tech Stack:** as in stage 3. One new dependency, `x509-parser` 0.18, to read a certificate. `Cargo.lock` already names it as an optional part of another crate. Nothing new in the browser.

**Spec:** `docs/superpowers/specs/2026-12-23-rookery-design.md`, sections "VMs and containers", "Privileged containers", "Certificate of a private authority", "Tasks and errors", "Security".

## Global Constraints

- Minimum Proxmox VE version: 9.1. Idle memory with two nodes: under 64 MB.
- The token of a node never gets `Sys.Modify` and is never of `root@pam`.
- The `root@pam` password, the one-time code, the ticket and the password of a new container exist only in memory. Never in the database, in a job, in a log, in an error or in an answer. Their types have no readable `Debug`.
- Rookery never repeats a request that changes something. Without an answer the outcome is "unknown".
- A guest is deleted only when it is stopped, and only after its name is typed again. The server checks both.
- A change to a configuration sends the `digest` it was read with.
- Public repository: only `192.0.2.0/24`, `node-a`, `node-b`, `02:00:00:00:00:01`.
- Usable at 360 px, by touch and from the keyboard. A state is always written. Texts from Proxmox are inserted as text.
- New error codes have a translation. English and Italian. Documentation, code and commits in English.
- Checks for every task: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test`, `npm test`, `npm run build`, and the browser tests when the page changes.

## Facts about Proxmox VE, read in its source

Read in `pve-container` 6.1.30, `qemu-server` 9.2.26, `pve-storage` 9.1.26, `pve-manager` 9.3.1.

| Call | Needs | Notes |
|---|---|---|
| `GET /cluster/nextid` | a login | A free ID. With `vmid=N` it refuses one in use. It follows the range set in Proxmox |
| `GET /nodes/{n}/storage` | `Datastore.Audit` | `content` is a list: `vztmpl`, `iso`, and for guest disks `rootdir` and `images`, or the newer `ct-vol` and `vm-vol`. Both spellings count |
| `GET /nodes/{n}/storage/{s}/content?content=vztmpl` | `Datastore.Audit` | `volid`, `size`. The same with `iso` |
| `GET /nodes/{n}/aplinfo` | a login | The official templates of Proxmox: `template`, `os`, `section`, `headline`. The node refreshes the list by itself, and it is empty on a node that never did |
| `POST /nodes/{n}/aplinfo` | `Datastore.AllocateTemplate` on the storage | `storage`, `template`. Returns a UPID. The node checks the checksum |
| `GET /nodes/{n}/network?type=any_bridge` | `SDN.Use` or `SDN.Audit` on the bridge | A bridge without the privilege is **left out, with no error** |
| `POST /nodes/{n}/lxc` | `VM.Allocate`, `Datastore.AllocateSpace`, `SDN.Use`, and the `VM.Config.*` of each option. `VM.PowerMgmt` with `start` | Returns a UPID. `unprivileged` is 1 if missing. `unprivileged=0` needs `Sys.Modify` on `/`. `password` has at least 5 characters |
| `POST /nodes/{n}/qemu` | the same, with `VM.Config.HWType` for `scsihw` | Returns a UPID. Makes the MAC addresses |
| `POST /nodes/{n}/qemu/{id}/clone` | `VM.Clone` on the template, `VM.Allocate`, `Datastore.AllocateSpace`, `SDN.Use` | A template gives a linked clone by default. `storage` is refused without `full=1` |
| `PUT .../{id}/resize` | `VM.Config.Disk`, `Datastore.AllocateSpace` | `disk`, `size`, `digest`. Returns a UPID. Disks only grow |
| `DELETE .../{id}` | `VM.Allocate` | Refused while running, with `protection`, with a lock. `purge=1` also removes it from backup and replication jobs |
| `PUT .../lxc/{id}/config` with `mpN` | `VM.Config.Disk`, `Datastore.AllocateSpace` | **Makes the disk before it answers**, so it can take long. A new mount point is not in the backups without `backup=1` |
| `POST .../qemu/{id}/config` | by option | Returns a UPID, or null if it ended at once |
| `POST /access/ticket` | a password | Answers `NeedTFA` with a ticket to send back as `tfa-challenge`, and `password=totp:CODE`. A wrong password waits 3 seconds and gives 401. After 8 wrong codes in a row Proxmox locks the one-time codes of that user |

**Only `root@pam`:** `devN` of a container, features other than nesting, any feature of a privileged container. `root@pam` can send all of them in the creation itself, so a container never exists without a device that was asked for.

**Changing a network card** checks `SDN.Use` on the old bridge and on the new one, even when only the address changes. A card that is written again keeps only what is sent: `hwaddr`, `firewall`, `mtu`, `rate` and the rest must go back as they were.

**A ticket cannot be revoked.** It lasts two hours on the node. Rookery can only forget it.

## Decisions of this plan

- The free ID comes from the node, not from Rookery.
- A container is created with its devices in one request, not in two as the design says. The partial failure that the design describes cannot happen.
- The password and the code travel in one request. Rookery makes both logins and keeps nothing between requests.
- `purge` is a box in the dialog, off as in Proxmox, with an explanation.
- The clone of a template asks for user name, SSH key and address only if the template has a cloud-init drive.
- Templates and ISOs are the ones that the chosen node can see, on its own storages and on shared ones such as NFS. Proxmox has no call to read them from a node, so Rookery cannot copy them from another one.
- A node can download an official template from the page of creation, as the user asked on 2026-12-28. The download belongs to the node: it goes on if the page closes, and Rookery keeps nothing about it. ISOs are still added in Proxmox.
- Removing disks and adding or removing network cards stay in Proxmox: the design lists only add and grow, and changes to a card.
- The compatible API of the tokens does not get these calls here. `VM.Allocate` and the others stay closed. Serving them needs the IDs of volumes and new guests translated both ways, so it gets its own plan after this stage.

## Review Focus

1. No answer to a creation, or Rookery stopped in the middle: the outcome is "unknown", nothing is sent twice, and the page says to look at the list. Tasks 3 and 4.
2. A wrong password or code: no secret in the log, in the error or in the database, and Rookery stops before Proxmox locks the codes of `root@pam`. Task 7.
3. The guest with that ID is deleted and made again in Proxmox while the deletion dialog is open: the new one is not deleted. Task 5.
4. A network card with options that Rookery does not show: they are all still there after a change. Task 6.
5. A token made for stage 3: all that worked still works, and each new button names the missing privilege, bridges included. Tasks 1 and 4.

## Files

```
server/src/create.rs             forms to options of Proxmox, checks, no network
server/src/guest_disks.rs        disks: sizes, free names, no network
server/src/guest_networks.rs     network cards: reading and changing, no network
server/src/root.rs               login of root@pam, attempts per node
server/src/authority.rs          certificate of an authority: reading and checks
server/src/pve/{client,types}.rs new calls
server/src/jobs.rs               creation, clone, deletion, disks, steps left
server/src/api/{create,guests,authority}.rs
web/src/create-page.ts           form for containers and VMs
web/src/create-rules.ts          checks of the form, no DOM
web/src/delete-dialog.ts
web/src/{disks-section,networks-section}.ts
web/src/password-dialog.ts       password of root@pam and one-time code
web/src/authority-section.ts     settings, and the command to paste
```

---

### Task 1: New calls, privileges and samples

**Files:** Modify `server/src/pve/{client,types,mod}.rs`, `server/tests/support/fake_pve.rs`, `scripts/{record-fixtures.pl,test-record-fixtures.sh,README.md}`, `docs/installation.md`. Create fixtures `storage-content-vztmpl`, `storage-content-iso`, `network-bridges`. Test: `server/tests/{pve_client,nodes}.rs`.

**Interfaces, Produces:**
```rust
pub struct Volume { pub id: String, pub size: u64 }                 // "local:vztmpl/debian-13.tar.zst"
pub struct Bridge { pub name: String, pub vlan_aware: bool, pub comment: String }
pub struct Official { pub name: String, pub os: String, pub section: String, pub headline: String }
pub enum Holds { Containers, Vms, Templates, Images }               // both spellings of Proxmox
impl Storage { pub fn holds(&self, what: Holds) -> bool; }
impl PveClient {
    pub async fn free_id(&self, wanted: Option<u32>) -> Result<u32, PveError>;
    pub async fn volumes(&self, node: &str, storage: &str, what: Holds) -> Result<Vec<Volume>, PveError>;
    pub async fn bridges(&self, node: &str) -> Result<Vec<Bridge>, PveError>;
    pub async fn official_templates(&self, node: &str) -> Result<Vec<Official>, PveError>;
    pub async fn download_template(&self, node: &str, storage: &str, name: &str) -> Result<String, PveError>;
    pub async fn create_guest(&self, node: &str, kind: GuestKind, options: &[(String, String)]) -> Result<String, PveError>;
    pub async fn clone_vm(&self, node: &str, template: u32, options: &[(String, String)]) -> Result<String, PveError>;
    pub async fn delete_guest(&self, node: &str, guest: GuestId, purge: bool) -> Result<String, PveError>;
    pub async fn grow_disk(&self, node: &str, guest: GuestId, disk: &str, add_gib: u32, digest: &str) -> Result<String, PveError>;
    pub async fn add_disk(&self, node: &str, guest: GuestId, name: &str, value: &str, digest: &str) -> Result<Option<String>, PveError>;
}
```

New privileges in `missing_privileges`: on `/vms` `VM.Allocate`, `VM.Clone`, `VM.Config.Disk`, `VM.Config.HWType`, `VM.Config.Cloudinit`. On `/storage` `Datastore.AllocateSpace`, `Datastore.AllocateTemplate`. On `/sdn` `SDN.Use`.

- [ ] **Step 1:** write the tests. `storage_holds_both_spellings`: `rootdir` and `ct-vol` give `Containers`, `images` and `vm-vol` give `Vms`, `backup` gives none. `volumes_and_bridges_are_read` compares with the fixtures. `creation_sends_each_option_once` compares the form that the fake received. `added_disk_can_end_at_once`: `data: null` gives `None`. `official_templates_are_read_and_downloaded`. `old_token_lists_what_it_lacks` also names the eight new ones.
- [ ] **Step 2:** `cargo test --test pve_client --test nodes`. Expected: does not compile, the methods are missing.
- [ ] **Step 3:** implement. `add_disk` waits up to 10 minutes for a container, the others 30 seconds.
- [ ] **Step 4:** the same command. Expected: PASS.
- [ ] **Step 5:** the script records the three new answers. Names of volumes become `template-1.tar.zst` and `image-1.iso`, comments of bridges are removed. Its test checks both. Guide: the new role, and the `--append` command for who upgrades.
- [ ] **Step 6:** commit `feat: calls for creating guests`.

### Task 2: From the form to the options of Proxmox

**Files:** Create `server/src/create.rs`. Modify `server/src/lib.rs`. Test: in the module.

**Interfaces, Produces:**
```rust
pub enum Address { Dhcp, Static { cidr: String, gateway: Option<String> }, None }
pub struct Net { pub bridge: String, pub vlan: Option<u16>, pub v4: Address, pub v6: Address }
pub struct NewContainer { pub vmid: u32, pub name: String, pub template: String, pub password: Secret, pub ssh_keys: String,
    pub storage: String, pub disk_gib: u32, pub cores: Option<u32>, pub memory: u32, pub swap: u32, pub net: Net,
    pub start_at_boot: bool, pub nesting: bool, pub start: bool,
    pub privileged: bool, pub devices: Vec<String>, pub features: Vec<Feature> }
pub enum Feature { Keyctl, Fuse, Mknod }
pub struct NewVm { pub vmid: u32, pub name: String, pub iso: Option<String>, pub os: String, pub storage: String, pub disk_gib: u32,
    pub cores: u32, pub memory: u32, pub bridge: String, pub vlan: Option<u16>, pub uefi: bool, pub start_at_boot: bool, pub start: bool }
pub struct NewClone { pub vmid: u32, pub name: String, pub template: u32, pub full: Option<String> /* storage */, pub grow_gib: u32,
    pub cores: Option<u32>, pub memory: Option<u32>, pub cloud: Option<Cloud>, pub start_at_boot: bool, pub start: bool }
pub struct Cloud { pub user: String, pub ssh_keys: String, pub v4: Address, pub v6: Address }
pub enum Wrong { Id, Name, Password, Keys, NoWayIn, Disk, Cores, Memory, Vlan, Address, Gateway, Device, Features, Os }
impl NewContainer { pub fn needs_root(&self) -> bool; pub fn check(&self) -> Result<(), Wrong>; pub fn options(&self) -> Vec<(String, String)>; }
impl NewVm { pub fn check(&self) -> Result<(), Wrong>; pub fn options(&self) -> Vec<(String, String)>; }
impl NewClone { pub fn check(&self) -> Result<(), Wrong>; pub fn clone_options(&self) -> Vec<(String, String)>; pub fn settings(&self) -> Vec<(String, String)>; }
```
`Secret` is a `String` whose `Debug` writes `***` and that is overwritten when dropped.

What a VM gets, as the Proxmox interface does for Linux: `ostype=l26`, `scsihw=virtio-scsi-single`, `scsi0=STORAGE:GIB,iothread=1`, `cpu=x86-64-v2-AES`, `net0=virtio,bridge=BRIDGE`, `agent=1`, `ide2=ISO,media=cdrom`, `boot=order=scsi0;ide2`. UEFI adds `bios=ovmf`, `machine=q35`, `efidisk0=STORAGE:1,efitype=4m,pre-enrolled-keys=1`. `os` is `l26` or `other`. Without an ISO the drive is left out.

- [ ] **Step 1:** write the tests. `container_options` and `vm_options` compare whole lists, one with every field and one with the fewest. `container_needs_a_way_in`: no password and no key is `NoWayIn`. `only_root_for_devices_and_features`: nesting alone does not need root, `keyctl`, a device or `privileged` do. `values_cannot_add_options`: a comma, an equals sign or a new line in a bridge, a name, an address, a storage or a device is refused. `keys_are_checked_by_line`: a private key is `Keys`. `device_is_under_dev`: `/dev/dri/renderD128` passes, `/dev/../etc` and `/etc` do not. `cloud_keys_are_encoded`: `sshkeys` is percent-encoded, with `%20` for a space. `secret_is_never_written`: `format!("{:?}")` of a `NewContainer` lacks the password.
- [ ] **Step 2:** `cargo test --lib create`. Expected: does not compile.
- [ ] **Step 3:** implement. **Step 4:** the same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: options of a new guest`.

### Task 3: Jobs that create, clone and delete

**Files:** Modify `server/src/jobs.rs`, `server/src/pve/client.rs`. Test: `server/tests/jobs.rs`.

**Interfaces, Consumes:** Tasks 1 and 2. **Produces:**
```rust
pub enum Action { /* as now */ Create, Clone, Delete, DiskAdd, DiskGrow }
pub struct Job { /* as now */ #[serde(default)] pub left: Vec<Left> }
pub enum Left { Settings(Vec<(String, String)>), Grow { disk: String, gib: u32 }, Start }   // of a clone, nothing secret
pub async fn create(state: &AppState, node_id: i64, new: New) -> Result<Job>;
pub enum New { Container(NewContainer), Vm(NewVm), Clone(NewClone) }
pub async fn delete(state: &AppState, node_id: i64, vmid: u32, identity: i64, name: &str, purge: bool) -> Result<Job>;
pub enum JobError { /* as now */ IdTaken, Running, OtherName, Replaced }
```

`accept` takes the ID, kind and name of the guest instead of a `GuestView`, so it also works for one that does not exist yet. Two creations with the same ID are refused by the rule that already forbids two actions on one guest.

After the clone, `run` does what is in `left` one at a time and writes the job before each step. If a step fails, the job is a warning that says which step failed. The VM stays, and the later steps are not done. After a restart, a step that was being sent makes the outcome "unknown".

A full clone can last longer than an hour: the present limit counts silence, not length, so it stays.

- [ ] **Step 1:** write the tests. `create_follows_its_task`. `create_without_answer_is_unknown`: one request, outcome `unknown`, reason `no_answer`. `restart_while_creating_sends_nothing`. `clone_then_settings_disk_and_start`: four requests in this order. `clone_settings_that_fail_stop_there`: warning, no start sent. `restart_between_the_steps_of_a_clone`: continues from the first one not yet sent. `delete_needs_stopped_and_name`: `running` and `other_name`, nothing sent. `delete_of_a_replaced_guest_is_refused`: the identity differs, nothing sent. `deleted_guest_leaves_the_list_at_once`. `password_is_not_in_the_job`: the row of the database lacks it.
- [ ] **Step 2:** `cargo test --test jobs`. Expected: does not compile.
- [ ] **Step 3:** implement. **Step 4:** the same command. Expected: PASS.
- [ ] **Step 5:** commit `feat: jobs that create, clone and delete guests`.

### Task 4: Create page

**Files:** Create `server/src/api/create.rs`, `web/src/{create-page,create-rules}.ts`, `web/test/create-rules.test.ts`, `web/e2e/create.spec.ts`. Modify `server/src/api/mod.rs`, `web/src/{main,guests-page,guest-actions,types}.ts`, `web/src/i18n/*`. Test: `server/tests/create.rs`.

**Produces:** `GET /api/nodes/{id}/create-options` → `{free_id, containers: [storage], vms: [storage], templates: [{id, size}], images: [{id, size}], bridges: [bridge], vm_templates: [{vmid, name, cloud_init, disk}], missing: [privilege]}`. Each part is read by itself: one that fails is empty and its reason is in `problems`. `POST /api/nodes/{id}/guests` takes `{type: "container"|"vm"|"clone", ...}` and answers 202 with the job. `GET /api/nodes/{id}/official-templates` gives the list. `POST` on it with `{storage, name}` answers `{upid}`, and `GET /api/nodes/{id}/task-state?upid=` says how it goes.

The page is `#/new`, from a button on the list of guests. First the server, among those that are on. Then container, VM from an ISO, or VM from a template. The fields come in the order of the design, the rare ones under "Advanced". Swap, VLAN, IPv6 and nesting are there. Nesting is on by default for containers, as in Proxmox. A storage shows its free space. When the job is accepted the page goes to the page of the guest, which shows the steps until it exists.

- [ ] **Step 1:** write the server tests. `options_come_from_the_node`. `one_broken_storage_does_not_hide_the_others`. `wrong_values_name_the_field`: 400 with `field`. `taken_id_is_refused`: 409 `id_taken`. `node_off_is_refused`. `creation_answers_with_the_job`.
- [ ] **Step 2:** write the unit tests of the form: free ID, address with its gateway in the same network, disk larger than the free space is a warning and not an error.
- [ ] **Step 3:** run both. Expected: FAIL.
- [ ] **Step 4:** implement server and page.
- [ ] **Step 5:** write the browser tests: a container from start to end, a VM from an ISO, a clone with cloud-init, a template without cloud-init shows no such fields, a template is downloaded and then chosen, no ISO on the node says to add one in Proxmox, a missing `SDN.Use` says so instead of "no bridge", 360 px.
- [ ] **Step 6:** `cargo test --test create`, `npm test`, `npx playwright test create`. Expected: PASS.
- [ ] **Step 7:** commit `feat: create containers and VMs`.

### Task 5: Delete a guest

**Files:** Create `web/src/delete-dialog.ts`, `web/e2e/delete.spec.ts`. Modify `server/src/api/{guests,mod}.rs`, `web/src/guest-page.ts`, `web/src/i18n/*`. Test: `server/tests/guests.rs`.

**Produces:** `DELETE /api/nodes/{id}/guests/{vmid}` with `{name, identity, purge}` → 202 with the job. The guest in the list carries its `identity`.

Before sending, the server reads the configuration on the node and compares the identity as `Guests::confirm` does, so a guest replaced a moment ago is not deleted. The dialog lists disks and snapshots that go away. A template says that linked clones stop it from being deleted. The button is off until the name matches, and is not on the row of the list: only on the page of the guest.

- [ ] **Step 1:** write the tests. `deletion_checks_with_the_node`: same name, another creation time, answers 409 `guest_replaced` and sends nothing. `deletion_forgets_links_and_choices`: a new guest with that ID starts from zero. `deletion_ends_the_permissions_of_tokens`. `protected_guest_shows_the_words_of_proxmox`.
- [ ] **Step 2:** `cargo test --test guests`. Expected: FAIL.
- [ ] **Step 3:** implement server and dialog. Browser tests: the button is off while running, wrong name, right name, after the end the page goes to the list and says it.
- [ ] **Step 4:** `cargo test --test guests`, `npx playwright test delete`. Expected: PASS.
- [ ] **Step 5:** commit `feat: delete a guest`.

### Task 6: Disks and networks of a guest

**Files:** Create `server/src/{guest_disks,guest_networks}.rs`, `web/src/{disks-section,networks-section}.ts`, `web/e2e/hardware.spec.ts`. Modify `server/src/api/{guests,mod}.rs`, `web/src/{guest-form,guest-page}.ts`, `web/src/i18n/*`. Test: in the modules, `server/tests/guests.rs`.

**Interfaces, Produces:**
```rust
pub struct DiskView { pub name: String, pub storage: String, pub gib: Option<f64>, pub mount: Option<String>, pub can_grow: bool }
pub fn free_name(kind: GuestKind, config: &GuestConfig, taken: &[String]) -> Option<String>;     // mp0, scsi1
pub fn new_disk(kind: GuestKind, storage: &str, gib: u32, mount: Option<&str>, backup: bool) -> Result<String, Wrong>;
pub struct Card { pub name: String, pub mac: String, pub bridge: String, pub vlan: Option<u16>, pub v4: Option<Address>, pub v6: Option<Address> }
pub fn cards(kind: GuestKind, config: &GuestConfig) -> Vec<Card>;
pub fn change(kind: GuestKind, old: &str, card: &Card) -> Result<String, Wrong>;                  // keeps what it does not know
```
`POST /api/nodes/{id}/guests/{vmid}/disks` `{storage, gib, mount?, backup, digest}`, `POST .../disks/{name}/grow` `{gib, digest}`, both 202 with a job. `PUT .../networks/{name}` with the card and `digest` answers with the configuration, as the settings do.

The new disk name also looks at the pending options, or a disk that waits for a restart would be replaced. A mount point is an absolute path without `..`. "In the backups" starts as in Proxmox: off for a mount point of a container, on for a disk of a VM. For VMs the page says that the system inside must use the new space.

- [ ] **Step 1:** write the module tests. `card_keeps_unknown_options` for both kinds: only the bridge changes in the text. `card_without_vlan_loses_the_tag`. `free_name_counts_pending_and_unused`. `disk_sizes_are_read`: `8G`, `512M`, `1T`. `cdrom_and_cloud_init_do_not_grow`. `mount_stays_inside`: `/`, `a`, `/a/../b` and `/a,ro=1` are refused.
- [ ] **Step 2:** write the server tests: `disk_grows`, `changed_elsewhere_is_refused` with 409 `config_changed`, `container_disk_waits_for_its_answer`, `network_after_restart_is_said`.
- [ ] **Step 3:** run them. Expected: FAIL. **Step 4:** implement server and sections.
- [ ] **Step 5:** browser tests: grow, add to a container with a mount point, change of VLAN, a card that waits for a restart, no privilege.
- [ ] **Step 6:** `cargo test`, `npx playwright test hardware`. Expected: PASS.
- [ ] **Step 7:** commit `feat: disks and networks of a guest`.

### Task 7: Privileged containers and devices

**Files:** Create `server/src/root.rs`, `web/src/password-dialog.ts`, `web/e2e/privileged.spec.ts`. Modify `server/src/{state,lib}.rs`, `server/src/pve/client.rs`, `server/src/api/{create,guests,mod}.rs`, `server/tests/support/fake_pve.rs`, `web/src/{create-page,guest-page}.ts`, `web/src/i18n/*`. Test: `server/tests/root.rs`.

**Interfaces, Produces:**
```rust
pub struct Proof { pub password: Secret, pub code: Option<Secret> }
pub enum RootError { WrongPassword, CodeNeeded, WrongCode, OnlyHardwareKeys, Wait(u64), Pve(PveError) }
pub struct Roots { /* attempts per node */ }
impl Roots { pub async fn enter(&self, state: &AppState, node_id: i64, proof: Proof) -> Result<PveClient, RootError>; }
```
The client sends `Cookie: PVEAuthCookie=…` and `CSRFPreventionToken`, over the connection with the saved fingerprint. It is dropped when the request has its answer. The task is then followed with the token of the node.

`POST /api/nodes/{id}/guests` takes `proof` when `needs_root()`: without it 403 `password_needed`, with a needed code 403 `code_needed`. `PUT .../guests/{vmid}/devices` `{devices, features, digest, proof}` changes an existing container.

After 3 failures on a node, passwords and codes together, the wait is 30 seconds and doubles up to 15 minutes. A right login clears it. The check comes before the call to Proxmox, so its limit of 8 codes is never reached by one series here.

The dialog shows the summary, the risk in one sentence, the name of the server, then the password. The code field appears only when it is needed, and the password stays in the form until then. Both fields are emptied when the dialog closes.

- [ ] **Step 1:** write the tests. `privileged_uses_the_ticket_once`: login, creation with cookie and CSRF token, nothing else with them. `second_factor`: the form of both logins. `only_hardware_keys_is_said`. `wrong_password_then_wait`: the fourth try does not reach the node. `attempts_are_per_node`. `nothing_secret_is_kept`: after a success and after each error, the log, the answers and the bytes of the database lack password, code and ticket. `devices_go_in_the_creation`. `token_is_used_without_a_need`: an unprivileged container with nesting makes no login. `changed_certificate_gets_no_password`: the fingerprint differs, the password is not sent.
- [ ] **Step 2:** `cargo test --test root`. Expected: does not compile.
- [ ] **Step 3:** implement server and dialog. **Step 4:** the same command. Expected: PASS.
- [ ] **Step 5:** browser tests: privileged from start to end, code asked, wrong password, devices on an existing container that apply after a restart, fields empty when the dialog opens again.
- [ ] **Step 6:** commit `feat: privileged containers and devices`.

### Task 8: Certificate of a private authority

**Files:** Create `server/src/authority.rs`, `server/src/api/authority.rs`, `web/src/authority-section.ts`, `web/e2e/authority.spec.ts`. Modify `server/Cargo.toml`, `server/src/{settings,lib}.rs`, `server/src/api/mod.rs`, `web/src/{settings-page,create-page,guest-page}.ts`, `web/src/i18n/*`, `THIRD-PARTY-NOTICES.md`. Test: in the module, `server/tests/authority.rs`.

**Interfaces, Produces:**
```rust
pub struct Authority { pub pem: String, pub name: String, pub expires: i64, pub fingerprint: String }
pub enum AuthorityError { PrivateKey, NotOne, NotAuthority, Expired }
pub fn read(text: &str, now: i64) -> Result<Authority, AuthorityError>;
```
`GET`, `PUT` and `DELETE /api/settings/authority`. The certificate is written again from its bytes, so nothing else that was pasted is kept.

The option in the creation form only makes the page of the new container show the command. The command depends on `ostype`: Debian, Ubuntu, Devuan and Alpine use `/usr/local/share/ca-certificates/rookery-authority.crt` and `update-ca-certificates`. Fedora and CentOS use `/etc/pki/ca-trust/source/anchors/` and `update-ca-trust`. For the others the page shows the certificate and says that the command is unknown. The same section is on the page of every container.

- [ ] **Step 1:** write the tests with certificates made by `rcgen`: a right one, a server certificate is `NotAuthority`, a private key in the text is `PrivateKey` and is in no log, two certificates are `NotOne`, an expired one. `command_by_system` compares the whole text, in `web/test`.
- [ ] **Step 2:** `cargo test authority`. Expected: does not compile.
- [ ] **Step 3:** implement. **Step 4:** the same command, `npm test`, `npx playwright test authority`. Expected: PASS.
- [ ] **Step 5:** `python3 scripts/third-party-notices.py`, commit `feat: certificate of a private authority`.

### Task 9: Guide, memory and package

**Files:** Modify `docs/installation.md`, `README.md`, `scripts/README.md`, `server/Cargo.toml`, `web/package.json`. Create `docs/guests.md`.

- [ ] **Step 1:** guide: what each new privilege is for and the command that upgrades the role, creating, deleting, what asks for the password of `root@pam` and what Rookery does with it, the certificate. README: what works now.
- [ ] **Step 2:** measure the memory with two fake nodes of 50 guests each and two open pages, while ten containers are created. Expected: under 64 MB.
- [ ] **Step 3:** every check in Global Constraints, the notices, the tests of the scripts and of the package. Expected: PASS. Version 0.3.0.
- [ ] **Step 4:** commit `docs: guide for creating guests`.
- [ ] **Step 5, maintainer:** on a real node, only with guests made for the trial:
  - [ ] role upgraded with the command, no missing privilege on the card
  - [ ] a container from a template, with a login through its console
  - [ ] a VM from an ISO, and a clone with cloud-init
  - [ ] a disk grown and one added, a VLAN changed
  - [ ] a privileged container, with the second factor if the node uses it
  - [ ] each of them deleted, and the storage is free again
  - [ ] the new samples recorded with the script

---

## Left for later

Creation and deletion through the compatible API, in its own plan. Removing disks, adding and removing network cards, adding ISOs and guided Windows VMs stay in Proxmox. Updates and the agent are in stage 5.
