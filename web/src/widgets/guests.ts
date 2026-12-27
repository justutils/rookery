import { h } from "../dom.ts";
import { t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { groups } from "./groups.ts";
import type { WidgetView } from "./scope.ts";

export function guestsWidget(widget: Widget, store: Store): WidgetView {
  return groups(widget, store, (_, readings) => {
    const slow = readings?.slow;
    if (!slow?.guests) return { at: undefined, content: [h("p", { class: "hint" }, t("metric.none"))] };
    if (slow.guests.length === 0) return { at: slow.at, content: [h("p", { class: "hint" }, t("guests.none"))] };
    const items = [...slow.guests].sort((a, b) => a.vmid - b.vmid).map((guest) =>
      h(
        "li",
        {},
        h("span", { class: "mono" }, String(guest.vmid)),
        h("span", { class: "guest" }, guest.name),
        h("span", { class: "hint" }, t(`power.${guest.kind}`)),
        h("span", { class: guest.running ? "state ok" : "state" }, t(guest.running ? "guests.running" : "guests.stopped")),
      ),
    );
    return { at: slow.at, content: [h("ul", { class: "guests" }, ...items)] };
  });
}
