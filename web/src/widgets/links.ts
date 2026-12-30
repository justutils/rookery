import { h } from "../dom.ts";
import { guestAddress, guestKey } from "../guest-actions.ts";
import { t } from "../i18n.ts";
import { linkList } from "../links-card.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { groups } from "./groups.ts";
import type { WidgetView } from "./scope.ts";

export function linksWidget(widget: Widget, store: Store): WidgetView {
  return groups(widget, store, (view) => {
    const node = store.guests.get(view.node.id);
    const guests = node?.guests.filter((guest) => guest.links.length > 0) ?? [];
    if (guests.length === 0) return { at: node?.at, content: [h("p", { class: "hint" }, t("links.none_widget"))] };
    const items = guests.map((guest) => {
      const { vmid, name } = guest.status;
      return h(
        "li",
        { class: "links-row" },
        h("a", { class: "guest", href: guestAddress(view.node.id, vmid) }, name),
        linkList({ node: view, guest }, guestKey(view.node.id, vmid)),
      );
    });
    return { at: node?.at, content: [h("ul", { class: "guests" }, ...items)] };
  });
}
