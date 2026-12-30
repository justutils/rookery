import { call } from "./api.ts";
import { withOptions } from "./disks-section.ts";
import { field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { AUTO, addressFields, bridgeField, DHCP, FIXED, NONE } from "./hardware-fields.ts";
import { t } from "./i18n.ts";
import { lacks, privilegeHint } from "./privilege.ts";
import type { Card, Configuration, NewAddress } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

const NEEDS = ["VM.Config.Network", "SDN.Use"];

/** The network cards as they are in the configuration. */
export function cardList(row: Row, configuration: Configuration, path: string, busy: boolean, saved: (configuration: Configuration) => void): HTMLElement {
  const { node } = row;
  const refused = !isOn(node) || busy || NEEDS.some((privilege) => lacks(node, privilege));
  return h(
    "div",
    { class: "card" },
    h("h3", {}, t("card.title")),
    configuration.networks.length === 0 && h("p", { class: "hint" }, t("card.none")),
    h(
      "ul",
      { class: "items hardware" },
      ...configuration.networks.map((card) =>
        h(
          "li",
          {},
          h(
            "div",
            {},
            h("strong", {}, card.name),
            h("span", {}, ` ${card.bridge || t("card.no_bridge")}`),
            card.vlan !== null && h("span", {}, ` VLAN ${card.vlan}`),
            configuration.pending.includes(card.name) && h("span", { class: "waits" }, t("config.after_restart")),
            h("div", { class: "hint" }, [card.mac, spell("IPv4", card.v4), spell("IPv6", card.v6)].filter((one) => one !== "").join(", ")),
          ),
          h(
            "button",
            { type: "button", disabled: refused, "data-focus": `card-${card.name}`, "aria-label": t("card.change_named", { name: card.name }), onclick: () => cardDialog(row, card, configuration.digest, path, saved) },
            t("card.change"),
          ),
        ),
      ),
    ),
    privilegeHint(node, NEEDS),
  );
}

function spell(kind: string, address: NewAddress | null): string {
  if (address === null || address.type === "none") return "";
  if (address.type === "static") return address.address;
  return `${kind} ${address.type === "dhcp" ? "DHCP" : "SLAAC"}`;
}

function cardDialog({ node, guest }: Row, card: Card, digest: string, path: string, saved: (configuration: Configuration) => void): void {
  openDialog(t("card.dialog", { name: card.name }), (close) => {
    const body = h("div", {}, h("p", { class: "hint", role: "status" }, t("create.loading")));
    void withOptions(node.node.id, "bridges", body, (options) => {
      const { bridge, element } = bridgeField(options, node, card.bridge);
      const vlan = h("input", { type: "number", min: 1, max: 4094, step: 1, value: card.vlan });
      const fixed = card.v4 && card.v6;
      const v4 = fixed && addressFields("v4", [DHCP(), FIXED(), NONE()], card.v4!.type, card.v4!);
      const v6 = fixed && addressFields("v6", [NONE(), DHCP(), AUTO(), FIXED()], card.v6!.type, card.v6!);
      const { form } = taskForm(
        [
          element,
          field(t("create.vlan"), vlan, t("card.vlan_hint")),
          ...(v4 && v6 ? [v4.element, v6.element] : [h("p", { class: "hint" }, t("card.vm_address"))]),
          ...(guest.status.running ? [h("p", { class: "hint" }, t("card.running"))] : []),
        ],
        t("config.save"),
        async () => {
          const wanted = {
            ...card, bridge: bridge.value, vlan: Number.isNaN(vlan.valueAsNumber) ? null : vlan.valueAsNumber,
            v4: v4 ? v4.value() : null, v6: v6 ? v6.value() : null, digest,
          };
          saved(await call<Configuration>("PUT", `${path}/networks/${card.name}`, wanted));
          close();
        },
        [cancelButton(close)],
      );
      return form;
    });
    return [body];
  });
}
