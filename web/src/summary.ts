import type { IconName } from "./icons.ts";
import { counted, percent, t } from "./i18n.ts";
import type { Store } from "./store.ts";
import type { Tone } from "./status.ts";
import type { Readings } from "./types.ts";

const ALMOST_FULL = 0.9;

export interface Disk {
  /** Null for the disk of the system. */
  name: string | null;
  used: number;
  total: number;
  /** From 0 to 1. */
  share: number;
  full: boolean;
}

/** The disk of the system and the storages. A storage of its same size is on that disk already. */
export function disksOf(readings: Readings | undefined): Disk[] {
  if (!readings) return [];
  const { root_used: used, root_total: total, slow } = readings;
  const storages = slow?.storages ?? [];
  const own = storages.some((storage) => storage.total === total) ? [] : [{ name: null, used, total }];
  return [...own, ...storages].map(({ name, used, total }) => {
    const share = total > 0 ? Math.min(used / total, 1) : 0;
    return { name, used, total, share, full: share >= ALMOST_FULL };
  });
}

export interface Fact {
  text: string;
  href: string;
  icon: IconName;
  tone: Tone | "attention";
}

/** What matters of all the nodes together. What is not known is left out. */
export function summaryOf({ nodes, guests, readings, updates, guestUpdates }: Pick<Store, "nodes" | "guests" | "readings" | "updates" | "guestUpdates">): Fact[] {
  const all = nodes ?? [];
  const on = all.filter(({ view }) => view.state === "online").length;
  const tone = all.some(({ view }) => view.state === "error") ? "error" : on > 0 ? "ok" : "off";
  const facts: Fact[] = [
    { text: t(all.length === 1 ? "summary.nodes.one" : "summary.nodes.other", { on, all: all.length }), href: "#/nodes", icon: "node", tone },
  ];
  const known = all.map(({ node }) => guests.get(node.id)).filter((one) => one !== undefined && one.at !== null);
  const own = known.flatMap((one) => one!.guests).filter(({ status }) => !status.template);
  if (known.length > 0) {
    const running = own.filter(({ state }) => state === "running").length;
    facts.push({ text: t("summary.guests", { on: running, all: own.length }), href: "#/guests", icon: "container", tone: "off" });
  }
  const alarms = own.filter(({ state }) => state === "alarm").length;
  if (alarms > 0) facts.push({ text: counted("alarm", alarms), href: "#/guests?state=alarm", icon: "problem", tone: "error" });
  for (const { node } of all) {
    for (const disk of disksOf(readings.get(node.id)).filter(({ full }) => full)) {
      const text = t("summary.disk", { disk: disk.name ?? t("disk.system"), node: node.name, share: percent(disk.share) });
      facts.push({ text, href: "#/nodes", icon: "disk", tone: "error" });
    }
  }
  const waiting = [...updates, ...guestUpdates].filter(({ node_id }) => all.some(({ node }) => node.id === node_id)).reduce((sum, { count }) => sum + count, 0);
  if (waiting > 0) facts.push({ text: t("summary.updates", { count: counted("package", waiting) }), href: "#/updates", icon: "updates", tone: "attention" });
  return facts;
}
