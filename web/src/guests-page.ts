import { choice, field, h } from "./dom.ts";
import { restoreFocus } from "./form.ts";
import { creations, guestActions, guestAddress, guestKey } from "./guest-actions.ts";
import { addressNote, describeGuest, type Filter, filterOf, matches, type Row, sorted, STATES, textOf } from "./guest-state.ts";
import { counted, t } from "./i18n.ts";
import { linkList } from "./links-card.ts";
import { privilegeHint } from "./privilege.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import type { GuestState, GuestView, Network } from "./types.ts";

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
  const list = h("ul", { class: "guest-list" });
  const count = h("p", { class: "hint" });
  const clear = h("button", { onclick: () => void change(filterOf("")) }, t("guests.clear"));
  const none = h("div", { class: "empty", hidden: true }, h("p", {}, t("guests.no_match")), clear);
  const filters = h("div", { class: "filters", role: "search", "aria-label": t("guests.filter") });
  const search = h("input", { type: "search", autocomplete: "off", spellcheck: "false" });
  search.addEventListener("input", () => void change({ ...filter, text: search.value }));
  const searchField = field(t("guests.search"), search, undefined);
  search.placeholder = t("guests.search_hint");
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("kind.guests")), count, h("a", { class: "page-link", href: "#/new" }, t("create.open"))),
    notice,
    filters,
    hints,
    said,
    making,
    list,
    none,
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
    const tags = [...new Set(rows.flatMap(({ guest }) => guest.status.tags))].sort();
    // A filter for something that is gone must still be seen, to be taken away.
    if (filter.tag !== null && !tags.includes(filter.tag)) tags.push(filter.tag);
    const nodes = (store.nodes ?? []).map(({ node }): [string, string] => [String(node.id), node.name]);
    const now = JSON.stringify([nodes, tags, { ...filter, text: "" }]);
    if (now === drawn) return;
    drawn = now;
    const all: [string, string] = ["", t("guests.all")];
    const select = (name: "node" | "kind" | "state" | "tag", label: string, options: [string, string][]) => {
      const control = choice([all, ...options], String(filter[name] ?? ""));
      control.dataset.focus = `filter-${name}`;
      control.addEventListener("change", () => {
        change(filterOf(textOf({ ...filter, [name]: control.value || null } as Filter)));
      });
      return field(label, control);
    };
    const parts = [
      searchField,
      select("node", t("widget.scope"), nodes),
      select("kind", t("guests.kind"), [["vm", t("power.vm")], ["container", t("power.container")]]),
      select("state", t("guests.state"), STATES.map((state) => [state, t(stateName(state))])),
      ...(tags.length > 0 ? [select("tag", t("guests.tag"), tags.map((tag) => [tag, tag]))] : []),
    ];
    const focused = document.activeElement?.getAttribute("data-focus");
    // The search keeps its cursor because it is never taken out.
    for (const old of [...filters.children].slice(1)) old.remove();
    if (!searchField.isConnected) filters.append(searchField);
    filters.append(...parts.slice(1));
    if (focused) restoreFocus(focused, filters);
  };

  const rows = new Map<string, { element: HTMLElement; content: string }>();
  let hinted = "";
  let made = "";
  const show = () => {
    if (store.nodes === null) return;
    const all = sorted(rowsOf(store));
    drawFilters(all);
    const shown = all.filter((row) => matches(row, filter));
    count.textContent =
      shown.length === all.length ? counted("guest", all.length) : t("guests.some", { some: shown.length, all: all.length });
    none.hidden = shown.length > 0 || all.length === 0;
    const focused = document.activeElement?.getAttribute("data-focus");
    const keys = new Set<string>();
    const elements = shown.map((row) => {
      const key = `${row.node.node.id}/${row.guest.status.vmid}`;
      keys.add(key);
      const fresh = guestRow(row, store, copy);
      const content = fresh.outerHTML;
      const old = rows.get(key);
      if (old?.content === content) return old.element;
      if (old?.element.querySelector("details[open]")) fresh.querySelector("details")?.setAttribute("open", "");
      rows.set(key, { element: fresh, content });
      return fresh;
    });
    for (const key of rows.keys()) if (!keys.has(key)) rows.delete(key);
    if (elements.length !== list.children.length || elements.some((one, i) => list.children[i] !== one)) {
      list.replaceChildren(...elements);
      if (focused) restoreFocus(focused, list);
    }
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
  show();
  return { element, close: store.onChange(show) };
}

function stateName(state: GuestState) {
  if (state === "unknown") return "guests.unknown";
  if (state === "alarm") return "guest.alarm";
  return state === "stopped_by_user" ? "state.stopped_by_user" : (`guests.${state}` as const);
}

function guestRow({ node, guest }: Row, store: Store, copy: (text: string) => void): HTMLElement {
  const { status } = guest;
  const { label, tone } = describeGuest(guest);
  const key = guestKey(node.node.id, status.vmid);
  return h(
    "li",
    {
      class: guest.state === "unknown" ? "card off" : `card ${tone === "error" ? "error" : ""}`.trim(),
      "aria-label": status.name,
      "data-focus": `${key}-card`,
      tabindex: -1,
    },
    h(
      "div",
      { class: "guest-name" },
      h("h2", {}, h("a", { href: guestAddress(node.node.id, status.vmid) }, status.name)),
      h(
        "p",
        { class: "facts" },
        h("span", { class: "mono" }, String(status.vmid)),
        h("span", {}, t(`power.${status.kind}`)),
        h("span", {}, node.node.name),
      ),
      status.tags.length > 0 && h("ul", { class: "tags", "aria-label": t("guests.tags") }, ...status.tags.map((tag) => h("li", {}, tag))),
    ),
    h("span", { class: `state ${tone}` }, t(label)),
    networkList(guest, key, copy),
    guest.links.length > 0 && linkList({ node, guest }, key),
    guestActions({ node, guest }, store, { compact: true }),
  );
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
        { class: "copy", "data-focus": `${key}-copy-${text}`, "aria-label": t("guests.copy_of", { text }), onclick: () => copy(text) },
        t("guests.copy"),
      ),
    );
  return h(
    "div",
    { class: "network" },
    h("span", { class: "hint" }, card.name),
    card.mac && value(card.mac),
    ...card.addresses.map((address) =>
      h("span", { class: "address" }, value(address.ip), h("span", { class: "hint" }, addressNote(guest, address))),
    ),
  );
}
