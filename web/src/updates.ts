/** Rules about updates. No DOM here. */

import { counted, t } from "./i18n.ts";
import type { GuestUpdates, Outcome, Package, Transaction, UpdateSummary } from "./types.ts";

const OLD_SECONDS = 48 * 3600;
/** The first version of Proxmox that tells its history and the changes of the packages. */
const HISTORY = [9, 2, 31];

/** The nodes and the guests that have something to update. */
export function waiting(nodes: UpdateSummary[], guests: GuestUpdates[]): number {
  return [...nodes, ...guests].filter(({ count }) => count > 0).length;
}

/** Proxmox looks for updates every day. After two, something is wrong. */
export function checkIsOld(checkedAt: number, now = Date.now() / 1000): boolean {
  return now - checkedAt > OLD_SECONDS;
}

/** An empty list that nobody could read is not "no updates". */
export function isUnknown({ list_needs_root, listed_at }: Pick<UpdateSummary, "list_needs_root" | "listed_at">): boolean {
  return list_needs_root && listed_at === null;
}

/** How many packages wait, in words. */
export function countText(updates: Pick<UpdateSummary, "count" | "list_needs_root" | "listed_at">): string {
  if (isUnknown(updates)) return t("updates.count_unknown");
  return updates.count > 0 ? counted("package", updates.count) : t("updates.none");
}

export function isInstalling({ upgrade }: Pick<UpdateSummary, "upgrade">): boolean {
  return upgrade !== null && upgrade.outcome === null;
}

/** What the node is doing with its packages now. */
export function workText(updates: Pick<UpdateSummary, "check" | "upgrade">): string | null {
  if (isInstalling(updates)) return t("upgrade.running");
  return updates.check?.state === "running" ? t("updates.checking") : null;
}

export function hasHistory(version: string | null): boolean {
  const parts = (version ?? "").split(/[.~-]/).map(Number);
  for (const [i, wanted] of HISTORY.entries()) {
    const part = parts[i] || 0;
    if (part !== wanted) return part > wanted;
  }
  return true;
}

/** A kernel comes as a new package, and runs only after a reboot. */
export function bringsKernel(packages: Package[]): boolean {
  return packages.some(({ name, old }) => old === null && /^(proxmox|pve)-kernel-\d/.test(name));
}

export function outcomeText(outcome: Outcome): string {
  if (outcome.result !== "remaining") return t(`upgrade.${outcome.result}`);
  return t("upgrade.remaining", { count: counted("package", outcome.count) });
}

export function runState({ end, error, running }: Transaction): "running" | "failed" | "interrupted" | "done" {
  if (running) return "running";
  if (error !== null) return "failed";
  return end === null ? "interrupted" : "done";
}
