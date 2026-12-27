import { h } from "./dom.ts";
import { t } from "./i18n.ts";
import type { NodeView } from "./types.ts";

/** Names what the token cannot read, and how to allow it. Null when it can, unless it was just `refused`. */
export function privilegeHint(view: NodeView, privilege?: string, refused = false): HTMLElement | null {
  const missing = view.missing_privileges.filter((missing) => !privilege || missing.privilege === privilege);
  if (missing.length === 0 && !refused) return null;
  // A refusal can come before Rookery has read the privileges again.
  const names = [...new Set(missing.map((missing) => missing.privilege))];
  if (names.length === 0) names.push(privilege!);
  // The role of the guide. Who named it otherwise changes the name.
  const command = `pveum role modify Rookery --append 1 --privs "${names.join(" ")}"`;
  return h(
    "div",
    { class: "privilege" },
    h("p", {}, t("privilege.missing", { names: names.join(", ") })),
    h("pre", { tabindex: 0 }, command),
  );
}
