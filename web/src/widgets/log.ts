import { choice, h } from "../dom.ts";
import { moment, t } from "../i18n.ts";
import type { Store } from "../store.ts";
import { type Level, LEVELS, type Log, type Widget } from "../types.ts";
import { logRow } from "../logs-page.ts";
import { feed } from "./feed.ts";
import { seeAll } from "./guests.ts";
import { nodesOf, type WidgetView } from "./scope.ts";
import { logsAddress } from "./tasks.ts";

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
        build: () => logRow(entry, nodesOf(widget, store).length > 1 ? node.node.name : undefined),
      })),
  });
  // It lasts as long as this page. The settings keep the one to start from.
  filter.addEventListener("change", view.restart);
  const head = h(
    "div",
    { class: "log-head" },
    h("label", { class: "filter" }, h("span", { class: "spoken" }, t("widget.level")), filter),
    seeAll(logsAddress("system", widget.node), t("logs.all_messages")),
  );
  return { ...view, head };
}
