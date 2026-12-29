import { h } from "../dom.ts";
import { guestActions, guestAddress, guestKey } from "../guest-actions.ts";
import { describeGuest } from "../guest-state.ts";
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
    const guests = node.guests.filter((guest) => !guest.status.template);
    if (guests.length === 0) {
      // Without the privilege Proxmox leaves them out and gives no error.
      return { at, content: [privilegeHint(view, "VM.Audit") ?? h("p", { class: "hint" }, t("guests.none"))] };
    }
    const items = guests.map((guest) => {
      const { status } = guest;
      const { label, tone } = describeGuest(guest);
      return h(
        "li",
        { "data-focus": `${guestKey(view.node.id, status.vmid)}-card`, tabindex: -1 },
        h("span", { class: "mono" }, String(status.vmid)),
        h("a", { class: "guest", href: guestAddress(view.node.id, status.vmid) }, status.name),
        h("span", { class: "hint" }, t(`power.${status.kind}`)),
        h("span", { class: `state ${tone}` }, t(label)),
        guestActions({ node: view, guest }, store, { compact: true, power: false }),
      );
    });
    return { at, content: [h("ul", { class: "guests" }, ...items)] };
  });
}
