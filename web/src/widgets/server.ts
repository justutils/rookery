import { call, messageOf } from "../api.ts";
import { type Line, lineChart, type Point, valuesTable } from "../chart.ts";
import { type Child, h, svg } from "../dom.ts";
import { restoreFocus } from "../form.ts";
import { bytes, moment, percent, t } from "../i18n.ts";
import { powerControls, uptimeText } from "../node-card.ts";
import { panelAddress } from "../node-form.ts";
import { privilegeHint } from "../privilege.ts";
import { repeatWhileSeen } from "../repeat.ts";
import { niceMax, type Sample } from "../series.ts";
import { describe } from "../status.ts";
import type { Store } from "../store.ts";
import type { NodeView, Part, Readings, Widget } from "../types.ts";
import { isOld, isOn, nodesOf, type WidgetView } from "./scope.ts";

/** From this width on there is room for the rings, the chart and the disks side by side. */
const WIDE = 720;
/** A scroll bar that comes and goes must not change the drawing back and forth. */
const MARGIN = 30;
const ALMOST_FULL = 0.9;

const speed = (value: number) => t("metric.per_second", { size: bytes(value) });

interface Host {
  /** State and power. It goes beside the title of the widget, or of the server. */
  head: HTMLElement;
  body: HTMLElement;
  /** The body, with its own title. */
  element: HTMLElement;
  update: (view: NodeView) => void;
  close: () => void;
}

/** All that is known of a server together. Without a chosen one, it shows each of them. */
export function serverWidget(widget: Widget, store: Store): WidgetView {
  const alone = widget.node !== null;
  const hosts = new Map<number, Host>();
  const element = h("div", { class: alone ? "hosts" : `hosts many ${widget.style}` });
  const head = h("div", { class: "host-place" });
  return {
    element,
    head: alone ? head : undefined,
    update: () => {
      const views = nodesOf(widget, store);
      for (const [id, host] of hosts) {
        if (views.some(({ node }) => node.id === id)) continue;
        host.close();
        host.element.remove();
        hosts.delete(id);
      }
      views.forEach((view, i) => {
        let host = hosts.get(view.node.id);
        if (!host) {
          hosts.set(view.node.id, (host = createHost(view, widget, store)));
          if (alone) head.append(host.head);
          else host.element.prepend(h("div", { class: "host-title" }, h("h3", {}, view.node.name), host.head));
        }
        if (element.children[i] !== host.element) element.insertBefore(host.element, element.children[i] ?? null);
        host.update(view);
      });
    },
    close: () => {
      for (const host of hosts.values()) host.close();
    },
  };
}

