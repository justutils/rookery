import { h, svg } from "./dom.ts";
import { dayName, moment, monthName, t, timeName } from "./i18n.ts";
import { type Point, timeTicks } from "./series.ts";

export type { Point };

export interface Line {
  name: string;
  points: Point[];
  tone: 1 | 2;
}

interface Options {
  /** What the chart shows, for who cannot see it. */
  label: string;
  max: number;
  format: (value: number) => string;
  /** Without the scale and the times, for a small one. */
  bare?: boolean;
  /** Values to mark on the scale, from nothing to `max` at equal steps. The times get marks too. */
  ticks?: number[];
}

/** The drawing is 1000 by 100 and stretches to its box. Text and dots are HTML, so they do not. */
const WIDTH = 1000;
const HEIGHT = 100;

/** A line for each series over the same times. */
export function lineChart(lines: Line[], { label, max, format, bare = false, ticks }: Options): HTMLElement {
  const times = [...new Set(lines.flatMap((line) => line.points.map((point) => point.time)))].sort((a, b) => a - b);
  const first = times[0] ?? 0;
  const last = times.at(-1) ?? first;
  const across = (time: number) => (last === first ? 1 : (time - first) / (last - first));
  const up = (value: number) => Math.min(Math.max(value / max, 0), 1);

  const drawing = svg("svg", { viewBox: `0 0 ${WIDTH} ${HEIGHT}`, preserveAspectRatio: "none", "aria-hidden": "true" });
  if (lines.length === 1) {
    drawing.append(svg("path", { class: `area-fill tone-${lines[0]!.tone}`, d: area(lines[0]!.points, across, up) }));
  }
  for (const line of lines) {
    drawing.append(svg("path", { class: `line tone-${line.tone}`, d: path(line.points, across, up) }));
  }
  const values = lines.map((line) => new Map(line.points.map((point) => [point.time, point.value])));
  const cross = h("div", { class: "cross", hidden: true });
  const dots = lines.map((line) => h("div", { class: `dot tone-${line.tone}`, hidden: true }));
  const tip = h("div", { class: "tip", role: "status" });
  const plot = h("div", { class: "plot", role: "img", tabindex: 0, "aria-label": label });
  const mark = (side: "left" | "bottom", share: number) => {
    const rule = h("div", { class: `rule ${side}` });
    rule.style.setProperty(side, `${share * 100}%`);
    return rule;
  };
  const marked = ticks ? timeTicks(first, last) : null;
  const names = { time: timeName, day: dayName, month: monthName };
  if (ticks) plot.append(...ticks.slice(1, -1).map((value) => mark("bottom", up(value))), ...marked!.times.map((time) => mark("left", across(time))));
  plot.append(drawing, cross, ...dots);

  let index = -1;
  const point = (next: number) => {
    index = Math.min(Math.max(next, 0), times.length - 1);
    const time = times[index];
    if (time === undefined) return;
    const x = `${across(time) * 100}%`;
    cross.hidden = false;
    cross.style.setProperty("left", x);
    const texts = lines.map((line, i) => {
      const value = values[i]!.get(time) ?? null;
      const dot = dots[i]!;
      dot.hidden = value === null;
      if (value !== null) {
        dot.style.setProperty("left", x);
        dot.style.setProperty("bottom", `${up(value) * 100}%`);
      }
      const text = value === null ? t("chart.missing") : format(value);
      return h(
        "span",
        {},
        lines.length > 1 && h("i", { class: `key tone-${line.tone}` }),
        lines.length > 1 && `${line.name} `,
        h("b", {}, text),
      );
    });
    tip.replaceChildren(h("span", { class: "when" }, moment(time)), ...texts);
    tip.classList.toggle("left", across(time) > 0.5);
    tip.style.setProperty("left", x);
  };
  const clear = () => {
    index = -1;
    for (const mark of [cross, ...dots]) mark.hidden = true;
    tip.replaceChildren();
  };
  const follow = (event: PointerEvent) => {
    const box = plot.getBoundingClientRect();
    const wanted = first + ((event.clientX - box.left) / box.width) * (last - first);
    let nearest = 0;
    times.forEach((time, i) => {
      if (Math.abs(time - wanted) < Math.abs(times[nearest]! - wanted)) nearest = i;
    });
    point(nearest);
  };
  plot.addEventListener("pointermove", follow);
  plot.addEventListener("pointerdown", follow);
  plot.addEventListener("pointerleave", clear);
  plot.addEventListener("blur", clear);
  plot.addEventListener("keydown", (event) => {
    const from = index < 0 ? times.length : index;
    const next = { ArrowLeft: from - 1, ArrowRight: from + 1, Home: 0, End: times.length - 1 }[event.key];
    if (event.key === "Escape") clear();
    if (next === undefined) return;
    event.preventDefault();
    point(next);
  });
  const scale = ticks ? ticks.toReversed() : [max, 0];
  const under = marked
    ? marked.times.map((time) => {
        const text = h("span", {}, names[marked.unit](time));
        text.style.setProperty("left", `${across(time) * 100}%`);
        return text;
      })
    : [h("span", {}, moment(first)), h("span", {}, moment(last))];
  return h(
    "div",
    { class: `chart${bare ? " bare" : ""}${ticks ? " marked" : ""}` },
    !bare && h("div", { class: "scale", "aria-hidden": "true" }, ...scale.map((value) => h("span", {}, format(value)))),
    h("div", { class: "area" }, plot, tip),
    !bare && h("div", { class: "times", "aria-hidden": "true" }, ...under),
  );
}

