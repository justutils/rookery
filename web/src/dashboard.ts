import { ApiError, call, messageOf } from "./api.ts";
import { h, icon } from "./dom.ts";
import { openDialog } from "./form.ts";
import { append, COLUMNS, inOrder, put, type Rect, remove, swap } from "./grid.ts";
import { type Key, t } from "./i18n.ts";
import { ICONS, type IconName } from "./icons.ts";
import { nodesPage } from "./nodes.ts";
import { MOST_WIDGETS } from "./server-widget.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import { summaryOf } from "./summary.ts";
import type { Dashboard, NodeView, Widget } from "./types.ts";
import { newWidget, widgetForm } from "./widget-form.ts";
import { region } from "./widgets/figures.ts";
import { createWidget, nodesOf, titleOf, type WidgetView } from "./widgets/index.ts";

/** What the page shows until someone edits the dashboard: a widget for each server, then two lists. */
function firstLayout(nodes: NodeView[]): Widget[] {
  const [w, height] = nodes.length <= 2 ? [12, 3] : [6, 4];
  const columns = 12 / w!;
  const servers = nodes.slice(0, MOST_WIDGETS - 2).map(({ node }, i) =>
    newWidget("server", { id: `server-${node.id}`, node: node.id, x: (i % columns) * w!, y: Math.floor(i / columns) * height!, w: w!, h: height! }),
  );
  const y = Math.ceil(servers.length / columns) * height!;
  return [
    ...servers,
    newWidget("guests", { id: "guests", x: 0, y, w: 6, h: 4 }),
    newWidget("tasks", { id: "tasks", x: 6, y, w: 6, h: 4 }),
  ];
}

interface Frame {
  element: HTMLElement;
  heading: HTMLElement;
  /** What the view puts beside the title. */
  beside: HTMLElement;
  body: HTMLElement;
  view: WidgetView | null;
  /** What the view was made from. Another place or title does not need a new view. */
  made: string;
}

/** The dashboard, or the list of servers until there is one. */
export function dashboardPage(store: Store): Page {
  const element = h("div");
  let inner: Page | undefined;
  let empty: boolean | undefined;
  const choose = () => {
    if (store.nodes === null) return;
    const none = store.nodes.length === 0;
    if (none === empty) return;
    empty = none;
    inner?.close();
    inner = none ? nodesPage(store) : grid(store);
    element.replaceChildren(inner.element);
  };
  choose();
  const stop = store.onChange(choose);
  return {
    element,
    close: () => {
      stop();
      inner?.close();
    },
    leave: async () => (inner?.leave ? inner.leave() : true),
  };
}

