import { h } from "../dom.ts";
import { moment, t } from "../i18n.ts";
import type { Store } from "../store.ts";
import { taskRow } from "../task-row.ts";
import type { Task, Widget } from "../types.ts";
import { feed } from "./feed.ts";
import { nodesOf, type WidgetView } from "./scope.ts";

export function tasksWidget(widget: Widget, store: Store): WidgetView {
  const named = () => nodesOf(widget, store).length > 1;
  return feed<Task[]>(widget, store, {
    path: () => "/tasks",
    items: (tasks, view) =>
      tasks.map((task) => ({
        key: JSON.stringify([task.upid, task.outcome]),
        time: task.started,
        stamp: `${moment(task.started)} ${view.node.name} ${named()}`,
        build: () => taskRow(task, view, { named: named() }),
      })),
  }, h("a", { class: "more", href: logsAddress("tasks", widget.node) }, t("logs.all_tasks")));
}

export function logsAddress(tab: "tasks" | "system", node: number | null): string {
  return node === null ? `#/logs?tab=${tab}` : `#/logs?tab=${tab}&node=${node}`;
}
