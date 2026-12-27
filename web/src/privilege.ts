import { h } from "./dom.ts";
import { t } from "./i18n.ts";
import type { NodeView } from "./types.ts";

/** The role of the guide. Who named it otherwise changes the name. */
const COMMAND = 'pveum role modify Rookery --append 1 --privs "Sys.Syslog Datastore.Audit"';

/** Names what the token cannot read, and how to allow it. Null when it can, unless it was just `refused`. */
export function privilegeHint(view: NodeView, privilege?: string, refused = false): HTMLElement | null {
  const missing = view.missing_privileges.filter((missing) => !privilege || missing.privilege === privilege);
  if (missing.length === 0 && !refused) return null;
  // A refusal can come before Rookery has read the privileges again.
  const names = [...new Set(missing.map((missing) => missing.privilege))].join(", ") || privilege!;
  return h(
    "div",
    { class: "privilege" },
    h("p", {}, t("privilege.missing", { names })),
    h("pre", { tabindex: 0 }, COMMAND),
  );
}
