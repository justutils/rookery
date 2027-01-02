import { h, icon } from "./dom.ts";
import { restoreFocus } from "./form.ts";
import { ICONS } from "./icons.ts";
import { t } from "./i18n.ts";
import { cardList } from "./node-card.ts";
import { addNode } from "./node-form.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";

/** The list where servers are added, edited and removed. */
export function nodesPage(store: Store, query = ""): Page {
  /** The card to go to, once. */
  let wanted = new URLSearchParams(query).get("node");
  const add = () => h("button", { class: "primary", "data-focus": "add", onclick: () => addNode(store) }, icon(ICONS.add), t("nodes.add"));
  const list = cardList(store);
  const none = h(
    "div",
    { class: "empty", hidden: true },
    h("h2", {}, t("nodes.empty")),
    h("p", {}, t("nodes.empty_hint")),
    add(),
  );
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("nodes.title")), add()),
    list.element,
    none,
  );
  const show = () => {
    if (store.nodes === null) return;
    const focused = document.activeElement?.getAttribute("data-focus");
    list.show(store.nodes);
    none.hidden = store.nodes.length > 0;
    if (focused) restoreFocus(focused);
    const card = wanted !== null && element.isConnected && element.querySelector<HTMLElement>(`[data-focus="${CSS.escape(wanted)}-card"]`);
    if (card) {
      wanted = null;
      card.focus();
    }
  };
  show();
  // The page is not in the document yet.
  queueMicrotask(show);
  const stop = store.onChange(show);
  return {
    element,
    close: () => {
      stop();
      list.close();
    },
  };
}
