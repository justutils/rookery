import { installAgent, removeAgent } from "./agent-dialog.ts";
import { call, messageOf } from "./api.ts";
import { versionText } from "./changes.ts";
import { h } from "./dom.ts";
import { endText, stepText } from "./guest-actions.ts";
import { counted, moment, t } from "./i18n.ts";
import { menuButton } from "./menu.ts";
import type { Row } from "./guest-state.ts";
import { drawer, type Section } from "./section.ts";
import { rollbackDialog } from "./snapshots.ts";
import type { Store } from "./store.ts";
import type { GuestItem, GuestReport, GuestUpdates, Job } from "./types.ts";
import { confirmInstall, parts } from "./update-guest-dialog.ts";
import { checkIsOld } from "./updates.ts";
import { isOn } from "./widgets/scope.ts";

export const agentOf = (store: Store, node: number, vmid: number) =>
  store.guestUpdates.find((one) => one.node_id === node && one.vmid === vmid);

/** How many updates wait, in words. A source that could not look says nothing. */
export function guestCountText({ count, security, checked_at, sources }: GuestUpdates): string {
  if (checked_at === null) return t("updates.count_unknown");
  if (count === 0) return t(sources.some(({ error }) => error !== null) ? "updates.count_unknown" : "updates.none");
  const packages = counted("package", count);
  return security > 0 ? t("agent.security_count", { packages, count: security }) : packages;
}

/** What is wrong with an agent, or what it says about its guest. */
export function agentNotes(now: GuestUpdates, live: boolean): HTMLElement[] {
  const note = (text: string, tone = "attention") => h("p", { class: tone }, text);
  return [
    ...(now.copy ? [note(t("agent.is_copied"), "notice")] : []),
    ...(live && now.silent ? [note(t("agent.silent"))] : []),
    ...(now.outdated ? [note(t("agent.outdated"))] : []),
    ...(now.reboot ? [note(t("agent.reboot"))] : []),
  ];
}

export function checkedText({ checked_at }: GuestUpdates): HTMLElement {
  if (checked_at === null) return h("p", { class: "hint" }, t("agent.first_check"));
  const old = checkIsOld(checked_at);
  return h("p", { class: old ? "hint attention" : "hint" }, t(old ? "updates.checked_old" : "updates.checked", { moment: moment(checked_at) }));
}

