import { choice, h } from "../dom.ts";
import { moment, t } from "../i18n.ts";
import type { Store } from "../store.ts";
import { type Level, LEVELS, type Log, type LogEntry, type NodeView, type Widget } from "../types.ts";
import { feed } from "./feed.ts";
import { nodesOf, type WidgetView } from "./scope.ts";

export function logWidget(widget: Widget, store: Store): WidgetView {
  const filter = choice(LEVELS.map((level) => [level, t(`level.${level}`)]), widget.level);
  const view = feed<Log>(widget, store, {
    path: () => `/log?level=${filter.value as Level}`,
    privilege: "Sys.Syslog",
    note: (log) => (log.levels ? null : t("log.no_levels")),
    items: (log, node) =>
      log.entries.map((entry) => ({
        key: JSON.stringify(entry),
        time: entry.time,
        stamp: `${entry.time === null ? "" : moment(entry.time)} ${node.node.name} ${nodesOf(widget, store).length > 1}`,
        build: () => row(entry, node, nodesOf(widget, store).length > 1),
      })),
  }, h("label", { class: "filter" }, h("span", { class: "hint" }, t("widget.level")), filter));
  // It lasts as long as this page. The settings keep the one to start from.
  filter.addEventListener("change", view.restart);
  return view;
}

function row({ time, source, message, level }: LogEntry, { node }: NodeView, named: boolean): HTMLElement {
  return h(
    "li",
    {},
    h(
      "p",
      { class: "hint facts" },
      time !== null && h("span", {}, moment(time)),
      named && h("span", {}, node.name),
      source && h("span", {}, source),
      level && h("span", { class: `level ${level}` }, t(`log.${level}`)),
    ),
    h("p", { class: "message" }, message),
  );
}
