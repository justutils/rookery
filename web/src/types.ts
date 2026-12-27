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
    guests_at: number | null;
    net_at: number | null;
    storages: Storage[] | null;
    guests: GuestStatus[] | null;
    net_in: number | null;
    net_out: number | null;
  } | null;
}

export interface UpdateSummary {
  node_id: number;
  read_at: number;
  checked_at: number | null;
  count: number;
  waiting_kernel: string | null;
}

export interface Package {
  name: string;
  title: string;
  /** Null when the update brings in a new package. */
  old: string | null;
  new: string;
  origin: string;
}

export interface NodeUpdates extends Omit<UpdateSummary, "count"> {
  packages: Package[];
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

export type Kind = "status" | "cpu" | "memory" | "disk" | "network" | "guests" | "updates" | "tasks" | "log";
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
  total: boolean;
  range: Range;
  level: Level;
  x: number;
  y: number;
  w: number;
  h: number;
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
  running: Guest[] | null;
  hosts_panel: boolean;
}

export interface SavedNode {
  node: PveNode;
  missing_privileges: MissingPrivilege[];
}
