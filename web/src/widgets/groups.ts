import { h } from "../dom.ts";
import { restoreFocus } from "../form.ts";
import type { Store } from "../store.ts";
import type { NodeView, Readings, Widget } from "../types.ts";
import { isOn, nodesOf, staleText, type WidgetView } from "./scope.ts";

export interface Group {
  /** When the content was read. It is shown when it is not current. */
  at: number | null | undefined;
  content: HTMLElement[];
}

/** One titled part for each server, rebuilt only when it changes. */
export function groups(
  widget: Widget,
  store: Store,
  build: (view: NodeView, readings: Readings | undefined) => Group,
  /** Some values are not read every minute. They are never old while the server is on. */
  rare = false,
): WidgetView {
  const element = h("div", { class: "groups" });
  let shown: string[] = [];
  return {
    element,
    update: () => {
      const parts = nodesOf(widget, store).map((view) => {
        const { at, content } = build(view, store.readings.get(view.node.id));
        const stale = rare && isOn(view) ? null : staleText(view, at);
        return h(
          "section",
          { class: isOn(view) ? null : "off", role: "group", "aria-label": view.node.name },
          h("div", { class: "group-head" }, h("h3", {}, view.node.name), stale !== null && h("span", { class: "hint" }, stale)),
          ...content,
        );
      });
      const focused = document.activeElement?.closest(".groups") === element && document.activeElement?.getAttribute("data-focus");
      const now = parts.map((part) => part.outerHTML);
      if (now.length !== shown.length) element.replaceChildren(...parts);
      else {
        parts.forEach((part, i) => {
          if (now[i] !== shown[i]) element.children[i]!.replaceWith(part);
        });
      }
      shown = now;
      if (focused) restoreFocus(focused, element);
    },
    close: () => {},
  };
}
