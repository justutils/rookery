import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, restoreFocus, taskForm } from "./form.ts";
import { duration, moment, t } from "./i18n.ts";
import { addNode, addressOf, editNode } from "./node-form.ts";
import { confirmPower } from "./power-dialog.ts";
import { type Action, actions, describe, needsNewCertificate } from "./status.ts";
import type { NodeView } from "./types.ts";

export interface NodesPage {
  element: HTMLElement;
  show: (nodes: NodeView[]) => void;
  setConnected: (connected: boolean) => void;
}

interface Card {
  element: HTMLElement;
  content: string;
  /** When the node started, in this browser's clock, so the uptime keeps growing. */
  startedAt: number | null;
}

export function nodesPage(logout: () => Promise<void>): NodesPage {
  const offline = h("p", { class: "offline", role: "status", hidden: true }, t("app.offline"));
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
  const tryLogout = async () => {
    failure.hidden = true;
    try {
      await logout();
    } catch (error) {
      failure.textContent = t("app.logout_failed", { message: messageOf(error) });
      failure.hidden = false;
    }
  };
  const list = h("div", { class: "cards" });
  const cards = new Map<number, Card>();
  const add = () => h("button", { class: "primary", "data-focus": "add", onclick: addNode }, t("nodes.add"));

  const show = (nodes: NodeView[]) => {
    const focused = document.activeElement?.getAttribute("data-focus");
    for (const id of cards.keys()) {
      if (!nodes.some(({ node }) => node.id === id)) cards.delete(id);
    }
    for (const view of nodes) {
      const startedAt = view.uptime === null ? null : Date.now() / 1000 - view.uptime;
      const content = JSON.stringify([view.node, view.view, view.pve_version]);
      if (cards.get(view.node.id)?.content === content) continue;
      cards.set(view.node.id, { element: card(view, startedAt), content, startedAt });
    }
    if (nodes.length === 0) {
      list.replaceChildren(
        h("div", { class: "empty" }, h("h2", {}, t("nodes.empty")), h("p", {}, t("nodes.empty_hint")), add()),
      );
      if (focused) restoreFocus(focused);
      return;
    }
    const wanted = nodes.map(({ node }) => cards.get(node.id)!.element);
    if (wanted.length !== list.children.length || wanted.some((card, i) => list.children[i] !== card)) {
      list.replaceChildren(...wanted);
    }
    // A rebuilt card must not take the keyboard away from who is using it.
    if (focused) restoreFocus(focused);
  };

  setInterval(() => {
    for (const { element, startedAt } of cards.values()) {
      const uptime = element.querySelector(".uptime");
      if (uptime && startedAt !== null) uptime.textContent = uptimeText(startedAt);
    }
  }, 30_000);

  const element = h(
    "div",
    {},
    h(
      "header",
      { class: "bar" },
      h("span", { class: "brand" }, h("img", { src: "/rookery.svg", alt: "", width: 28, height: 28 }), "Rookery"),
      h("button", { class: "quiet", onclick: tryLogout }, t("app.logout")),
    ),
    offline,
    h("main", {}, failure, h("div", { class: "title" }, h("h1", {}, t("nodes.title")), add()), list),
  );
  return {
    element,
    show,
    setConnected: (connected) => {
      offline.hidden = connected;
      list.classList.toggle("stale", !connected);
    },
  };
}

function uptimeText(startedAt: number): string {
  return t("nodes.uptime", { duration: duration(Date.now() / 1000 - startedAt) });
}

function card(view: NodeView, startedAt: number | null): HTMLElement {
  const { node } = view;
  const { label, tone, detail } = describe(view.view);
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
  const message = "message" in view.view ? (view.view.message ?? "") : "";
  const online = view.view.state === "online";
  const facts = online
    ? [
        view.pve_version && h("span", {}, t("nodes.version", { version: view.pve_version })),
        startedAt !== null && h("span", { class: "uptime" }, uptimeText(startedAt)),
      ]
    : [view.last_seen !== null && h("span", {}, t("nodes.last_seen", { moment: moment(view.last_seen) }))];

  const run = async (action: Action, button: HTMLButtonElement) => {
    if (action === "shutdown" || action === "reboot") return confirmPower(node, action);
    failure.hidden = true;
    button.disabled = true;
    try {
      await call("POST", `/nodes/${node.id}/${action}`);
    } catch (error) {
      failure.textContent = messageOf(error);
      failure.hidden = false;
    } finally {
      button.disabled = false;
    }
  };
  const buttons = actions(view).map((action) => {
    const button = h(
      "button",
      {
        class: action === "start" ? "primary" : null,
        "data-focus": `${node.id}-${action}`,
        onclick: () => void run(action, button),
      },
      t(`nodes.${action}`),
    );
    return button;
  });
  if (needsNewCertificate(view)) {
    const check = () => editNode(node, true);
    buttons.push(h("button", { "data-focus": `${node.id}-certificate`, onclick: check }, t("nodes.check_certificate")));
  }
  const host = node.host.includes(":") ? `[${node.host}]` : node.host;
  const isOff = view.view.state === "off" || view.view.state === "stopped_by_user";

  return h(
    "article",
    { class: `card ${tone}`, "aria-label": node.name, "data-focus": `${node.id}-card`, tabindex: -1 },
    h(
      "div",
      { class: "head" },
      h("h2", {}, node.name),
      h("span", { class: `state ${tone}` }, t(label)),
    ),
    h("p", { class: "facts" }, h("span", { class: "mono" }, addressOf(node)), ...facts),
    detail && h("p", { class: "detail" }, t(detail, { message })),
    isOff && !node.mac && h("p", { class: "hint" }, t("nodes.no_mac")),
    failure,
    h(
      "div",
      { class: "foot" },
      h("div", { class: "actions" }, ...buttons),
      h(
        "div",
        { class: "links" },
        h(
          "a",
          { href: `https://${host}:${node.port}/`, target: "_blank", rel: "noreferrer" },
          t("nodes.open"),
        ),
        h("button", { class: "quiet", "data-focus": `${node.id}-edit`, onclick: () => editNode(node, false) }, t("nodes.edit")),
        h("button", { class: "quiet", "data-focus": `${node.id}-remove`, onclick: () => confirmRemoval(view) }, t("nodes.remove")),
      ),
    ),
  );
}

function confirmRemoval({ node }: NodeView): void {
  openDialog(t("remove.title", { name: node.name }), (close) => {
    const { form } = taskForm(
      [h("p", {}, t("remove.text"))],
      t("nodes.remove"),
      async () => {
        await call("DELETE", `/nodes/${node.id}`);
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    return [form];
  });
}