function grid(store: Store): Page {
  const frames = new Map<string, Frame>();
  const board = h("div", { class: "grid" });
  const none = h("p", { class: "hint", hidden: true }, t("dashboard.none"));
  const hint = h("p", { class: "hint edit-hint", hidden: true }, t("dashboard.hint"));
  const notice = h("p", { class: "notice", role: "status", hidden: true }, t("dashboard.changed"));
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
  const spoken = h("p", { class: "spoken", "aria-live": "assertive" });
  const tools = h("div", { class: "actions" });
  const summary = h("ul", { class: "summary", "aria-label": t("summary.label") });
  const title = h("div", { class: "title" }, h("h1", {}, t("dashboard.title")), tools);
  const element = h(
    "main",
    { class: "wide" },
    title,
    summary,
    hint, notice, failure, spoken, none, board,
  );

  /** The layout being edited, with the revision it started from. */
  let draft: { from: Dashboard; before: Widget[]; widgets: Widget[] } | null = null;
  /** The widget that is following the pointer or the arrows. */
  let held: { id: string; mode: "move" | "resize"; before: Widget[]; rect: Rect } | null = null;
  let saving: Promise<void> | null = null;

  const saved = () => store.dashboard?.widgets ?? firstLayout(store.nodes ?? []);
  const layout = () => draft?.widgets ?? saved();
  const changed = () => draft !== null && JSON.stringify(draft.widgets) !== JSON.stringify(draft.before);
  const fail = (error: unknown) => {
    failure.textContent = error === null ? "" : messageOf(error);
    failure.hidden = error === null;
  };

  const showTools = () => {
    const button = (label: Key, onclick: () => void, tone: string | null = null, name?: IconName) =>
      h("button", { class: tone, onclick, "data-focus": label }, name && icon(ICONS[name]), t(label));
    tools.replaceChildren(
      ...(draft
        ? [
            button("dashboard.add", addWidget, null, "add"),
            button("dashboard.cancel", stopEditing),
            button("dashboard.save", () => save(draft!.from.revision), "primary"),
          ]
        : [button("dashboard.edit", edit, null, "edit")]),
    );
  };
  const focusTool = (label: Key) => tools.querySelector<HTMLElement>(`[data-focus="${label}"]`)?.focus();

  const edit = () => {
    if (!store.dashboard) return;
    const before = saved();
    draft = { from: store.dashboard, before, widgets: before };
    showTools();
    show();
    focusTool("dashboard.add");
  };
  const stopEditing = () => {
    draft = null;
    held = null;
    notice.hidden = true;
    fail(null);
    showTools();
    show();
    focusTool("dashboard.edit");
  };
  const change = (widgets: Widget[]) => {
    draft!.widgets = widgets;
    show();
  };
  const addWidget = () => {
    if (draft && draft.widgets.length >= MOST_WIDGETS) return fail(new Error(t("dashboard.full")));
    fail(null);
    widgetForm(null, store.nodes ?? [], (widget) => {
      if (!draft) return;
      change(append(draft.widgets, widget));
      frames.get(widget.id)?.element.scrollIntoView({ block: "nearest" });
    });
  };
  const save = (revision: number) => {
    if (saving) return;
    // What changed meanwhile would not be in the save.
    board.inert = tools.inert = true;
    saving = send(revision).finally(() => {
      saving = null;
      board.inert = tools.inert = false;
      focusTool(draft ? "dashboard.save" : "dashboard.edit");
    });
  };
  const send = async (revision: number) => {
    if (!draft) return;
    fail(null);
    try {
      store.setDashboard(await call<Dashboard>("PUT", "/dashboard", { revision, widgets: draft.widgets }));
      stopEditing();
    } catch (error) {
      if (error instanceof ApiError && error.code === "changed_elsewhere") askWhichOne();
      else fail(error);
    }
  };
  const askWhichOne = () => {
    openDialog(t("dashboard.changed"), (close) => {
      const choose = (label: Key, use: (latest: Dashboard) => void, tone: string | null = null) =>
        h("button", {
          class: tone,
          onclick: async () => {
            close();
            try {
              use(await call<Dashboard>("GET", "/dashboard"));
            } catch (error) {
              fail(error);
            }
          },
        }, t(label));
      const load = choose("dashboard.load", (latest) => {
        store.setDashboard(latest);
        stopEditing();
      });
      const keep = choose("dashboard.keep", (latest) => save(latest.revision), "primary");
      return [h("div", {}, h("p", {}, t("dashboard.changed_text")), h("div", { class: "buttons" }, load, keep))];
    });
  };
  /** Outside the edit mode, one widget can go by itself: its server was removed. */
  const dropWidget = async (id: string) => {
    if (draft) return change(remove(draft.widgets, id));
    if (!store.dashboard) return;
    const { revision } = store.dashboard;
    fail(null);
    try {
      const body = { revision, widgets: remove(saved(), id) };
      store.setDashboard(await call<Dashboard>("PUT", "/dashboard", body));
    } catch (error) {
      fail(error);
    }
  };

  const hold = (id: string, mode: "move" | "resize") => {
    const { x, y, w, h } = draft!.widgets.find((widget) => widget.id === id)!;
    held = { id, mode, before: draft!.widgets, rect: { x, y, w, h } };
  };
  /** Moves or resizes the held widget by whole cells from where it was. */
  const shift = (columns: number, rows: number) => {
    if (!held || !draft) return;
    const { before, id, mode, rect } = held;
    const next = mode === "move"
      ? { ...rect, x: rect.x + columns, y: rect.y + rows }
      : { ...rect, w: rect.w + columns, h: rect.h + rows };
    change(put(before, id, next));
  };
  const letGo = (keep: boolean) => {
    if (!held || !draft) return;
    const { id, mode, before } = held;
    held = null;
    if (!keep) draft.widgets = before;
    show();
    frames.get(id)?.element.querySelector<HTMLElement>(`.tool.${mode}`)?.focus({ preventScroll: true });
  };
  const speak = (id: string) => {
    const widget = draft?.widgets.find((widget) => widget.id === id);
    if (!widget) return;
    const { x, y, w, h } = widget;
    spoken.textContent = t("dashboard.place", { name: titleOf(widget, store), x: x + 1, y: y + 1, w, h });
  };

  const handle = (id: string, mode: "move" | "resize"): HTMLElement => {
    const button = h("button", { class: `tool ${mode}`, type: "button" }, icon(ICONS[mode]));
    let start: { x: number; y: number } | null = null;
    button.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return;
      hold(id, mode);
      start = { x: event.clientX, y: event.clientY + scrollY };
      button.setPointerCapture(event.pointerId);
    });
    button.addEventListener("pointermove", (event) => {
      if (!start) return;
      const style = getComputedStyle(board);
      const gap = parseFloat(style.columnGap);
      const column = (board.clientWidth + gap) / COLUMNS;
      const row = parseFloat(style.getPropertyValue("--row-pixels")) + gap;
      shift(
        Math.round((event.clientX - start.x) / column),
        Math.round((event.clientY + scrollY - start.y) / row),
      );
      if (event.clientY > innerHeight - 40) scrollBy(0, 12);
      if (event.clientY < 40) scrollBy(0, -12);
    });
    const end = (keep: boolean) => () => {
      if (!start) return;
      start = null;
      letGo(keep);
    };
    button.addEventListener("pointerup", end(true));
    button.addEventListener("pointercancel", end(false));

    let moved = { columns: 0, rows: 0 };
    const toggle = () => {
      const holding = button.getAttribute("aria-pressed") === "true";
      if (holding) {
        button.removeAttribute("aria-pressed");
        letGo(true);
      } else {
        moved = { columns: 0, rows: 0 };
        hold(id, mode);
        button.setAttribute("aria-pressed", "true");
      }
      speak(id);
    };
    // A screen reader clicks without a pointer.
    button.addEventListener("click", (event) => {
      if (event.detail === 0) toggle();
    });
    button.addEventListener("keydown", (event) => {
      if (button.getAttribute("aria-pressed") !== "true") return;
      const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
      if (step) {
        event.preventDefault();
        // Past the edges the count would grow without any effect to see.
        const rect = held!.rect;
        const bottom = Math.max(...held!.before.map(({ y, h }) => y + h));
        const [low, high, top, last] = mode === "move"
          ? [-rect.x, COLUMNS - rect.w - rect.x, -rect.y, bottom - rect.y]
          : [2 - rect.w, COLUMNS - rect.w, 1 - rect.h, 12 - rect.h];
        moved.columns = Math.min(Math.max(moved.columns + step[0]!, low), high);
        moved.rows = Math.min(Math.max(moved.rows + step[1]!, top), last);
        shift(moved.columns, moved.rows);
        speak(id);
      } else if (event.key === "Escape") {
        button.removeAttribute("aria-pressed");
        letGo(false);
        speak(id);
      }
    });
    button.addEventListener("blur", () => {
      if (button.getAttribute("aria-pressed") !== "true") return;
      button.removeAttribute("aria-pressed");
      held = null;
      show();
    });
    return button;
  };

  const frame = (id: string): Frame => {
    const widgetOf = () => layout().find((widget) => widget.id === id)!;
    const tool = (name: "settings" | "remove" | "up" | "down", onclick: () => void) =>
      h("button", { class: `tool ${name}`, type: "button", onclick }, icon(ICONS[name]));
    const neighbour = (step: 1 | -1) => () => {
      const order = inOrder(draft!.widgets);
      const other = order[order.findIndex((widget) => widget.id === id) + step];
      if (!other) return;
      change(swap(draft!.widgets, step < 0 ? other.id : id, step < 0 ? id : other.id));
      const { element } = frames.get(id)!;
      element.scrollIntoView({ block: "nearest" });
      element.querySelector<HTMLElement>(step < 0 ? ".tool.up" : ".tool.down")?.focus();
      speak(id);
    };
    const settings = () =>
      widgetForm(widgetOf(), store.nodes ?? [], (widget) => {
        if (!draft) return;
        change(draft.widgets.map((old) => (old.id === id ? { ...widget, x: old.x, y: old.y, w: old.w, h: old.h } : old)));
        frames.get(id)?.element.querySelector<HTMLElement>(".tool.settings")?.focus();
      });
    const heading = h("h2");
    const beside = h("div", { class: "beside" });
    const body = h("div", { class: "content" });
    const element = h(
      "section",
      { class: "widget" },
      h(
        "div",
        { class: "widget-head" },
        heading,
        beside,
        h(
          "div",
          { class: "tools" },
          handle(id, "move"),
          tool("up", neighbour(-1)),
          tool("down", neighbour(1)),
          tool("settings", settings),
          tool("remove", () => {
            change(remove(draft!.widgets, id));
            focusTool("dashboard.add");
          }),
        ),
      ),
      body,
      handle(id, "resize"),
    );
    return { element, heading, beside, body, view: null, made: "" };
  };

  const drawSummary = region(summary);
  const show = () => {
    if (!store.dashboard || !store.nodes) return;
    const facts = summaryOf(store);
    drawSummary(facts, () => facts.map(({ text, href, icon: name, tone }) => h("li", {}, h("a", { href, class: tone }, icon(ICONS[name]), text))));
    summary.hidden = draft !== null;
    title.classList.toggle("stuck", draft !== null);
    const widgets = inOrder(layout());
    for (const [id, { element, view }] of frames) {
      if (widgets.some((widget) => widget.id === id)) continue;
      view?.close();
      element.remove();
      frames.delete(id);
    }
    for (const widget of widgets) {
      let found = frames.get(widget.id);
      if (!found) frames.set(widget.id, (found = frame(widget.id)));
      const { element, heading, beside, body } = found;
      const name = titleOf(widget, store);
      if (heading.textContent !== name) {
        heading.textContent = name;
        element.setAttribute("aria-label", name);
        for (const action of ["move", "resize", "settings", "remove", "up", "down"] as const) {
          element.querySelector(`.tool.${action}`)!.setAttribute("aria-label", t(`widget.${action}`, { name }));
        }
      }
      // While it is being arranged, the name of a node does not lead to its page.
      const linked = widget.kind === "server" && widget.node !== null && !draft;
      if (linked !== (heading.firstElementChild !== null)) {
        heading.replaceChildren(linked ? h("a", { href: "#/nodes" }, name) : name);
      }
      for (const [property, value] of [["--x", widget.x + 1], ["--y", widget.y + 1], ["--w", widget.w], ["--h", widget.h]] as const) {
        element.style.setProperty(property, String(value));
      }
      // While it is being arranged, a widget does nothing else.
      body.inert = beside.inert = draft !== null;
      element.classList.toggle("held", held?.id === widget.id);
      const gone = (widget.node !== null || widget.group !== null) && nodesOf(widget, store).length === 0;
      const { x, y, w, h: height, title, ...content } = widget;
      const made = JSON.stringify([content, gone]);
      if (made !== found.made) {
        found.view?.close();
        found.made = made;
        found.view = gone ? null : createWidget(widget, store);
        beside.replaceChildren(...(found.view?.head ? [found.view.head] : []));
        body.replaceChildren(found.view?.element ?? goneNotice(t(widget.group === null ? "widget.gone" : "widget.gone_group"), () => void dropWidget(widget.id)));
      }
      found.view?.update();
    }
    // Moving the element that is held would drop it.
    if (!held) {
      const wanted = widgets.map((widget) => frames.get(widget.id)!.element);
      if (wanted.some((element, i) => board.children[i] !== element)) {
        const focused = document.activeElement;
        board.replaceChildren(...wanted);
        if (focused instanceof HTMLElement && board.contains(focused)) focused.focus({ preventScroll: true });
      }
    }
    board.classList.toggle("editing", draft !== null);
    hint.hidden = draft === null;
    none.hidden = widgets.length > 0 || draft !== null;
    notice.hidden = !draft || saving !== null || store.dashboard.revision <= draft.from.revision;
  };

  const warn = (event: BeforeUnloadEvent) => {
    if (changed()) event.preventDefault();
  };
  addEventListener("beforeunload", warn);
  const stop = store.onChange(show);
  showTools();
  show();
  return {
    element,
    close: () => {
      stop();
      removeEventListener("beforeunload", warn);
      for (const { view } of frames.values()) view?.close();
    },
    leave: async () => {
      await saving;
      return changed() ? confirmLeave() : true;
    },
  };
}

function goneNotice(text: string, drop: () => void): HTMLElement {
  return h("div", { class: "gone" }, h("p", {}, text), h("button", { onclick: drop }, t("widget.drop")));
}

function confirmLeave(): Promise<boolean> {
  return new Promise((resolve) => {
    openDialog(t("dashboard.leave"), (close) => {
      const answer = (label: Key, leave: boolean, tone: string | null = null) =>
        h("button", { class: tone, onclick: () => { resolve(leave); close(); } }, t(label));
      const content = h(
        "div",
        {},
        h("p", {}, t("dashboard.leave_text")),
        h("div", { class: "buttons" }, answer("dashboard.stay", false), answer("dashboard.discard", true, "danger")),
      );
      // Escape closes the dialog without a choice, so the user stays.
      queueMicrotask(() => content.closest("dialog")?.addEventListener("close", () => resolve(false)));
      return [content];
    });
  });
}
