import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { grouped, type Row } from "./guest-state.ts";
import { type Key, t } from "./i18n.ts";
import { networkWarning } from "./power-dialog.ts";
import { lacks, TO_HIBERNATE } from "./privilege.ts";
import type { Store } from "./store.ts";
import type { Job, NodeView } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

/** What can be done to many guests at once. */
export const MANY = ["start", "shutdown", "hibernate"] as const;
export type Many = (typeof MANY)[number];

/** The first version of Proxmox VE that does it. */
const BULK_ACTIONS = [9, 0, 13];

interface Reason {
  key: Key;
  values?: Record<string, string>;
}

interface Plan {
  /** Each node has one request. */
  nodes: { node: NodeView; rows: Row[] }[];
  left: { row: Row; why: Reason }[];
}

interface Accepted {
  left_out: { vmid: number; why: "busy" | "not_found" | "already_so" | "template" | "not_a_vm" | "paused" }[];
}

function isOld(version: string | null): boolean {
  if (version === null) return false;
  const numbers = version.split(/\D+/).map(Number);
  const first = BULK_ACTIONS.findIndex((wanted, i) => (numbers[i] ?? 0) !== wanted);
  return first >= 0 && (numbers[first] ?? 0) < BULK_ACTIONS[first]!;
}

/** Why a guest has no part in it. */
export function whyNot({ node, guest }: Row, action: Many, jobs: Job[]): Reason | null {
  const { status } = guest;
  const wanted = action === "hibernate" ? TO_HIBERNATE : ["VM.PowerMgmt"];
  const missing = wanted.filter((name) => lacks(node, name));
  if (status.template) return { key: "many.template" };
  if (action === "hibernate" && status.kind !== "vm") return { key: "many.not_a_vm" };
  // Many guests never turn on a node.
  if (!isOn(node)) return { key: "many.node_off" };
  if (isOld(node.pve_version)) return { key: "many.old_node" };
  if (missing.length > 0) return { key: "action.lacks", values: { names: missing.join(", ") } };
  if (jobs.some((job) => job.node_id === node.node.id && job.vmid === status.vmid && job.step !== "done")) return { key: "many.busy" };
  if (action === "start") return status.running && !status.paused ? { key: "many.already_on" } : null;
  if (!status.running) return { key: "many.already_off" };
  return status.paused ? { key: "many.paused" } : null;
}

export function plan(rows: Row[], action: Many, jobs: Job[]): Plan {
  const all = rows.map((row) => ({ row, why: whyNot(row, action, jobs) }));
  const able = all.filter(({ why }) => why === null).map(({ row }) => row);
  return {
    nodes: grouped(able).map((rows) => ({ node: rows[0]!.node, rows })),
    left: all.flatMap(({ row, why }) => (why ? [{ row, why }] : [])),
  };
}

const named = ({ guest, node }: Row, note: string, withNode = false) =>
  h(
    "li",
    {},
    h("span", { class: "mono" }, String(guest.status.vmid)),
    h("span", { class: "guest" }, guest.status.name),
    h("span", { class: "hint" }, withNode ? `${node.node.name}. ${note}` : note),
  );

/** Asks before it acts. It touches exactly the guests that it lists. `done` runs once something was sent. */
export function confirmMany(rows: Row[], action: Many, store: Store, done: () => void): void {
  const { nodes, left } = plan(rows, action, store.jobs);
  openDialog(t(`many.${action}_title`), (close) => {
    const out = left.length > 0 && h(
      "section",
      { "aria-label": t("many.left") },
      h("h3", {}, t("many.left")),
      h("ul", { class: "guests" }, ...left.map(({ row, why }) => named(row, t(why.key, why.values), true))),
    );
    const parts = nodes.map(({ node, rows }) =>
      h("section", { "aria-label": node.node.name }, h("h3", {}, node.node.name), h("ul", { class: "guests" }, ...rows.map((row) => named(row, t(`power.${row.guest.status.kind}`))))));
    if (nodes.length === 0) return [h("p", {}, t("many.nobody")), ...(out ? [out] : []), h("div", { class: "buttons" }, cancelButton(close))];
    const touched = nodes.flatMap(({ rows }) => rows);
    const labels = [...new Set(touched.flatMap(({ guest }) => guest.labels))];
    const warnings = action === "start" ? [] : [
      ...labels.map(networkWarning),
      ...(nodes.some(({ node }) => node.node.hosts_panel) ? [h("p", { class: "notice" }, t("confirm.panel"))] : []),
    ];
    const { form } = taskForm(
      [h("p", {}, t(`many.${action}`)), ...parts, ...(out ? [out] : []), ...warnings],
      t(`action.${action}`),
      async () => {
        const problems = (await Promise.all(nodes.map((one) => send(one, action)))).flat();
        done();
        if (problems.length === 0) return close();
        // It is never sent twice from here.
        form.replaceWith(
          h("div", { class: "alert", role: "alert" }, h("p", {}, t("many.not_all")), h("ul", {}, ...problems.map((text) => h("li", {}, text)))),
          h("div", { class: "buttons" }, h("button", { type: "button", onclick: close }, t("app.close"))),
        );
      },
      [cancelButton(close)],
      action === "start" ? "primary" : "danger",
    );
    return [form];
  });
}

/** Returns what did not go as the dialog said. */
async function send({ node, rows }: Plan["nodes"][number], action: Many): Promise<string[]> {
  const guests = rows.map(({ guest }) => ({ vmid: guest.status.vmid, identity: guest.identity }));
  try {
    const { left_out } = await call<Accepted>("POST", `/nodes/${node.node.id}/many`, { action, guests });
    return left_out.map(({ vmid, why }) => {
      const name = rows.find(({ guest }) => guest.status.vmid === vmid)!.guest.status.name;
      const key: Key = why === "already_so" ? (action === "start" ? "many.already_on" : "many.already_off") : `many.${why}`;
      return t("many.problem", { name, message: t(key) });
    });
  } catch (error) {
    return [t("many.problem", { name: node.node.name, message: messageOf(error) })];
  }
}
