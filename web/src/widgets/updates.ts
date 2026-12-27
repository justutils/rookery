import { h } from "../dom.ts";
import { counted, moment, t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { UpdateSummary, Widget } from "../types.ts";
import { checkIsOld } from "../updates.ts";
import { groups } from "./groups.ts";
import type { WidgetView } from "./scope.ts";

export function updatesWidget(widget: Widget, store: Store): WidgetView {
  return groups(widget, store, (view) => {
    const found = store.updates.find((updates) => updates.node_id === view.node.id);
    if (!found) return { at: undefined, content: [h("p", { class: "hint" }, t("metric.none"))] };
    const count = found.count > 0
      ? h("a", { href: "#/updates" }, counted("package", found.count))
      : h("span", {}, t("updates.none"));
    return { at: found.read_at, content: [h("p", {}, count), ...updateFacts(found)] };
  });
}

/** The last check and the waiting kernel, in words. */
export function updateFacts(updates: Pick<UpdateSummary, "checked_at" | "waiting_kernel">): HTMLElement[] {
  const { checked_at, waiting_kernel } = updates;
  const old = checked_at !== null && checkIsOld(checked_at);
  const check = checked_at === null
    ? t("updates.never")
    : t(old ? "updates.checked_old" : "updates.checked", { moment: moment(checked_at) });
  const facts = [h("p", { class: old || checked_at === null ? "hint attention" : "hint" }, check)];
  if (waiting_kernel) facts.push(h("p", { class: "attention" }, t("updates.kernel", { kernel: waiting_kernel })));
  return facts;
}