function path(points: Point[], across: (time: number) => number, up: (value: number) => number): string {
  let text = "";
  let drawing = false;
  points.forEach(({ time, value }, i) => {
    if (value === null) {
      drawing = false;
      return;
    }
    const at = `${(across(time) * WIDTH).toFixed(1)} ${((1 - up(value)) * HEIGHT).toFixed(2)}`;
    text += `${drawing ? "L" : "M"}${at}`;
    // A value between two gaps would be a line without length. The round end makes it a dot.
    if (!drawing && (points[i + 1]?.value ?? null) === null) text += "h0.01";
    drawing = true;
  });
  return text;
}

/** What is below a line, with the same gaps. */
function area(points: Point[], across: (time: number) => number, up: (value: number) => number): string {
  let text = "";
  let open: number | null = null;
  points.forEach(({ time, value }, i) => {
    if (value === null) return;
    const x = (across(time) * WIDTH).toFixed(1);
    text += open === null ? `M${x} ${HEIGHT}V` : `L${x} `;
    text += ((1 - up(value)) * HEIGHT).toFixed(2);
    open ??= i;
    if ((points[i + 1]?.value ?? null) !== null) return;
    text += `V${HEIGHT}Z`;
    open = null;
  });
  return text;
}

/** The same numbers as the charts, newest first. */
export function valuesTable(lines: { name: string; points: Point[]; format: (value: number) => string }[]): HTMLElement {
  const times = [...new Set(lines.flatMap((line) => line.points.map((point) => point.time)))].sort((a, b) => b - a);
  const values = lines.map((line) => new Map(line.points.map((point) => [point.time, point.value])));
  const cell = (i: number, time: number) => {
    const value = values[i]!.get(time) ?? null;
    return h("td", {}, value === null ? t("chart.missing") : lines[i]!.format(value));
  };
  return h(
    "table",
    { class: "values" },
    h("thead", {}, h("tr", {}, h("th", {}, t("chart.time")), ...lines.map((line) => h("th", {}, line.name)))),
    h("tbody", {}, ...times.map((time) => h("tr", {}, h("th", {}, moment(time)), ...lines.map((_, i) => cell(i, time))))),
  );
}
