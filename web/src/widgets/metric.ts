import { call, messageOf } from "../api.ts";
import { type Line, lineChart, type Point, valuesTable } from "../chart.ts";
import { h } from "../dom.ts";
import { bytes, moment, percent, t } from "../i18n.ts";
import { repeatWhileSeen } from "../repeat.ts";
import {
  niceMax, type NodeReadings, type Sample, slotOf, totalCpu, totalHistory, totalMemory, totalNetwork,
} from "../series.ts";
import { describe } from "../status.ts";
import type { Store } from "../store.ts";
import type { NodeView, Readings, Widget } from "../types.ts";
import { isOld, isOn, nodesOf, type WidgetView } from "./scope.ts";

/** What a row says in words. */
interface Now {
  /** Large. With more than one, each has the color of its line. */
  values: string[];
  note: string | null;
  off: boolean;
}

/** One measure, for one server or for all together. */
interface Row {
  key: string;
  name: string;
  now: Now;
  lines: Line[];
  max: number;
  /** Why there is no chart, or why it is not up to date. */
  problem: string | null;
}

interface Shown {
  element: HTMLElement;
  text: HTMLElement;
  chart: HTMLElement;
  /** What the chart was drawn from. */
  drawn: string;
}

const speed = (value: number) => t("metric.per_second", { size: bytes(value) });

/** CPU, RAM and network: the value now and a line of the last hour, day or more. */
export function metricWidget(widget: Widget, store: Store): WidgetView {
  const histories = new Map<number, Sample[]>();
  const problems = new Map<number, string>();
  const rows = new Map<string, Shown>();
  const list = h("div", { class: "metrics" });
  const table = h("div", { class: "table", hidden: true });
  const toggle = h("button", { class: "quiet small-button", type: "button" }, t("chart.show_table"));
  const element = h("div", { class: "metric-widget" }, list, table, toggle);
  toggle.addEventListener("click", () => {
    table.hidden = !table.hidden;
    list.hidden = !table.hidden;
    toggle.textContent = t(table.hidden ? "chart.show_table" : "chart.show_chart");
    update();
  });

  // A slow server is asked again only after it has answered.
  const pending = new Set<number>();
  const read = () => {
    for (const { node } of nodesOf(widget, store).filter(isOn)) {
      if (pending.has(node.id)) continue;
      pending.add(node.id);
      void call<Sample[]>("GET", `/nodes/${node.id}/history?range=${widget.range}`).then(
        (history) => {
          histories.set(node.id, history);
          problems.delete(node.id);
        },
        (error) => problems.set(node.id, messageOf(error)),
      ).then(() => {
        pending.delete(node.id);
        update();
      });
    }
  };
  const repeat = repeatWhileSeen(element, 60, read);

  const format = widget.kind === "cpu" ? percent : widget.kind === "memory" ? bytes : speed;
  const linesOf = (points: (pick: (sample: Sample) => number | null) => Point[]): Line[] => {
    if (widget.kind === "cpu") return [{ name: t("kind.cpu"), tone: 1, points: points((row) => row.cpu) }];
    if (widget.kind === "memory") {
      return [{ name: t("kind.memory"), tone: 1, points: points((row) => row.memory_used) }];
    }
    return [
      { name: t("metric.in"), tone: 1, points: points((row) => row.net_in) },
      { name: t("metric.out"), tone: 2, points: points((row) => row.net_out) },
    ];
  };
  const highest = (lines: Line[]) =>
    niceMax(Math.max(0, ...lines.flatMap((line) => line.points.map((point) => point.value ?? 0))));

  const nodeRow = (view: NodeView): Row => {
    const readings = store.readings.get(view.node.id);
    const history = histories.get(view.node.id) ?? [];
    const lines = linesOf((pick) => history.map((row) => ({ time: row.time, value: pick(row) })));
    const max = {
      cpu: 1,
      memory: Math.max(readings?.memory_total ?? 0, ...history.map((row) => row.memory_total ?? 0)),
    }[widget.kind as string] ?? highest(lines);
    return {
      key: String(view.node.id),
      name: view.node.name,
      now: nodeNow(widget, view, readings),
      lines,
      max,
      problem: isOn(view) ? (problems.get(view.node.id) ?? null) : null,
    };
  };

  const totalRow = (views: NodeView[]): Row => {
    const nodes = views.map((view): NodeReadings => ({
      online: isOn(view),
      readings: store.readings.get(view.node.id),
    }));
    const kept = views.filter(isOn).map(({ node }) => histories.get(node.id)).filter((history) => history !== undefined);
    const slot = slotOf(kept);
    const sum = widget.kind === "cpu" ? totalCpu(nodes) : widget.kind === "memory" ? totalMemory(nodes) : totalNetwork(nodes, "net_in");
    let lines = linesOf((pick) => totalHistory(kept, pick, slot));
    let max = widget.kind === "memory" ? sum.max : highest(lines);
    let values = [format(sum.value)];
    if (widget.kind === "cpu") {
      const busy = totalHistory(kept, (row) => (row.cpu === null || row.cores === null ? null : row.cpu * row.cores), slot);
      const cores = totalHistory(kept, (row) => (row.cpu === null ? null : row.cores), slot);
      const points = busy.map(({ time, value }, i) => {
        const all = cores[i]!.value;
        return { time, value: value === null || !all ? null : value / all };
      });
      lines = [{ ...lines[0]!, points }];
      max = 1;
      values = [percent(sum.max ? sum.value / sum.max : 0)];
    }
    if (widget.kind === "memory") {
      max = Math.max(max, ...totalHistory(kept, (row) => row.memory_total, slot).map((point) => point.value ?? 0));
    }
    if (widget.kind === "network") values.push(speed(totalNetwork(nodes, "net_out").value));
    const { on, all } = sum;
    const none = !views.some(isOn);
    const servers = t("metric.servers", { on, all });
    const of = widget.kind === "memory" && on > 0 ? `${t("metric.of", { size: bytes(sum.max) })}, ` : "";
    return {
      key: "total",
      name: t("metric.total"),
      now: none
        ? { values: [t("state.off")], note: servers, off: true }
        : { values: on > 0 ? values : [t("metric.none")], note: of + servers, off: false },
      lines,
      max,
      problem: views
        .filter((view) => isOn(view) && problems.has(view.node.id))
        .map(({ node }) => t("feed.of", { name: node.name, text: problems.get(node.id)! }))
        .join(" ") || null,
    };
  };

  const update = () => {
    const views = nodesOf(widget, store);
    const wanted = widget.total ? [totalRow(views)] : views.map(nodeRow);
    for (const [key, { element }] of rows) {
      if (wanted.some((row) => row.key === key)) continue;
      element.remove();
      rows.delete(key);
    }
    wanted.forEach((row, i) => {
      let shown = rows.get(row.key);
      if (!shown) {
        const text = h("div", { class: "now" });
        const chart = h("div", { class: "chart-place" });
        shown = { text, chart, element: h("div", { class: "metric", role: "group" }, text, chart), drawn: "" };
        rows.set(row.key, shown);
      }
      if (list.children[i] !== shown.element) list.insertBefore(shown.element, list.children[i] ?? null);
      draw(shown, row, format);
    });
    if (!table.hidden) showTable(wanted);
  };
  let tabled = "";
  const showTable = (wanted: Row[]) => {
    const columns = wanted.flatMap((row) =>
      row.lines.map((line) => ({
        name: row.lines.length > 1 ? `${row.name} ${line.name}` : row.name,
        points: line.points,
        format,
      })),
    );
    const content = JSON.stringify(columns);
    if (content === tabled) return;
    tabled = content;
    table.replaceChildren(valuesTable(columns));
  };

  let on = "";
  return {
    element,
    update: () => {
      const now = nodesOf(widget, store).filter(isOn).map(({ node }) => node.id).join();
      // A server that comes back has a history again.
      if (now !== on) repeat.now();
      on = now;
      update();
    },
    close: repeat.close,
  };
}

