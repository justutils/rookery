import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { counted, t } from "./i18n.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import type { NodeUpdates, Package } from "./types.ts";
import { isOn, staleText } from "./widgets/scope.ts";
import { updateFacts } from "./widgets/updates.ts";

/** Every package that waits, server by server. Rookery installs nothing. */
export function updatesPage(store: Store): Page {
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
  const list = h("div", { class: "update-list" });
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("nav.updates"))),
    h("p", { class: "hint intro" }, t("updates.security")),
    failure,
    list,
  );
  let updates: NodeUpdates[] | null = null;
  let known = "";
  let closed = false;

  const read = async () => {
    try {
      const answer = await call<NodeUpdates[]>("GET", "/updates");
      if (closed) return;
      updates = answer;
      failure.hidden = true;
    } catch (error) {
      known = "";
      failure.textContent = messageOf(error);
      failure.hidden = false;
    }
    show();
  };
  let shown = "";
  const show = () => {
    if (updates === null || store.nodes === null) return;
    const parts = store.nodes.map((view) => {
      const found = updates!.find(({ node_id }) => node_id === view.node.id);
      const stale = isOn(view) ? null : staleText(view, found?.read_at);
      const count = found && (found.packages.length > 0 ? counted("package", found.packages.length) : t("updates.none"));
      return h(
        "section",
        { class: isOn(view) ? "card" : "card off", "aria-label": view.node.name },
        h("div", { class: "group-head" }, h("h2", {}, view.node.name), stale !== null && h("span", { class: "hint" }, stale)),
        h("p", {}, count ?? t("metric.none")),
        ...(found ? updateFacts({ ...found, count: found.packages.length }) : []),
        found && found.packages.length > 0 && h("ul", { class: "packages" }, ...found.packages.map(row)),
      );
    });
    const now = parts.map((part) => part.outerHTML).join("");
    if (now === shown) return;
    shown = now;
    list.replaceChildren(...parts);
  };
  const update = () => {
    // The event has only counts. When one changes, so did the list.
    const now = JSON.stringify(store.updates);
    if (now !== known) {
      known = now;
      void read();
    }
    show();
  };
  update();
  const stop = store.onChange(update);
  return {
    element,
    close: () => {
      closed = true;
      stop();
    },
  };
}

function row({ name, title, old, new: next, origin }: Package): HTMLElement {
  return h(
    "li",
    {},
    h("div", {}, h("b", {}, name), title && h("p", { class: "hint" }, title)),
    h("p", { class: "mono" }, old === null ? t("updates.new", { version: next }) : `${old} → ${next}`),
    h("p", { class: "hint" }, origin),
  );
}