/** A part of the page that is made again only when what it shows changes. */
function region(element: HTMLElement): (content: unknown, make: () => Child[]) => void {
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

function createHost(first: NodeView, widget: Widget, store: Store): Host {
  const { id } = first.node;
  const shows = (part: Part) => !widget.hidden.includes(part);
  const place = (name: string) => h("div", { class: name });
  const head = place("host-head");
  const notes = place("host-notes");
  const figures = place("figures");
  const disks = place("disks");
  const facts = place("host-facts");
  const table = h("div", { class: "table", hidden: true });
  const toggle = h("button", { class: "quiet small-button", type: "button" }, t("chart.show_table"));
  const main = h("div", { class: "host-main" }, figures, disks);
  const foot = h("div", { class: "host-foot" }, facts, toggle);
  const body = h("div", { class: "host" }, notes, main, table, foot);
  const element = h("section", { class: "host-frame", role: "group", "aria-label": first.node.name }, body);
  const show = { head: region(head), notes: region(notes), disks: region(disks), facts: region(facts), table: region(table) };

  let view = first;
  let history: Sample[] = [];
  let problem: string | null = null;
  let wide = false;
  let startedAt: number | null = null;

  toggle.hidden = !(["cpu", "memory", "network"] as const).some(shows);
  toggle.addEventListener("click", () => {
    table.hidden = !table.hidden;
    main.hidden = !table.hidden;
    toggle.textContent = t(table.hidden ? "chart.show_table" : "chart.show_chart");
    draw();
  });

  let pending = false;
  const repeat = repeatWhileSeen(body, 60, () => {
    if (pending || toggle.hidden || !isOn(view)) return;
    pending = true;
    void call<Sample[]>("GET", `/nodes/${id}/history?range=${widget.range}`).then(
      (read) => {
        history = read;
        problem = null;
      },
      (error) => (problem = messageOf(error)),
    ).then(() => {
      pending = false;
      draw();
    });
  });
  const observer = new ResizeObserver(([entry]) => {
    const { width } = entry!.contentRect;
    const now = wide ? width >= WIDE - MARGIN : width >= WIDE;
    if (now === wide) return;
    wide = now;
    draw();
  });
  observer.observe(body);
  const timer = setInterval(() => {
    const uptime = head.querySelector(".uptime");
    if (uptime && startedAt !== null) uptime.textContent = uptimeText(startedAt);
  }, 30_000);

  const drawFigures = figuresDrawer(figures);
  const draw = () => {
    const readings = store.readings.get(id);
    const on = isOn(view);
    const { tone, detail } = describe(view.view);
    const rings = widget.style === "rings" || (widget.style === "auto" && wide);
    body.className = `host ${rings ? "rings" : "lines"}${on ? "" : " off"}`;
    disks.hidden = !shows("disks");

    const message = "message" in view.view ? (view.view.message ?? "") : "";
    // The state is beside the title already.
    const stale = on || !readings ? null : t("widget.values_of", { moment: moment(readings.at) });
    const isOff = view.view.state === "off" || view.view.state === "stopped_by_user";
    show.notes([detail, message, stale, tone, view.node.mac], () => [
      detail && h("p", { class: `detail ${tone}` }, t(detail, { message })),
      stale && h("p", { class: "hint" }, stale),
      isOff && !view.node.mac && h("p", { class: "hint" }, t("nodes.no_mac")),
    ]);
    const lines = linesOf(history, readings);
    drawFigures({ name: view.node.name, on, rings, shows, readings, lines, problem: on ? problem : null });
    if (shows("disks")) {
      const slow = readings?.slow;
      const missing = privilegeHint(view, "Datastore.Audit") !== null;
      const old = on && isOld(slow?.storages_at) ? moment(slow!.storages_at!) : null;
      const root = readings && [readings.root_used, readings.root_total];
      show.disks([root, slow?.storages, missing, old], () => diskList(view, readings, old));
    }
    if (!table.hidden) {
      const columns = [
        ...(shows("cpu") ? [{ ...lines.cpu, format: percent }] : []),
        ...(shows("memory") ? [{ ...lines.memory, format: percent }] : []),
        ...(shows("network") ? [{ ...lines.in, format: speed }, { ...lines.out, format: speed }] : []),
      ];
      show.table(columns, () => [valuesTable(columns)]);
    }
    drawFacts();
  };

  const drawFacts = () => {
    const guests = store.guests.get(id);
    const own = guests && guests.at !== null ? guests.guests.filter(({ status }) => !status.template) : null;
    const running = own?.filter(({ status }) => status.running).length ?? 0;
    const updates = store.updates.find((one) => one.node_id === id);
    const link = panelAddress(view.node);
    const on = isOn(view);
    show.facts([own?.length, running, updates?.count, view.pve_version, link, on, view.missing_privileges], () => [
      shows("guests") && own && !(own.length === 0 && privilegeHint(view, "VM.Audit")) &&
        h("a", { href: "#/guests" }, on
          ? t("server.guests", { on: running, all: own.length })
          : t("server.guests_off", { all: own.length })),
      shows("updates") && updates && (updates.count > 0
        ? h("a", { href: "#/updates" }, t("server.updates", { count: updates.count }))
        : h("span", {}, t("updates.none"))),
      shows("version") && view.pve_version !== null && h("span", {}, t("nodes.version", { version: view.pve_version })),
      h("a", { href: link, target: "_blank", rel: "noreferrer" }, t("nodes.open")),
      !toggle.hidden && h("span", {}, t(`range.${widget.range}`)),
    ]);
  };

  let wasOn = isOn(first);
  return {
    head,
    body,
    element,
    update: (next) => {
      view = next;
      if (view.uptime === null) startedAt = null;
      else if (startedAt === null || Math.abs(Date.now() / 1000 - view.uptime - startedAt) > 60) {
        startedAt = Date.now() / 1000 - view.uptime;
      }
      const { label, tone } = describe(view.view);
      const seen = isOn(view) || view.last_seen === null ? null : moment(view.last_seen);
      show.head([view.node, view.view, seen, startedAt], () => {
        const { buttons, failure } = powerControls(view);
        return [
          h("span", { class: `state ${tone}` }, t(label)),
          isOn(view)
            ? startedAt !== null && h("span", { class: "hint uptime" }, uptimeText(startedAt))
            : seen !== null && h("span", { class: "hint" }, t("nodes.last_seen", { moment: seen })),
          h("div", { class: "actions", "data-focus": `${id}-card`, tabindex: -1 }, ...buttons),
          failure,
        ];
      });
      // A server that comes back has a history again.
      if (isOn(view) && !wasOn) repeat.now();
      wasOn = isOn(view);
      draw();
    },
    close: () => {
      repeat.close();
      observer.disconnect();
      clearInterval(timer);
    },
  };
}

type Lines = Record<"cpu" | "memory" | "in" | "out", Line>;

/** RAM is a share here, so it has the same scale as CPU. */
function linesOf(history: Sample[], readings: Readings | undefined): Lines {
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

interface Figures {
  name: string;
  on: boolean;
  rings: boolean;
  shows: (part: Part) => boolean;
  readings: Readings | undefined;
  lines: Lines;
  problem: string | null;
}

/** CPU, RAM and network, in one of the two drawings. */
function figuresDrawer(element: HTMLElement): (figures: Figures) => void {
  let layout = "";
  let parts: Record<string, (content: unknown, make: () => Child[]) => void> = {};
  return ({ name, on, rings, shows, readings, lines, problem }) => {
    const seen = (["cpu", "memory", "network"] as const).filter(shows);
    const names = rings ? ["numbers", "chart"] : seen.flatMap((part) => [part, `${part}-chart`]);
    const wanted = JSON.stringify([rings, seen]);
    if (wanted !== layout) {
      layout = wanted;
      const places = names.map((part) => h("div", { class: part.endsWith("chart") ? "chart-place" : rings ? "numbers" : "number" }));
      parts = Object.fromEntries(names.map((part, i) => [part, region(places[i]!)]));
      element.replaceChildren(...(rings
        ? places
        : seen.map((part, i) => h("div", { class: "figure", role: "group", "aria-label": t(`server.${part}`) }, places[2 * i]!, places[2 * i + 1]!))));
      element.hidden = seen.length === 0;
    }
    const values = {
      cpu: readings && [percent(readings.cpu), t(readings.cores === 1 ? "metric.cores.one" : "metric.cores.other", { count: readings.cores })],
      memory: readings && [
        percent(share(readings.memory_used, readings.memory_total)),
        t("disk.used", { used: bytes(readings.memory_used), total: bytes(readings.memory_total) }),
      ],
    };
    const slow = readings?.slow;
    const known = slow && slow.net_in !== null && slow.net_out !== null;
    const network = known ? [speed(slow.net_in!), speed(slow.net_out!)] : null;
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
          parts[part]!([network, old], () => [h("h4", {}, t("server.network")), ...networkValues(network, true), old !== null && h("p", { class: "hint" }, old)]);
          chart("network-chart", flow, top, speed, true);
        } else {
          parts[part]!(values[part], () => [
            h("h4", {}, t(`server.${part}`)),
            ...(values[part]
              ? [h("p", { class: "value" }, values[part][0]!), h("p", { class: "hint" }, values[part][1]!)]
              : [h("p", { class: "hint" }, t("metric.none"))]),
          ]);
          // Alone in its chart, each line has the first color.
          chart(`${part}-chart`, [{ ...lines[part], tone: 1 }], 1, percent, true);
        }
      }
      return;
    }
    const shares = { cpu: readings?.cpu ?? 0, memory: readings ? share(readings.memory_used, readings.memory_total) : 0 };
    parts.numbers!([seen, values, network, old], () => [
      ...seen.map((part) => part === "network"
        ? h("div", { class: "flow", role: "group", "aria-label": t("server.network") },
            h("h4", {}, t("server.network")),
            // Without the other two, the chart is about the network and its lines need a key.
            ...networkValues(network, seen.length === 1),
            old !== null && h("p", { class: "hint" }, old))
        : ring(t(`server.${part}`), part === "cpu" ? 1 : 2, shares[part], values[part])),
    ]);
    const both = [...(shows("cpu") ? [lines.cpu] : []), ...(shows("memory") ? [lines.memory] : [])];
    if (both.length > 0) chart("chart", both, 1, percent, false);
    else chart("chart", flow, top, speed, false);
  };
}

