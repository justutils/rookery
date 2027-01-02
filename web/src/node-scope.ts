import { h } from "./dom.ts";
import { t } from "./i18n.ts";
import type { NodeView, PveNode } from "./types.ts";

/** One node, the nodes of a group, or all of them. Never a node and a group together. */
export interface Scope {
  node: number | null;
  group: string | null;
}

export function isIn(node: PveNode, scope: Scope): boolean {
  return (scope.node === null || node.id === scope.node) && (scope.group === null || node.group === scope.group);
}

/** The groups that a node has, by name. */
export function groupsOf(nodes: NodeView[]): string[] {
  const names = new Set(nodes.flatMap(({ node }) => (node.group === null ? [] : [node.group])));
  return [...names].sort((a, b) => a.localeCompare(b));
}

const GROUP = "g:";

export function valueOf({ node, group }: Scope): string {
  return group === null ? String(node ?? "") : `${GROUP}${group}`;
}

export function scopeOf(value: string): Scope {
  if (value.startsWith(GROUP)) return { node: null, group: value.slice(GROUP.length) };
  return { node: value === "" ? null : Number(value), group: null };
}

/** Chooses among the nodes and the groups. Without `all`, one of them must be chosen. */
export function scopeChoice(nodes: NodeView[], now: Scope, all: string | null): HTMLSelectElement {
  const option = (value: string, text: string) => h("option", { value, selected: value === valueOf(now) }, text);
  const own = nodes.map(({ node }) => option(String(node.id), node.name));
  const names = groupsOf(nodes);
  // What is gone must still be seen, to be taken away.
  if (now.group !== null && !names.includes(now.group)) names.push(now.group);
  const gone = now.node !== null && !nodes.some(({ node }) => node.id === now.node);
  if (gone) own.push(option(String(now.node), t("scope.gone")));
  const groups = names.map((name) => option(`${GROUP}${name}`, name));
  return h(
    "select",
    {},
    all !== null && option("", all),
    ...(groups.length === 0 ? own : [h("optgroup", { label: t("scope.nodes") }, ...own), h("optgroup", { label: t("scope.groups") }, ...groups)]),
  );
}
