import { call, messageOf } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { lastJob } from "./guest-actions.ts";
import type { Row } from "./guest-state.ts";
import { moment, t } from "./i18n.ts";
import { networkWarning } from "./power-dialog.ts";
import { lacks } from "./privilege.ts";
import { drawer, type Section } from "./section.ts";
import type { Store } from "./store.ts";
import type { Snapshot } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

interface Answer {
  supported: boolean;
  snapshots: Snapshot[];
}

export function snapshotsSection(store: Store, path: string): Section {
  const element = h("section", { class: "card", "aria-label": t("snapshot.title") });
  const draw = drawer(element);
  let answer: Answer | null = null;
  let failure: string | null = null;
  /** What the last reading was for. An action that ends asks for another. */
  let read = "";
  let present: Row | null = null;

  const load = async (reason: string) => {
    read = reason;
    let found: Answer | null = null;
    let problem: string | null = null;
    try {
      found = await call<Answer>("GET", `${path}/snapshots`);
    } catch (error) {
      problem = messageOf(error);
    }
    if (read !== reason) return;
    answer = found ?? answer;
    failure = problem;
    if (present) show(present);
  };

  const show = (row: Row) => {
    present = row;
    const { node, guest } = row;
    const on = isOn(node);
    const job = lastJob(store, node.node.id, guest.status.vmid);
    const busy = job !== undefined && job.step !== "done";
    const reason = `${on} ${job?.id} ${job?.step === "done"}`;
    if (on && !busy && reason !== read) void load(reason);
    if (!on) read = "";

    const refused = (privilege: string) => !on || busy || lacks(node, privilege);
    const hint = ["VM.Snapshot", "VM.Snapshot.Rollback"].filter((privilege) => lacks(node, privilege));
    const known = answer;
    draw(
      h(
        "div",
        { class: "section-head" },
        h("h2", {}, t("snapshot.title")),
        known?.supported &&
          h("button", { disabled: refused("VM.Snapshot"), "data-focus": "snapshot-new", onclick: () => createDialog(present!, path) }, t("snapshot.create")),
      ),
      !on && h("p", { class: "hint" }, t("guest.node_off")),
      failure !== null && on && h("p", { class: "alert", role: "alert" }, failure),
      known && !known.supported && h("p", { class: "hint" }, t("snapshot.unsupported")),
      known?.supported && known.snapshots.length === 0 && h("p", { class: "hint" }, t("snapshot.none")),
      known !== null && known.snapshots.length > 0 &&
        h(
          "ul",
          { class: "items" },
          ...known.snapshots.map((snapshot) =>
            h(
              "li",
              {},
              h(
                "div",
                {},
                h("b", {}, snapshot.name),
                h(
                  "p",
                  { class: "hint facts" },
                  snapshot.time !== null && h("span", {}, moment(snapshot.time)),
                  snapshot.memory && h("span", {}, t("snapshot.with_memory")),
                ),
                snapshot.description && h("p", {}, snapshot.description),
              ),
              h(
                "button",
                { disabled: refused("VM.Snapshot.Rollback"), "data-focus": `rollback_${snapshot.name}`, onclick: () => rollbackDialog(present!, snapshot, path) },
                t("snapshot.rollback"),
              ),
              h(
                "button",
                { disabled: refused("VM.Snapshot"), "data-focus": `delete_${snapshot.name}`, onclick: () => deleteDialog(snapshot, path) },
                t("snapshot.delete"),
              ),
            ),
          ),
        ),
      hint.length > 0 && h("p", { class: "hint" }, t("action.lacks", { names: hint.join(", ") })),
    );
  };
  return { element, show };
}

function suggestedName(now = new Date()): string {
  const two = (value: number) => String(value).padStart(2, "0");
  const day = `${now.getFullYear()}${two(now.getMonth() + 1)}${two(now.getDate())}`;
  return `before-${day}-${two(now.getHours())}${two(now.getMinutes())}`;
}

function createDialog({ guest }: Row, path: string): void {
  openDialog(t("snapshot.create"), (close) => {
    const name = h("input", { type: "text", required: true, maxlength: 40, autocomplete: "off", spellcheck: "false", value: suggestedName() });
    const description = h("textarea", { rows: 3, maxlength: 4000 });
    const memory = h("input", { type: "checkbox" });
    const { form } = taskForm(
      [
        field(t("snapshot.name"), name),
        field(t("snapshot.description"), description),
        ...(guest.status.kind === "vm" && guest.status.running
          ? [checkbox(t("snapshot.memory"), memory), h("p", { class: "hint" }, t("snapshot.memory_hint"))]
          : []),
      ],
      t("snapshot.create_button"),
      async () => {
        await call("POST", `${path}/snapshots`, { name: name.value, description: description.value, memory: memory.checked });
        close();
      },
      [cancelButton(close)],
    );
    return [form];
  });
}

function rollbackDialog({ node, guest }: Row, { name, time }: Snapshot, path: string): void {
  openDialog(t("snapshot.rollback_title", { name }), (close) => {
    const { form } = taskForm(
      [
        h("p", {}, time === null ? t("snapshot.rollback_text_undated") : t("snapshot.rollback_text", { time: moment(time) })),
        ...(guest.status.running
          ? [
              h("p", {}, t("snapshot.rollback_running")),
              ...guest.labels.map(networkWarning),
              ...(node.node.hosts_panel ? [h("p", { class: "notice" }, t("confirm.panel"))] : []),
            ]
          : []),
      ],
      t("snapshot.rollback"),
      async () => {
        await call("POST", `${path}/snapshots/${encodeURIComponent(name)}/rollback`);
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    return [form];
  });
}

function deleteDialog({ name }: Snapshot, path: string): void {
  openDialog(t("snapshot.delete_title", { name }), (close) => {
    const { form } = taskForm(
      [h("p", {}, t("snapshot.delete_text"))],
      t("snapshot.delete"),
      async () => {
        await call("DELETE", `${path}/snapshots/${encodeURIComponent(name)}`);
        close();
      },
      [cancelButton(close)],
      "danger",
    );
    return [form];
  });
}
