import { h } from "../dom.ts";
import { t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { diskWidget } from "./disk.ts";
import { guestsWidget } from "./guests.ts";
import { metricWidget } from "./metric.ts";
import { nodesOf, type WidgetView } from "./scope.ts";
import { statusWidget } from "./status.ts";

export { nodesOf, type WidgetView };

export function createWidget(widget: Widget, store: Store): WidgetView {
  switch (widget.kind) {
    case "status":
      return statusWidget(widget, store);
    case "cpu":
    case "memory":
    case "network":
      return metricWidget(widget, store);
    case "disk":
      return diskWidget(widget, store);
    case "guests":
      return guestsWidget(widget, store);
    default:
      return { element: h("div"), update: () => {}, close: () => {} };
  }
}

export function hasTotal(widget: Widget): boolean {
  return ["cpu", "memory", "network"].includes(widget.kind);
}

export function titleOf(widget: Widget, store: Store): string {
  if (widget.title) return widget.title;
  const kind = t(`kind.${widget.kind}`);
  if (widget.total) return t("widget.total", { kind });
  const node = widget.node !== null && nodesOf(widget, store)[0]?.node.name;
  return node ? t("widget.one", { kind, node }) : kind;
}
