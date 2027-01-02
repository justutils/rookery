export type Mode = "always" | "on_demand";

export interface PveNode {
  id: number;
  name: string;
  host: string;
  port: number;
  pve_node: string;
  fingerprint: string;
  token_id: string;
  mode: Mode;
  mac: string | null;
  broadcast: string | null;
  hosts_panel: boolean;
  /** The first digits of the IDs of its guests in the API. */
  api_prefix: number;
  /** Null when it is the one of Proxmox. */
  api_name: string | null;
  group: string | null;
}

export interface ApiPrivilege {
  name: string;
  open: boolean;
}

export interface ApiGrant {
  /** Null for every node. */
  node_id: number | null;
  vmid: number | null;
  privileges: string[];
  /** Its guest is no longer there. */
  ended: boolean;
}

export interface ApiToken {
  id: number;
  name: string;
  created_at: number;
  expires_at: number | null;
  last_used: number | null;
  grants: ApiGrant[];
}

export interface ApiAction {
  time: number;
  token: string;
  method: string;
  call: string;
  node: string;
  node_id: number | null;
  vmid: number | null;
  guest: string;
  options: string[];
  status: number;
  message: string;
  upid: string | null;
}

export type View =
  | { state: "online"; warning: "still_running" | null }
  | { state: "checking" | "off" | "stopped_by_user" | "starting" | "stopping" | "rebooting" }
  | { state: "error"; reason: "unreachable" | "start_timeout" | "reboot_timeout" }
  | {
      state: "error";
      reason: "problem";
      problem: "unauthorized" | "forbidden" | "fingerprint_changed" | "other";
      message?: string;
    };

export interface NodeView {
  node: PveNode;
  view: View;
  last_seen: number | null;
  uptime: number | null;
  pve_version: string | null;
  missing_privileges: MissingPrivilege[];
}

export interface MissingPrivilege {
  path: string;
  privilege: string;
}

export interface Storage {
  name: string;
  kind: string;
  shared: boolean;
  used: number;
  total: number;
}

export interface GuestStatus extends Guest {
  running: boolean;
  /** It is in the RAM and does nothing. Only a VM can be. */
  paused: boolean;
  template: boolean;
  uptime: number;
  /** From 0 to 1, over its cores. */
  cpu: number;
  cores: number;
  memory_used: number;
  memory_total: number;
  tags: string[];
  /** What Proxmox is doing to it, for example "backup". */
  lock: string | null;
}

export type GuestState = "running" | "stopped" | "stopped_by_user" | "alarm" | "unknown";
export type Label = "dns" | "dhcp";

export interface Link {
  name: string;
  address: string;
}

export interface Network {
  name: string;
  mac: string | null;
  addresses: Address[];
  /** It exists only inside the guest, such as the bridge of Docker. */
  inside: boolean;
}

export interface Address {
  ip: string;
  /** It is written in the configuration. */
  fixed: boolean;
  /** When the guest last had it. Null if nobody saw it yet. */
  seen: number | null;
}

export interface GuestView {
  status: GuestStatus;
  /** Tells it from others with its ID. Empty while the server is not sure. */
  identity: string;
  state: GuestState;
  mode: Mode;
  /** What counts: what the user chose, and what the agent found for the rest. */
  labels: Label[];
  chosen: Partial<Record<Label, boolean>>;
  found: Label[];
  /** Its system is, or can be, one that the agent knows. */
  can_have_agent: boolean;
  links: Link[];
  networks: Network[];
  /** Why no address is known. */
  address_problem: "no_agent" | "agent_silent" | "missing_privilege" | "never_seen" | null;
}

export type GuestAction = "start" | "shutdown" | "stop" | "reboot" | "reset" | "pause" | "resume" | "hibernate";