function networkValues(values: string[] | null, keyed: boolean): HTMLElement[] {
  if (!values) return [h("p", { class: "hint" }, t("metric.none"))];
  return values.map((value, i) =>
    h("p", { class: "value small" },
      keyed && h("i", { class: `key tone-${i + 1}` }),
      h("span", {}, value), " ",
      h("span", { class: "hint" }, t(i === 0 ? "metric.in" : "metric.out"))),
  );
}

function ring(name: string, tone: 1 | 2, value: number, texts: string[] | undefined): HTMLElement {
  const circle = { cx: 40, cy: 40, r: 34 };
  const full = Math.min(Math.max(value, 0), 1) * 100;
  const drawing = svg("svg", { viewBox: "0 0 80 80", "aria-hidden": "true" }, svg("circle", { ...circle, class: "track" }));
  // The round ends would draw a dot for nothing at all.
  if (full > 0) {
    drawing.append(svg("circle", {
      ...circle, class: `arc tone-${tone}`, pathLength: 100, "stroke-dasharray": `${full} 100`, transform: "rotate(-90 40 40)",
    }));
  }
  const dial = h("div", { class: "dial" });
  dial.append(drawing, h("p", { class: "value" }, texts?.[0] ?? ""));
  return h(
    "div",
    { class: "ring", role: "group", "aria-label": name },
    dial,
    h("h4", {}, name),
    h("p", { class: "hint" }, texts?.[1] ?? t("metric.none")),
  );
}