/** The updates of one guest, source by source. */
export function guestUpdatesSection(store: Store, path: string): Section {
  const element = h("section", { class: "card", "aria-label": t("nav.updates") });
  const draw = drawer(element);
  let report: GuestReport | null = null;
  let failure: string | null = null;
  /** What the last reading was for. */
  let read: string | null = null;
  let present: Row | null = null;
  const output = h("pre", { class: "log-text", tabindex: 0 });
  /** What the output was read for. */
  let heard = "";
  let whole = false;
  const again = () => {
    if (present) show(present);
  };
  const tell = async (task: Promise<unknown>) => {
    failure = null;
    try {
      await task;
    } catch (error) {
      failure = messageOf(error);
    }
    again();
  };

  const load = async (reason: string) => {
    read = reason;
    try {
      const found = await call<GuestReport>("GET", `${path}/updates`);
      if (read === reason) report = found;
    } catch (error) {
      if (read !== reason) return;
      failure = messageOf(error);
    }
    again();
  };

  const listen = async (job: Job) => {
    const reason = `${job.id} ${job.update!.parts} ${job.step}`;
    if (reason === heard) return;
    if (!heard.startsWith(`${job.id} `)) output.textContent = "";
    heard = reason;
    try {
      const { text } = await call<{ text: string }>("GET", `/jobs/${job.id}/output`);
      if (heard !== reason) return;
      const atEnd = output.scrollTop + output.clientHeight >= output.scrollHeight - 4;
      output.textContent = text;
      // Whoever reads above is left there.
      if (atEnd) output.scrollTop = output.scrollHeight;
    } catch {
      // The next part asks again.
      if (heard === reason) heard = "";
    }
  };

  /** The update that runs, or how the last one went. */
  const updatePart = (row: Row, job: Job): HTMLElement => {
    if (job.step !== "done") {
      return h(
        "div",
        { class: "source" },
        h("p", { class: "state busy", role: "status" }, stepText(job, row.node.node.name)),
        h("p", { class: "hint" }, t("agent.can_close")),
        job.update!.given_at !== null && h("div", { class: "output" }),
      );
    }
    const { snapshot, kept, given_at } = job.update!;
    const failed = job.outcome === "failed";
    const back = snapshot !== null && given_at !== null && job.outcome !== "warning" && job.outcome !== "ok" && job.reason !== "not_allowed";
    const wrote = h("details", { open: whole, ontoggle: () => {
      whole = wrote.open;
    } }, h("summary", {}, t("agent.output")), h("div", { class: "output" }));
    return h(
      "div",
      { class: `outcome source ${failed ? "alert" : "notice"}`, role: failed ? "alert" : "status" },
      h("p", {}, endText(job)),
      kept.length > 0 && h("div", {}, h("p", {}, t("agent.kept")), h("ul", { class: "mono" }, ...kept.map((file) => h("li", {}, file)))),
      given_at !== null && wrote,
      h(
        "div",
        { class: "actions" },
        back && h("button", { type: "button", "data-focus": "agent-back", onclick: () => rollbackDialog(present!, { name: snapshot, time: job.started }, path) }, t("agent.roll_back")),
        h("button", { type: "button", "data-focus": "agent-dismiss", onclick: () => void tell(call("DELETE", `/jobs/${job.id}`)) }, t("job.dismiss")),
      ),
    );
  };

  const show = (row: Row) => {
    present = row;
    const { node, guest } = row;
    const { vmid, name, running } = guest.status;
    const now = agentOf(store, node.node.id, vmid);
    const live = isOn(node) && running;
    const title = h("h2", {}, t("nav.updates"));
    const install = (allowed: boolean) => void tell(installAgent(store, node.node.id, vmid, name, allowed));
    if (!now) {
      report = null;
      read = null;
      draw(
        title,
        h("p", { class: "hint" }, t(guest.can_have_agent ? "agent.about" : "agent.not_supported")),
        guest.can_have_agent && !live && h("p", { class: "hint" }, t("agent.guest_off")),
        failure !== null && h("p", { class: "alert", role: "alert" }, failure),
        guest.can_have_agent && h("div", { class: "actions" },
          h("button", { type: "button", class: "primary", "data-focus": "agent-install", disabled: !live, onclick: () => install(false) }, t("agent.install"))),
      );
      return;
    }
    // Two checks can end in the same second.
    const reason = JSON.stringify([now.checked_at, now.sources]);
    if (now.checked_at !== null && reason !== read) void load(reason);
    const jobs = store.jobs.filter((job) => job.node_id === node.node.id && job.vmid === vmid);
    const busy = jobs.some(({ step }) => step !== "done");
    // A forced stop does not hide the update that it ended. Going back does.
    const job = jobs.slice(jobs.findLastIndex(({ action }) => action === "snapshot_rollback") + 1).findLast(({ action }) => action === "update");
    if (job && job.update!.given_at !== null) void listen(job);
    const sources = now.checked_at === null ? [] : report?.sources ?? [];
    const ready = (source: GuestReport["sources"][number]) => source.can_update && parts(source).ready > 0;
    const open = live && !busy && now.updates_allowed;
    const check = h("button", { type: "button", "data-focus": "agent-check", "aria-disabled": now.checking ? "true" : null, onclick: () => {
      if (!now.checking) void tell(call("POST", `${path}/updates/check`));
    } }, t("updates.check"));
    draw(
      h("div", { class: "section-head" }, title, h("div", { class: "buttons" },
        live && !busy && check,
        menuButton(t("agent.actions"), "agent-more", () => [
          { label: t("agent.install_again"), icon: "updates", run: () => install(now.updates_allowed), refused: live ? null : t("agent.guest_off") },
          { label: t("agent.remove"), icon: "remove", tone: "danger", run: () => removeAgent(path, name) },
        ]))),
      h("p", {}, guestCountText(now)),
      checkedText(now),
      now.checking && h("p", { class: "attention", role: "status" }, t("updates.checking")),
      ...agentNotes(now, live),
      failure !== null && h("p", { class: "alert", role: "alert" }, failure),
      job !== undefined && updatePart(row, job),
      live && !now.updates_allowed && sources.some(ready) && h(
        "div",
        {},
        h("p", { class: "hint" }, t("agent.disallowed")),
        h("div", { class: "actions" }, h("button", { type: "button", "data-focus": "agent-allow", onclick: () => install(true) }, t("agent.allow_open"))),
      ),
      ...sources.map((source) => sourcePart(source, open && ready(source) ? () => confirmInstall(present!, source, path) : null)),
    );
    // It is not drawn with the rest, so whoever reads it is not moved.
    const place = element.querySelector(".output");
    if (place && output.parentElement !== place) {
      const top = output.scrollTop;
      place.append(output);
      output.scrollTop = top;
    }
  };
  return { element, show };
}

function sourcePart({ name, title, can_update, items, more, error }: GuestReport["sources"][number], install: (() => void) | null): HTMLElement {
  // What is for security comes first. The rest stays in its order.
  const sorted = [...items].sort((a, b) => Number(b.security) - Number(a.security));
  return h(
    "section",
    { class: "source", "aria-label": title },
    h("div", { class: "section-head" }, h("h3", {}, title),
      install !== null && h("button", { type: "button", class: "primary", "data-focus": `agent-update_${name}`, onclick: install }, t("agent.install_updates"))),
    error !== null && h("p", { class: "alert", role: "alert" }, t("agent.source_failed", { message: error })),
    !can_update && h("p", { class: "hint" }, t("agent.read_only")),
    error === null && items.length === 0 && h("p", { class: "hint" }, t("updates.none")),
    items.length > 0 && h("ul", { class: "packages" }, ...sorted.map(itemRow)),
    more > 0 && h("p", { class: "hint" }, t("agent.more", { count: more })),
  );
}

function itemRow({ name, old, new: next, security, by_hand }: GuestItem): HTMLElement {
  const marks = [security && t("agent.security"), by_hand && t("agent.by_hand")].filter((one) => one !== false);
  return h(
    "li",
    {},
    h("b", {}, name),
    h("p", { class: "versions" }, versionText({ old, new: next })),
    h("p", { class: security ? "attention" : "hint" }, marks.join(", ")),
  );
}
