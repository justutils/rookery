import type { Key } from "./i18n/en.ts";
import { moment, t } from "./i18n.ts";
import { isIn, type Scope } from "./node-scope.ts";
import type { Tone } from "./status.ts";
import type { Address, GuestState, GuestStatus, GuestView, NodeView } from "./types.ts";

export interface Row {
  node: NodeView;
  guest: GuestView;
}

export interface Filter extends Scope {
  kind: "vm" | "container" | null;
  state: GuestState | null;
  /** Running, or anything else. */
  on: boolean | null;
  tag: string | null;
  text: string;
}

export const STATES: GuestState[] = ["running", "stopped", "stopped_by_user", "alarm", "unknown"];

/** The addresses are read every five minutes. After some misses they are not the present ones. */
const OLD_SECONDS = 900;

export function matches({ node, guest }: Row, filter: Filter): boolean {
  const { status } = guest;
  const text = filter.text.trim().toLowerCase();
  const words = [
    status.name,
    String(status.vmid),
    ...status.tags,
    ...guest.networks.flatMap((card) => [card.mac ?? "", ...card.addresses.map(({ ip }) => ip)]),
  ];
  return (
    isIn(node.node, filter) &&
    (filter.kind === null || status.kind === filter.kind) &&
    (filter.state === null || guest.state === filter.state) &&
    (filter.on === null || (guest.state === "running") === filter.on) &&
    (filter.tag === null || status.tags.includes(filter.tag)) &&
    // A MAC address can come with dashes.
    words.some((word) => word.toLowerCase().includes(text) || word.toLowerCase() === text.replaceAll("-", ":"))
  );
}

/** The filter written in the address of the page. */
export function filterOf(query: string): Filter {
  const values = new URLSearchParams(query);
  const node = Number(values.get("node") ?? Number.NaN);
  const kind = values.get("kind");
  const state = values.get("state") as GuestState;
  return {
    node: Number.isInteger(node) ? node : null,
    group: Number.isInteger(node) ? null : values.get("group") || null,
    kind: kind === "vm" || kind === "container" ? kind : null,
    state: STATES.includes(state) ? state : null,
    on: { true: true, false: false }[values.get("on") ?? ""] ?? null,
    tag: values.get("tag") || null,
    text: values.get("text") ?? "",
  };
}

export function textOf(filter: Filter): string {
  const values = new URLSearchParams();
  for (const [name, value] of Object.entries(filter)) {
    if (value !== null && value !== "") values.set(name, String(value));
  }
  return values.toString();
}

/** Alarms first. The servers keep their order. */
export function sorted(rows: Row[]): Row[] {
  const alarm = ({ guest }: Row) => (guest.state === "alarm" ? 0 : 1);
  const order = [...new Set(rows.map(({ node }) => node.node.id))];
  const place = ({ node }: Row) => order.indexOf(node.node.id);
  return [...rows].sort(
    (a, b) => alarm(a) - alarm(b) || place(a) - place(b) || a.guest.status.vmid - b.guest.status.vmid,
  );
}

/** The rows of each server together, in the order of its first one: a server with an alarm comes first. */
export function grouped(rows: Row[]): Row[][] {
  const groups = new Map<number, Row[]>();
  for (const row of rows) groups.set(row.node.node.id, [...(groups.get(row.node.node.id) ?? []), row]);
  return [...groups.values()];
}

/** Its RAM is on the disk, and a start takes it up again. */
export const isHibernated = ({ kind, running, lock }: GuestStatus) => kind === "vm" && !running && lock === "suspended";

export function describeGuest({ status, state }: GuestView): { label: Key; tone: Tone } {
  if (status.template) return { label: "guest.template", tone: "off" };
  if (state === "running" && status.paused) return { label: "guest.paused", tone: "off" };
  if (state.startsWith("stopped") && isHibernated(status)) return { label: "guest.hibernated", tone: "off" };
  switch (state) {
    case "running":
      return { label: "guests.running", tone: "ok" };
    case "alarm":
      return { label: "guest.alarm", tone: "error" };
    case "stopped_by_user":
      return { label: "state.stopped_by_user", tone: "off" };
    case "unknown":
      return { label: status.running ? "guest.was_running" : "guest.was_stopped", tone: "off" };
    default:
      return { label: "guests.stopped", tone: "off" };
  }
}

/** "fixed", or "variable, last seen 22:14" when nobody sees it now. */
export function addressNote(guest: GuestView, address: Address, now = Date.now() / 1000): string {
  if (address.fixed) return t("guest.fixed");
  const present = guest.state === "running" && address.seen !== null && now - address.seen < OLD_SECONDS;
  if (present || address.seen === null) return t("guest.variable");
  return t("guest.variable_seen", { moment: moment(address.seen) });
}
