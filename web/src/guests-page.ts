import { choice, field, h, icon } from "./dom.ts";
import { restoreFocus } from "./form.ts";
import { creations, guestKey } from "./guest-actions.ts";
import { guestRow } from "./guest-row.ts";
import { addressNote, type Filter, filterOf, grouped, matches, type Row, sorted, STATES, textOf } from "./guest-state.ts";
import { ICONS } from "./icons.ts";
import { counted, type Key, t } from "./i18n.ts";
import { linkList } from "./links-card.ts";
import { scopeChoice, scopeOf } from "./node-scope.ts";
import { privilegeHint } from "./privilege.ts";
import type { Page } from "./shell.ts";
import { describe } from "./status.ts";
import type { Store } from "./store.ts";
import { confirmMany, MANY } from "./together.ts";
import type { GuestState, GuestView, Network } from "./types.ts";
import { viewBar } from "./views.ts";
import { groupHead } from "./widgets/groups.ts";
import { isOn } from "./widgets/scope.ts";

/** Copies a text, and says it in `said`. */
export function copier(said: HTMLElement): (text: string) => Promise<void> {
  return async (text) => {
    try {
      await navigator.clipboard.writeText(text);
      said.textContent = t("guests.copied", { text });
    } catch {
      said.textContent = t("guests.not_copied");
    }
  };
}

export function rowsOf(store: Store): Row[] {
  return (store.nodes ?? []).flatMap((node) =>
    (store.guests.get(node.node.id)?.guests ?? []).map((guest) => ({ node, guest })),
  );
}

let news = "";

/** The list says this once, the next time it opens. */
export function sayOnList(text: string): void {
  news = text;
}

