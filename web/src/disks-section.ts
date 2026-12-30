import { call, messageOf } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { diskFields, numberInput, tick } from "./hardware-fields.ts";
import { language, t } from "./i18n.ts";
import { lacks, privilegeHint } from "./privilege.ts";
import type { Configuration, CreateOptions, DiskView } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

const NEEDS = ["VM.Config.Disk", "Datastore.AllocateSpace"];

/** The disks of a guest. They only grow: Proxmox cannot make one smaller. */
export function diskList(row: Row, configuration: Configuration, path: string, busy: boolean): HTMLElement {
  const { node, guest } = row;
  const refused = !isOn(node) || busy || NEEDS.some((privilege) => lacks(node, privilege));
  const waits = (name: string) => configuration.pending.includes(name);
  return h(
    "div",
    { class: "card" },
    h(
      "div",
      { class: "section-head" },
      h("h3", {}, t("config.disks")),
      !guest.status.template &&
        h("button", { type: "button", disabled: refused, "data-focus": "disk-new", onclick: () => addDialog(row, configuration, path) }, t("disk.add")),
    ),
    configuration.disks.length === 0 && h("p", { class: "hint" }, t("disk.none")),
    h(
      "ul",
      { class: "items hardware" },
      ...configuration.disks.map((disk) =>
        h(
          "li",
          {},
          h(
            "div",
            {},
            h("strong", {}, disk.name),
            disk.gib !== null && h("span", {}, ` ${size(disk.gib)}`),
            disk.mount !== null && h("span", {}, ` ${disk.mount}`),
            waits(disk.name) && h("span", { class: "waits" }, t("config.after_restart")),
            h("div", { class: "hint mono" }, disk.value),
          ),
          disk.can_grow && !guest.status.template &&
            h(
              "button",
              { type: "button", disabled: refused, "data-focus": `disk-${disk.name}`, "aria-label": t("disk.grow_named", { name: disk.name }), onclick: () => growDialog(row, disk, configuration.digest, path) },
              t("disk.grow"),
            ),
        ),
      ),
    ),
    privilegeHint(node, NEEDS),
  );
}

const size = (gib: number) => t("disk.gib", { size: new Intl.NumberFormat(language, { maximumFractionDigits: 1 }).format(gib) });

function growDialog({ guest }: Row, disk: DiskView, digest: string, path: string): void {
  openDialog(t("disk.grow_title", { name: disk.name }), (close) => {
    const gib = numberInput(null, 1);
    const { form } = taskForm(
      [
        field(t("create.grow"), gib, disk.gib === null ? undefined : t("create.grow_hint", { size: size(disk.gib) })),
        h("p", { class: "hint" }, t("disk.only_grows")),
        guest.status.kind === "vm" && h("p", { class: "hint" }, t("disk.grow_inside")),
      ].filter((one) => one !== false),
      t("disk.grow"),
      async () => {
        await call("POST", `${path}/disks/${disk.name}/grow`, { gib: gib.valueAsNumber, digest });
        close();
      },
      [cancelButton(close)],
    );
    return [form];
  });
}

function addDialog({ node, guest }: Row, { digest }: Configuration, path: string): void {
  const container = guest.status.kind === "container";
  openDialog(t("disk.add"), (close) => {
    const body = h("div", {}, h("p", { class: "hint", role: "status" }, t("create.loading")));
    void withOptions(node.node.id, "storages", body, (options) => {
      const { storage, disk, element } = diskFields(container ? options.containers : options.vms, 8);
      const mount = h("input", { autocomplete: "off", autocapitalize: "none", spellcheck: "false", required: true, placeholder: "/data" });
      const backup = tick(!container);
      const { form } = taskForm(
        [
          element,
          ...(container ? [field(t("disk.mount"), mount, t("disk.mount_hint"))] : [h("p", { class: "hint" }, t("disk.add_inside"))]),
          checkbox(t("disk.backup"), backup),
        ],
        t("disk.add"),
        async () => {
          const wanted = { storage: storage.value, gib: disk.valueAsNumber, mount: container ? mount.value.trim() : null, backup: backup.checked, digest };
          await call("POST", `${path}/disks`, wanted);
          close();
        },
        [cancelButton(close)],
      );
      return form;
    });
    return [body];
  });
}

/** Fills a dialog once the server has said what it offers. */
export async function withOptions(node: number, only: "storages" | "bridges", body: HTMLElement, build: (options: CreateOptions) => HTMLElement): Promise<void> {
  try {
    body.replaceChildren(build(await call<CreateOptions>("GET", `/nodes/${node}/create-options?only=${only}`)));
    body.querySelector<HTMLElement>("select, input")?.focus();
  } catch (error) {
    body.replaceChildren(h("p", { class: "alert", role: "alert" }, messageOf(error)));
  }
}
