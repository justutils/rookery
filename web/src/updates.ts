/** Rules about updates. No DOM here. */

import type { UpdateSummary } from "./types.ts";

const OLD_SECONDS = 48 * 3600;

export function serversWithUpdates(updates: UpdateSummary[]): number {
  return updates.filter((node) => node.count > 0).length;
}

/** Proxmox looks for updates every day. After two, something is wrong. */
export function checkIsOld(checkedAt: number, now = Date.now() / 1000): boolean {
  return now - checkedAt > OLD_SECONDS;
}
