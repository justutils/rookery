import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { type Key, t } from "./i18n.ts";
import type { IconName } from "./icons.ts";
import type { Item } from "./menu.ts";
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

const ICON: Record<GuestAction, IconName> = {
  start: "power", shutdown: "power", reboot: "reboot", stop: "problem", reset: "problem", pause: "pause", resume: "play", hibernate: "sleep",
};

/** What the token needs to keep the RAM of a VM on a storage. */
export const TO_HIBERNATE = ["VM.PowerMgmt", "VM.Config.Disk", "Datastore.AllocateSpace"];

/** Refusals of the last click, so that a row that is drawn again still shows them. */
const refusals = new Map<string, string>();

/** The last thing that Rookery did to a guest. The older ones no longer matter. */
export function lastJob(store: Store, node: number, vmid: number): Job | undefined {
  return store.jobs.filter((job) => job.node_id === node && job.vmid === vmid).at(-1);
}

/** A part that looks the same is not drawn again, so what it knew can be old. */
export function presentRow({ node, guest }: Row, store: Store): Row {
  const view = store.nodes?.find((view) => view.node.id === node.node.id) ?? node;
  const guests = store.guests.get(node.node.id)?.guests;
  return { node: view, guest: guests?.find(({ status }) => status.vmid === guest.status.vmid) ?? guest };
}

export interface Work {
  /** What is being done to it. */
  busy: HTMLElement | null;
  /** What starts and stops it. The first one is the main one. */
  power: Item[];
  console: Item | null;
  /** What went wrong. */
  notes: HTMLElement[];
}

/** What can be done to a guest now, what is being done, and what went wrong. */
export function guestWork(row: Row, store: Store): Work {
  const { node, guest } = row;
  const id = guestKey(node.node.id, guest.status.vmid);
  const path = `/nodes/${node.node.id}/guests/${guest.status.vmid}`;
  const refusal = h("p", { class: "alert", role: "alert", hidden: !refusals.has(id), "data-refusal": id }, refusals.get(id));
  const refuse = (message: string | null) => {
    if (message === null) refusals.delete(id);
    else refusals.set(id, message);
    // The row can have been drawn again meanwhile.
    for (const place of document.querySelectorAll<HTMLElement>(`[data-refusal="${id}"]`)) {
      place.textContent = message;
      place.hidden = message === null;
    }
  };

  const present = () => presentRow(row, store);
  /** What nobody has to confirm. */
  const now = async (action: "resume") => {
    try {
      await call("POST", `${path}/${action}`);
    } catch (error) {
      refuse(messageOf(error));
    }
  };
  const start = async () => {
    const row = present();
    if (!isOn(row.node) && store.settings.node_off === "ask") return confirmNode(row, path);
    try {
      await call("POST", `${path}/start`, {});
    } catch (error) {
      refuse(messageOf(error));
    }
  };
  const job = lastJob(store, node.node.id, guest.status.vmid);
  const updating = job?.step === "running" && Boolean(job.update?.given_at);
  const without = (names: string[]) => {
    const missing = names.filter((name) => lacks(node, name));
    return missing.length > 0 ? t("action.lacks", { names: missing.join(", ") }) : null;
  };
  const lacking = without(["VM.PowerMgmt"]);
  const item = (action: GuestAction, refused = lacking, label = t(`action.${action}`)): Item => ({
    label,
    icon: ICON[action],
    focus: `${id}-${action}`,
    refused,
    ...((action === "stop" || action === "reset") && { tone: "danger" }),
    ...((action === "start" || action === "resume") && { tone: "primary" }),
    ...((action === "pause" || action === "hibernate") && { apart: true }),
    run: () => {
      refuse(null);
      if (action === "start") void start();
      else if (action === "resume") void now(action);
      else confirmAction(present(), action, path, updating);
    },
  });

  const power: Item[] = [];
  const busy = job && job.step !== "done" ? h("span", { class: "state busy", role: "status" }, stepText(job, node.node.name)) : null;
  if (busy) {
    if (job!.action === "shutdown" || updating) power.push(item("stop"));
  } else if (!guest.status.template) {
    const name = node.node.name;
    if (!isOn(node)) {
      const choice = store.settings.node_off;
      const refused = choice === "never" ? t("action.node_off", { node: name }) : node.node.mac ? null : t("action.no_mac", { node: name });
      const label = choice === "automatic" && refused === null ? t("action.start_with", { node: name }) : undefined;
      power.push(item("start", refused ?? lacking, label));
    } else if (guest.status.running && guest.status.paused) {
      power.push(item("resume"), item("reset"), item("stop"));
    } else if (guest.status.running) {
      const vm = guest.status.kind === "vm";
      power.push(item("shutdown"), item("reboot"));
      if (vm) power.push(item("pause"), item("hibernate", without(TO_HIBERNATE)), item("reset"));
      power.push(item("stop"));
    } else {
      power.push(item("start"));
    }
  }
  const console: Item | null = isOn(node) && guest.status.running && !guest.status.template
    ? {
        label: t("console.open"),
        icon: "console",
        focus: `${id}-console`,
        href: `/console.html?node=${node.node.id}&guest=${guest.status.vmid}`,
        blank: true,
        refused: lacks(node, "VM.Console") ? t("action.lacks", { names: "VM.Console" }) : null,
      }
    : null;
  const bad = job && job.step === "done" && job.outcome !== "ok" ? [outcome(job, id, refuse)] : [];
  return { busy, power, console, notes: [...bad, refusal] };
}

export function stepText(job: Job, node: string): string {
  if (job.step === "waiting_for_node") return t("job.waiting_for_node", { node });
  if (job.step === "waiting_for_agent") return t("job.waiting_for_agent", { detail: job.detail });
  const snapshot = job.update?.given_at === null && job.update.snapshot;
  return snapshot ? t("job.snapshot_create", { detail: snapshot }) : t(`job.${job.action}`, { detail: job.detail });
}

function actionName(job: Job): string {
  const power = job.action in ICON;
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

/** How an action ended, in words. */
export function endText(job: Job): string {
  const message = [job.reason && t(`job.${job.reason}`), job.message].filter(Boolean).join(" ");
  const action = actionName(job);
  return job.outcome === "ok" ? t("job.done_ok", { action }) : t(`job.done_${job.outcome!}`, { action, message });
}

/** An action that did not end well. It stays until someone puts it away. */
function outcome(job: Job, id: string, refuse: (message: string) => void): HTMLElement {
  const text = endText(job);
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

function confirmAction({ node, guest }: Row, action: Exclude<GuestAction, "start" | "resume">, path: string, updating: boolean): void {
  openDialog(t(`confirm.${action}_title`, { name: guest.status.name }), (close) => {
    const { form } = taskForm(
      [
        h("p", {}, t(`confirm.${action}`)),
        ...(updating ? [h("p", { class: "notice" }, t("confirm.stop_update"))] : []),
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
