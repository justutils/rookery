import { call, messageOf } from "./api.ts";
import { changeText, sourceOf, versionText } from "./changes.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog } from "./form.ts";
import { counted, moment, t } from "./i18n.ts";
import type { Changes, PveNode, Transaction } from "./types.ts";
import { runState } from "./updates.ts";

const TONES = { running: "busy", failed: "error", interrupted: "error", done: "ok" };

/** What apt did on a node, the newest first. */
export function openHistory(node: PveNode): void {
  openDialog(t("history.title", { name: node.name }), (close) => {
    const list = h("div", { "aria-live": "polite" }, h("p", {}, t("app.working")));
    call<Transaction[]>("GET", `/nodes/${node.id}/update-history`).then(
      (runs) => list.replaceChildren(
        runs.length === 0 ? h("p", {}, t("history.none")) : h("ul", { class: "history" }, ...runs.map((run) => row(node, run))),
      ),
      (error) => list.replaceChildren(h("p", { class: "alert", role: "alert" }, messageOf(error))),
    );
    return [h("div", {}, list, h("div", { class: "buttons" }, cancelButton(close, t("app.close"))))];
  });
}

function row(node: PveNode, run: Transaction): HTMLElement {
  const state = runState(run);
  const path = `/nodes/${node.id}/update-history/${run.start}/${run.index}`;
  const more = h("div", { "aria-live": "polite" });
  const load = (read: () => Promise<HTMLElement[]>) => async () => {
    more.replaceChildren(h("p", {}, t("app.working")));
    try {
      more.replaceChildren(...(await read()));
    } catch (error) {
      more.replaceChildren(h("p", { class: "alert" }, messageOf(error)));
    }
  };
  const changes = load(async () => {
    const list = await call<Changes[]>("GET", `${path}/changes`);
    if (list.length === 0) return [h("p", { class: "hint" }, t("updates.no_changes"))];
    return list.flatMap((one) => [h("h3", {}, sourceOf(one)), changeText(one)]);
  });
  const output = load(async () => {
    const { text, cut } = await call<{ text: string; cut: boolean }>("GET", `${path}/log`);
    return [...(cut ? [h("p", { class: "hint" }, t("history.cut"))] : []), h("pre", { class: "log-text", tabindex: 0 }, text)];
  });
  return h(
    "li",
    {},
    h(
      "details",
      {},
      h(
        "summary",
        {},
        moment(run.start),
        " ",
        h("span", { class: "hint" }, counted("package", run.packages.length)),
        " ",
        h("span", { class: `state plain ${TONES[state]}` }, t(`history.${state}`)),
      ),
      run.error !== null && h("p", { class: "alert" }, run.error),
      run.command !== null && h("p", { class: "mono hint" }, run.command),
      h("ul", { class: "packages" }, ...run.packages.map((one) =>
        h("li", {}, h("b", {}, one.name), h("p", { class: "versions" }, versionText(one)), h("p", { class: "hint" }, one.action)))),
      h(
        "div",
        { class: "buttons" },
        h("button", { type: "button", onclick: changes }, t("history.changes")),
        h("button", { type: "button", onclick: output }, t("history.output")),
      ),
      more,
    ),
  );
}
