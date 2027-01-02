import { busiest, useOf } from "../busiest.ts";
import { h } from "../dom.ts";
import { guestAddress, guestKey } from "../guest-actions.ts";
import { meter } from "../guest-row.ts";
import { percent, t } from "../i18n.ts";
import { privilegeHint } from "../privilege.ts";
import { drawer } from "../section.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { seeAll } from "./guests.ts";
import { isOn, nodesOf, type WidgetView } from "./scope.ts";

/** The guests that use the most CPU or RAM now, over all the nodes of the widget. */
export function busiestWidget(widget: Widget, store: Store): WidgetView {
  const element = h("div", {});
  const draw = drawer(element);
  const update = () => {
    const nodes = nodesOf(widget, store);
    const on = nodes.filter(isOn);
    const rows = on.flatMap((node) => (store.guests.get(node.node.id)?.guests ?? []).map((guest) => ({ node, guest })));
    const found = busiest(rows, widget.metric);
    if (found.length === 0) {
      const lacking = rows.length === 0 ? on.map((node) => privilegeHint(node, "VM.Audit")).find((hint) => hint !== null) : null;
      draw(lacking ?? h("p", { class: "hint" }, t("busiest.none")));
      return;
    }
    draw(
      h(
        "ol",
        { class: "busiest", "aria-label": t(`metric.${widget.metric}`) },
        ...found.map(({ node: { node }, guest: { status } }) =>
          h(
            "li",
            {},
            h("a", { href: guestAddress(node.id, status.vmid), "data-focus": `busy-${guestKey(node.id, status.vmid)}` }, status.name),
            nodes.length > 1 && h("span", { class: "hint" }, node.name),
            h("span", { class: "value" }, percent(useOf(status, widget.metric))),
            meter(useOf(status, widget.metric), widget.metric === "cpu" ? 1 : 2),
          ),
        ),
      ),
    );
  };
  return { element, head: seeAll("#/guests"), update, close: () => {} };
}
