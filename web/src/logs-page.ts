import { ApiError, call, messageOf } from "./api.ts";
import { choice, field, h } from "./dom.ts";
import { language, moment, t } from "./i18n.ts";
import { isIn, scopeChoice, scopeOf, valueOf } from "./node-scope.ts";
import { privilegeHint } from "./privilege.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import { eventRow, taskRow } from "./task-row.ts";
import { type Level, LEVELS, type LogEntry, type NodeView, type Task } from "./types.ts";
import { viewBar } from "./views.ts";
import { isOn } from "./widgets/scope.ts";

/** A page of the tasks of one or more nodes. */
interface Tasks {
  tasks: (Task & { node_id: number })[];
  missing: number[];
  more: boolean;
}

interface LogPage {
  levels: boolean;
  entries: LogEntry[];
  before: string | null;
  cut: boolean;
}

/** What a reading gives to the page. */
interface Answer {
  rows: HTMLElement[];
  next: string | null;
  notes: (HTMLElement | null)[];
}

/** The tasks of the nodes, or the whole log of the system of one of them. */
export function logsPage(store: Store, query: string): Page {
  const asked = new URLSearchParams(query);
  const system = asked.get("tab") === "system";
  const notes = h("div", { class: "notes", role: "status" });
  const list = h("ul", { class: "feed whole", "aria-label": t(system ? "logs.system" : "logs.tasks") });
  const more = h("button", { hidden: true, onclick: () => void read(true) }, t("logs.older"));

  const server = choice([], "");
  const guest = h("input", { type: "number", min: 100, step: 1, inputmode: "numeric", value: asked.get("vmid") });
  const state = choice([["", t("guests.all")], ["errors", t("logs.errors")], ["running", t("logs.running")]], asked.get("state") ?? "");
  const level = choice([["", t("guests.all")], ...LEVELS.map((level): [string, string] => [level, t(`level.${level}`)])], asked.get("level") ?? "");
  const service = h("input", { maxlength: 128, autocomplete: "off", autocapitalize: "none", spellcheck: "false", value: asked.get("service") });
  const from = h("input", { type: "datetime-local", value: asked.get("from") });
  const to = h("input", { type: "datetime-local", value: asked.get("to") });
  const filters: [string, HTMLInputElement | HTMLSelectElement][] = system
    ? [["level", level], ["service", service], ["from", from], ["to", to]]
    : [["vmid", guest], ["state", state]];
  /** The place, as an address has it. */
  const place = (value: string) => {
    const { node, group } = scopeOf(value);
    return new URLSearchParams(group !== null ? { group } : node !== null ? { node: String(node) } : {});
  };

  const tab = (name: "tasks" | "system") => {
    const current = (name === "system") === system;
    return h("a", { href: `#/logs?${new URLSearchParams([["tab", name], ...place(server.value)])}`, "aria-current": current ? "page" : null }, t(`logs.${name}`));
  };
  /** What is asked now, as the address of the page has it. */
  const present = () => {
    const kept = new URLSearchParams([["tab", system ? "system" : "tasks"], ...place(server.value)]);
    for (const [name, control] of filters) if (control.value) kept.set(name, control.value);
    return kept.toString();
  };
  const views = viewBar("logs", store, present);
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("nav.logs"))),
    views.element,
    h("nav", { class: "tabs", "aria-label": t("nav.logs") }, tab("tasks"), tab("system")),
    h(
      "form",
      {
        class: "filters log-filters",
        onsubmit: (event) => {
          event.preventDefault();
          void read(false);
        },
      },
      field(t("widget.scope"), server),
      ...(system
        ? [
            field(t("widget.level"), level),
            field(t("logs.service"), service, t("logs.service_hint")),
            field(t("logs.from"), from),
            field(t("logs.to"), to),
          ]
        : [field(t("logs.guest"), guest), field(t("logs.state"), state)]),
      h("button", { type: "submit" }, t("logs.read")),
    ),
    notes,
    list,
    h("p", {}, more),
  );

  let closed = false;
  /** Counts the questions, so a late answer to an old one is left out. */
  let turn = 0;
  let next: string | null = null;
  /** The nodes that are asked. */
  const chosen = (): NodeView[] => (store.nodes ?? []).filter(({ node }) => isIn(node, scopeOf(server.value)));

  const say = (...parts: (HTMLElement | null)[]) => notes.replaceChildren(...parts.filter((part) => part !== null));
  const hint = (text: string) => h("p", { class: "hint" }, text);

  const readTasks = async (start: number): Promise<Answer> => {
    const wanted = place(server.value);
    wanted.set("start", String(start));
    if (guest.value !== "") wanted.set("vmid", String(guest.valueAsNumber));
    if (state.value) wanted.set(state.value, "true");
    const { tasks, missing, more } = await call<Tasks>("GET", `/tasks?${wanted}`);
    const nodes = new Map((store.nodes ?? []).map((view) => [view.node.id, view]));
    const names = missing.flatMap((id) => nodes.get(id)?.node.name ?? []);
    const named = scopeOf(server.value).node === null;
    const rows = tasks.flatMap((task) => {
      const node = nodes.get(task.node_id);
      return node === undefined ? [] : [taskRow(task, node, { named, open: true })];
    });
    return {
      rows,
      next: more ? String(start + tasks.length) : null,
      notes: [names.length === 0 ? null : h("p", { class: "notice" }, t("logs.missing", { names: names.join(", ") }))],
    };
  };
  const readSystem = async (node: NodeView, before: string | null): Promise<Answer> => {
    const wanted = new URLSearchParams();
    if (level.value) wanted.set("level", level.value);
    if (service.value.trim()) wanted.set("service", service.value.trim());
    if (from.value || to.value) {
      // One end alone goes to now, or a day back.
      const until = to.value ? seconds(to.value) : Math.floor(Date.now() / 1000);
      wanted.set("since", String(from.value ? seconds(from.value) : until - 24 * 3600));
      wanted.set("until", String(until));
    } else if (before !== null) wanted.set("before", before);
    const page = await call<LogPage>("GET", `/nodes/${node.node.id}/journal?${wanted}`);
    return {
      rows: page.entries.reverse().map((entry) => logRow(entry)),
      next: wanted.has("since") ? null : page.before,
      notes: [
        page.cut ? h("p", { class: "notice" }, t("logs.cut", { count: new Intl.NumberFormat(language).format(page.entries.length) })) : null,
        page.levels ? null : hint(t("log.no_levels")),
      ],
    };
  };

  const read = async (older: boolean) => {
    const nodes = chosen();
    const mine = ++turn;
    more.disabled = true;
    if (!older) {
      history.replaceState(null, "", `#/logs?${present()}`);
      views.update();
      element.querySelector(".tabs")!.replaceChildren(tab("tasks"), tab("system"));
    }
    const node = nodes.find(isOn);
    if (!node) {
      list.replaceChildren();
      list.hidden = true;
      more.hidden = true;
      if (store.nodes !== null) say(hint(t(nodes.length === 0 ? "logs.no_server" : scopeOf(server.value).node === null ? "logs.none_on" : "logs.off")));
      return;
    }
    if (!older) say(hint(t("app.working")));
    const start = older ? next : null;
    try {
      const answer = await (system ? readSystem(node, start) : readTasks(Number(start ?? 0)));
      if (closed || mine !== turn) return;
      const { rows } = answer;
      next = answer.next;
      if (older) list.append(...rows);
      else list.replaceChildren(...rows);
      say(...answer.notes, !older && rows.length === 0 ? hint(t("feed.empty")) : null);
    } catch (error) {
      if (closed || mine !== turn) return;
      if (!older) list.replaceChildren();
      if (error instanceof ApiError && error.code === "deep_page") next = null;
      const lacking = error instanceof ApiError && error.code === "missing_privilege";
      say(lacking ? privilegeHint(node, "Sys.Syslog", true) : h("p", { class: "alert", role: "alert" }, messageOf(error)));
    }
    list.hidden = list.children.length === 0;
    more.hidden = next === null;
    more.disabled = false;
  };
  for (const control of [server, ...filters.map(([, control]) => control)]) control.addEventListener("change", () => void read(false));

  let known = "";
  const update = () => {
    if (store.nodes === null) return;
    const now = JSON.stringify(store.nodes.map(({ node }) => [node.id, node.name, node.group]));
    if (now !== known) {
      let wanted = known === "" ? scopeOf(valueOf({ node: Number(asked.get("node")) || null, group: asked.get("group") })) : scopeOf(server.value);
      if (system && !store.nodes.some(({ node }) => node.id === wanted.node)) {
        // The log of the system is of one node.
        const inside = store.nodes.filter(({ node }) => isIn(node, { node: null, group: wanted.group }));
        wanted = { node: ([...inside, ...store.nodes].find(isOn) ?? store.nodes[0])?.node.id ?? null, group: null };
      }
      const nodes = system ? store.nodes.map((view) => ({ ...view, node: { ...view.node, group: null } })) : store.nodes;
      server.replaceChildren(...scopeChoice(nodes, wanted, system ? null : t("guests.all")).childNodes);
      server.value = valueOf(wanted);
    }
    // It reads by itself when it opens, and when the server comes back.
    const on = chosen().some(isOn);
    if (now !== known || on !== wasOn) void read(false);
    known = now;
    wasOn = on;
    views.update();
  };
  let wasOn: boolean | null = null;
  server.addEventListener("change", () => {
    wasOn = chosen().some(isOn);
  });
  update();
  const stop = store.onChange(update);
  return {
    element,
    close: () => {
      closed = true;
      stop();
    },
  };
}

function seconds(local: string): number {
  return Math.floor(new Date(local).getTime() / 1000);
}

/** One message of the system. */
export function logRow({ time, source, message, level }: LogEntry, named?: string): HTMLElement {
  const [tone, mark] = level === "error" ? (["error", "problem"] as const) : level === "warning" ? (["attention", "problem"] as const) : (["", "note"] as const);
  return eventRow(
    tone,
    mark,
    time === null ? "" : moment(time),
    h("p", { class: "message" }, message),
    h(
      "p",
      { class: "hint facts" },
      level && h("span", { class: `level ${level}` }, t(`log.${level as Level}`)),
      named !== undefined && h("span", {}, named),
      source && h("span", {}, source),
    ),
  );
}