/** Something that Rookery asked Proxmox to do to a guest. */
export interface Job {
  id: number;
  node_id: number;
  vmid: number;
  kind: "vm" | "container";
  guest_name: string;
  action: GuestAction | "snapshot_create" | "snapshot_rollback" | "snapshot_delete"
    | "create" | "clone" | "delete" | "disk_add" | "disk_grow" | "update";
  /** The name of a snapshot, of a disk or of what is updated. Empty for the rest. */
  detail: string;
  step: "waiting_for_node" | "waiting_for_agent" | "sending" | "running" | "done";
  upid: string | null;
  started: number;
  ended: number | null;
  outcome: "ok" | "warning" | "failed" | "unknown" | null;
  /** Why it ended, when Proxmox did not say it. */
  reason: "node_timeout" | "interrupted" | "no_answer" | "task_forgotten" | "guest_gone" | "node_off" | "node_lost"
    | "settings_left" | "disk_left" | "start_left" | "snapshot_failed" | "agent_silent" | "agent_lost" | "withdrawn" | "guest_stopped" | "update_interrupted"
    | "not_verified" | "service_missing" | "not_allowed" | "files_kept" | null;
  message: string;
  update: {
    source: string;
    snapshot: string | null;
    /** When the agent took it. */
    given_at: number | null;
    /** How many times the agent wrote. */
    parts: number;
    kept: string[];
  } | null;
}

export interface GuestSettings {
  name: string;
  /** Null when a container can use all of them. */
  cores: number | null;
  /** In MiB. */
  memory: number;
  /** In MiB. Only containers have it. */
  swap: number | null;
  start_at_boot: boolean;
  notes: string;
  tags: string[];
}

export interface Configuration {
  digest: string;
  settings: GuestSettings;
  /** The options that wait for a restart, as Proxmox calls them. */
  pending: string[];
  sockets: number | null;
  disks: DiskView[];
  networks: Card[];
  /** The kind of system, for example `debian`. */
  system: string | null;
  /** Only for containers. */
  hardware: Hardware | null;
}

/** The public certificate of an authority of the user. */
export interface Authority {
  pem: string;
  name: string;
  expires: number;
  fingerprint: string;
}

export type Feature = "keyctl" | "fuse" | "mknod";

/** What only root@pam can change. */
export interface Hardware {
  privileged: boolean;
  devices: string[];
  features: Feature[];
}

export interface DiskView {
  name: string;
  /** Empty when it is not on a storage. */
  storage: string;
  gib: number | null;
  mount: string | null;
  can_grow: boolean;
  /** As Proxmox writes it. */
  value: string;
}

export interface Card {
  name: string;
  mac: string;
  bridge: string;
  vlan: number | null;
  /** Missing for a VM: the system inside has its addresses. */
  v4: NewAddress | null;
  v6: NewAddress | null;
}

export type NewAddress =
  | { type: "none" | "dhcp" | "auto" }
  | { type: "static"; address: string; gateway: string | null };

/** What a server offers for a new guest. */
export interface CreateOptions {
  free_id: number | null;
  containers: Storage[];
  vms: Storage[];
  templates: Volume[];
  images: Volume[];
  template_storages: Storage[];
  bridges: { name: string; vlan_aware: boolean; comment: string }[];
  vm_templates: VmTemplate[];
  problems: string[];
}

export interface Volume {
  id: string;
  size: number;
}

export interface VmTemplate {
  vmid: number;
  name: string;
  cloud_init: boolean;
  disk: { name: string; size: string } | null;
}

/** A template that Proxmox offers for download. */
export interface OfficialTemplate {
  name: string;
  os: string;
  section: string;
  headline: string;
}

export type NewGuest = { type: "container" | "vm" | "clone"; vmid: number } & Record<string, unknown>;

export interface Snapshot {
  name: string;
  description: string;
  time: number | null;
  parent: string | null;
  /** It also holds the RAM of a running VM. */
  memory: boolean;
}

export interface Settings {
  /** What to do when a guest is started and its server is off. */
  node_off: "ask" | "automatic" | "never";
}

export interface NodeGuests {
  node_id: number;
  /** Null if the list was never read. */
  at: number | null;
  guests: GuestView[];
}

/** The last values of a node. What is null was never read. */
export interface Readings {
  at: number;
  /** From 0 to 1, over all the cores. */
  cpu: number;
  cores: number;
  memory_used: number;
  memory_total: number;
  root_used: number;
  root_total: number;
  slow: {
    storages_at: number | null;
    net_at: number | null;
    storages: Storage[] | null;
    net_in: number | null;
    net_out: number | null;
  } | null;
}

export interface UpdateSummary {
  node_id: number;
  read_at: number;
  checked_at: number | null;
  /** The node lists its updates only to root. */
  list_needs_root: boolean;
  /** When root last read such a list. Without it, what waits is unknown. */
  listed_at: number | null;
  count: number;
  waiting_kernel: string | null;
  check: { state: "running" } | { state: "failed"; message: string } | null;
  upgrade: Upgrade | null;
}

