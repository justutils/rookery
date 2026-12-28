import { call, messageOf } from "./api.ts";
import { authoritySettings } from "./authority-section.ts";
import { h } from "./dom.ts";
import { t } from "./i18n.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import type { Settings } from "./types.ts";

const CHOICES: Settings["node_off"][] = ["ask", "automatic", "never"];

/** The pages of the settings. */
export function settingsTabs(current: string): HTMLElement {
  const tab = (href: string, text: string) => h("a", { href, "aria-current": href === current ? "page" : null }, text);
  return h("nav", { class: "tabs", "aria-label": t("settings.title") }, tab("#/settings", t("settings.general")), tab("#/settings/tokens", t("token.title")));
}

/** Choices for the whole of Rookery. Each is saved at once. */
export function settingsPage(store: Store): Page {
  const said = h("p", { class: "hint", role: "status" });
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
  const inputs = CHOICES.map((value) =>
    h("input", { type: "radio", name: "node-off", value, onchange: () => void save(value) }),
  );
  const save = async (node_off: Settings["node_off"]) => {
    failure.hidden = true;
    said.textContent = "";
    try {
      await call("PUT", "/settings", { node_off });
      said.textContent = t("settings.saved");
    } catch (error) {
      failure.textContent = messageOf(error);
      failure.hidden = false;
      show();
    }
  };
  const show = () => {
    for (const input of inputs) input.checked = input.value === store.settings.node_off;
  };
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("settings.title"))),
    settingsTabs("#/settings"),
    h(
      "section",
      { class: "card" },
      h(
        "fieldset",
        {},
        h("legend", {}, t("settings.node_off")),
        ...CHOICES.map((value, i) =>
          h("label", { class: "check" }, inputs[i]!, h("span", {}, t(`settings.${value}`), h("span", { class: "hint" }, t(`settings.${value}_hint`)))),
        ),
      ),
      failure,
      said,
    ),
    authoritySettings(),
  );
  show();
  return { element, close: store.onChange(show) };
}
