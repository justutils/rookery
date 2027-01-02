import { call } from "./api.ts";
import { field, h, icon } from "./dom.ts";
import { cancelButton, openDialog, restoreFocus, taskForm } from "./form.ts";
import { ICONS } from "./icons.ts";
import { t } from "./i18n.ts";
import { menuButton } from "./menu.ts";
import type { Store } from "./store.ts";
import type { SavedView } from "./types.ts";

export interface ViewBar {
  element: HTMLElement;
  /** Runs after each change of the filters or of the store. */
  update: () => void;
}

/** The same filters in another order are the same view. */
export function isSame(a: string, b: string): boolean {
  const sorted = (query: string) => {
    const values = new URLSearchParams(query);
    values.sort();
    return values.toString();
  };
  return sorted(a) === sorted(b);
}

/** The saved filters of a page. `present` is what its address has now, and it is empty without filters. */
export function viewBar(page: SavedView["page"], store: Store, present: () => string): ViewBar {
  const list = h("ul", {});
  const save = h("button", { "data-focus": "view-save", onclick: () => saveView(page, present()) }, icon(ICONS.add), t("view.save"));
  const element = h("nav", { class: "views", "aria-label": t("view.title") }, list, save);
  let drawn = "";
  const update = () => {
    const now = present();
    const views = store.views.filter((view) => view.page === page);
    const known = views.some((view) => isSame(view.query, now));
    save.hidden = now === "" || known;
    element.hidden = views.length === 0 && save.hidden;
    const made = JSON.stringify([views, views.map((view) => isSame(view.query, now))]);
    if (made === drawn) return;
    drawn = made;
    const focused = element.contains(document.activeElement) ? document.activeElement?.getAttribute("data-focus") : null;
    list.replaceChildren(...views.map((view) => viewItem(view, isSame(view.query, now), present)));
    if (focused) restoreFocus(focused, element);
  };
  return { element, update };
}

function viewItem(view: SavedView, current: boolean, present: () => string): HTMLElement {
  const menu = menuButton(t("app.actions_of", { name: view.name }), `view${view.id}-more`, () => {
    const now = present();
    return [
      { label: t("view.rename"), icon: "edit", run: () => renameView(view) },
      {
        label: t("view.update"), icon: "done", run: () => updateView(view, present()),
        refused: now === "" ? t("view.no_filter") : isSame(view.query, now) ? t("view.same") : null,
      },
      { label: t("view.delete"), icon: "remove", tone: "danger", run: () => deleteView(view) },
    ];
  });
  return h(
    "li",
    { class: current ? "current" : null },
    h("a", { href: `#/${view.page}?${view.query}`, "data-focus": `view${view.id}`, "aria-current": current ? "true" : null }, view.name),
    menu,
  );
}

function nameForm(title: string, start: string, label: string, run: (name: string) => Promise<unknown>): void {
  openDialog(title, (close) => {
    const name = h("input", { autocomplete: "off", maxlength: 40, required: true, autofocus: true, value: start });
    const { form } = taskForm([field(t("view.name"), name)], label, async () => {
      await run(name.value);
      close();
    }, [cancelButton(close)]);
    return [form];
  });
}

const saveView = (page: SavedView["page"], query: string) =>
  nameForm(t("view.save"), "", t("dashboard.save"), (name) => call("POST", "/views", { page, name, query }));

const renameView = ({ id, name, query }: SavedView) =>
  nameForm(t("view.rename_title", { name }), name, t("dashboard.save"), (name) => call("PUT", `/views/${id}`, { name, query }));

/** Asks first, because what the view had is lost. */
function confirmed(title: string, text: string, label: string, tone: string, run: () => Promise<unknown>): void {
  openDialog(title, (close) => {
    const { form } = taskForm([h("p", {}, text)], label, async () => {
      await run();
      close();
    }, [cancelButton(close)], tone);
    return [form];
  });
}

const updateView = ({ id, name }: SavedView, query: string) =>
  confirmed(t("view.update_title", { name }), t("view.update_text"), t("view.update"), "primary", () => call("PUT", `/views/${id}`, { name, query }));

const deleteView = ({ id, name }: SavedView) =>
  confirmed(t("view.delete_title", { name }), t("view.delete_text"), t("view.delete"), "danger", () => call("DELETE", `/views/${id}`));