/** Every VM and container of every server. */
export function guestsPage(store: Store, query: string): Page {
  let filter = filterOf(query);
  const said = h("p", { class: "spoken", role: "status" });
  const hints = h("div", { class: "notes" });
  const notice = h("p", { class: "notice", role: "status", hidden: news === "" }, news);
  news = "";
  const making = h("div", { class: "notes" });
  const list = h("div", { class: "guest-list" });
  const count = h("p", { class: "hint" });
  const clear = h("button", { onclick: () => void change(filterOf("")) }, t("guests.clear"));
  const none = h("div", { class: "empty", hidden: true }, h("p", {}, t("guests.no_match")), clear);
  const search = h("input", { type: "search", autocomplete: "off", spellcheck: "false", placeholder: t("guests.search_hint"), "aria-label": t("guests.search") });
  search.addEventListener("input", () => void change({ ...filter, text: search.value }));
  const run = ([on, label]: [boolean | null, Key]) => {
    const input = h("input", { type: "radio", name: "guests-on", onchange: () => void change({ ...filter, on }) });
    return { on, input, element: h("label", {}, input, h("span", {}, t(label))) };
  };
  const runs = ([[null, "guests.all"], [true, "guests.on"], [false, "guests.off"]] as [boolean | null, Key][]).map(run);
  const panel = h("div", { class: "filters", id: "guest-filters", hidden: true });
  const opener = h("button", { "aria-expanded": "false", "aria-controls": "guest-filters", onclick: () => openPanel(!!panel.hidden) }, icon(ICONS.settings), t("guests.filters"));
  const openPanel = (open: boolean) => {
    panel.hidden = !open;
    opener.setAttribute("aria-expanded", String(open));
  };
  /** The chosen guests, with what tells each one from another that takes its ID. Null while nobody chooses. */
  let chosen: Map<string, string> | null = null;
  const chooser = h("button", { "aria-pressed": "false", onclick: () => choose(chosen === null) }, icon(ICONS.done), t("many.select"));
  const chosenCount = h("p", { role: "status" });
  const everyone = h("button", { onclick: () => void pickAll() }, t("many.all"));
  const acts = MANY.map((action) =>
    h("button", { "data-focus": `many-${action}`, onclick: () => confirmMany(picked(), action, store, () => choose(false)) }, t(`action.${action}`)));
  const bar = h("section", { class: "many-bar", "aria-label": t("many.bar"), hidden: true }, chosenCount, everyone, ...acts, h("button", { onclick: () => choose(false) }, t("app.cancel")));
  const views = viewBar("guests", store, () => textOf(filter));
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("kind.guests")), count, h("a", { class: "button primary", href: "#/new" }, icon(ICONS.add), t("create.open"))),
    notice,
    views.element,
    h(
      "div",
      { class: "find", role: "search", "aria-label": t("guests.filter") },
      h("label", { class: "search" }, icon(ICONS.search), search),
      h("fieldset", { class: "segments" }, h("legend", { class: "spoken" }, t("guests.state")), ...runs.map(({ element }) => element)),
      opener,
      chooser,
      panel,
    ),
    hints,
    said,
    making,
    list,
    none,
    bar,
  );

  const change = (next: Filter) => {
    filter = next;
    if (search.value !== filter.text) search.value = filter.text;
    const text = textOf(filter);
    // Not a new step in the history: going back leaves the page.
    history.replaceState(null, "", text ? `#/guests?${text}` : "#/guests");
    show();
  };

  let drawn = "";
  const drawFilters = (rows: Row[]) => {
    for (const { on, input } of runs) input.checked = on === filter.on;
    const tags = [...new Set(rows.flatMap(({ guest }) => guest.status.tags))].sort();
    // A filter for something that is gone must still be seen, to be taken away.
    if (filter.tag !== null && !tags.includes(filter.tag)) tags.push(filter.tag);
    const nodes = (store.nodes ?? []).map(({ node }) => [node.id, node.name, node.group]);
    const now = JSON.stringify([nodes, tags, { ...filter, text: "", on: null }]);
    if (now === drawn) return;
    drawn = now;
    const all: [string, string] = ["", t("guests.all")];
    const select = (name: "kind" | "state" | "tag", label: string, options: [string, string][]) => {
      const control = choice([all, ...options], String(filter[name] ?? ""));
      control.dataset.focus = `filter-${name}`;
      control.addEventListener("change", () => {
        change(filterOf(textOf({ ...filter, [name]: control.value || null } as Filter)));
      });
      return field(label, control);
    };
    const scope = scopeChoice(store.nodes ?? [], filter, t("guests.all"));
    scope.dataset.focus = "filter-node";
    scope.addEventListener("change", () => change({ ...filter, ...scopeOf(scope.value) }));
    const focused = document.activeElement?.getAttribute("data-focus");
    panel.replaceChildren(
      field(t("widget.scope"), scope),
      select("kind", t("guests.kind"), [["vm", t("power.vm")], ["container", t("power.container")]]),
      select("state", t("guests.state"), STATES.map((state) => [state, t(stateName(state))])),
      ...(tags.length > 0 ? [select("tag", t("guests.tag"), tags.map((tag) => [tag, tag]))] : []),
    );
    if (focused) restoreFocus(focused, panel);
  };

  const rows = new Map<string, { element: HTMLElement; content: string }>();
  const parts = new Map<number, { element: HTMLElement; list: HTMLElement; head: string }>();
  let hinted = "";
  let made = "";
  const keyOf = ({ node, guest }: Row) => `${node.node.id}/${guest.status.vmid}`;
  const shownRows = () => sorted(rowsOf(store)).filter((row) => matches(row, filter));
  const picked = () => shownRows().filter((row) => chosen?.has(keyOf(row)));
  const pick = (row: Row, on: boolean) => {
    if (on) chosen?.set(keyOf(row), row.guest.identity);
    else chosen?.delete(keyOf(row));
  };
  const choose = (on: boolean) => {
    chosen = on ? new Map() : null;
    chooser.setAttribute("aria-pressed", String(on));
    show();
  };
  const pickAll = () => {
    const rows = shownRows();
    const all = chosen?.size === rows.length;
    for (const row of rows) pick(row, !all);
    show();
  };
  /** Who leaves the list, or is another guest now, is no longer chosen. */
  const drawChoice = (shown: Row[]) => {
    bar.hidden = chosen === null;
    if (!chosen) return;
    const present = new Map(shown.map((row) => [keyOf(row), row.guest.identity]));
    for (const [key, identity] of chosen) {
      if (present.get(key) !== identity) chosen.delete(key);
    }
    for (const row of shown) {
      const box = rows.get(keyOf(row))?.element.querySelector<HTMLInputElement>(".pick input");
      if (box) box.checked = chosen.has(keyOf(row));
    }
    chosenCount.textContent = counted("chosen", chosen.size);
    everyone.textContent = t(chosen.size === shown.length && shown.length > 0 ? "many.none" : "many.all");
    for (const button of acts) button.disabled = chosen.size === 0;
  };
  const drawRow = (row: Row): HTMLElement => {
    const key = keyOf(row);
    const { name } = row.guest.status;
    const box = chosen && h(
      "label",
      { class: "pick" },
      h("input", {
        type: "checkbox", "aria-label": t("many.pick", { name }), "data-focus": `${guestKey(row.node.node.id, row.guest.status.vmid)}-pick`,
        onchange: (event) => {
          const now = shownRows().find((one) => keyOf(one) === key);
          if (now) pick(now, (event.target as HTMLInputElement).checked);
          drawChoice(shownRows());
        },
      }),
    );
    const fresh = listedRow(row, store, copy, box);
    const content = fresh.outerHTML;
    const old = rows.get(key);
    if (old?.content === content) return old.element;
    if (old?.element.querySelector("details[open]")) fresh.querySelector("details")?.setAttribute("open", "");
    rows.set(key, { element: fresh, content });
    return fresh;
  };
  /** The rows of one server below its name. */
  const drawPart = (own: Row[]): HTMLElement => {
    const { node } = own[0]!;
    let part = parts.get(node.node.id);
    if (!part) {
      const list = h("ul", { class: "guests" });
      parts.set(node.node.id, (part = { element: h("section", {}, list), list, head: "" }));
    }
    const head = groupHead(node, isOn(node) ? null : t(describe(node.view).label), "h2");
    if (head.outerHTML !== part.head) {
      part.head = head.outerHTML;
      part.element.setAttribute("aria-label", node.node.name);
      part.element.replaceChildren(head, part.list);
    }
    put(part.list, own.map(drawRow));
    return part.element;
  };
  const show = () => {
    if (store.nodes === null) return;
    const all = sorted(rowsOf(store));
    drawFilters(all);
    views.update();
    const shown = all.filter((row) => matches(row, filter));
    count.textContent =
      shown.length === all.length ? counted("guest", all.length) : t("guests.some", { some: shown.length, all: all.length });
    none.hidden = shown.length > 0 || all.length === 0;
    const focused = document.activeElement?.getAttribute("data-focus");
    put(list, grouped(shown).map(drawPart));
    const keys = new Set(shown.map(keyOf));
    for (const key of rows.keys()) if (!keys.has(key)) rows.delete(key);
    drawChoice(shown);
    if (focused) restoreFocus(focused, list);
    const unfinished = creations(store);
    const present = unfinished.map((one) => one.outerHTML).join("");
    if (present !== made) making.replaceChildren(...unfinished);
    made = present;
    const needed = store.nodes.flatMap((node) => {
      const own = all.filter((row) => row.node === node);
      const agent = own.some(({ guest }) => guest.address_problem === "missing_privilege");
      const wanted = agent ? ["VM.PowerMgmt", "VM.GuestAgent.Audit"] : "VM.PowerMgmt";
      const hint = privilegeHint(node, own.length === 0 ? "VM.Audit" : wanted);
      return hint ? [h("section", { "aria-label": node.node.name }, h("b", {}, node.node.name), hint)] : [];
    });
    const text = needed.map((one) => one.outerHTML).join("");
    if (text !== hinted) hints.replaceChildren(...needed);
    hinted = text;
  };
  const copy = copier(said);
  search.value = filter.text;
  openPanel([filter.node, filter.group, filter.kind, filter.state, filter.tag].some((one) => one !== null));
  show();
  return { element, close: store.onChange(show) };
}

