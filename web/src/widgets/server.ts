import { call, messageOf } from "../api.ts";
import { type Child, h } from "../dom.ts";
import { bytes, moment, percent, t } from "../i18n.ts";
import { certificateButton, uptimeText } from "../node-card.ts";
import { panelAddress } from "../node-form.ts";
import { privilegeHint } from "../privilege.ts";
import { repeatWhileSeen } from "../repeat.ts";
import type { Sample } from "../series.ts";
import { describe } from "../status.ts";
import type { Store } from "../store.ts";
import type { NodeView, Part, Readings, Widget } from "../types.ts";
import { openDetails } from "./details.ts";
import { type Figure, figuresDrawer, linesOf, region, share } from "./figures.ts";
import { isOld, isOn, nodesOf, type WidgetView } from "./scope.ts";

/** From this width on there is room for the rings, the chart and the disks side by side. */
const WIDE = 720;
/** A scroll bar that comes and goes must not change the drawing back and forth. */
const MARGIN = 30;
const ALMOST_FULL = 0.9;

interface Host {
  /** The state. It goes beside the title of the widget, or of the node. */
  head: HTMLElement;
  body: HTMLElement;
  /** The body, with its own title. */
  element: HTMLElement;
  update: (view: NodeView) => void;
  close: () => void;
}

/** All that is known of a node together. Without a chosen one, it shows each of them. */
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
          else host.element.prepend(h("div", { class: "host-title" }, h("h3", {}, h("a", { href: "#/nodes" }, view.node.name)), host.head));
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

function createHost(first: NodeView, widget: Widget, store: Store): Host {
  const { id } = first.node;
  const shows = (part: Part) => !widget.hidden.includes(part);
  const place = (name: string) => h("div", { class: name });
  const head = place("host-head");
  const notes = place("host-notes");
  const figures = place("figures");
  const disks = place("disks");
  const facts = place("host-facts");
  const main = h("div", { class: "host-main" }, figures, disks);
  const foot = h("div", { class: "host-foot" }, facts);
  const body = h("div", { class: "host" }, notes, main, foot);
  const element = h("section", { class: "host-frame", role: "group", "aria-label": first.node.name }, body);
  const show = { head: region(head), notes: region(notes), disks: region(disks), facts: region(facts) };

  let view = first;
  let history: Sample[] = [];
  let problem: string | null = null;
  let wide = false;
  let startedAt: number | null = null;

  const charted = (["cpu", "memory", "network"] as const).some(shows);
  let details: (() => void) | null = null;
  const open = (from: EventTarget | null) => {
    const chosen = from instanceof Element ? from.closest<HTMLElement>("[data-figures]") : null;
    if (!chosen) return;
    const parts = chosen.dataset.figures!.split(" ") as Figure[];
    // The place where the keyboard comes back is the name: a chart can be drawn again meanwhile.
    figures.querySelector<HTMLElement>(`[data-focus="${id}-${parts[0]}"]`)?.focus({ preventScroll: true });
    details = openDetails(id, parts, widget.range, store);
  };
  figures.addEventListener("click", (event) => open(event.target));
  figures.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && event.target instanceof Element && event.target.matches(".plot")) {
      event.preventDefault();
      open(event.target);
    }
  });

  let pending = false;
  const repeat = repeatWhileSeen(body, 60, () => {
    if (pending || !charted || !isOn(view)) return;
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
    show.notes([detail, message, stale, tone], () => [
      detail && h("p", { class: `detail ${tone}` }, t(detail, { message })),
      stale && h("p", { class: "hint" }, stale),
    ]);
    const lines = linesOf(history, readings);
    drawFigures({ id, name: view.node.name, on, rings, shows, readings, lines, problem: on ? problem : null });
    if (shows("disks")) {
      const slow = readings?.slow;
      const missing = privilegeHint(view, "Datastore.Audit") !== null;
      const old = on && isOld(slow?.storages_at) ? moment(slow!.storages_at!) : null;
      const root = readings && [readings.root_used, readings.root_total];
      show.disks([root, slow?.storages, missing, old], () => diskList(view, readings, old));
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
      charted && h("span", {}, t(`range.${widget.range}`)),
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
        const certificate = certificateButton(view);
        return [
          h("span", { class: `state ${tone}` }, t(label)),
          isOn(view)
            ? startedAt !== null && h("span", { class: "hint uptime" }, uptimeText(startedAt))
            : seen !== null && h("span", { class: "hint" }, t("nodes.last_seen", { moment: seen })),
          certificate && h("div", { class: "actions" }, certificate),
        ];
      });
      // A node that comes back has a history again.
      if (isOn(view) && !wasOn) repeat.now();
      wasOn = isOn(view);
      draw();
    },
    close: () => {
      details?.();
      repeat.close();
      observer.disconnect();
      clearInterval(timer);
    },
  };
}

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
