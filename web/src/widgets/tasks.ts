import { h } from "../dom.ts";
import { isKey, moment, t } from "../i18n.ts";
import type { Store } from "../store.ts";
import type { NodeView, Task, Widget } from "../types.ts";
import { feed } from "./feed.ts";
import { nodesOf, type WidgetView } from "./scope.ts";

const TONES: Record<Task["outcome"], string> = {
  running: "state busy", ok: "state ok", warning: "state attention", failed: "state error",
};

export function tasksWidget(widget: Widget, store: Store): WidgetView {
  return feed<Task[]>(widget, store, {
    path: () => "/tasks",
    items: (tasks, view) =>
      tasks.map((task) => ({
        key: JSON.stringify([task.upid, task.outcome]),
        time: task.started,
        stamp: `${moment(task.started)} ${view.node.name} ${nodesOf(widget, store).length > 1}`,
        build: () => row(task, view, nodesOf(widget, store).length > 1),
      })),
  });
}

function row(task: Task, { node }: NodeView, named: boolean): HTMLElement {
  const key = `task.${task.kind}`;
  // A kind that Rookery does not know keeps the name that Proxmox gives it.
  const kind = isKey(key) ? t(key) : task.kind;
  const failed = task.outcome === "failed" || task.outcome === "warning";
  return h(
    "li",
    {},
    h(
      "div",
      { class: "feed-head" },
      h("b", {}, task.target ? `${kind} ${task.target}` : kind),
      h("span", { class: TONES[task.outcome] }, t(`outcome.${task.outcome}`)),
    ),
    h(
      "p",
      { class: "hint facts" },
      h("span", {}, moment(task.started)),
      named && h("span", {}, node.name),
      h("span", {}, task.user),
    ),
    failed && h("p", { class: task.outcome === "failed" ? "warning" : "hint" }, task.message),
  );
}