/** Changes the children only when they are other ones, so what is open or has the focus stays. */
function put(parent: HTMLElement, wanted: HTMLElement[]): void {
  if (wanted.length === parent.children.length && wanted.every((one, i) => parent.children[i] === one)) return;
  parent.replaceChildren(...wanted);
}

function stateName(state: GuestState) {
  if (state === "unknown") return "guests.unknown";
  if (state === "alarm") return "guest.alarm";
  return state === "stopped_by_user" ? "state.stopped_by_user" : (`guests.${state}` as const);
}

function listedRow(row: Row, store: Store, copy: (text: string) => void, pick: HTMLElement | null): HTMLElement {
  const { node, guest } = row;
  const { tags } = guest.status;
  const key = guestKey(node.node.id, guest.status.vmid);
  return guestRow(row, store, {
    network: networkList(guest, key, copy),
    tags: tags.length > 0 ? h("ul", { class: "tags", "aria-label": t("guests.tags") }, ...tags.map((tag) => h("li", {}, tag))) : null,
    below: guest.links.length > 0 ? linkList(row, key) : null,
    pick,
  });
}

export function networkList(guest: GuestView, key: string, copy: (text: string) => void): HTMLElement {
  const outside = guest.networks.filter((card) => !card.inside);
  const inside = guest.networks.filter((card) => card.inside);
  const draw = (card: Network) => networkLine(guest, card, key, copy);
  return h(
    "div",
    { class: "networks" },
    ...outside.map(draw),
    guest.address_problem !== null && !guest.status.template && h("p", { class: "hint" }, t(`address.${guest.address_problem}`)),
    inside.length > 0 && h("details", {}, h("summary", {}, t("guests.more", { count: inside.length })), ...inside.map(draw)),
  );
}

function networkLine(guest: GuestView, card: Network, key: string, copy: (text: string) => void): HTMLElement {
  const value = (text: string) =>
    h(
      "span",
      { class: "copied" },
      h("span", { class: "mono" }, text),
      h(
        "button",
        { class: "copy", "data-focus": `${key}-copy-${text}`, "aria-label": t("guests.copy_of", { text }), title: t("guests.copy"), onclick: () => copy(text) },
        icon(ICONS.copy),
      ),
    );
  return h(
    "div",
    { class: "network" },
    ...card.addresses.map((address) =>
      h("span", { class: "address" }, value(address.ip), h("span", { class: "hint" }, addressNote(guest, address))),
    ),
    h("span", { class: "address hint" }, card.mac && value(card.mac), h("span", {}, card.name)),
  );
}
