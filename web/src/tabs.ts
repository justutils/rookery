import { h } from "./dom.ts";

export interface Tabs<Name extends string> {
  element: HTMLElement;
  panels: Record<Name, HTMLElement>;
  /** Whether a tab is there. */
  show: (name: Name, present: boolean) => void;
}

/** Parts of a page, one at a time. The others stay as they are, with what someone was typing. */
export function tabBar<Name extends string>(label: string, tabs: [Name, string][], first: string | null, chosen: (name: Name) => void): Tabs<Name> {
  const buttons = new Map<Name, HTMLButtonElement>();
  const panels = {} as Record<Name, HTMLElement>;
  const names = tabs.map(([name]) => name);
  const select = (wanted: Name) => {
    for (const [name, button] of buttons) {
      const current = name === wanted;
      button.setAttribute("aria-selected", String(current));
      button.tabIndex = current ? 0 : -1;
      panels[name].hidden = !current;
    }
  };
  for (const [name, text] of tabs) {
    buttons.set(name, h("button", { type: "button", role: "tab", id: `tab-${name}`, "aria-controls": `panel-${name}`, onclick: () => (select(name), chosen(name)) }, text));
    panels[name] = h("div", { class: `panel ${name}`, role: "tabpanel", id: `panel-${name}`, "aria-labelledby": `tab-${name}` });
  }
  const bar = h("div", { class: "tabs", role: "tablist", "aria-label": label }, ...buttons.values());
  bar.addEventListener("keydown", (event) => {
    const present = [...buttons.values()].filter((button) => !button.hidden);
    const now = present.indexOf(document.activeElement as HTMLButtonElement);
    const next = { ArrowRight: now + 1, ArrowLeft: now - 1, Home: 0, End: -1 }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    const button = present.at(next % present.length)!;
    button.focus();
    button.click();
  });
  select(names.find((name) => name === first) ?? names[0]!);
  return {
    element: h("div", { class: "tabbed" }, bar, ...Object.values<HTMLElement>(panels)),
    panels,
    show: (name, present) => {
      const button = buttons.get(name)!;
      button.hidden = !present;
      if (!present && button.getAttribute("aria-selected") === "true") select(names[0]!);
    },
  };
}
