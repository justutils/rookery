import { call, messageOf } from "../api.ts";
import { type Line, lineChart, valuesTable } from "../chart.ts";
import { h } from "../dom.ts";
import { openDialog } from "../form.ts";
import { bytes, moment, percent, t } from "../i18n.ts";
import { repeatWhileSeen } from "../repeat.ts";
import { niceMax, type Sample, scaleTicks } from "../series.ts";
import type { Store } from "../store.ts";
import type { Readings, Widget } from "../types.ts";
import { type Figure, linesOf, networkValues, region, ring, share, speed, textsOf } from "./figures.ts";
import { isOld, isOn } from "./scope.ts";

const RANGES = ["hour", "day", "week", "month", "year"] as const;

interface Drawing {
  lines: Line[];
  max: number;
  format: (value: number) => string;
  round: boolean;
}

/** What to draw, and on which scale. RAM alone counts bytes. Beside CPU it is a share, like CPU. */
function drawingOf(parts: Figure[], history: Sample[], readings: Readings | undefined): Drawing {
  const lines = linesOf(history, readings);
  if (parts[0] === "network") {
    const both = [lines.in, lines.out];
    const top = Math.max(0, ...both.flatMap((line) => line.points.map((point) => point.value ?? 0)));
    return { lines: both, max: niceMax(top), format: speed, round: true };
  }
  if (parts.length === 1 && parts[0] === "memory") {
    const points = history.map((row) => ({ time: row.time, value: row.memory_used }));
    const max = Math.max(readings?.memory_total ?? 0, ...history.map((row) => row.memory_total ?? 0));
    return { lines: [{ ...lines.memory, points }], max, format: bytes, round: false };
  }
  return { lines: parts.map((part) => lines[part as "cpu" | "memory"]), max: 1, format: percent, round: false };
}

/** The present values of a node, large, and their history with marks on both axes. Returns what closes it. */
export function openDetails(id: number, parts: Figure[], first: Widget["range"], store: Store): () => void {
  const viewOf = () => store.nodes?.find(({ node }) => node.id === id);
  const node = viewOf()?.node;
  if (!node) return () => {};
  const what = parts.length > 1 ? t("details.both") : t(`server.${parts[0]!}`);
  const label = `${node.name}, ${what}`;

  let range = first;
  let history: Sample[] | null = null;
  let problem: string | null = null;
  let asked = 0;
  let table = false;
  let wasOn = false;
  let shut = () => {};

  const now = h("div");
  const past = h("div", { class: "past" });
  const showNow = region(now);
  const showPast = region(past);
  const toggle = h("button", { class: "quiet small-button", type: "button" }, t("chart.show_table"));
  toggle.addEventListener("click", () => {
    table = !table;
    toggle.textContent = t(table ? "chart.show_chart" : "chart.show_table");
    draw();
  });
  const spans = h(
    "fieldset",
    { class: "segments spans" },
    h("legend", { class: "spoken" }, t("details.range")),
    ...RANGES.map((name) => {
      const input = h("input", { type: "radio", name: "details-range", value: name, checked: name === range });
      input.addEventListener("change", () => {
        range = name;
        history = problem = null;
        draw();
        repeat.now();
      });
      return h("label", {}, input, h("span", {}, t(`details.${name}`)));
    }),
  );
  const body = h("div", { class: "details" }, now, h("div", { class: "over-time" }, spans, past));

  const draw = () => {
    const view = viewOf();
    if (!view) return shut();
    const on = isOn(view);
    const readings = store.readings.get(id);
    const texts = textsOf(readings);
    const at = parts[0] === "network" ? (readings?.slow?.net_at ?? readings?.at) : readings?.at;
    const old = at !== undefined && (!on || isOld(at)) ? t("widget.values_of", { moment: moment(at) }) : null;
    now.className = on ? "now" : "now off";
    showNow([readings && parts.map((part) => texts[part]), old], () => [
      ...parts.map((part) => {
        if (part === "network") return h("div", { class: "flow", role: "group", "aria-label": what }, ...networkValues(texts.network, true));
        const used = !readings ? 0 : part === "cpu" ? readings.cpu : share(readings.memory_used, readings.memory_total);
        return ring(part, used, texts[part], parts.length > 1 ? h("h3", {}, t(`server.${part}`)) : null);
      }),
      old !== null && h("p", { class: "hint" }, old),
    ]);

    const drawing = drawingOf(parts, history ?? [], readings);
    const { lines, max, format, round } = drawing;
    const some = on && max > 0 && lines.some((line) => line.points.some((point) => point.value !== null));
    toggle.hidden = !some;
    showPast([on, some && [lines, max, table], problem, history === null], () => {
      if (!on) return [h("p", { class: "hint" }, t("details.off"))];
      const failed = problem !== null && h("p", { class: "hint" }, some ? t("chart.not_updated", { message: problem }) : problem);
      if (!some) return [failed || h("p", { class: "hint", role: "status" }, t(history === null ? "details.loading" : "details.empty"))];
      return [
        table
          ? h("div", { class: "table", tabindex: 0 }, valuesTable(lines.map((line) => ({ ...line, format }))))
          : lineChart(lines, { label: t("chart.label", { name: label }), max, format, ticks: scaleTicks(max, round) }),
        failed,
      ];
    });
    // A node that comes back has a history again.
    if (on && !wasOn) repeat.now();
    wasOn = on;
  };

  const repeat = repeatWhileSeen(body, 60, () => {
    const view = viewOf();
    if (!view || !isOn(view)) return;
    const mine = ++asked;
    void call<Sample[]>("GET", `/nodes/${id}/history?range=${range}`).then(
      (read) => {
        if (mine === asked) [history, problem] = [read, null];
      },
      (error) => {
        if (mine === asked) problem = messageOf(error);
      },
    ).then(() => {
      if (mine === asked) draw();
    });
  });
  const stop = store.onChange(draw);
  openDialog(
    t("details.title", { what, node: node.name }),
    (close) => {
      shut = close;
      const done = h("button", { type: "button", onclick: close }, t("app.close"));
      return [body, h("div", { class: "buttons details-foot" }, toggle, done)];
    },
    () => {
      stop();
      repeat.close();
      asked++;
    },
  );
  draw();
  return () => shut();
}