const share = (used: number, total: number) => (total > 0 ? Math.min(used / total, 1) : 0);

function diskList(view: NodeView, readings: Readings | undefined, old: string | null): Child[] {
  const title = h("h4", {}, t("server.disks"));
  if (!readings) return [title, h("p", { class: "hint" }, t("metric.none"))];
  const storages = readings.slow?.storages;
  // The storage that is on the disk of the system has its same size.
  const own = !storages?.some((storage) => storage.total === readings.root_total);
  return [
    title,
    own && bar(t("disk.system"), readings.root_used, readings.root_total),
    ...(storages ?? []).map((storage) => bar(storage.name, storage.used, storage.total)),
    !storages && h("p", { class: "hint" }, t("server.no_storages")),
    old !== null && h("p", { class: "hint" }, t("widget.values_of", { moment: old })),
    // Without the privilege Proxmox gives an empty list, not an error.
    storages?.length === 0 && privilegeHint(view, "Datastore.Audit"),
  ];
}

function bar(name: string, used: number, total: number): HTMLElement {
  const part = share(used, total);
  const full = part >= ALMOST_FULL;
  const fill = h("div", { class: "fill" });
  fill.style.setProperty("width", `${part * 100}%`);
  return h(
    "div",
    { class: full ? "disk full" : "disk" },
    h("span", { class: "disk-name" }, name),
    h("div", { class: "meter", "aria-hidden": "true" }, fill),
    h("b", {}, percent(part)),
    h(
      "span",
      { class: "hint" },
      t("disk.used", { used: bytes(used), total: bytes(total) }),
      full && h("b", { class: "warning" }, ` ${t("disk.almost_full")}`),
    ),
  );
}
