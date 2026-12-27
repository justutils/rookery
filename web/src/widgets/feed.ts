import { ApiError, call, messageOf } from "../api.ts";
import { h } from "../dom.ts";
import { t } from "../i18n.ts";
import { privilegeHint } from "../privilege.ts";
import { type Repeat, repeatWhileSeen } from "../repeat.ts";
import { describe } from "../status.ts";
import type { Store } from "../store.ts";
import type { NodeView, Widget } from "../types.ts";
import { isOn, nodesOf, type WidgetView } from "./scope.ts";

export interface Item {
  /** Equal for the same content, so its place on the screen can be kept. */
  key: string;
  /** Null when the server does not say it. Those stay in the order they came in. */
  time: number | null;
  /** Texts that can change for the same content, such as a time that gets its date. */
  stamp: string;
  build: () => HTMLElement;
}

interface Source<T> {
  path: (view: NodeView) => string;
  /** From the newest. */
  items: (answer: T, view: NodeView) => Item[];
  /** Something to know about this answer. */
  note?: (answer: T, view: NodeView) => string | null;
  privilege?: string;
}

interface Feed extends WidgetView {
  /** Forgets what is shown and reads again. */
  restart: () => void;
}

/** A list that grows at the top, from one server or from all of them. */
export function feed<T>(widget: Widget, store: Store, source: Source<T>, above?: HTMLElement): Feed {
  const answers = new Map<number, T>();
  /** What went wrong at the last read. The rows of the one before stay. */
  const errors = new Map<number, Error>();
  const notes = h("div", { class: "notes" });
  const list = h("ul", { class: "feed", tabindex: 0, "aria-label": t(`kind.${widget.kind}`) });
  const element = h("div", { class: "feed-widget" }, above, notes, list);
  let elements = new Map<string, { element: HTMLElement; stamp: string }>();
  /** The reads on their way. A slow server is asked again only after it has answered. */
  const pending = new Set<string>();

  const read = () => {
    for (const view of nodesOf(widget, store).filter(isOn)) {
      const path = `/nodes/${view.node.id}${source.path(view)}`;
      if (pending.has(path)) continue;
      pending.add(path);
      const finish = (keep: () => void) => {
        pending.delete(path);
        // Another filter was chosen meanwhile.
        if (!path.endsWith(source.path(view))) return;
        keep();
        show();
      };
      void call<T>("GET", path).then(
        (answer) => finish(() => {
          answers.set(view.node.id, answer);
          errors.delete(view.node.id);
        }),
        (error: unknown) => finish(() => {
          errors.set(view.node.id, error instanceof Error ? error : new Error(String(error)));
        }),
      );
    }
  };
  const repeat: Repeat = repeatWhileSeen(element, 15, read);

  let noted = "";
  const showNotes = (views: NodeView[]) => {
    const parts: HTMLElement[] = [];
    const say = (view: NodeView, text: string) =>
      parts.push(h("p", { class: "hint" }, views.length > 1 ? t("feed.of", { name: view.node.name, text }) : text));
    for (const view of views) {
      const answer = answers.get(view.node.id);
      const error = errors.get(view.node.id);
      if (!isOn(view)) say(view, t(describe(view.view).label));
      else if (error instanceof ApiError && error.code === "missing_privilege" && source.privilege) {
        parts.push(privilegeHint(view, source.privilege, true)!);
      } else if (error) say(view, messageOf(error));
      else if (answer !== undefined) {
        const note = source.note?.(answer, view);
        if (note) say(view, note);
      }
    }
    const answered = views.length > 0 && views.every((view) => !isOn(view) || answers.has(view.node.id));
    if (answered && elements.size === 0 && parts.length === 0) parts.push(h("p", { class: "hint" }, t("feed.empty")));
    const now = parts.map((part) => part.outerHTML).join("");
    if (now === noted) return;
    noted = now;
    notes.replaceChildren(...parts);
  };

  const show = () => {
    const views = nodesOf(widget, store);
    const items: Item[] = [];
    for (const view of views) {
      const answer = answers.get(view.node.id);
      if (answer === undefined) continue;
      // The same line twice is two lines. They are counted from the oldest, which does not change.
      const seen = new Map<string, number>();
      const own = source.items(answer, view).reverse().map((item) => {
        const count = seen.get(item.key) ?? 0;
        seen.set(item.key, count + 1);
        return { ...item, key: `${view.node.id} ${count} ${item.key}` };
      });
      items.push(...own.reverse());
    }
    items.sort((a, b) => (b.time ?? 0) - (a.time ?? 0));

    const next = new Map(items.map((item) => {
      const old = elements.get(item.key);
      const same = old?.stamp === item.stamp;
      return [item.key, same ? old : { element: item.build(), stamp: item.stamp }];
    }));
    const wanted = [...next.values()].map(({ element }) => element);
    if (wanted.length !== list.children.length || wanted.some((element, i) => list.children[i] !== element)) {
      const top = list.scrollTop;
      const reading = top > 0
        ? wanted.find((element) => element.isConnected && element.offsetTop + element.offsetHeight > top)
        : undefined;
      const place = () => reading?.getBoundingClientRect().top ?? 0;
      const before = place();
      list.replaceChildren(...wanted);
      list.scrollTop = top;
      if (reading) list.scrollTop += place() - before;
    }
    elements = next;
    list.hidden = wanted.length === 0;
    showNotes(views);
  };

  let on = "";
  return {
    element,
    update: () => {
      const now = nodesOf(widget, store).filter(isOn).map(({ node }) => node.id).join();
      if (now !== on) repeat.now();
      on = now;
      show();
    },
    restart: () => {
      answers.clear();
      errors.clear();
      show();
      repeat.now();
    },
    close: repeat.close,
  };
}
