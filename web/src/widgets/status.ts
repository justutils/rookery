import { cardList } from "../node-card.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { nodesOf, type WidgetView } from "./scope.ts";

export function statusWidget(widget: Widget, store: Store): WidgetView {
  const list = cardList(true);
  return {
    element: list.element,
    update: () => list.show(nodesOf(widget, store)),
    close: list.close,
  };
}
