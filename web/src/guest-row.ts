import { h, icon } from "./dom.ts";
import { guestAddress, guestKey, guestWork, presentRow } from "./guest-actions.ts";
import { describeGuest, type Row } from "./guest-state.ts";
import { ICONS } from "./icons.ts";
import { percent, t } from "./i18n.ts";
import { type Item, itemButton, menuButton } from "./menu.ts";
import type { Store } from "./store.ts";
import type { GuestStatus } from "./types.ts";

export const kindIcon = ({ kind }: Pick<GuestStatus, "kind">, tone = "") =>
  h("span", { class: `kind ${tone}`.trim(), "aria-hidden": "true" }, icon(ICONS[kind]));

/** A thin bar, from 0 to 1. The number is beside it. */
export function meter(share: number, tone: 1 | 2): HTMLElement {
  const fill = h("div", { class: `fill tone-${tone}` });
  fill.style.setProperty("width", `${Math.min(Math.max(share, 0), 1) * 100}%`);
  return h("div", { class: "meter", "aria-hidden": "true" }, fill);
}

const usage = (name: string, share: number, tone: 1 | 2) =>
  h("div", { class: `usage of-${tone}` }, h("span", {}, `${name} ${percent(share)}`), meter(share, tone));

export const memoryShare = ({ memory_used, memory_total }: GuestStatus) => (memory_total > 0 ? memory_used / memory_total : 0);

interface Extra {
  /** Beside the use. */
  network: HTMLElement;
  /** Below the name. */
  tags: HTMLElement | null;
  /** Below everything. */
  below: HTMLElement | null;
  /** In place of the icon, while many are chosen. */
  pick: HTMLElement | null;
}

/** One guest in a list. Without `extra` it is the short one, which starts and stops nothing. */
export function guestRow(row: Row, store: Store, extra?: Extra): HTMLElement {
  const { node, guest } = row;
  const { status } = guest;
  const { label, tone } = describeGuest(guest);
  const key = guestKey(node.node.id, status.vmid);
  const href = guestAddress(node.node.id, status.vmid);
  const live = guest.state === "running" && !status.template;
  const { busy, console, notes } = guestWork(row, store);
  const items = (): Item[] => {
    const now = guestWork(presentRow(row, store), store);
    return [
      ...(now.console ? [now.console] : []),
      ...(extra ? now.power : []),
      { label: t("guest.details"), icon: "note", href },
    ];
  };
  const direct = extra && console && itemButton(console);
  if (direct) {
    direct.className = "tool";
    direct.replaceChildren(icon(ICONS.console));
    direct.setAttribute("aria-label", console.label);
    direct.title = console.refused ?? console.label;
  }
  return h(
    "li",
    {
      class: ["guest-row", !live && "off", tone === "error" && "error", extra && "full"].filter(Boolean).join(" "),
      "aria-label": status.name,
      "data-focus": `${key}-card`,
      tabindex: -1,
    },
    extra?.pick ?? kindIcon(status, live ? "on" : ""),
    h(
      "div",
      { class: "guest-name" },
      h("a", { href }, status.name),
      h(
        "p",
        { class: "facts" },
        h("span", {}, String(status.vmid)),
        h("span", {}, t(`power.${status.kind}`)),
        busy ?? h("span", { class: `state plain ${tone}` }, t(label)),
      ),
      extra?.tags,
    ),
    live ? usage(t("server.cpu"), status.cpu, 1) : h("span", { class: "of-1" }),
    live ? usage(t("server.memory"), memoryShare(status), 2) : h("span", { class: "of-2" }),
    extra?.network,
    h("div", { class: "row-tools" }, direct, menuButton(t("app.actions_of", { name: status.name }), `${key}-more`, items)),
    h("div", { class: "row-notes" }, extra?.below, ...notes),
  );
}
