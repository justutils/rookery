import { agentCommand, type Invitation } from "./agent-command.ts";
import { call } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { copier } from "./guests-page.ts";
import { t } from "./i18n.ts";
import type { Store } from "./store.ts";

/** Shows the command that installs the agent, and waits for its first report. */
export async function installAgent(store: Store, node: number, vmid: number, name: string, allowed: boolean): Promise<void> {
  const reported = () => store.guestUpdates.find((one) => one.node_id === node && one.vmid === vmid)?.checked_at ?? null;
  const before = reported();
  const invitation = await call<Invitation>("POST", `/nodes/${node}/guests/${vmid}/agent`);
  let stop = () => {};
  openDialog(t("agent.install_title", { name }), (close) => {
    const address = h("input", { value: invitation.address ?? "", autocomplete: "off", autocapitalize: "none", spellcheck: "false" });
    const updates = h("input", { type: "checkbox", role: "switch", checked: allowed });
    const command = h("pre", { class: "mono command", tabindex: 0 });
    const said = h("p", { class: "hint", role: "status" }, t("agent.waiting"));
    const spoken = h("p", { class: "hint", role: "status" });
    const write = copier(spoken);
    const copy = h("button", { type: "button", class: "primary", onclick: () => void write(command.textContent).then(() => {
      // The whole text is too long to be said again.
      if (spoken.textContent !== t("guests.not_copied")) spoken.textContent = t("authority.copied");
    }) }, t("agent.copy"));
    const cancel = cancelButton(close);
    const missing = h("p", { class: "notice" }, t("agent.write_address"));
    const show = () => {
      const text = agentCommand(invitation, address.value, updates.checked);
      command.textContent = text;
      command.hidden = copy.hidden = said.hidden = text === null;
      missing.hidden = text !== null;
    };
    address.addEventListener("input", show);
    updates.addEventListener("change", show);
    show();
    stop = store.onChange(() => {
      if (reported() === before) return;
      stop();
      said.textContent = t("agent.works");
      said.className = "state ok";
      cancel.textContent = t("app.close");
    });
    return [h(
      "div",
      { class: "stack" },
      h("p", {}, t("agent.install_text")),
      field(t("agent.address"), address),
      missing,
      checkbox(t("agent.allow"), updates),
      h("p", { class: "hint" }, t("agent.allow_hint")),
      command,
      said,
      spoken,
      h("div", { class: "buttons" }, cancel, copy),
    )];
  }, () => stop());
}

/** Takes the key away. The agent itself goes only from inside the guest. */
export function removeAgent(path: string, name: string): void {
  openDialog(t("agent.remove_title", { name }), (close) => {
    const { form } = taskForm(
      [h("p", {}, t("agent.remove_text")), h("pre", { class: "mono" }, "rookery-agent remove")],
      t("agent.remove_now"),
      async () => {
        await call("DELETE", `${path}/agent`);
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    return [form];
  });
}
