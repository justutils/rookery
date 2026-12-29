import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, restoreFocus, taskForm } from "./form.ts";
import { duration, moment, t } from "./i18n.ts";
import { addressOf, editNode, panelAddress } from "./node-form.ts";
import { confirmPower } from "./power-dialog.ts";
import { type Action, actions, describe, needsNewCertificate } from "./status.ts";
import { privilegeHint } from "./privilege.ts";
import type { NodeView } from "./types.ts";

interface Card {
  element: HTMLElement;
  content: string;
  /** When the node started, in this browser's clock, so the uptime keeps growing. */
  startedAt: number | null;
}

export interface CardList {
  element: HTMLElement;
  show: (nodes: NodeView[]) => void;
  close: () => void;
}

/** The cards of some nodes. */
export function cardList(): CardList {
  const element = h("div", { class: "cards" });
  const cards = new Map<number, Card>();
  const timer = setInterval(() => {
    for (const { element, startedAt } of cards.values()) {
      const uptime = element.querySelector(".uptime");
      if (uptime && startedAt !== null) uptime.textContent = uptimeText(startedAt);
    }
  }, 30_000);

  const show = (nodes: NodeView[]) => {
    const active = document.activeElement;
    const focused = element.contains(active) ? active?.getAttribute("data-focus") : null;
    for (const id of cards.keys()) {
      if (!nodes.some(({ node }) => node.id === id)) cards.delete(id);
    }
    for (const view of nodes) {
      const startedAt = view.uptime === null ? null : Date.now() / 1000 - view.uptime;
      // While it is on, the last contact changes all the time and is not shown.
      const seen = view.view.state === "online" || view.last_seen === null ? null : moment(view.last_seen);
      const content = JSON.stringify([view.node, view.view, view.pve_version, view.missing_privileges, seen]);
      if (cards.get(view.node.id)?.content === content) continue;
      cards.set(view.node.id, { element: card(view, startedAt), content, startedAt });
    }
    const wanted = nodes.map(({ node }) => cards.get(node.id)!.element);
    if (wanted.length !== element.children.length || wanted.some((card, i) => element.children[i] !== card)) {
      element.replaceChildren(...wanted);
    }
    // A rebuilt card must not take the keyboard away from who is using it.
    if (focused) restoreFocus(focused, element);
  };
  return { element, show, close: () => clearInterval(timer) };
}

export function uptimeText(startedAt: number): string {
  return t("nodes.uptime", { duration: duration(Date.now() / 1000 - startedAt) });
}

/** The buttons for the power of a node, and where they say what went wrong. */
function powerControls(view: NodeView): { buttons: HTMLElement[]; failure: HTMLElement } {
  const { node } = view;
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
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
  const certificate = certificateButton(view);
  return { buttons: certificate ? [...buttons, certificate] : buttons, failure };
}

/** Null when the certificate is the known one. */
export function certificateButton(view: NodeView): HTMLElement | null {
  if (!needsNewCertificate(view)) return null;
  const check = () => editNode(view.node, true);
  return h("button", { "data-focus": `${view.node.id}-certificate`, onclick: check }, t("nodes.check_certificate"));
}

function card(view: NodeView, startedAt: number | null): HTMLElement {
  const { node } = view;
  const { label, tone, detail } = describe(view.view);
  const { buttons, failure } = powerControls(view);
  const message = "message" in view.view ? (view.view.message ?? "") : "";
  const online = view.view.state === "online";
  const facts = online
    ? [
        view.pve_version && h("span", {}, t("nodes.version", { version: view.pve_version })),
        startedAt !== null && h("span", { class: "uptime" }, uptimeText(startedAt)),
      ]
    : [view.last_seen !== null && h("span", {}, t("nodes.last_seen", { moment: moment(view.last_seen) }))];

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
    privilegeHint(view),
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
          { href: panelAddress(node), target: "_blank", rel: "noreferrer" },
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
