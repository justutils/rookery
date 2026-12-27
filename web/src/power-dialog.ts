import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";
import type { PveNode, ShutdownPreview } from "./types.ts";

export function confirmPower(node: PveNode, action: "shutdown" | "reboot"): void {
  const title = t(action === "reboot" ? "power.reboot_title" : "power.shutdown_title", {
    name: node.name,
  });
  openDialog(title, (close) => {
    const guests = h("div", { "aria-live": "polite" }, h("p", {}, t("app.working")));
    const panel = t(action === "reboot" ? "power.panel_reboot" : "power.panel_shutdown");
    const { form, button } = taskForm(
      [guests, ...(node.hosts_panel ? [h("p", { class: "notice" }, panel)] : [])],
      t(action === "reboot" ? "nodes.reboot" : "nodes.shutdown"),
      async () => {
        await call("POST", `/nodes/${node.id}/${action}`);
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    // Nobody should confirm before reading what will stop.
    button.disabled = true;
    void call<ShutdownPreview>("GET", `/nodes/${node.id}/shutdown-preview`).then(
      (preview) => guests.replaceChildren(...guestList(preview)),
      (error) => {
        const message = t("power.failed", { message: messageOf(error) });
        guests.replaceChildren(h("p", { class: "notice" }, message));
      },
    ).finally(() => {
      button.disabled = false;
    });
    return [form];
  });
}

function guestList({ running }: ShutdownPreview): HTMLElement[] {
  if (running === null) return [h("p", { class: "notice" }, t("power.unknown"))];
  if (running.length === 0) return [h("p", {}, t("power.none"))];
  const items = running.map((guest) =>
    h(
      "li",
      {},
      h("span", { class: "mono" }, String(guest.vmid)),
      h("span", { class: "guest" }, guest.name),
      h("span", { class: "hint" }, t(`power.${guest.kind}`)),
    ),
  );
  return [h("p", {}, t("power.running")), h("ul", { class: "guests" }, ...items)];
}
