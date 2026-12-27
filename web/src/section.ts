import { h } from "./dom.ts";
import { restoreFocus } from "./form.ts";
import type { Row } from "./guest-state.ts";

/** A part of the page of a guest that reads something of its own. */
export interface Section {
  element: HTMLElement;
  show: (row: Row) => void;
}

/** Fills an element again only when something changed, and leaves the keyboard where it was. */
export function drawer(element: HTMLElement): (...children: Parameters<typeof h>[2][]) => void {
  let shown = "";
  return (...children) => {
    const fresh = h("div", {}, ...children);
    if (fresh.innerHTML === shown) return;
    shown = fresh.innerHTML;
    const focused = element.contains(document.activeElement) && document.activeElement?.getAttribute("data-focus");
    element.replaceChildren(...fresh.childNodes);
    if (focused) restoreFocus(focused, element);
  };
}
