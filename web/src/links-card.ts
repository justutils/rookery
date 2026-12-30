import { call, messageOf } from "./api.ts";
import { field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { t } from "./i18n.ts";
import { addressOf, whyClosed } from "./links.ts";
import { drawer } from "./section.ts";
import type { Store } from "./store.ts";
import type { Link } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

/** The buttons that open the web pages of a guest. One that cannot open says why. */
export function linkList({ node, guest }: Row, key: string): HTMLElement {
  return h(
    "ul",
    { class: "pages" },
    ...guest.links.map((link, i) => {
      const target = addressOf(link, guest.networks);
      const closed = whyClosed(target, isOn(node) && guest.status.running);
      if (closed === null && "url" in target) {
        return h(
          "li",
          {},
          h("a", { class: "page-link", href: target.url, target: "_blank", rel: "noopener noreferrer", "data-focus": `${key}-link${i}` }, link.name),
        );
      }
      const why = closed === null ? "" : t(closed);
      return h(
        "li",
        {},
        h("span", { class: "page-link", role: "link", "aria-disabled": "true", title: why }, link.name, h("span", { class: "spoken" }, ` ${why}`)),
      );
    }),
  );
}

export function linksCard(row: Row, store: Store, path: string): HTMLElement {
  const { node, guest } = row;
  const { vmid } = guest.status;
  // The list may have changed since this card was drawn.
  const links = () => store.guests.get(node.node.id)?.guests.find(({ status }) => status.vmid === vmid)?.links ?? guest.links;
  const on = isOn(node) && guest.status.running;
  return h(
    "section",
    { class: "card", "aria-label": t("links.title") },
    h(
      "div",
      { class: "section-head" },
      h("h2", {}, t("links.title")),
      h(
        "div",
        { class: "buttons" },
        h("button", { "data-focus": "links-look", disabled: !on, onclick: () => lookDialog(links, guest.status.name, path) }, t("links.look")),
        h("button", { "data-focus": "links-edit", onclick: () => editDialog(links(), path) }, t("links.edit")),
      ),
    ),
    guest.links.length === 0 ? h("p", { class: "hint" }, t("links.none")) : linkList(row, "links"),
  );
}

function nameInput(value: string): HTMLInputElement {
  return h("input", { required: true, maxlength: 40, autocomplete: "off", value });
}

function editDialog(links: Link[], path: string): void {
  openDialog(t("links.title"), (close) => {
    const rows = h("div", { class: "link-rows" });
    const inputs = new Map<HTMLElement, () => Link>();
    const addRow = ({ name, address }: Link): HTMLInputElement => {
      const nameField = nameInput(name);
      const addressField = h("input", { maxlength: 200, autocomplete: "off", autocapitalize: "none", spellcheck: "false", value: address });
      const row = h(
        "div",
        { class: "link-row", role: "group" },
        field(t("links.name"), nameField),
        field(t("links.address"), addressField),
        h(
          "button",
          {
            type: "button",
            onclick: () => {
              inputs.delete(row);
              row.remove();
              adder.focus();
            },
          },
          t("links.remove"),
        ),
      );
      inputs.set(row, () => ({ name: nameField.value.trim(), address: addressField.value.trim() }));
      rows.append(row);
      return nameField;
    };
    const adder = h("button", { type: "button", onclick: () => addRow({ name: "", address: "" }).focus() }, t("links.add"));
    links.forEach(addRow);
    if (links.length === 0) addRow({ name: "", address: "" });
    const { form } = taskForm(
      [h("p", { class: "hint" }, t("links.address_hint")), rows, h("p", {}, adder)],
      t("links.save"),
      async () => {
        await call("PUT", `${path}/links`, [...inputs.values()].map((read) => read()));
        close();
      },
      [cancelButton(close)],
    );
    return [form];
  });
}

/** Shows what answered. Nothing is added by itself. */
function lookDialog(links: () => Link[], name: string, path: string): void {
  openDialog(t("links.look"), (close) => {
    const content = h("div", { role: "status" }, h("p", {}, t("links.looking")));
    const draw = drawer(content);
    // The whole list is sent each time, so one waits for the other, and what the store does not know yet is kept.
    const added: Link[] = [];
    let saving: Promise<unknown> = Promise.resolve();
    const add = (link: Link): Promise<void> => {
      const mine = saving.then(async () => {
        const known = links();
        const missing = added.filter((one) => !known.some(({ name, address }) => name === one.name && address === one.address));
        await call("PUT", `${path}/links`, [...known, ...missing, link]);
        added.push(link);
      });
      saving = mine.catch(() => undefined);
      return mine;
    };
    const show = (found: Link[]) => {
      if (found.length === 0) return draw(h("p", {}, t("links.found_none")));
      draw(
        h("p", {}, t("links.found")),
        h("div", { class: "link-rows" }, ...found.map((link) => suggestion(link, name, add))),
      );
    };
    call<Link[]>("POST", `${path}/links/suggest`).then(
      (found) => show(found.filter((link) => !links().some((old) => old.address === link.address))),
      (error) => draw(h("p", { class: "alert", role: "alert" }, messageOf(error))),
    );
    return [content, h("div", { class: "buttons" }, cancelButton(close, t("app.close")))];
  });
}

function suggestion(link: Link, name: string, add: (link: Link) => Promise<void>): HTMLElement {
  const input = nameInput(name.slice(0, 40));
  const label = link.address || ":80";
  const { form } = taskForm([field(t("links.name"), input)], t("links.add_named", { address: label }), async () => {
    await add({ name: input.value.trim(), address: link.address });
    form.replaceWith(h("p", {}, `${input.value.trim()} ${label}`));
  });
  return form;
}
