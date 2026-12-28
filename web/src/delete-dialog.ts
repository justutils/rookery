import { call, messageOf } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { lastJob } from "./guest-actions.ts";
import type { Row } from "./guest-state.ts";
import { t } from "./i18n.ts";
import { lacks, privilegeHint } from "./privilege.ts";
import type { Store } from "./store.ts";
import type { Configuration, Snapshot } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

/** The only place that can delete a guest. It says why when it cannot. */
export function deleteCard(row: Row, store: Store, path: string, focus: string): HTMLElement {
  const { node, guest } = row;
  const busy = lastJob(store, node.node.id, guest.status.vmid)?.step ?? "done";
  const lacking = lacks(node, "VM.Allocate");
  const refused = !isOn(node) ? t("guest.node_off") : guest.status.running ? t("error.guest_running") : null;
  return h(
    "section",
    { class: "card", "aria-label": t("delete.title") },
    h("h2", {}, t("delete.title")),
    refused !== null && h("p", { class: "hint" }, refused),
    lacking && privilegeHint(node, "VM.Allocate"),
    h(
      "div",
      { class: "actions" },
      h(
        "button",
        {
          class: "danger", "data-focus": focus, disabled: refused !== null || lacking || busy !== "done" || guest.identity === "",
          onclick: () => confirmDeletion(row, path),
        },
        t("delete.open"),
      ),
    ),
  );
}

function confirmDeletion({ guest }: Row, path: string): void {
  const { name, template } = guest.status;
  openDialog(t("delete.confirm", { name }), (close) => {
    const lost = h("div", { role: "status" }, h("p", { class: "hint" }, t("app.working")));
    const typed = h("input", { autocomplete: "off", autocapitalize: "none", spellcheck: "false", required: true });
    const purge = h("input", { type: "checkbox" });
    const { form, button } = taskForm(
      [
        h("p", {}, t("delete.forever")),
        lost,
        ...(template ? [h("p", { class: "notice" }, t("delete.template"))] : []),
        checkbox(t("delete.purge"), purge),
        field(t("delete.type", { name }), typed),
      ],
      t("delete.submit"),
      async () => {
        await call("DELETE", path, { name: typed.value, identity: guest.identity, purge: purge.checked });
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    button.disabled = true;
    typed.addEventListener("input", () => {
      button.disabled = typed.value !== name;
    });
    void describe(path, lost);
    return [form];
  });
}

/** Names what goes away. If it cannot be read, it says so and the choice stays with the user. */
async function describe(path: string, element: HTMLElement): Promise<void> {
  try {
    const [{ disks }, { snapshots }] = await Promise.all([
      call<Configuration>("GET", `${path}/config`),
      call<{ snapshots: Snapshot[] }>("GET", `${path}/snapshots`),
    ]);
    const own = disks.filter(({ value }) => !value.includes("media=cdrom") || value.includes("cloudinit"));
    element.replaceChildren(
      h("p", {}, t(own.length === 0 ? "delete.no_disks" : "delete.disks")),
      h("ul", { class: "items" }, ...own.map(({ value }) => h("li", {}, h("span", { class: "mono" }, value)))),
      ...(snapshots.length > 0 ? [h("p", {}, t("delete.snapshots", { names: snapshots.map(({ name }) => name).join(", ") }))] : []),
    );
  } catch (error) {
    element.replaceChildren(h("p", { class: "hint" }, messageOf(error)));
  }
}
