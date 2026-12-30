import { call } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { copier } from "./guests-page.ts";
import { isKey, t } from "./i18n.ts";
import { privilegeHint } from "./privilege.ts";
import type { Store } from "./store.ts";
import { FIRST_PRIVILEGES, fitsGuest, grouped, lacking, placeOf, readPlace } from "./token-rules.ts";
import type { ApiGrant, ApiPrivilege, ApiToken } from "./types.ts";

interface Grant extends Pick<ApiGrant, "node_id" | "vmid" | "privileges"> {
  /** It was there before, for this very place. */
  kept?: boolean;
}

interface Editor {
  element: HTMLElement;
  read: () => Grant;
}

/** Creates a token, or changes one. */
export function tokenDialog(store: Store, privileges: ApiPrivilege[], token: ApiToken | null, done: () => void): void {
  openDialog(token ? t("token.edit_title", { name: token.name }) : t("token.new"), (close) => {
    const body = h("div");
    const name = h("input", {
      type: "text", required: true, minlength: 2, maxlength: 60, pattern: "[A-Za-z][A-Za-z0-9._\\-]+",
      autocomplete: "off", autocapitalize: "none", spellcheck: "false", autofocus: true,
    });
    const expiry = h("input", { type: "date", value: token?.expires_at ? dayOf(token.expires_at) : "" });
    const password = h("input", { type: "password", autocomplete: "current-password", required: true });
    const lacks = h("div", { class: "notes" });
    const editors = new Set<Editor>();
    const list = h("div", { class: "grants" });

    const refresh = () => {
      const missing = lacking([...editors].map((one) => one.read()), store.nodes ?? []);
      lacks.replaceChildren(
        ...missing.map(([view, names]) => h("div", { class: "notice" }, h("b", {}, view.node.name), privilegeHint(view, names))),
      );
      for (const button of list.querySelectorAll<HTMLElement>(".remove-grant")) button.hidden = editors.size < 2;
    };
    const add = (grant: Grant) => {
      const editor = grantEditor(store, privileges, grant, refresh, () => {
        editors.delete(editor);
        editor.element.remove();
        refresh();
        more.focus();
      });
      editors.add(editor);
      list.append(editor.element);
      refresh();
      return editor;
    };
    const more = h(
      "button",
      { type: "button", class: "more", onclick: () => add({ node_id: null, vmid: null, privileges: [] }).element.querySelector("select")!.focus() },
      t("token.add_permission"),
    );
    // One for a guest that is gone would now go to the guest that has its ID.
    const kept = token?.grants.filter(({ ended }) => !ended);
    for (const grant of kept ?? [{ node_id: null, vmid: null, privileges: FIRST_PRIVILEGES }]) add({ ...grant, kept: kept !== undefined });
    if (editors.size === 0) add({ node_id: null, vmid: null, privileges: [] });

    const { form } = taskForm(
      [
        ...(token ? [] : [field(t("form.name"), name, t("token.name_hint"))]),
        field(t("token.expiry"), expiry, t("token.expiry_hint")),
        ...(kept && kept.length < token!.grants.length ? [h("p", { class: "notice" }, t("token.ended_drop"))] : []),
        list,
        more,
        lacks,
        field(t("app.password"), password, t("token.password_hint")),
      ],
      token ? t("form.save") : t("token.create"),
      async () => {
        const input = {
          name: token?.name ?? name.value,
          expires_at: expiry.value ? endOf(expiry.value) : null,
          grants: [...editors].map((one) => one.read()),
          password: password.value,
        };
        if (token) {
          await call("PUT", `/tokens/${token.id}`, input);
          close();
        } else {
          const { secret } = await call<{ secret: string }>("POST", "/tokens", input);
          body.replaceChildren(secretView(input.name, secret, close));
          body.querySelector("button")!.focus();
        }
        done();
      },
      [cancelButton(close)],
    );
    body.append(form);
    return [body];
  });
}

