import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { type Key, t } from "./i18n.ts";
import { networkWarning } from "./power-dialog.ts";
import { lacks } from "./privilege.ts";
import type { Store } from "./store.ts";
import { openTaskLog } from "./task-log.ts";
import type { GuestAction, Job } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

/** Names a guest in `data-focus`, where a dash has its own meaning. */
export function guestKey(node: number, vmid: number): string {
  return `g${node}_${vmid}`;
}

export function guestAddress(node: number, vmid: number): string {
  return `#/guests/${node}/${vmid}`;
}

/** Refusals of the last click, so that a row that is drawn again still shows them. */
const refusals = new Map<string, string>();

/** The last thing that Rookery did to a guest. The older ones no longer matter. */
export function lastJob(store: Store, node: number, vmid: number): Job | undefined {
  return store.jobs.filter((job) => job.node_id === node && job.vmid === vmid).at(-1);
}

/** What can be done to a guest now, what is being done, and what went wrong. `compact` has only the main one, and without `power` nothing starts or stops it. */
export function guestActions(row: Row, store: Store, { compact, power = true }: { compact: boolean; power?: boolean }): HTMLElement {
  const { node, guest } = row;
  const id = guestKey(node.node.id, guest.status.vmid);
  const path = `/nodes/${node.node.id}/guests/${guest.status.vmid}`;
  const refusal = h("p", { class: "alert", role: "alert", hidden: !refusals.has(id) }, refusals.get(id));
  const refuse = (message: string | null) => {
    if (message === null) refusals.delete(id);
    else refusals.set(id, message);
    refusal.textContent = message;
    refusal.hidden = message === null;
  };

  // A part that looks the same is not drawn again, so what it knew can be old.
  const present = (): Row => {
    const view = store.nodes?.find((view) => view.node.id === node.node.id) ?? node;
    const guests = store.guests.get(node.node.id)?.guests;
    return { node: view, guest: guests?.find(({ status }) => status.vmid === guest.status.vmid) ?? guest };
  };
  const start = async (button: HTMLButtonElement) => {
    refuse(null);
    const row = present();
    if (!isOn(row.node) && store.settings.node_off === "ask") return confirmNode(row, path);
    button.disabled = true;
    try {
      await call("POST", `${path}/start`, {});
    } catch (error) {
      refuse(messageOf(error));
    } finally {
      button.disabled = false;
    }
  };
  const button = (action: GuestAction, label = t(`action.${action}`), disabled = false) => {
    const element = h(
      "button",
      {
        class: action === "start" ? "primary" : null,
        "data-focus": `${id}-${action}`,
        disabled,
        onclick: () => {
          refuse(null);
          if (action === "start") void start(element);
          else confirmAction(present(), action, path);
        },
      },
      label,
    );
    return element;
  };

  const parts: (HTMLElement | null)[] = [];
  const job = lastJob(store, node.node.id, guest.status.vmid);
  const lacking = lacks(node, "VM.PowerMgmt");
  if (job && job.step !== "done") {
    parts.push(h("span", { class: "state busy", role: "status" }, stepText(job, node.node.name)));
    if (power && job.action === "shutdown" && !compact) parts.push(button("stop", undefined, lacking));
  } else if (power && !guest.status.template) {
    const name = node.node.name;
    if (!isOn(node)) {
      const choice = store.settings.node_off;
      const refused = choice === "never" ? t("action.node_off", { node: name }) : node.node.mac ? null : t("action.no_mac", { node: name });
      const label = choice === "automatic" && refused === null ? t("action.start_with", { node: name }) : undefined;
      parts.push(button("start", label, refused !== null || lacking), refused === null ? null : h("p", { class: "hint" }, refused));
    } else if (guest.status.running) {
      const all: GuestAction[] = compact ? ["shutdown"] : ["shutdown", "reboot", "stop"];
      parts.push(...all.map((action) => button(action, undefined, lacking)));
    } else {
      parts.push(button("start", undefined, lacking));
    }
  }
  const names = power && lacking ? ["VM.PowerMgmt"] : [];
  if (isOn(node) && guest.status.running) {
    const refused = lacks(node, "VM.Console");
    if (refused) names.push("VM.Console");
    const href = `/console.html?node=${node.node.id}&guest=${guest.status.vmid}`;
    parts.push(
      refused
        ? h("span", { class: "page-link", role: "link", "aria-disabled": "true" }, t("console.open"))
        : h("a", { class: "page-link", href, target: "_blank", "data-focus": `${id}-console` }, t("console.open")),
    );
  }
  if (names.length > 0 && !guest.status.template) parts.push(h("p", { class: "hint" }, t("action.lacks", { names: names.join(", ") })));
  if (job && job.step === "done" && job.outcome !== "ok") parts.push(outcome(job, id, refuse));
  return h("div", { class: "guest-actions" }, ...parts, refusal);
}

