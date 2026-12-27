export type Child = Node | string | null | undefined | false;
type Handler = (event: Event) => void;
type Props = Record<string, string | number | boolean | null | undefined | Handler>;

/** Builds an element. Text is always inserted as text, never as HTML. */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Props = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (value === null || value === undefined || value === false) continue;
    if (typeof value === "function") element.addEventListener(name.slice(2), value);
    else element.setAttribute(name, value === true ? "" : String(value));
  }
  element.append(...children.filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}

/** Builds a drawing. */
export function svg<K extends keyof SVGElementTagNameMap>(
  tag: K,
  props: Record<string, string | number> = {},
  ...children: Node[]
): SVGElementTagNameMap[K] {
  const element = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(props)) element.setAttribute(name, String(value));
  element.append(...children);
  return element;
}

/** A line drawing on a grid of 24 by 24. The text beside it, or its button, says what it means. */
export function icon(path: string): SVGElement {
  return svg("svg", { class: "icon", viewBox: "0 0 24 24", "aria-hidden": "true" }, svg("path", { d: path }));
}

let nextId = 0;

/** A labelled control with an optional hint, tied together for screen readers. */
export function field(label: string, control: HTMLElement, hint?: string): HTMLElement {
  const id = `f${++nextId}`;
  control.id = id;
  if (hint) control.setAttribute("aria-describedby", `${id}h`);
  return h(
    "div",
    { class: "field" },
    h("label", { for: id }, label),
    control,
    hint && h("p", { class: "hint", id: `${id}h` }, hint),
  );
}

export function choice(options: [string, string][], selected: string): HTMLSelectElement {
  const items = options.map(([value, text]) => h("option", { value, selected: value === selected }, text));
  return h("select", {}, ...items);
}

export function checkbox(label: string, input: HTMLInputElement): HTMLElement {
  return h("label", { class: "check" }, input, h("span", {}, label));
}