/** One place with its privileges. */
function grantEditor(store: Store, privileges: ApiPrivilege[], grant: Grant, changed: () => void, remove: () => void): Editor {
  const place = h("select", {}, h("option", { value: "" }, t("token.everything")));
  for (const { node } of store.nodes ?? []) {
    const guests = store.guests.get(node.id)?.guests ?? [];
    place.append(
      h(
        "optgroup",
        { label: node.name },
        h("option", { value: placeOf({ node_id: node.id, vmid: null }) }, t("token.whole_node", { node: node.name })),
        ...guests.map(({ status }) =>
          h("option", { value: placeOf({ node_id: node.id, vmid: status.vmid }) }, t("token.guest", { name: status.name, id: status.vmid, node: node.name })),
        ),
      ),
    );
  }
  place.value = placeOf(grant);
  let moved = false;
  const boxes = new Map<string, HTMLInputElement>();
  const box = ({ name, open }: ApiPrivilege) => {
    const input = h("input", { type: "checkbox", value: name, disabled: !open, checked: open && grant.privileges.includes(name), onchange: changed });
    if (open) boxes.set(name, input);
    const key = `privilege.${name}`;
    const label = checkbox(name, input);
    label.lastElementChild!.append(h("span", { class: "hint" }, isKey(key) ? t(key) : t("token.closed")));
    return label;
  };
  const section = ([name, all]: [string, ApiPrivilege[]]) =>
    h("fieldset", { class: "privileges" }, h("legend", {}, name), ...all.map(box));
  const hint = h("p", { class: "hint" }, t("token.guest_hint"));
  const closed = privileges.filter(({ open }) => !open);
  const show = () => {
    const guest = readPlace(place.value).vmid !== null;
    hint.hidden = !guest;
    for (const [name, input] of boxes) {
      input.disabled = guest && !fitsGuest(name);
      if (input.disabled) input.checked = false;
    }
  };
  place.addEventListener("change", () => {
    moved = true;
    show();
    changed();
  });
  const element = h(
    "fieldset",
    { class: "grant" },
    h("legend", { class: "spoken" }, t("token.permission")),
    field(t("token.place"), place),
    hint,
    ...grouped(privileges.filter(({ open }) => open)).map(section),
    h("details", { class: "help" }, h("summary", {}, t("token.closed_title", { count: closed.length })), ...grouped(closed).map(section)),
    h("button", { type: "button", class: "remove-grant", onclick: remove }, t("token.remove_permission")),
  );
  show();
  return {
    element,
    read: () => ({
      ...readPlace(place.value),
      kept: grant.kept === true && !moved,
      privileges: [...boxes].filter(([, input]) => input.checked).map(([name]) => name),
    }),
  };
}

/** The only time that the secret can be read. */
function secretView(name: string, secret: string, close: () => void): HTMLElement {
  const said = h("p", { class: "spoken", role: "status" });
  const copy = copier(said);
  const id = `rookery@pve!${name}`;
  const header = `Authorization: PVEAPIToken=${id}=${secret}`;
  const row = (label: string, value: string) =>
    h(
      "div",
      { class: "field" },
      h("div", { class: "section-head" }, h("b", {}, label), h("button", { type: "button", class: "copy", "aria-label": t("guests.copy_of", { text: label }), onclick: () => void copy(value) }, t("guests.copy"))),
      h("pre", { tabindex: 0, class: "secret" }, value),
    );
  return h(
    "div",
    { class: "secrets" },
    h("p", { class: "notice" }, t("token.once")),
    row(t("form.token_id"), id),
    row(t("form.token_secret"), secret),
    row(t("token.header"), header),
    row(t("token.header_pdm"), `Authorization: PDMAPIToken=rookery@pdm!${name}:${secret}`),
    row(t("token.example"), `curl -H '${header}' ${location.origin}/api2/json/nodes`),
    h("p", { class: "hint" }, t("token.example_hint")),
    said,
    h("div", { class: "buttons" }, cancelButton(close, t("app.close"))),
  );
}

const two = (value: number) => String(value).padStart(2, "0");

/** The day of a moment, as a field for days wants it. */
function dayOf(seconds: number): string {
  const date = new Date(seconds * 1000);
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
}

/** The last second of a day, here. */
function endOf(day: string): number {
  return Math.floor(new Date(`${day}T23:59:59`).getTime() / 1000);
}
