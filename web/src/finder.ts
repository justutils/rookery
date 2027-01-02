import { h, icon } from "./dom.ts";
import { openDialog } from "./form.ts";
import { describeGuest, filterOf, matches, sorted, textOf } from "./guest-state.ts";
import { rowsOf } from "./guests-page.ts";
import { ICONS, type IconName } from "./icons.ts";
import { t } from "./i18n.ts";
import { addressOf } from "./node-form.ts";
import { describe } from "./status.ts";
import type { Store } from "./store.ts";

/** More of them are in the page of the guests. */
const MOST = 12;

export interface Result {
  href: string;
  icon: IconName;
  name: string;
  note: string;
}

/** What the browser already has, so nothing is asked of the nodes. */
export function find(store: Store, text: string): Result[] {
  const wanted = text.trim().toLowerCase();
  if (wanted === "") return [];
  const nodes = (store.nodes ?? []).filter(({ node }) =>
    [node.name, node.pve_node, addressOf(node)].some((word) => word.toLowerCase().includes(wanted)),
  );
  const guests = sorted(rowsOf(store)).filter((row) => matches(row, { ...filterOf(""), text }));
  const found: Result[] = [
    ...nodes.map(({ node, view }) => ({
      href: `#/nodes?node=${node.id}`, icon: "node" as const, name: node.name, note: `${addressOf(node)}, ${t(describe(view).label)}`,
    })),
    ...guests.map(({ node, guest }) => ({
      href: `#/guests/${node.node.id}/${guest.status.vmid}`, icon: guest.status.kind, name: guest.status.name,
      note: `${guest.status.vmid}, ${node.node.name}, ${t(describeGuest(guest).label)}`,
    })),
  ];
  const last: Result = { href: `#/guests?${textOf({ ...filterOf(""), text: text.trim() })}`, icon: "search", name: t("find.all", { text: text.trim() }), note: "" };
  return [...found.slice(0, MOST), last];
}

/** One field that finds nodes and guests, and goes there. */
export function openFinder(store: Store): void {
  let stop = () => {};
  openDialog(
    t("find.title"),
    (close) => {
      const input = h("input", {
        type: "search", role: "combobox", autocomplete: "off", autocapitalize: "none", spellcheck: "false", autofocus: true,
        placeholder: t("find.hint"), "aria-label": t("find.title"), "aria-controls": "found", "aria-expanded": "true", "aria-autocomplete": "list",
      });
      const list = h("ul", { id: "found", class: "found", role: "listbox", "aria-label": t("find.results") });
      const none = h("p", { class: "hint", role: "status" });
      let results: Result[] = [];
      let at = 0;
      const mark = () => {
        [...list.children].forEach((item, i) => item.setAttribute("aria-selected", String(i === at)));
        list.children[at]?.scrollIntoView({ block: "nearest" });
        if (results.length > 0) input.setAttribute("aria-activedescendant", `found-${at}`);
        else input.removeAttribute("aria-activedescendant");
      };
      const go = (result: Result | undefined) => {
        if (!result) return;
        close();
        location.hash = result.href;
      };
      const show = (chosen?: string) => {
        results = find(store, input.value);
        at = Math.max(0, results.findIndex(({ href }) => href === chosen));
        none.textContent = results.length === 1 ? t("find.nothing") : "";
        list.replaceChildren(
          ...results.map((result, i) =>
            h(
              "li",
              { id: `found-${i}`, role: "option", onclick: () => go(result) },
              icon(ICONS[result.icon]), h("span", { class: "name" }, result.name), result.note && h("span", { class: "hint" }, result.note),
            ),
          ),
        );
        mark();
      };
      input.addEventListener("input", () => show());
      input.addEventListener("keydown", (event) => {
        const next = { ArrowDown: at + 1, ArrowUp: at - 1 }[event.key];
        if (event.key === "Enter") go(results[at]);
        else if (next !== undefined && results.length > 0) {
          at = (next + results.length) % results.length;
          mark();
        } else return;
        event.preventDefault();
      });
      // What changes meanwhile does not move the choice.
      stop = store.onChange(() => show(results[at]?.href));
      return [input, none, list];
    },
    () => stop(),
  );
}

/** Opens it with the key `/`, outside what takes text or keys. */
export function finderKey(store: Store): (event: KeyboardEvent) => void {
  return (event) => {
    if (event.key !== "/" || event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target?.closest("input, textarea, select, canvas, [contenteditable], [role=menu]") || document.querySelector("dialog[open]")) return;
    event.preventDefault();
    openFinder(store);
  };
}
