import { h } from "../dom.ts";
import { bytes, percent, t } from "../i18n.ts";
import { privilegeHint } from "../privilege.ts";
import type { Store } from "../store.ts";
import type { Widget } from "../types.ts";
import { groups } from "./groups.ts";
import type { WidgetView } from "./scope.ts";

const ALMOST_FULL = 0.9;

export function diskWidget(widget: Widget, store: Store): WidgetView {
  return groups(widget, store, (view, readings) => {
    if (!readings?.slow) return { at: undefined, content: [h("p", { class: "hint" }, t("metric.none"))] };
    const storages = readings.slow.storages ?? [];
    // Without the privilege Proxmox gives an empty list, not an error.
    const bars = storages.length > 0
      ? storages.map((storage) => bar(storage.name, storage.used, storage.total))
      : [bar(t("disk.system"), readings.root_used, readings.root_total)];
    const hint = storages.length === 0 && privilegeHint(view, "Datastore.Audit");
    return { at: readings.slow.at, content: hint ? [...bars, hint] : bars };
  });
}

function bar(name: string, used: number, total: number): HTMLElement {
  const share = total > 0 ? Math.min(used / total, 1) : 0;
  const full = share >= ALMOST_FULL;
  const fill = h("div", { class: "fill" });
  fill.style.setProperty("width", `${share * 100}%`);
  return h(
    "div",
    { class: full ? "disk full" : "disk" },
    h("p", { class: "disk-name" }, h("span", {}, name), h("b", {}, percent(share))),
    h("div", { class: "meter", "aria-hidden": "true" }, fill),
    h(
      "p",
      { class: "hint" },
      t("disk.used", { used: bytes(used), total: bytes(total) }),
      full && h("b", { class: "warning" }, ` ${t("disk.almost_full")}`),
    ),
  );
}
