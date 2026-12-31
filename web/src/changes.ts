import { h } from "./dom.ts";
import { t } from "./i18n.ts";
import type { Changed, Changes } from "./types.ts";

export const sourceOf = ({ source, packages }: Changes) => source ?? packages[0]?.name ?? "";

/** What a changelog says, the newest first. It comes from the packages, so it is only text. */
export function changeText({ entries, error, cut }: Changes): HTMLElement {
  return h(
    "div",
    { class: "changelog" },
    ...entries.map(({ version, date, text }) =>
      h("section", {}, h("p", {}, h("b", {}, version), date && h("span", { class: "hint" }, ` ${date}`)), h("pre", { tabindex: 0 }, text)),
    ),
    error !== null && h("p", { class: "hint" }, error),
    entries.length === 0 && error === null && h("p", { class: "hint" }, t("updates.no_changes")),
    cut && h("p", { class: "hint" }, t("updates.cut")),
  );
}

export function versionText({ old, new: next }: Pick<Changed, "old" | "new">): string {
  if (next === null) return old ?? "";
  return old === null ? t("updates.new", { version: next }) : `${old} → ${next}`;
}
