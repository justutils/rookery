import { memoryShare } from "./guest-row.ts";
import type { Row } from "./guest-state.ts";
import type { GuestStatus, Metric } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

const MOST = 10;

/** From 0 to 1. */
export const useOf = (status: GuestStatus, metric: Metric) => (metric === "cpu" ? status.cpu : memoryShare(status));

/** The guests that use the most now. What a node that is off said last is not now. */
export function busiest(rows: Row[], metric: Metric): Row[] {
  const live = rows.filter(({ node, guest: { status } }) => isOn(node) && status.running && !status.template);
  const sorted = live.sort((one, other) => {
    const [a, b] = [one.guest.status, other.guest.status];
    return useOf(b, metric) - useOf(a, metric) || a.name.localeCompare(b.name) || one.node.node.id - other.node.node.id || a.vmid - b.vmid;
  });
  return sorted.slice(0, MOST);
}
