import { type Child, h, icon } from "./dom.ts";
import { ICONS, type IconName } from "./icons.ts";

export interface Item {
  label: string;
  icon: IconName;
  tone?: "danger" | "primary";
  /** One step further than the main buttons of a page. */
  apart?: boolean;
  /** Names its button in `data-focus`, where it is a button and not in a menu. */
  focus?: string;
  href?: string;
  /** Opens in another tab. */
  blank?: boolean;
  run?: () => void;
  /** Why it cannot be done now. */
  refused?: string | null;
}

const GAP = 6;
/** Where the present menu stops being open. It belongs to the page, not to its button: a row that is drawn again keeps it. */
let opened: { focus: string; close: (back: boolean) => void } | null = null;

/** A button that opens a menu. `focus` is its place in `data-focus`, and `items` are read when it opens. */
export function menuButton(label: string, focus: string, items: () => Item[], ...content: Child[]): HTMLButtonElement {
  return h(
    "button",
    {
      type: "button",
      class: content.length > 0 ? null : "tool",
      "aria-haspopup": "menu",
      "aria-label": label,
      title: label,
      "data-focus": focus,
      onclick: () => {
        const again = opened?.focus === focus;
        opened?.close(again);
        if (!again) open(label, focus, items());
      },
    },
    ...(content.length > 0 ? content : [icon(ICONS.more)]),
  );
}

function open(label: string, focus: string, items: Item[]): void {
  // The button can be another one by now.
  const button = () => document.querySelector<HTMLElement>(`[data-focus="${focus}"]`);
  const entries = items.map((item) => entry(item, close));
  const menu = h("div", { class: "menu", role: "menu", "aria-label": label, popover: "manual" }, ...entries);

  const place = () => {
    const box = button()?.getBoundingClientRect();
    if (!box) return close(false);
    const { offsetWidth: width, offsetHeight: height } = menu;
    const below = box.bottom + GAP;
    const top = below + height > innerHeight - GAP ? Math.max(GAP, box.top - GAP - height) : below;
    menu.style.setProperty("top", `${top}px`);
    menu.style.setProperty("left", `${Math.min(Math.max(GAP, box.right - width), innerWidth - width - GAP)}px`);
  };
  const outside = (event: Event) => {
    const { target } = event;
    if (!(target instanceof Node) || menu.contains(target) || button()?.contains(target)) return;
    close(false);
  };
  const leave = () => close(false);
  menu.addEventListener("keydown", (event) => {
    const now = entries.indexOf(document.activeElement as HTMLElement);
    const next = { ArrowDown: now + 1, ArrowUp: now - 1, Home: 0, End: -1 }[event.key];
    if (event.key === "Escape") close(true);
    else if (event.key === "Tab") close(true);
    else if (next !== undefined) entries.at(next % entries.length)?.focus();
    else return;
    if (event.key !== "Tab") event.preventDefault();
  });
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("scroll", place, true);
  addEventListener("resize", place);
  addEventListener("hashchange", leave);

  function close(back: boolean): void {
    opened = null;
    document.removeEventListener("pointerdown", outside, true);
    document.removeEventListener("scroll", place, true);
    removeEventListener("resize", place);
    removeEventListener("hashchange", leave);
    menu.remove();
    if (back) button()?.focus({ preventScroll: true });
  }

  opened = { focus, close };
  document.body.append(menu);
  menu.showPopover();
  place();
  entries[0]?.focus({ preventScroll: true });
}

function entry({ label, icon: name, tone, href, blank, run, refused }: Item, close: (back: boolean) => void): HTMLElement {
  const content = [icon(ICONS[name]), h("span", {}, label, !!refused && h("small", {}, refused))];
  const props = { class: tone === "danger" ? "bad" : null, role: "menuitem", tabindex: -1 };
  if (refused) return h("button", { ...props, type: "button", "aria-disabled": "true" }, ...content);
  // The focus goes back first, so a dialog knows where to return it.
  if (href === undefined) return h("button", { ...props, type: "button", onclick: () => (close(true), run?.()) }, ...content);
  return h("a", { ...props, href, target: blank ? "_blank" : null, onclick: () => close(blank === true) }, ...content);
}

/** The same thing as a button of the page. */
export function itemButton({ label, icon: name, tone, focus, href, blank, run, refused }: Item): HTMLElement {
  const content = [icon(ICONS[name]), h("span", {}, label)];
  const props = { class: ["button", tone].filter(Boolean).join(" "), "data-focus": focus };
  if (href === undefined) return h("button", { ...props, type: "button", disabled: !!refused, onclick: run }, ...content);
  if (refused) return h("span", { ...props, role: "link", "aria-disabled": "true", title: refused }, ...content);
  return h("a", { ...props, href, target: blank ? "_blank" : null }, ...content);
}
