import { call, messageOf } from "./api.ts";
import { field, h } from "./dom.ts";
import { openDialog, cancelButton, taskForm } from "./form.ts";
import { copier } from "./guests-page.ts";
import { moment, t } from "./i18n.ts";
import { trustCommand } from "./trust-command.ts";
import type { Authority } from "./types.ts";

const PATH = "/settings/authority";

/** The certificate in the settings. */
export function authoritySettings(): HTMLElement {
  const body = h("div", {});
  const said = h("p", { class: "hint", role: "status" });
  const text = h("textarea", { rows: 6, class: "mono", required: true, autocomplete: "off", autocapitalize: "none", spellcheck: "false", placeholder: "-----BEGIN CERTIFICATE-----" });
  const { form } = taskForm([field(t("authority.paste"), text, t("authority.paste_hint"))], t("authority.save"), async () => {
    const found = await call<Authority>("PUT", PATH, { text: text.value });
    text.value = "";
    said.textContent = t("settings.saved");
    show(found);
  });
  const remove = () =>
    openDialog(t("authority.remove_title"), (close) => {
      const { form } = taskForm(
        [h("p", {}, t("authority.remove_note"))],
        t("authority.remove"),
        async () => {
          await call("DELETE", PATH);
          close();
          said.textContent = t("authority.removed");
          show(null);
        },
        [cancelButton(close)],
        "danger",
      );
      return [form];
    });
  const show = (found: Authority | null) => {
    if (!found) {
      body.replaceChildren(form);
      return;
    }
    const expired = found.expires * 1000 < Date.now();
    body.replaceChildren(
      h(
        "dl",
        { class: "values-list" },
        ...[
          [t("authority.name"), found.name],
          [t("authority.expires"), moment(found.expires)],
          [t("authority.fingerprint"), found.fingerprint],
        ].map(([name, value]) => h("div", {}, h("dt", {}, name), h("dd", { class: "mono" }, value))),
      ),
      ...(expired ? [h("p", { class: "alert" }, t("error.authority_expired"))] : []),
      h("div", { class: "actions" }, h("button", { type: "button", class: "danger", "data-focus": "authority-remove", onclick: remove }, t("authority.remove"))),
    );
  };
  call<Authority | null>("GET", PATH).then(show, (error) => {
    said.textContent = messageOf(error);
  });
  return h("section", { class: "card", "aria-label": t("authority.title") }, h("h2", {}, t("authority.title")), h("p", {}, t("authority.about")), body, said);
}

/** The new containers whose page opens with the command in sight. */
const offered = new Set<string>();

export function offerTrust(node: number, vmid: number): void {
  offered.add(`${node}/${vmid}`);
}

/** How to make a container trust the authority. */
export function trustPart(node: number, vmid: number, system: string | null, authority: Authority): HTMLElement {
  const key = `${node}/${vmid}`;
  const command = trustCommand(system, authority.pem);
  const said = h("p", { class: "hint", role: "status" });
  const copy = copier(said);
  return h(
    "details",
    {
      class: "help", open: offered.has(key),
      ontoggle: (event) => {
        // A new drawing leaves it as it was.
        if ((event.target as HTMLDetailsElement).open) offered.add(key);
        else offered.delete(key);
      },
    },
    h("summary", {}, t("authority.trust", { name: authority.name })),
    h("p", {}, t(command === null ? "authority.unknown" : "authority.run")),
    h("pre", { class: "mono", tabindex: 0 }, command ?? authority.pem),
    h("button", { type: "button", onclick: () => void copy(command ?? authority.pem).then(() => {
      // The whole text is too long to be said again.
      if (said.textContent !== t("guests.not_copied")) said.textContent = t("authority.copied");
    }) }, t("authority.copy")),
    said,
  );
}
