import { h } from "../dom.ts";
import { moment, t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { UpdateSummary, Widget } from "../types.ts";
import { checkIsOld, countText, isUnknown, workText } from "../updates.ts";
import { groups } from "./groups.ts";
import { seeAll } from "./guests.ts";
import type { WidgetView } from "./scope.ts";

export function updatesWidget(widget: Widget, store: Store): WidgetView {
  const view = groups(widget, store, (view) => {
    const found = store.updates.find((updates) => updates.node_id === view.node.id);
    const waiting = store.guestUpdates.filter((one) => one.node_id === view.node.id && one.count > 0).length;
    const guests = waiting > 0
      ? [h("p", {}, h("a", { href: "#/updates" }, t(waiting === 1 ? "agent.waiting_guests.one" : "agent.waiting_guests.other", { count: waiting })))]
      : [];
    if (!found) return { at: undefined, content: [h("p", { class: "hint" }, t("metric.none")), ...guests] };
    const work = workText(found);
    const count = found.count > 0 || work || isUnknown(found)
      ? h("a", { href: "#/updates" }, work ?? countText(found))
      : h("span", {}, countText(found));
    return { at: found.read_at, content: [h("p", {}, count), ...updateFacts(found), ...guests] };
  }, true);
  return { ...view, head: seeAll("#/updates") };
}

/** The last check and the waiting kernel, in words. */
export function updateFacts(
  { checked_at, listed_at, list_needs_root, waiting_kernel, count }: Omit<UpdateSummary, "node_id" | "read_at" | "check" | "upgrade">,
): HTMLElement[] {
  const old = checked_at !== null && checkIsOld(checked_at);
  const check = checked_at === null
    // With updates to install there was a check, but the node has forgotten when.
    ? t(count > 0 ? "updates.unknown" : "updates.never")
    : t(old ? "updates.checked_old" : "updates.checked", { moment: moment(checked_at) });
  const facts = [h("p", { class: old || checked_at === null ? "hint attention" : "hint" }, check)];
  // Since then only root can say what changed.
  if (list_needs_root && listed_at !== null) facts.push(h("p", { class: "hint" }, t("updates.listed", { moment: moment(listed_at) })));
  if (waiting_kernel) facts.push(h("p", { class: "attention" }, t("updates.kernel", { kernel: waiting_kernel })));
  return facts;
}