function nodeNow(widget: Widget, view: NodeView, readings: Readings | undefined): Now {
  let values: string[] | null = null;
  let note: string | null = null;
  let at: number | null | undefined = readings?.at;
  if (readings && widget.kind === "cpu") {
    values = [percent(readings.cpu)];
    note = t(readings.cores === 1 ? "metric.cores.one" : "metric.cores.other", { count: readings.cores });
  } else if (readings && widget.kind === "memory") {
    values = [bytes(readings.memory_used)];
    note = t("metric.of", { size: bytes(readings.memory_total) });
  } else if (readings?.slow && readings.slow.net_in !== null && readings.slow.net_out !== null) {
    values = [speed(readings.slow.net_in), speed(readings.slow.net_out)];
    at = readings.slow.net_at;
    if (isOld(at)) note = t("widget.values_of", { moment: moment(at) });
  }
  if (isOn(view)) return { values: values ?? [t("metric.none")], note, off: false };
  const last = values && typeof at === "number"
    ? t("metric.last", { value: values.join(" / "), moment: moment(at) })
    : t("metric.none");
  return { values: [t(describe(view.view).label)], note: last, off: true };
}

function draw(shown: Shown, row: Row, format: (value: number) => string): void {
  const { now, lines, max } = row;
  const text = JSON.stringify([row.name, now]);
  if (shown.text.dataset.shown !== text) {
    shown.text.dataset.shown = text;
    shown.element.setAttribute("aria-label", row.name);
    shown.element.classList.toggle("off", now.off);
    const keyed = !now.off && lines.length > 1 && now.values.length > 1;
    shown.text.replaceChildren(
      h("h3", {}, row.name),
      ...now.values.map((value, i) =>
        h(
          "p",
          { class: keyed ? "value keyed" : "value" },
          keyed && h("i", { class: `key tone-${lines[i]!.tone}` }),
          h("span", {}, value),
          keyed && h("span", { class: "hint" }, lines[i]!.name),
        ),
      ),
      h("p", { class: "hint" }, now.note),
    );
  }
  const known = lines.some((line) => line.points.some((point) => point.value !== null)) && max > 0;
  const content = JSON.stringify([row.name, known && [lines, max], row.problem]);
  if (content === shown.drawn) return;
  shown.drawn = content;
  // Who reads the chart with the keyboard stays on it when a new minute arrives.
  const focused = shown.chart.contains(document.activeElement);
  const { problem } = row;
  shown.chart.replaceChildren(
    ...(known ? [lineChart(lines, { label: t("chart.label", { name: row.name }), max, format })] : []),
    ...(problem ? [h("p", { class: "hint" }, known ? t("chart.not_updated", { message: problem }) : problem)] : []),
  );
  if (focused) shown.chart.querySelector<HTMLElement>(".plot")?.focus({ preventScroll: true });
}
