import { moment, t } from "../i18n.ts";
import { describe } from "../status.ts";
import type { Store } from "../store.ts";
import type { NodeView, Widget } from "../types.ts";

export interface WidgetView {
  element: HTMLElement;
  /** Shows what changed in the store. */
  update: () => void;
  close: () => void;
}

/** The servers that a widget covers. */
export function nodesOf(widget: Widget, store: Store): NodeView[] {
  const nodes = store.nodes ?? [];
  return widget.node === null ? nodes : nodes.filter(({ node }) => node.id === widget.node);
}

export function isOn(view: NodeView): boolean {
  return view.view.state === "online";
}

/** "off, values of 22:14" beside the name of a server that is not on. */
export function staleText(view: NodeView, at: number | undefined): string | null {
  if (isOn(view)) return null;
  const state = t(describe(view.view).label);
  return at === undefined ? state : t("widget.stale", { state, moment: moment(at) });
}
