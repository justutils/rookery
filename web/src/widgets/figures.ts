import { type Line, lineChart, type Point } from "../chart.ts";
import { type Child, h, svg } from "../dom.ts";
import { restoreFocus } from "../form.ts";
import { bytes, moment, percent, t } from "../i18n.ts";
import { niceMax, type Sample } from "../series.ts";
import type { Part, Readings } from "../types.ts";
import { isOld } from "./scope.ts";

export const speed = (value: number) => t("metric.per_second", { size: bytes(value) });

/** A part of the page that is made again only when what it shows changes. */
export function region(element: HTMLElement): (content: unknown, make: () => Child[]) => void {
  let shown = "";
  return (content, make) => {
    const now = JSON.stringify(content);
    if (now === shown) return;
    shown = now;
    // Who uses the keyboard stays where they were.
    const active = element.contains(document.activeElement) ? document.activeElement : null;
    const key = active?.getAttribute("data-focus");
    const plot = active?.classList.contains("plot");
    const parts = make().filter((part) => part !== null && part !== undefined && part !== false);
    element.replaceChildren(...parts);
    if (key) restoreFocus(key, element);
    if (plot) element.querySelector<HTMLElement>(".plot")?.focus({ preventScroll: true });
  };
}

export type Figure = "cpu" | "memory" | "network";

export type Lines = Record<"cpu" | "memory" | "in" | "out", Line>;

/** RAM is a share here, so it has the same scale as CPU. */
export function linesOf(history: Sample[], readings: Readings | undefined): Lines {
  const points = (pick: (row: Sample) => number | null): Point[] =>
    history.map((row) => ({ time: row.time, value: pick(row) }));
  const memory = (row: Sample) => {
    const total = row.memory_total ?? readings?.memory_total;
    return row.memory_used === null || !total ? null : row.memory_used / total;
  };
  return {
    cpu: { name: t("server.cpu"), tone: 1, points: points((row) => row.cpu) },
    memory: { name: t("server.memory"), tone: 2, points: points(memory) },
    in: { name: t("metric.in"), tone: 1, points: points((row) => row.net_in) },
    out: { name: t("metric.out"), tone: 2, points: points((row) => row.net_out) },
  };
}

/** The present values as text: the main one, then what explains it. */
export function textsOf(readings: Readings | undefined): Record<Figure, string[] | null> {
  if (!readings) return { cpu: null, memory: null, network: null };
  const { cpu, cores, memory_used, memory_total, slow } = readings;
  const known = slow && slow.net_in !== null && slow.net_out !== null;
  return {
    cpu: [percent(cpu), t(cores === 1 ? "metric.cores.one" : "metric.cores.other", { count: cores })],
    memory: [percent(share(memory_used, memory_total)), t("disk.used", { used: bytes(memory_used), total: bytes(memory_total) })],
    network: known ? [speed(slow.net_in!), speed(slow.net_out!)] : null,
  };
}

interface Figures {
  /** Of the node, for `data-focus`. */
  id: number;
  name: string;
  on: boolean;
  rings: boolean;
  shows: (part: Part) => boolean;
  readings: Readings | undefined;
  lines: Lines;
  problem: string | null;
}

/** The name of a value. It opens its details, like the drawing does for who has a pointer. */
function opener(id: number, part: Figure): HTMLElement {
  return h("h4", {}, h("button", { class: "opener", type: "button", "aria-haspopup": "dialog", "data-focus": `${id}-${part}` }, t(`server.${part}`)));
}

