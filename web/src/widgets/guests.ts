import { h } from "../dom.ts";
import { guestRow } from "../guest-row.ts";
import { t } from "../i18n.ts";
import { privilegeHint } from "../privilege.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { groups } from "./groups.ts";
import type { WidgetView } from "./scope.ts";

export function guestsWidget(widget: Widget, store: Store): WidgetView {
  const view = groups(widget, store, (view) => {
    const node = store.guests.get(view.node.id);
    if (!node || node.at === null) return { at: undefined, content: [h("p", { class: "hint" }, t("metric.none"))] };
    const at = node.at;
    const guests = node.guests.filter((guest) => !guest.status.template);
    if (guests.length === 0) {
      // Without the privilege Proxmox leaves them out and gives no error.
      return { at, content: [privilegeHint(view, "VM.Audit") ?? h("p", { class: "hint" }, t("guests.none"))] };
    }
    return { at, content: [h("ul", { class: "guests" }, ...guests.map((guest) => guestRow({ node: view, guest }, store)))] };
  });
  return { ...view, head: seeAll("#/guests") };
}

/** Beside the title of a widget: where the whole list is. */
export function seeAll(href: string, text = t("app.see_all")): HTMLElement {
  return h("a", { class: "see-all", href }, text);
}
