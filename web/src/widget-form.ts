import { field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";
import type { Kind, Level, NodeView, Range, Widget } from "./types.ts";
import { hasTotal } from "./widgets/index.ts";

const KINDS: Kind[] = ["status", "cpu", "memory", "disk", "network", "guests", "updates", "tasks", "log"];
const RANGES: Range[] = ["hour", "day", "week", "month", "year"];
const LEVELS: Level[] = ["error", "warning", "info"];

/** The size of a new widget, in columns and rows. */
const SIZES: Record<Kind, [number, number]> = {
  status: [6, 3], cpu: [6, 3], memory: [6, 3], network: [6, 3], disk: [4, 3],
  guests: [4, 4], updates: [4, 3], tasks: [6, 4], log: [8, 4],
};

export function newWidget(kind: Kind, place: Partial<Widget> = {}): Widget {
  const [w, h] = SIZES[kind];
  return {
    id: crypto.randomUUID(),
    kind, title: "", node: null, total: false, range: "hour", level: "warning", x: 0, y: 0, w, h,
    ...place,
  };
}

function choice(options: [string, string][], selected: string): HTMLSelectElement {
  const items = options.map(([value, text]) =>
    h("option", { value, selected: value === selected }, text),
  );
  return h("select", {}, ...items);
}

/** Asks what a widget shows. Without `old` it makes a new one. */
export function widgetForm(old: Widget | null, nodes: NodeView[], done: (widget: Widget) => void): void {
  const start = old ?? newWidget("cpu");
  openDialog(t(old ? "widget.edit_title" : "widget.add_title"), (close) => {
    const kind = choice(KINDS.map((kind) => [kind, t(`kind.${kind}`)]), start.kind);
    const servers: [string, string][] = nodes.map(({ node }) => [String(node.id), node.name]);
    // A widget of a removed server starts from all of them.
    const known = nodes.some(({ node }) => node.id === start.node);
    const scope = choice([["", t("widget.all")], ...servers], known ? String(start.node) : "");
    const values = choice(
      [["each", t("widget.per_node")], ["total", t("widget.sum")]],
      start.total ? "total" : "each",
    );
    const range = choice(RANGES.map((range) => [range, t(`range.${range}`)]), start.range);
    const level = choice(LEVELS.map((level) => [level, t(`level.${level}`)]), start.level);
    const title = h("input", { maxlength: 60, autocomplete: "off", value: start.title });
    const read = (): Widget => {
      const widget: Widget = {
        ...start,
        kind: kind.value as Kind,
        node: scope.value === "" ? null : Number(scope.value),
        range: range.value as Range,
        level: level.value as Level,
        title: title.value.trim(),
      };
      widget.total = hasTotal(widget) && widget.node === null && values.value === "total";
      if (!old) [widget.w, widget.h] = SIZES[widget.kind];
      return widget;
    };
    const valuesField = field(t("widget.values"), values);
    const rangeField = field(t("widget.range"), range);
    const levelField = field(t("widget.level"), level);
    const adapt = () => {
      const widget = read();
      valuesField.hidden = !hasTotal(widget) || widget.node !== null;
      rangeField.hidden = !hasTotal(widget);
      levelField.hidden = widget.kind !== "log";
    };
    kind.addEventListener("change", adapt);
    scope.addEventListener("change", adapt);
    adapt();
    const { form } = taskForm(
      [
        field(t("widget.kind"), kind),
        field(t("widget.scope"), scope),
        valuesField,
        rangeField,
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
