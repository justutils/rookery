import { ApiError, call, messageOf } from "./api.ts";
import { choice, field, h } from "./dom.ts";
import { language, moment, t } from "./i18n.ts";
import { privilegeHint } from "./privilege.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import { eventRow, taskRow } from "./task-row.ts";
import { type Level, LEVELS, type LogEntry, type NodeView, type Task } from "./types.ts";
import { viewBar } from "./views.ts";
import { isOn } from "./widgets/scope.ts";

const TASKS = 50;

interface LogPage {
  levels: boolean;
  entries: LogEntry[];
  before: string | null;
  cut: boolean;
}

/** The whole log of one server: its tasks, or what the system wrote. */
export function logsPage(store: Store, query: string): Page {
  const asked = new URLSearchParams(query);
  const system = asked.get("tab") === "system";
  const notes = h("div", { class: "notes", role: "status" });
  const list = h("ul", { class: "feed whole", "aria-label": t(system ? "logs.system" : "logs.tasks") });
  const more = h("button", { hidden: true, onclick: () => void read(true) }, t("logs.older"));

  const server = choice([], "");
  const guest = h("input", { type: "number", min: 100, step: 1, inputmode: "numeric", value: asked.get("vmid") });
  const level = choice([["", t("guests.all")], ...LEVELS.map((level): [string, string] => [level, t(`level.${level}`)])], asked.get("level") ?? "");
  const service = h("input", { maxlength: 128, autocomplete: "off", autocapitalize: "none", spellcheck: "false", value: asked.get("service") });
  const from = h("input", { type: "datetime-local", value: asked.get("from") });
  const to = h("input", { type: "datetime-local", value: asked.get("to") });
  const filters: [string, HTMLInputElement | HTMLSelectElement][] = system
    ? [["node", server], ["level", level], ["service", service], ["from", from], ["to", to]]
    : [["node", server], ["vmid", guest]];

  const tab = (name: "tasks" | "system") => {
    const current = (name === "system") === system;
    const node = asked.get("node");
    return h("a", { href: `#/logs?tab=${name}${node ? `&node=${node}` : ""}`, "aria-current": current ? "page" : null }, t(`logs.${name}`));
  };
  /** What is asked now, as the address of the page has it. */
  const present = () => {
    const kept = new URLSearchParams({ tab: system ? "system" : "tasks" });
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
        : [field(t("logs.guest"), guest)]),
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
  const view = (): NodeView | undefined => store.nodes?.find(({ node }) => String(node.id) === server.value);

  const say = (...parts: (HTMLElement | null)[]) => notes.replaceChildren(...parts.filter((part) => part !== null));
  const hint = (text: string) => h("p", { class: "hint" }, text);

  const readTasks = async (node: NodeView, start: number): Promise<HTMLElement[]> => {
    const own = guest.value === "" ? "" : `&vmid=${guest.valueAsNumber}`;
    const tasks = await call<Task[]>("GET", `/nodes/${node.node.id}/task-list?start=${start}${own}`);
    next = tasks.length < TASKS ? null : String(start + TASKS);
    say();
    return tasks.map((task) => taskRow(task, node, { open: true }));
  };
  const readSystem = async (node: NodeView, before: string | null): Promise<HTMLElement[]> => {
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
    next = wanted.has("since") ? null : page.before;
    say(
      page.cut ? h("p", { class: "notice" }, t("logs.cut", { count: new Intl.NumberFormat(language).format(page.entries.length) })) : null,
      page.levels ? null : hint(t("log.no_levels")),
    );
    return page.entries.reverse().map((entry) => logRow(entry));
  };

  const read = async (older: boolean) => {
    const node = view();
    const mine = ++turn;
    more.disabled = true;
    if (!older) {
      history.replaceState(null, "", `#/logs?${present()}`);
      views.update();
      asked.set("node", server.value);
      element.querySelector(".tabs")!.replaceChildren(tab("tasks"), tab("system"));
    }
    if (!node || !isOn(node)) {
      list.replaceChildren();
      list.hidden = true;
      more.hidden = true;
      if (store.nodes !== null) say(hint(t(node ? "logs.off" : "logs.no_server")));
      return;
    }
    if (!older) say(hint(t("app.working")));
    const start = older ? next : null;
    try {
      const rows = await (system ? readSystem(node, start) : readTasks(node, Number(start ?? 0)));
      if (closed || mine !== turn) return;
      if (older) list.append(...rows);
      else list.replaceChildren(...rows);
      if (!older && rows.length === 0) say(...[...notes.children] as HTMLElement[], hint(t("feed.empty")));
    } catch (error) {
      if (closed || mine !== turn) return;
      if (!older) list.replaceChildren();
      const lacking = error instanceof ApiError && error.code === "missing_privilege";
      say(lacking ? privilegeHint(node, "Sys.Syslog", true) : h("p", { class: "alert", role: "alert" }, messageOf(error)));
    }
    list.hidden = list.children.length === 0;
    more.hidden = next === null;
    more.disabled = false;
  };
  for (const [, control] of filters) control.addEventListener("change", () => void read(false));

  let known = "";
  const update = () => {
    if (store.nodes === null) return;
    const servers = store.nodes.map(({ node }): [number, string] => [node.id, node.name]);
    const now = JSON.stringify(servers);
    if (now !== known) {
      const first = store.nodes.find(isOn) ?? store.nodes[0];
      const wanted = server.value || asked.get("node") || String(first?.node.id ?? "");
      server.replaceChildren(...servers.map(([id, name]) => h("option", { value: id }, name)));
      server.value = wanted;
      if (server.selectedIndex < 0) server.selectedIndex = 0;
    }
    const node = view();
    // It reads by itself when it opens, and when the server comes back.
    const on = node !== undefined && isOn(node);
    if (now !== known || on !== wasOn) void read(false);
    known = now;
    wasOn = on;
    views.update();
  };
  let wasOn: boolean | null = null;
  server.addEventListener("change", () => {
    const node = view();
    wasOn = node !== undefined && isOn(node);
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
