import { type Child, h, icon } from "./dom.ts";
import { ICONS, type IconName } from "./icons.ts";
import { isKey, moment, t } from "./i18n.ts";
import { openTaskLog } from "./task-log.ts";
import type { NodeView, Task } from "./types.ts";

const MARKS: Record<Task["outcome"], [tone: string, icon: IconName]> = {
  running: ["busy", "busy"], ok: ["ok", "done"], warning: ["attention", "problem"], failed: ["error", "problem"],
};

/** A line of a list of events: what it is, what happened and when. */
export function eventRow(tone: string, mark: IconName, time: string, ...content: Child[]): HTMLElement {
  return h("li", { class: "event" }, h("span", { class: `mark ${tone}` }, icon(ICONS[mark])), h("div", {}, ...content), h("span", { class: "hint when" }, time));
}

/** One task. `named` shows its server, and `open` a button for its text. */
export function taskRow(task: Task, { node }: NodeView, { named = false, open = false }): HTMLElement {
  const key = `task.${task.kind}`;
  // A kind that Rookery does not know keeps the name that Proxmox gives it.
  const kind = isKey(key) ? t(key) : task.kind;
  const title = task.target ? `${kind} ${task.target}` : kind;
  const failed = task.outcome === "failed" || task.outcome === "warning";
  const [tone, mark] = MARKS[task.outcome];
  return eventRow(
    tone,
    mark,
    moment(task.started),
    h("b", {}, title),
    failed && h("p", { class: task.outcome === "failed" ? "warning" : "hint" }, task.message),
    h(
      "p",
      { class: "hint facts" },
      // The icon is enough for the eyes when it went well.
      h("span", { class: task.outcome === "ok" ? "spoken" : tone }, t(`outcome.${task.outcome}`)),
      named && h("span", {}, node.name),
      h("span", {}, task.user),
      open &&
        h(
          "button",
          { class: "text", "data-focus": `task_${task.upid}`, "aria-label": t("logs.text_of", { title }), onclick: () => openTaskLog(title, node.id, task.upid) },
          t("logs.text"),
        ),
    ),
  );
}
