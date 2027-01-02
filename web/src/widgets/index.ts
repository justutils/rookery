import { t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { busiestWidget } from "./busiest.ts";
import { guestsWidget } from "./guests.ts";
import { linksWidget } from "./links.ts";
import { logWidget } from "./log.ts";
import { nodesOf, type WidgetView } from "./scope.ts";
import { serverWidget } from "./server.ts";
import { tasksWidget } from "./tasks.ts";
import { updatesWidget } from "./updates.ts";

export { nodesOf, type WidgetView };

export function createWidget(widget: Widget, store: Store): WidgetView {
  switch (widget.kind) {
    case "server":
      return serverWidget(widget, store);
    case "guests":
      return guestsWidget(widget, store);
    case "busiest":
      return busiestWidget(widget, store);
    case "links":
      return linksWidget(widget, store);
    case "updates":
      return updatesWidget(widget, store);
    case "tasks":
      return tasksWidget(widget, store);
    case "log":
      return logWidget(widget, store);
  }
}

export function titleOf(widget: Widget, store: Store): string {
  if (widget.title) return widget.title;
  const kind = t(widget.kind === "busiest" ? `busiest.${widget.metric}` : `kind.${widget.kind}`);
  const node = widget.group ?? (widget.node !== null && nodesOf(widget, store)[0]?.node.name);
  if (widget.kind === "server") return node || t(widget.node === null ? "kind.servers" : "kind.server");
  return node ? t("widget.one", { kind, node }) : kind;
}