export interface Upgrade {
  started: number;
  /** The node keeps it without Rookery. */
  kept: boolean;
  /** Null while it runs. */
  outcome: Outcome | null;
}

export type Outcome =
  | { result: "up_to_date" | "lists_too_old" | "finished" | "interrupted" | "unknown" }
  | { result: "remaining"; count: number };

/** What the changelog of a source says about some packages. */
export interface Changes {
  source: string | null;
  packages: Changed[];
  entries: { version: string; date: string | null; urgency: string | null; text: string }[];
  error: string | null;
  cut: boolean;
}

export interface Changed {
  name: string;
  action: string;
  old: string | null;
  new: string | null;
}

/** One run of apt on a node. */
export interface Transaction {
  start: number;
  index: number;
  end: number | null;
  running: boolean;
  error: string | null;
  command: string | null;
  packages: Changed[];
}

export interface Package {
  name: string;
  title: string;
  /** Null when the update brings in a new package. */
  old: string | null;
  new: string;
  origin: string;
}

export interface NodeUpdates extends Omit<UpdateSummary, "count" | "check" | "upgrade"> {
  packages: Package[];
}

/** What the pages always know about the agent of a guest. */
export interface GuestUpdates {
  node_id: number;
  vmid: number;
  /** The guest runs, and its agent does not call. */
  silent: boolean;
  /** Another machine uses its key. */
  copy: boolean;
  outdated: boolean;
  checking: boolean;
  checked_at: number | null;
  /** The guest lets Rookery install updates. */
  updates_allowed: boolean;
  reboot: boolean;
  count: number;
  security: number;
  sources: GuestSource[];
}

export interface GuestSource {
  name: string;
  title: string;
  can_update: boolean;
  count: number;
  security: number;
  by_hand: number;
  error: string | null;
}

export interface GuestItem {
  name: string;
  old: string | null;
  new: string;
  security: boolean;
  by_hand: boolean;
}

export interface GuestReport {
  sources: { name: string; title: string; can_update: boolean; items: GuestItem[]; more: number; error: string | null }[];
}

export interface Task {
  upid: string;
  kind: string;
  target: string;
  user: string;
  started: number;
  ended: number | null;
  outcome: "running" | "ok" | "warning" | "failed";
  message: string;
}

export interface LogEntry {
  time: number | null;
  source: string;
  message: string;
  level: Level | null;
}

export interface Log {
  /** False on servers whose Proxmox cannot filter by level. */
  levels: boolean;
  entries: LogEntry[];
}

export type Metric = "cpu" | "memory";
export type Kind = "server" | "guests" | "busiest" | "links" | "updates" | "tasks" | "log";
/** How a server is drawn. With `auto` the width decides. */
export type Style = "auto" | "lines" | "rings";
export type Part = "cpu" | "memory" | "network" | "disks" | "guests" | "updates" | "version";
export const PARTS: Part[] = ["cpu", "memory", "network", "disks", "guests", "updates", "version"];
export type Range = "hour" | "day" | "week" | "month" | "year";
export type Level = "error" | "warning" | "info";
export const LEVELS: Level[] = ["error", "warning", "info"];

export interface Widget {
  id: string;
  kind: Kind;
  /** Empty when the page names it. */
  title: string;
  /** Null for all the servers. */
  node: number | null;
  /** Only the servers of this group. Never together with `node`. */
  group: string | null;
  range: Range;
  level: Level;
  style: Style;
  /** What the widget of the busiest compares. */
  metric: Metric;
  /** What the widget of a server leaves out. */
  hidden: Part[];
  x: number;
  y: number;
  w: number;
  h: number;
}

/** The filters of a page, saved with a name. */
export interface SavedView {
  id: number;
  name: string;
  page: "guests" | "logs";
  query: string;
}

export interface Dashboard {
  revision: number;
  /** Null until someone edits it. */
  widgets: Widget[] | null;
}

export interface Session {
  configured: boolean;
  authenticated: boolean;
  csrf?: string;
}

export interface Guest {
  vmid: number;
  name: string;
  kind: "vm" | "container";
}

export interface ShutdownPreview {
  running: (Guest & { labels: Label[] })[] | null;
  hosts_panel: boolean;
}

export interface SavedNode {
  node: PveNode;
  missing_privileges: MissingPrivilege[];
}
