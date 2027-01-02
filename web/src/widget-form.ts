import { checkbox, choice, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";
import { isIn, scopeChoice, scopeOf } from "./node-scope.ts";
import { type Kind, type Level, LEVELS, type Metric, type NodeView, PARTS, type Range, type Style, type Widget } from "./types.ts";

const KINDS: Kind[] = ["server", "guests", "busiest", "links", "updates", "tasks", "log"];
/** What was saved as "lines" is drawn as the first one. */
const DRAWINGS: Exclude<Style, "lines">[] = ["auto", "rings"];
const METRICS: Metric[] = ["cpu", "memory"];
const RANGES: Range[] = ["hour", "day", "week", "month", "year"];

/** The size of a new widget, in columns and rows. */
const SIZES: Record<Kind, [number, number]> = {
  server: [12, 3],
  guests: [6, 4], busiest: [6, 4], links: [4, 3], updates: [4, 3], tasks: [6, 4], log: [8, 4],
};

export function newWidget(kind: Kind, place: Partial<Widget> = {}): Widget {
  const [w, h] = SIZES[kind];
  return {
    id: crypto.randomUUID(),
    kind, title: "", node: null, group: null, range: "hour", level: "warning", style: "auto", metric: "cpu", hidden: [], x: 0, y: 0, w, h,
    ...place,
  };
}

/** Asks what a widget shows. Without `old` it makes a new one. */
export function widgetForm(old: Widget | null, nodes: NodeView[], done: (widget: Widget) => void): void {
  const start = old ?? newWidget("server", { node: nodes[0]?.node.id ?? null });
  openDialog(t(old ? "widget.edit_title" : "widget.add_title"), (close) => {
    const kind = choice(KINDS.map((kind) => [kind, t(`kind.${kind}`)]), start.kind);
    // A widget of what is gone starts from all of them.
    const known = nodes.some(({ node }) => isIn(node, start));
    const scope = scopeChoice(nodes, known ? start : { node: null, group: null }, t("widget.all"));
    const style = choice(DRAWINGS.map((style) => [style, t(`style.${style}`)]), start.style === "rings" ? "rings" : "auto");
    const switches = PARTS.map((part) => {
      const input = h("input", { type: "checkbox", role: "switch", checked: !start.hidden.includes(part) });
      return { part, input };
    });
    const range = choice(RANGES.map((range) => [range, t(`range.${range}`)]), start.range);
    const metric = choice(METRICS.map((metric) => [metric, t(`metric.${metric}`)]), start.metric);
    const level = choice(LEVELS.map((level) => [level, t(`level.${level}`)]), start.level);
    const title = h("input", { maxlength: 60, autocomplete: "off", value: start.title });
    const read = (): Widget => {
      const widget: Widget = {
        ...start,
        kind: kind.value as Kind,
        ...scopeOf(scope.value),
        range: range.value as Range,
        level: level.value as Level,
        style: style.value as Style,
        metric: metric.value as Metric,
        hidden: switches.filter(({ input }) => !input.checked).map(({ part }) => part),
        title: title.value.trim(),
      };
      if (!old) [widget.w, widget.h] = SIZES[widget.kind];
      return widget;
    };
    const styleField = field(t("widget.style"), style);
    const parts = h(
      "fieldset",
      { class: "switches" },
      h("legend", {}, t("widget.show")),
      ...switches.map(({ part, input }) => checkbox(t(part === "guests" || part === "updates" ? `server.${part}_label` : `server.${part}`), input)),
    );
    const rangeField = field(t("widget.range"), range);
    const metricField = field(t("widget.metric"), metric);
    const levelField = field(t("widget.level"), level);
    const adapt = () => {
      const widget = read();
      const server = widget.kind === "server";
      for (const one of [styleField, parts, rangeField]) one.hidden = !server;
      metricField.hidden = widget.kind !== "busiest";
      levelField.hidden = widget.kind !== "log";
    };
    kind.addEventListener("change", () => {
      // A server has its own widget. The lists are more useful with all of them.
      if (!old) scope.value = kind.value === "server" ? String(nodes[0]?.node.id ?? "") : "";
      adapt();
    });
    scope.addEventListener("change", adapt);
    adapt();
    const { form } = taskForm(
      [
        field(t("widget.kind"), kind),
        field(t("widget.scope"), scope),
        styleField,
        parts,
        rangeField,
        metricField,
        levelField,
        field(t("widget.name"), title, t("widget.name_hint")),
      ],
      t(old ? "widget.apply" : "widget.add"),
      async () => {
        close();
        done(read());
      },
      [cancelButton(close)],
    );
    return [form];
  });
}
