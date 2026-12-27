import { h } from "../dom.ts";
import { t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { NodeView, Widget } from "../types.ts";
import { statusWidget } from "./status.ts";

export interface WidgetView {
  element: HTMLElement;
  /** Shows what changed in the store. */
  update: () => void;
  close: () => void;
}

export function createWidget(widget: Widget, store: Store): WidgetView {
  switch (widget.kind) {
    case "status":
      return statusWidget(widget, store);
    default:
      return { element: h("div"), update: () => {}, close: () => {} };
  }
}

/** The servers that a widget covers. */
export function nodesOf(widget: Widget, store: Store): NodeView[] {
  const nodes = store.nodes ?? [];
  return widget.node === null ? nodes : nodes.filter(({ node }) => node.id === widget.node);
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
