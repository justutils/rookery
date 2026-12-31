import { call } from "./api.ts";
import { t } from "./i18n.ts";
import { askRoot } from "./password-dialog.ts";
import type { PveNode } from "./types.ts";

/** The page with the terminal of an installation. */
export const terminalOf = (node: number) => `/console.html?node=${node}&upgrade`;

/** Starts an installation. `done` opens its terminal. */
export function askUpgrade(node: PveNode, title: string, summary: string[], done: () => void, more: { risk?: string | undefined; reopen?: boolean } = {}): void {
  const { risk, reopen = false } = more;
  askRoot(title, summary, node.name, { submit: t("upgrade.open"), ...(risk && { risk }) }, async (proof) => {
    await call("POST", `/nodes/${node.id}/upgrade`, { proof, reopen });
    done();
  });
}

/** Finds again the last installation. The server then starts nothing. */
export function askReopen(node: PveNode, done: () => void): void {
  askUpgrade(node, t("upgrade.title", { name: node.name }), [t("upgrade.reopen_text")], done, { reopen: true });
}
