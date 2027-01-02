import { moment, t } from "../i18n.ts";
import { isIn } from "../node-scope.ts";
import { describe } from "../status.ts";
import type { Store } from "../store.ts";
import type { NodeView, Widget } from "../types.ts";

export interface WidgetView {
  element: HTMLElement;
  /** Goes beside the title. */
  head?: HTMLElement | undefined;
  /** Shows what changed in the store. */
  update: () => void;
  close: () => void;
}

/** The servers that a widget covers. */
export function nodesOf(widget: Widget, store: Store): NodeView[] {
  const nodes = store.nodes ?? [];
  return nodes.filter(({ node }) => isIn(node, widget));
}

export function isOn(view: NodeView): boolean {
  return view.view.state === "online";
}

/** Past this, values of a server that is on are not the current ones. They are read every minute. */
const OLD_SECONDS = 300;

export function isOld(at: number | null | undefined, now = Date.now() / 1000): at is number {
  return typeof at === "number" && now - at > OLD_SECONDS;
}

/** "off, values of 22:14" beside the name of a server that is not on, or that no longer tells them. */
export function staleText(view: NodeView, at: number | null | undefined, now = Date.now() / 1000): string | null {
  if (isOn(view)) return isOld(at, now) ? t("widget.values_of", { moment: moment(at) }) : null;
  const state = t(describe(view.view).label);
  return typeof at === "number" ? t("widget.stale", { state, moment: moment(at) }) : state;
}
