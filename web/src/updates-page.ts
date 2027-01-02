import { call, messageOf } from "./api.ts";
import { changeText, sourceOf, versionText } from "./changes.ts";
import { h } from "./dom.ts";
import { guestAddress } from "./guest-actions.ts";
import { agentNotes, agentOf, checkedText, guestCountText } from "./guest-updates.ts";
import { openHistory } from "./history-dialog.ts";
import { counted, moment, t } from "./i18n.ts";
import { askRoot } from "./password-dialog.ts";
import { confirmPower } from "./power-dialog.ts";
import { drawer } from "./section.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import type { Changes, NodeUpdates, NodeView, Package, UpdateSummary } from "./types.ts";
import { bringsKernel, checkIsOld, countText, hasHistory, isInstalling, isUnknown, outcomeText } from "./updates.ts";
import { askReopen, askUpgrade, terminalOf } from "./upgrade-dialog.ts";
import { groupHead } from "./widgets/groups.ts";
import { isOn, staleText } from "./widgets/scope.ts";
import { updateFacts } from "./widgets/updates.ts";

/** Every package that waits, server by server, and what can be done with them. */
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
  let changes = new Map<number, Changes[]>();
  /** The changelogs that are open. They stay so when the list is drawn again. */
  const opened = new Set<string>();
  let known = "";
  let closed = false;

  const read = async () => {
    try {
      const answer = await call<NodeUpdates[]>("GET", "/updates");
      const waiting = answer.filter(({ packages }) => packages.length > 0);
      const found = await Promise.all(waiting.map(async ({ node_id }) => [node_id, await changesOf(node_id)] as const));
      if (closed) return;
      updates = answer;
      changes = new Map(found);
      failure.hidden = true;
    } catch (error) {
      known = "";
      failure.textContent = messageOf(error);
      failure.hidden = false;
    }
    show();
  };
  const go = (node: number) => () => location.assign(terminalOf(node));
  const check = ({ node }: NodeView) =>
    askRoot(t("updates.check_title", { name: node.name }), [t("updates.check_text")], node.name, { submit: t("updates.check_now") }, (proof) =>
      call("POST", `/nodes/${node.id}/updates/check`, { proof }));
  const install = ({ node }: NodeView, packages: Package[]) => {
    const own = store.guests.get(node.id)?.guests.filter(({ status }) => status.running) ?? [];
    const summary = [
      counted("package", packages.length),
      bringsKernel(packages) && t("upgrade.kernel"),
      own.length > 0 && t("upgrade.guests", { names: own.map(({ status }) => status.name).join(", ") }),
      t("upgrade.asks"),
    ];
    const risk = node.hosts_panel ? t("upgrade.panel") : undefined;
    askUpgrade(node, t("upgrade.title", { name: node.name }), summary.filter((line) => line !== false), go(node.id), { risk });
  };

  /** The buttons of a node that is on. */
  const actions = (view: NodeView, now: UpdateSummary, packages: Package[]): HTMLElement => {
    const { node } = view;
    const checking = now.check?.state === "running";
    const busy = checking || isInstalling(now);
    const button = (name: string, text: string, onclick: () => void, tone = "") =>
      h("button", { type: "button", class: `button ${tone}`.trim(), "data-focus": `${node.id}-${name}`, onclick }, text);
    const parts: HTMLElement[] = [];
    if (!isInstalling(now)) {
      const one = button("check", t("updates.check"), () => {
        // It keeps the focus while it waits.
        if (one.getAttribute("aria-disabled") === null) check(view);
      });
      if (busy) one.setAttribute("aria-disabled", "true");
      parts.push(one);
    }
    if (now.upgrade?.outcome?.result === "interrupted") {
      parts.push(button("reopen", t("upgrade.reopen"), () => askReopen(node, go(node.id)), "primary"));
    } else if (isInstalling(now)) {
      parts.push(h("a", { class: "button primary", "data-focus": `${node.id}-open`, href: terminalOf(node.id) }, t("upgrade.open")));
    } else if (!checking && packages.length > 0 && now.checked_at !== null && !checkIsOld(now.checked_at)) {
      parts.push(button("install", t("upgrade.install"), () => install(view, packages), "primary"));
    }
    if (now.waiting_kernel && !isInstalling(now)) {
      parts.push(button("reboot", t("updates.reboot"), () => confirmPower(node, "reboot")));
    }
    if (hasHistory(view.pve_version)) parts.push(button("history", t("history.open"), () => openHistory(node)));
    return h("div", { class: "buttons update-actions" }, ...parts);
  };

  /** Each node has its own parts, so what changes in one leaves the rest alone. */
  const sections = new Map<number, ReturnType<typeof newSection>>();
  const show = () => {
    if (updates === null || store.nodes === null) return;
    const elements = store.nodes.map((view) => {
      const id = view.node.id;
      const on = isOn(view);
      const found = updates!.find(({ node_id }) => node_id === id);
      const now = store.updates.find(({ node_id }) => node_id === id);
      const stale = on ? null : staleText(view, found?.read_at);
      const known = found && { ...found, count: found.packages.length };
      const section = sections.get(id) ?? newSection(id, opened);
      sections.set(id, section);
      section.element.className = on ? "" : "off";
      section.element.setAttribute("aria-label", view.node.name);
      section.drawState(
        groupHead(view, stale, "h2"),
        h("p", {}, known ? countText(known) : t("metric.none")),
        ...(known ? updateFacts(known) : []),
        ...(now ? workFacts(now) : []),
        on && known && isUnknown(known) && h("p", { class: "hint" }, t("updates.needs_root")),
        on && now && actions(view, now, found?.packages ?? []),
        on && view.pve_version !== null && !hasHistory(view.pve_version) && h("p", { class: "hint" }, t("updates.needs_new")),
      );
      section.drawPackages(found?.packages ?? NONE, changes.get(id) ?? NONE);
      section.drawGuests(guestsPart(store, view));
      return section.element;
    });
    const same = elements.length === list.children.length && elements.every((one, at) => one === list.children[at]);
    if (!same) list.replaceChildren(...elements);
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

/** The guests of a node that have something to say, and how many have no agent. */
function guestsPart(store: Store, { node }: NodeView): HTMLElement | false {
  const own = store.guests.get(node.id)?.guests.filter(({ status }) => !status.template) ?? [];
  const found = own.flatMap((guest) => {
    const now = agentOf(store, node.id, guest.status.vmid);
    return now ? [{ guest, now }] : [];
  });
  const missing = own.filter((guest) => guest.can_have_agent && !found.some((one) => one.guest === guest)).length;
  if (found.length === 0 && missing === 0) return false;
  found.sort((a, b) => b.now.security - a.now.security || b.now.count - a.now.count);
  return h(
    "div",
    { class: "guest-updates" },
    h("h3", {}, t("kind.guests")),
    found.length > 0 && h("ul", { class: "packages", "aria-label": t("kind.guests") }, ...found.map(({ guest, now }) => {
      const { name, vmid, running } = guest.status;
      return h(
        "li",
        { class: running ? null : "off" },
        h("a", { href: `${guestAddress(node.id, vmid)}?tab=updates`, "data-focus": `${node.id}-${vmid}-updates` }, name),
        h("div", {}, h("p", { class: now.security > 0 ? "attention" : null }, guestCountText(now)), ...agentNotes(now, running)),
        checkedText(now),
      );
    })),
    missing > 0 && h("p", { class: "hint" }, t(missing === 1 ? "agent.missing.one" : "agent.missing.other", { count: missing })),
  );
}

const NONE: never[] = [];

function newSection(id: number, opened: Set<string>) {
  const [state, packages, guests] = [h("div", {}), h("div", {}), h("div", {})];
  const draw = drawer(packages);
  let shown: unknown[] = [];
  return {
    element: h("section", {}, state, packages, guests),
    drawState: drawer(state),
    drawGuests: drawer(guests),
    /** The changelogs can be long, so they are compared only after they were read again. */
    drawPackages: (own: Package[], changes: Changes[]) => {
      if (shown[0] === own && shown[1] === changes) return;
      shown = [own, changes];
      draw(own.length > 0 && packageList(id, own, changes, opened));
      for (const part of packages.querySelectorAll("details")) part.open = opened.has(part.dataset.key!);
    },
  };
}

/** Nobody has read them until a check with the password. */
async function changesOf(node: number): Promise<Changes[]> {
  try {
    return (await call<{ list: Changes[] }>("GET", `/nodes/${node}/updates/changes`)).list;
  } catch {
    return [];
  }
}

/** The check and the installation: what goes on, or how the last one ended. */
function workFacts({ check, upgrade }: UpdateSummary): HTMLElement[] {
  const facts: HTMLElement[] = [];
  if (upgrade?.outcome) {
    const bad = upgrade.outcome.result !== "up_to_date" && upgrade.outcome.result !== "finished";
    const text = t("upgrade.ended", { moment: moment(upgrade.started), text: outcomeText(upgrade.outcome) });
    facts.push(h("p", { class: bad ? "notice" : "hint" }, text));
  } else if (upgrade) {
    facts.push(h("p", { class: "attention", role: "status" }, t("upgrade.running")));
  }
  if (check?.state === "running") facts.push(h("p", { class: "attention", role: "status" }, t("updates.checking")));
  if (check?.state === "failed") {
    const text = check.message === "" ? t("updates.check_slow") : t("updates.check_failed", { message: check.message });
    facts.push(h("p", { class: "alert", role: "alert" }, text));
  }
  return facts;
}

/** The packages of one source are together, with their changelog below. */
function packageList(id: number, packages: Package[], changes: Changes[], opened: Set<string>): HTMLElement {
  const left = new Map(packages.map((one) => [one.name, one]));
  const items: HTMLElement[] = [];
  for (const group of changes) {
    const own = group.packages.flatMap(({ name }) => left.get(name) ?? []);
    if (own.length === 0) continue;
    for (const one of own) left.delete(one.name);
    const key = `${id}-${sourceOf(group)}`;
    const ontoggle = (event: Event) => {
      if ((event.target as HTMLDetailsElement).open) opened.add(key);
      else opened.delete(key);
    };
    const title = h("summary", { "data-focus": key }, t("updates.changes_of", { name: sourceOf(group) }));
    const text = changeText(group);
    // Who reads a text that goes away finds its title.
    for (const part of text.querySelectorAll("pre")) part.dataset.focus = key;
    items.push(...own.map(row), h("li", { class: "changes" }, h("details", { "data-key": key, ontoggle }, title, text)));
  }
  return h("ul", { class: "packages" }, ...items, ...[...left.values()].map(row));
}

function row({ name, title, old, new: next, origin }: Package): HTMLElement {
  return h(
    "li",
    {},
    h("div", {}, h("b", {}, name), title && h("p", { class: "hint" }, title)),
    h("p", { class: "versions" }, versionText({ old, new: next })),
    h("p", { class: "hint" }, origin),
  );
}
