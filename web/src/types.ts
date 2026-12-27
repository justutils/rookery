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
  missing_privileges: { path: string; privilege: string }[];
}