/** CPU, RAM and network, in one of the two drawings. What opens details has their names in `data-figures`. */
export function figuresDrawer(element: HTMLElement): (figures: Figures) => void {
  let layout = "";
  let parts: Record<string, (content: unknown, make: () => Child[]) => void> = {};
  return ({ id, name, on, rings, shows, readings, lines, problem }) => {
    const seen = (["cpu", "memory", "network"] as const).filter(shows);
    const names = rings ? ["numbers", "chart"] : seen.flatMap((part) => [part, `${part}-chart`]);
    const wanted = JSON.stringify([rings, seen]);
    if (wanted !== layout) {
      layout = wanted;
      const places = names.map((part) => h("div", { class: part.endsWith("chart") ? "chart-place" : rings ? "numbers" : "number" }));
      if (rings) places[1]!.dataset.figures = seen.filter((part) => part !== "network").join(" ") || "network";
      parts = Object.fromEntries(names.map((part, i) => [part, region(places[i]!)]));
      element.replaceChildren(...(rings
        ? places
        : seen.map((part, i) => h("div", { class: `figure tile${part === "network" ? " net" : ""}`, role: "group", "data-figures": part, "aria-label": t(`server.${part}`) }, places[2 * i]!, places[2 * i + 1]!))));
      element.hidden = seen.length === 0;
    }
    const values = textsOf(readings);
    const slow = readings?.slow;
    const { network } = values;
    const old = on && isOld(slow?.net_at) ? t("widget.values_of", { moment: moment(slow!.net_at!) }) : null;

    const chart = (part: string, chosen: Line[], max: number, format: (value: number) => string, bare: boolean) => {
      const drawn = on && max > 0 && chosen.some((line) => line.points.some((point) => point.value !== null));
      parts[part]!([drawn && [chosen, max], problem, name], () => [
        drawn && lineChart(chosen, {
          label: t("chart.label", { name: `${name}, ${chosen.map((line) => line.name).join(", ")}` }), max, format, bare,
        }),
        problem !== null && h("p", { class: "hint" }, drawn ? t("chart.not_updated", { message: problem }) : problem),
      ]);
    };
    const flow = [lines.in, lines.out];
    const top = niceMax(Math.max(0, ...flow.flatMap((line) => line.points.map((point) => point.value ?? 0))));

    if (!rings) {
      for (const part of seen) {
        if (part === "network") {
          parts[part]!([network, old], () => [opener(id, part), ...networkValues(network, true), old !== null && h("p", { class: "hint" }, old)]);
          chart("network-chart", flow, top, speed, true);
        } else {
          parts[part]!(values[part], () => [
            opener(id, part),
            ...(values[part]
              ? [h("p", { class: "value" }, h("span", {}, values[part][0]!), " ", h("span", { class: "hint" }, values[part][1]!))]
              : [h("p", { class: "hint" }, t("metric.none"))]),
          ]);
          chart(`${part}-chart`, [lines[part]], 1, percent, true);
        }
      }
      return;
    }
    const shares = { cpu: readings?.cpu ?? 0, memory: readings ? share(readings.memory_used, readings.memory_total) : 0 };
    parts.numbers!([seen, values, network, old], () => [
      ...seen.map((part) => part === "network"
        ? h("div", { class: "flow", role: "group", "aria-label": t("server.network"), "data-figures": part },
            opener(id, part),
            // Without the other two, the chart is about the network and its lines need a key.
            ...networkValues(network, seen.length === 1),
            old !== null && h("p", { class: "hint" }, old))
        : ring(part, shares[part], values[part], opener(id, part))),
    ]);
    const both = [...(shows("cpu") ? [lines.cpu] : []), ...(shows("memory") ? [lines.memory] : [])];
    if (both.length > 0) chart("chart", both, 1, percent, false);
    else chart("chart", flow, top, speed, false);
  };
}

export function networkValues(values: string[] | null, keyed: boolean): HTMLElement[] {
  if (!values) return [h("p", { class: "hint" }, t("metric.none"))];
  return values.map((value, i) =>
    h("p", { class: "value small" },
      keyed && h("i", { class: `key tone-${i + 1}` }),
      h("span", {}, value), " ",
      h("span", { class: "hint" }, t(i === 0 ? "metric.in" : "metric.out"))),
  );
}

export function ring(part: "cpu" | "memory", value: number, texts: string[] | null, title: HTMLElement | null): HTMLElement {
  const circle = { cx: 40, cy: 40, r: 34 };
  const full = Math.min(Math.max(value, 0), 1) * 100;
  const drawing = svg("svg", { viewBox: "0 0 80 80", "aria-hidden": "true" }, svg("circle", { ...circle, class: "track" }));
  // The round ends would draw a dot for nothing at all.
  if (full > 0) {
    drawing.append(svg("circle", {
      ...circle, class: `arc tone-${part === "cpu" ? 1 : 2}`, pathLength: 100, "stroke-dasharray": `${full} 100`, transform: "rotate(-90 40 40)",
    }));
  }
  const dial = h("div", { class: "dial" });
  dial.append(drawing, h("p", { class: "value" }, texts?.[0] ?? ""));
  return h(
    "div",
    { class: "ring", role: "group", "aria-label": t(`server.${part}`), "data-figures": part },
    dial,
    title,
    h("p", { class: "hint" }, texts?.[1] ?? t("metric.none")),
  );
}

export const share = (used: number, total: number) => (total > 0 ? Math.min(used / total, 1) : 0);
