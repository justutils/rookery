import { h } from "./dom.ts";
import { t } from "./i18n.ts";
import type { NodeView } from "./types.ts";

/** What the token needs to keep the RAM of a VM on a storage. */
export const TO_HIBERNATE = ["VM.PowerMgmt", "VM.Config.Disk", "Datastore.AllocateSpace"];

/** Names what the token cannot read, and how to allow it. Null when it can, unless it was just `refused`. */
export function privilegeHint(view: NodeView, privilege?: string | string[], refused = false): HTMLElement | null {
  const wanted = privilege === undefined ? null : [privilege].flat();
  const missing = view.missing_privileges.filter((missing) => !wanted || wanted.includes(missing.privilege));
  if (missing.length === 0 && !refused) return null;
  // A refusal can come before Rookery has read the privileges again.
  const names = [...new Set(missing.map((missing) => missing.privilege))];
  if (names.length === 0) names.push(...wanted!);
  // The role of the guide. Who named it otherwise changes the name.
  const command = `pveum role modify Rookery --append 1 --privs "${names.join(" ")}"`;
  return h(
    "div",
    { class: "privilege" },
    h("p", {}, t("privilege.missing", { names: names.join(", ") })),
    h("pre", { tabindex: 0 }, command),
  );
}

export function lacks(view: NodeView, privilege: string): boolean {
  return view.missing_privileges.some((missing) => missing.privilege === privilege);
}
