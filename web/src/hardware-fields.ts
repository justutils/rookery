import { addressOf, gatewayOutside, tooLarge } from "./create-rules.ts";
import { choice, field, h } from "./dom.ts";
import { bytes, t } from "./i18n.ts";
import { lacks } from "./privilege.ts";
import type { CreateOptions, NewAddress, NodeView, Storage } from "./types.ts";

export type Control = HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement;

export const tick = (checked: boolean) => h("input", { type: "checkbox", checked });

export function numberInput(value: number | null, min: number, required = true): HTMLInputElement {
  return h("input", { type: "number", min, step: 1, value, required });
}

/** A control with a note below that comes and goes, for what is allowed but may be a mistake. */
export function watched(element: HTMLElement, controls: Control[], text: () => string | null): HTMLElement {
  const note = h("p", { class: "hint", role: "status", hidden: true });
  const update = () => {
    const now = text();
    note.textContent = now;
    note.hidden = now === null;
  };
  for (const control of controls) control.addEventListener("input", update);
  update();
  element.append(note);
  return element;
}

export function storageChoice(storages: Storage[]): HTMLSelectElement {
  const items = storages.map((one): [string, string] => [
    one.name,
    one.total > 0 ? t("create.storage_free", { name: one.name, free: bytes(one.total - one.used) }) : one.name,
  ]);
  // The one with the most space is the likely one.
  const best = [...storages].sort((a, b) => b.total - b.used - (a.total - a.used))[0];
  const control = choice(items, best?.name ?? "");
  control.required = true;
  return control;
}

/** Where the disk goes and how large it is. */
export function diskFields(storages: Storage[], size: number) {
  const storage = storageChoice(storages);
  const disk = numberInput(size, 1);
  const chosen = () => storages.find(({ name }) => name === storage.value);
  const element = h(
    "div",
    { class: "fields" },
    field(t("create.storage"), storage, storages.length === 0 ? t("create.no_storage") : undefined),
    watched(field(t("create.disk"), disk), [storage, disk], () => (tooLarge(disk.valueAsNumber, chosen()) ? t("create.disk_large") : null)),
  );
  return { storage, disk, element };
}

/** `now` is the one in use: the list can lack it, when the token cannot use it. */
export function bridgeField(options: Pick<CreateOptions, "bridges">, node: NodeView, now?: string) {
  const items = options.bridges.map((one): [string, string] => [one.name, one.comment ? `${one.name}, ${one.comment}` : one.name]);
  if (now !== undefined && !items.some(([name]) => name === now)) items.unshift([now, now]);
  const bridge = choice(items, now ?? items[0]?.[0] ?? "");
  bridge.required = now !== "";
  const none = lacks(node, "SDN.Use") ? t("create.bridge_lacks") : t("create.no_bridge");
  return { bridge, element: field(t("create.bridge"), bridge, items.length === 0 ? none : undefined) };
}

export function addressFields(version: "v4" | "v6", ways: [string, string][], selected: string, before?: NewAddress) {
  const kind = version === "v4" ? "IPv4" : "IPv6";
  const way = choice(ways, selected);
  const props = { autocomplete: "off", autocapitalize: "none", spellcheck: "false" };
  const [ip, gw] = before?.type === "static" ? [before.address, before.gateway ?? ""] : ["", ""];
  const address = h("input", { ...props, value: ip });
  const gateway = h("input", { ...props, value: gw });
  const example = version === "v4" ? "192.0.2.21/24" : "2001:db8::21/64";
  const typed = () => ({ address: address.value, gateway: gateway.value });
  const fixed = h(
    "div",
    { class: "fields" },
    field(t("create.address", { kind }), address, t("create.address_hint", { example })),
    watched(field(t("create.gateway", { kind }), gateway), [address, gateway], () => (gatewayOutside(typed()) ? t("create.gateway_outside") : null)),
  );
  const show = () => {
    fixed.hidden = way.value !== "static";
    address.required = !fixed.hidden;
  };
  way.addEventListener("change", show);
  show();
  return { address, gateway, element: h("div", {}, field(t(`create.${version}`), way), fixed), value: (): NewAddress => addressOf(way.value, typed()) };
}

export const NONE = (): [string, string] => ["none", t("create.address_none")];
export const DHCP = (): [string, string] => ["dhcp", t("create.address_dhcp")];
export const AUTO = (): [string, string] => ["auto", t("create.address_auto")];
export const FIXED = (): [string, string] => ["static", t("create.address_static")];
