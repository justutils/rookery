import { call, messageOf } from "./api.ts";
import { type Child, h, icon } from "./dom.ts";
import { cancelButton, openDialog, restoreFocus, taskForm } from "./form.ts";
import { duration, moment, t } from "./i18n.ts";
import { ICONS } from "./icons.ts";
import { menuButton } from "./menu.ts";
import { addressOf, editNode, panelAddress } from "./node-form.ts";
import { openNotes } from "./node-notes.ts";
import { groupsOf } from "./node-scope.ts";
import { confirmPower } from "./power-dialog.ts";
import { type Action, actions, describe, needsNewCertificate } from "./status.ts";
import { privilegeHint } from "./privilege.ts";
import type { Store } from "./store.ts";
import type { NodeView } from "./types.ts";
import { countText, isUnknown, workText } from "./updates.ts";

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
export function cardList(store: Store): CardList {
  const element = h("div", { class: "card-groups" });
  let made = "";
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
      const known = knownOf(view, store);
      const content = JSON.stringify([view.node, view.view, view.pve_version, view.missing_privileges, seen, known]);
      if (cards.get(view.node.id)?.content === content) continue;
      cards.set(view.node.id, { element: card(view, startedAt, known, store), content, startedAt });
    }
    const names = groupsOf(nodes);
    const arranged = JSON.stringify([names, nodes.map(({ node }) => [node.id, node.group])]);
    const wanted = nodes.map(({ node }) => cards.get(node.id)!.element);
    if (arranged !== made || wanted.some((card) => !element.contains(card))) {
      made = arranged;
      const of = (group: string | null) => h("div", { class: "cards" }, ...nodes.flatMap(({ node }, i) => (node.group === group ? [wanted[i]!] : [])));
      const part = (title: string, group: string | null) => h("section", { class: "card-group", "aria-label": title }, h("h2", {}, title), of(group));
      const others = nodes.some(({ node }) => node.group === null);
      element.replaceChildren(
        ...(names.length === 0 ? [of(null)] : [...names.map((name) => part(name, name)), ...(others ? [part(t("nodes.no_group"), null)] : [])]),
      );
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
function powerControls(view: NodeView, store: Store): { buttons: HTMLElement[]; failure: HTMLElement } {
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
    const name = action === "reboot" ? "reboot" : action === "dismiss" ? "done" : "power";
    const button = h(
      "button",
      {
        class: action === "start" ? "primary" : null,
        "data-focus": `${node.id}-${action}`,
        onclick: () => void run(action, button),
      },
      icon(ICONS[name]),
      t(`nodes.${action}`),
    );
    return button;
  });
  const certificate = certificateButton(view, store);
  return { buttons: certificate ? [...buttons, certificate] : buttons, failure };
}

/** Null when the certificate is the known one. */
export function certificateButton(view: NodeView, store: Store): HTMLElement | null {
  if (!needsNewCertificate(view)) return null;
  const check = () => editNode(store, view.node, true);
  return h("button", { "data-focus": `${view.node.id}-certificate`, onclick: check }, t("nodes.check_certificate"));
}

interface Known {
  guests: { on: number; all: number } | null;
  updates: { text: string; link: boolean } | null;
}

function knownOf({ node }: NodeView, store: Store): Known {
  const guests = store.guests.get(node.id);
  const updates = store.updates.find(({ node_id }) => node_id === node.id);
  const own = guests?.guests.filter(({ status }) => !status.template) ?? [];
  return {
    guests: guests && guests.at !== null ? { on: own.filter(({ state }) => state === "running").length, all: own.length } : null,
    updates: updates ? { text: workText(updates) ?? countText(updates), link: updates.count > 0 || workText(updates) !== null || isUnknown(updates) } : null,
  };
}

function card(view: NodeView, startedAt: number | null, { guests, updates }: Known, store: Store): HTMLElement {
  const { node } = view;
  const { label, tone, detail } = describe(view.view);
  const { buttons, failure } = powerControls(view, store);
  const message = "message" in view.view ? (view.view.message ?? "") : "";
  const online = view.view.state === "online";
  const isOff = view.view.state === "off" || view.view.state === "stopped_by_user";
  const facts: [string, Child][] = [
    [t("nodes.address"), addressOf(node)],
    [t("server.version"), view.pve_version && t("nodes.version", { version: view.pve_version })],
    [t("kind.guests"), guests && h("a", { href: `#/guests?node=${node.id}` }, online ? t("nodes.guests", guests) : String(guests.all))],
    [t("nav.updates"), updates && (updates.link ? h("a", { class: "attention", href: "#/updates" }, updates.text) : updates.text)],
    [t("nodes.when_off"), t(`nodes.mode_${node.mode}`)],
  ];
  const menu = menuButton(t("app.actions_of", { name: node.name }), `${node.id}-more`, () => [
    { label: t("nodes.edit"), icon: "edit", run: () => editNode(store, node, false) },
    { label: t("notes.menu"), icon: "note", run: () => openNotes(node), refused: online ? null : t("notes.off") },
    { label: t("nodes.remove"), icon: "remove", tone: "danger", run: () => confirmRemoval(view) },
  ]);
  return h(
    "article",
    { class: `card node ${tone}`, "aria-label": node.name, "data-focus": `${node.id}-card`, tabindex: -1 },
    h(
      "div",
      { class: "head" },
      h("i", { class: `status ${tone}`, "aria-hidden": "true" }),
      h("h2", {}, node.name),
      h("span", { class: `state plain ${tone}` }, t(label)),
      online
        ? startedAt !== null && h("span", { class: "hint uptime" }, uptimeText(startedAt))
        : view.last_seen !== null && h("span", { class: "hint" }, t("nodes.last_seen", { moment: moment(view.last_seen) })),
      menu,
    ),
    detail && h("p", { class: "detail" }, t(detail, { message })),
    h("dl", { class: "pairs" }, ...facts.filter(([, value]) => value).flatMap(([name, value]) => [h("dt", {}, name), h("dd", {}, value)])),
    privilegeHint(view),
    isOff && !node.mac && h("p", { class: "hint" }, t("nodes.no_mac")),
    failure,
    h(
      "div",
      { class: "foot" },
      ...buttons,
      h("a", { class: "button apart", href: panelAddress(node), target: "_blank", rel: "noreferrer" }, icon(ICONS.open), t("nodes.open")),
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
