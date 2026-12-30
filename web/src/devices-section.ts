import { call } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { tick } from "./hardware-fields.ts";
import { t } from "./i18n.ts";
import { rootFields } from "./password-dialog.ts";
import type { Configuration, Feature, Hardware } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

export const FEATURES: readonly Feature[] = ["keyctl", "fuse", "mknod"];

/** What only root@pam can give to a container. */
export function deviceFields(before: Pick<Hardware, "devices" | "features">) {
  const devices = h("textarea", { rows: 3, autocomplete: "off", autocapitalize: "none", spellcheck: "false", placeholder: "/dev/ttyUSB0" }, before.devices.join("\n"));
  const features = FEATURES.map((name) => [name, tick(before.features.includes(name))] as const);
  return {
    devices,
    elements: [
      field(t("devices.list"), devices, t("devices.list_hint")),
      h("fieldset", {}, h("legend", {}, t("devices.features")), ...features.map(([name, box]) => checkbox(t(`devices.${name}`), box))),
    ],
    value: () => ({
      devices: devices.value.split("\n").map((line) => line.trim()).filter((line) => line !== ""),
      features: features.filter(([, box]) => box.checked).map(([name]) => name),
    }),
  };
}

export function deviceList(row: Row, configuration: Configuration, path: string, busy: boolean, saved: (configuration: Configuration) => void): HTMLElement | null {
  const { hardware, pending } = configuration;
  if (!hardware) return null;
  const waits = pending.some((name) => /^dev\d+$/.test(name) || name === "features");
  const features = hardware.features.map((name) => t(`devices.${name}`)).join(", ");
  return h(
    "div",
    { class: "card" },
    h(
      "div",
      { class: "section-head" },
      h("h3", {}, t("devices.title"), waits && h("span", { class: "waits" }, t("config.after_restart"))),
      h("button", { type: "button", disabled: !isOn(row.node) || busy, "data-focus": "devices", onclick: () => dialog(row, configuration, hardware, path, saved) }, t("devices.change")),
    ),
    h("p", {}, t(hardware.privileged ? "devices.privileged" : "devices.unprivileged")),
    hardware.devices.length > 0 && h("ul", { class: "items" }, ...hardware.devices.map((device) => h("li", {}, h("span", { class: "mono" }, device)))),
    features !== "" && h("p", {}, features),
  );
}

function dialog({ node, guest }: Row, { digest }: Configuration, hardware: Hardware, path: string, saved: (configuration: Configuration) => void): void {
  const root = rootFields(node.node.name);
  const fields = deviceFields(hardware);
  openDialog(
    t("devices.dialog", { name: guest.status.name }),
    (close) => {
      const { form } = taskForm(
        [
          ...fields.elements,
          h("p", { class: "notice" }, t("root.risk")),
          ...(guest.status.running ? [h("p", { class: "hint" }, t("devices.restart"))] : []),
          ...root.elements,
        ],
        t("config.save"),
        async () => {
          try {
            saved(await call<Configuration>("PUT", `${path}/devices`, { ...fields.value(), digest, proof: root.proof() }));
            close();
          } catch (error) {
            if (!root.asksCode(error)) throw error;
          }
        },
        [cancelButton(close)],
      );
      return [form];
    },
    root.clear,
  );
}
