import { h } from "./dom.ts";
import { isKey, moment, t } from "./i18n.ts";
import { openTaskLog } from "./task-log.ts";
import type { NodeView, Task } from "./types.ts";

const TONES: Record<Task["outcome"], string> = {
  running: "state busy", ok: "state ok", warning: "state attention", failed: "state error",
};

/** One task. `named` shows its server, and `open` a button for its text. */
export function taskRow(task: Task, { node }: NodeView, { named = false, open = false }): HTMLElement {
  const key = `task.${task.kind}`;
  // A kind that Rookery does not know keeps the name that Proxmox gives it.
  const kind = isKey(key) ? t(key) : task.kind;
  const title = task.target ? `${kind} ${task.target}` : kind;
  const failed = task.outcome === "failed" || task.outcome === "warning";
  return h(
    "li",
    {},
    h("div", { class: "feed-head" }, h("b", {}, title), h("span", { class: TONES[task.outcome] }, t(`outcome.${task.outcome}`))),
    h(
      "p",
      { class: "hint facts" },
      h("span", {}, moment(task.started)),
      named && h("span", {}, node.name),
      h("span", {}, task.user),
      open &&
        h(
          "button",
          { class: "text", "data-focus": `task_${task.upid}`, "aria-label": t("logs.text_of", { title }), onclick: () => openTaskLog(title, node.id, task.upid) },
          t("logs.text"),
        ),
    ),
    failed && h("p", { class: task.outcome === "failed" ? "warning" : "hint" }, task.message),
  );
}