function stepText(job: Job, node: string): string {
  if (job.step === "waiting_for_node") return t("job.waiting_for_node", { node });
  return t(`job.${job.action}`, { detail: job.detail });
}

function actionName(job: Job): string {
  const power = ["start", "shutdown", "stop", "reboot"].includes(job.action);
  const key: Key = power ? `action.${job.action as GuestAction}` : `job.${job.action}`;
  return t(key, { detail: job.detail });
}

/** What Rookery is doing to a guest that is not in the list, or how it went. Null if it did nothing to it. */
export function jobOfAbsent(store: Store, node: number, vmid: number, title: "h1" | "h2" = "h1"): HTMLElement | null {
  const job = lastJob(store, node, vmid);
  if (!job) return null;
  const said = h("p", { class: "alert", role: "alert", hidden: true });
  const refuse = (message: string) => {
    said.textContent = message;
    said.hidden = false;
  };
  const text = job.step !== "done" ? h("span", { class: "state busy", role: "status" }, stepText(job, ""))
    : job.outcome !== "ok" && outcome(job, guestKey(node, vmid), refuse);
  if (!text) return null;
  return h("section", { class: "card", "aria-label": job.guest_name }, h(title, {}, job.guest_name), text, said);
}

/** The guests that are being made, or that could not be made. They are in no list of Proxmox. */
export function creations(store: Store): HTMLElement[] {
  const last = new Map(store.jobs.map((job) => [guestKey(job.node_id, job.vmid), job]));
  return [...last.values()].flatMap((job) => {
    if (job.action !== "create" && job.action !== "clone") return [];
    const guests = store.guests.get(job.node_id);
    if (guests?.guests.some(({ status }) => status.vmid === job.vmid)) return [];
    return jobOfAbsent(store, job.node_id, job.vmid, "h2") ?? [];
  });
}

/** An action that did not end well. It stays until someone puts it away. */
function outcome(job: Job, id: string, refuse: (message: string) => void): HTMLElement {
  const message = [job.reason && t(`job.${job.reason}`), job.message].filter(Boolean).join(" ");
  const action = actionName(job);
  const text = t(`job.done_${job.outcome as "warning" | "failed" | "unknown"}`, { action, message });
  const dismiss = () => call("DELETE", `/jobs/${job.id}`).catch((error) => refuse(messageOf(error)));
  const failed = job.outcome === "failed";
  return h(
    "div",
    { class: `outcome ${failed ? "alert" : "notice"}`, role: failed ? "alert" : "status" },
    h("p", {}, text),
    h(
      "div",
      { class: "actions" },
      job.upid !== null && h("button", { "data-focus": `${id}-log`, onclick: () => showLog(job) }, t("job.log")),
      h("button", { "data-focus": `${id}-dismiss`, onclick: () => void dismiss() }, t("job.dismiss")),
    ),
  );
}

function showLog(job: Job): void {
  openTaskLog(t("job.log_title", { action: actionName(job), name: job.guest_name }), job.node_id, job.upid!);
}

function confirmNode({ node, guest }: Row, path: string): void {
  const names = { node: node.node.name, name: guest.status.name };
  openDialog(t("confirm.node_title", names), (close) => {
    const { form } = taskForm(
      [h("p", {}, t("confirm.node", names))],
      t("action.start_with", names),
      async () => {
        await call("POST", `${path}/start`, { turn_on_node: true });
        close();
      },
      [cancelButton(close)],
    );
    return [form];
  });
}

function confirmAction({ node, guest }: Row, action: Exclude<GuestAction, "start">, path: string): void {
  openDialog(t(`confirm.${action}_title`, { name: guest.status.name }), (close) => {
    const { form } = taskForm(
      [
        h("p", {}, t(`confirm.${action}`)),
        ...guest.labels.map(networkWarning),
        ...(node.node.hosts_panel ? [h("p", { class: "notice" }, t("confirm.panel"))] : []),
      ],
      t(`action.${action}`),
      async () => {
        await call("POST", `${path}/${action}`);
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    return [form];
  });
}
