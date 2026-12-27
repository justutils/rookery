import { h } from "../dom.ts";
import { t } from "../i18n.ts";
import { privilegeHint } from "../privilege.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { groups } from "./groups.ts";
import type { WidgetView } from "./scope.ts";

export function guestsWidget(widget: Widget, store: Store): WidgetView {
  return groups(widget, store, (view) => {
    const node = store.guests.get(view.node.id);
    if (!node || node.at === null) return { at: undefined, content: [h("p", { class: "hint" }, t("metric.none"))] };
    const at = node.at;
    const guests = node.guests.map((guest) => guest.status).filter((guest) => !guest.template);
    if (guests.length === 0) {
      // Without the privilege Proxmox leaves them out and gives no error.
      return { at, content: [privilegeHint(view, "VM.Audit") ?? h("p", { class: "hint" }, t("guests.none"))] };
    }
    const items = guests.map((guest) =>
      h(
        "li",
        {},
        h("span", { class: "mono" }, String(guest.vmid)),
        h("span", { class: "guest" }, guest.name),
        h("span", { class: "hint" }, t(`power.${guest.kind}`)),
        h("span", { class: guest.running ? "state ok" : "state" }, t(guest.running ? "guests.running" : "guests.stopped")),
      ),
    );
    return { at, content: [h("ul", { class: "guests" }, ...items)] };
  });
}
