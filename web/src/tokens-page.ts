import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog, restoreFocus, taskForm } from "./form.ts";
import { isKey, moment, t } from "./i18n.ts";
import { editNode } from "./node-form.ts";
import { repeatWhileSeen } from "./repeat.ts";
import { settingsTabs } from "./settings-page.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import { eventRow } from "./task-row.ts";
import { tokenDialog } from "./token-form.ts";
import { leftOut, nameInApi, notInPdm } from "./token-rules.ts";
import type { ApiAction, ApiGrant, ApiPrivilege, ApiToken, PveNode } from "./types.ts";

interface Answer {
  tokens: ApiToken[];
  privileges: ApiPrivilege[];
  /** Where the API answers alone. */
  port: number | null;
}

/** Of the latest actions, before the button for all of them. */
const FIRST = 20;

/** The tokens for programs that know Proxmox, and what they did. */
export function tokensPage(store: Store): Page {
  const failure = h("p", { class: "alert", role: "alert", hidden: true });
  const doubles = h("div", { class: "notes" });
  const list = h("ul", { class: "items" });
  const none = h("p", { class: "hint", hidden: true }, t("token.none"));
  const port = h("p", { class: "hint", hidden: true });
  const done = h("ul", { class: "feed whole" });
  const quiet = h("p", { class: "hint", hidden: true }, t("token.no_actions"));
  const all = h("button", { hidden: true, onclick: () => ((whole = true), showActions()) }, t("token.all_actions"));
  let answer: Answer | null = null;
  let actions: ApiAction[] = [];
  let whole = false;
  let closed = false;

  const create = h("button", { class: "primary", disabled: true, "data-focus": "add", onclick: () => tokenDialog(store, answer!.privileges, null, read.now) }, t("token.new"));
  const load = async () => {
    try {
      const [found, latest] = await Promise.all([call<Answer>("GET", "/tokens"), call<ApiAction[]>("GET", "/tokens/actions")]);
      if (closed) return;
      failure.hidden = true;
      const same = JSON.stringify(answer) === JSON.stringify(found);
      answer = found;
      // What has not changed stays, with the keyboard on it.
      if (!same) showTokens();
      if (JSON.stringify(actions) !== JSON.stringify(latest) || actions.length === 0) {
        actions = latest;
        showActions();
      }
    } catch (error) {
      failure.textContent = messageOf(error);
      failure.hidden = false;
    }
  };
  const showTokens = () => {
    const { tokens, privileges, port: alone } = answer!;
    const focus = document.activeElement?.getAttribute("data-focus");
    create.disabled = false;
    none.hidden = tokens.length > 0;
    port.hidden = alone === null;
    port.textContent = alone === null ? "" : t("token.port", { port: alone });
    list.replaceChildren(...tokens.map((token) => tokenRow(token, store, privileges, read.now)));
    if (focus) restoreFocus(focus);
  };
  const showActions = () => {
    const shown = whole ? actions : actions.slice(0, FIRST);
    done.hidden = actions.length === 0;
    quiet.hidden = actions.length > 0;
    all.hidden = shown.length === actions.length;
    done.replaceChildren(...shown.map((action) => actionRow(action, store)));
  };
  const showDoubles = () => {
    const nodes = (store.nodes ?? []).map(({ node }) => node);
    const same = leftOut(nodes);
    const long = notInPdm(nodes);
    const text = JSON.stringify([same, long]);
    if (doubles.dataset["shown"] === text) return;
    doubles.dataset["shown"] = text;
    const notice = (node: PveNode, what: string, fix: string) =>
      h(
        "div",
        { class: "notice outcome" },
        h("p", {}, what),
        h("div", { class: "actions" }, h("button", { "data-focus": `${node.id}-double`, onclick: () => editNode(store, node, false) }, fix)),
      );
    doubles.replaceChildren(
      ...same.map((node) => notice(node, t("token.double", { node: node.name, name: nameInApi(node) }), t("token.double_fix"))),
      ...long.map((node) => notice(node, t("token.long", { node: node.name }), t("token.long_fix"))),
    );
  };
  const element = h(
    "main",
    {},
    h("div", { class: "title" }, h("h1", {}, t("settings.title"))),
    settingsTabs("#/settings/tokens"),
    failure,
    doubles,
    h(
      "div",
      { class: "sections" },
      h(
        "section",
        { class: "card", "aria-label": t("token.title") },
        h("div", { class: "section-head" }, h("h2", {}, t("token.title")), create),
        h("p", { class: "hint" }, t("token.intro")),
        h("p", {}, t("token.address"), " ", h("code", { class: "address" }, `${location.origin}/api2/json`)),
        h("p", {}, t("token.first_word")),
        h(
          "ul",
          { class: "formats" },
          h("li", {}, h("code", { class: "address" }, "PVEAPIToken=rookery@pve!NAME=SECRET"), h("span", { class: "hint" }, t("token.pve"))),
          h("li", {}, h("code", { class: "address" }, "PDMAPIToken=rookery@pdm!NAME:SECRET"), h("span", { class: "hint" }, t("token.pdm"))),
        ),
        port,
        none,
        list,
      ),
      h("section", { "aria-label": t("token.actions") }, h("div", { class: "section-head" }, h("h2", {}, t("token.actions"))), quiet, done, all),
    ),
  );
  done.hidden = true;
  const read = repeatWhileSeen(element, 10, () => void load());
  showDoubles();
  const stop = store.onChange(showDoubles);
  return {
    element,
    close: () => {
      closed = true;
      read.close();
      stop();
    },
  };
}

function tokenRow(token: ApiToken, store: Store, privileges: ApiPrivilege[], changed: () => void): HTMLElement {
  const now = Date.now() / 1000;
  const over = token.expires_at !== null && token.expires_at <= now;
  return h(
    "li",
    { "aria-label": token.name },
    h(
      "div",
      {},
      h("b", {}, token.name),
      ...token.grants.map((grant) => h("p", { class: grant.ended ? "hint" : "" }, grantText(grant, store))),
      h(
        "p",
        { class: "hint facts" },
        h("span", {}, token.last_used === null ? t("token.never_used") : t("token.used", { time: moment(token.last_used) })),
        h("span", { class: over ? "warning" : "" }, token.expires_at === null ? t("token.no_expiry") : t(over ? "token.expired" : "token.expires", { time: moment(token.expires_at) })),
      ),
    ),
    h("button", { "data-focus": `token${token.id}-edit`, "aria-label": t("token.edit_of", { name: token.name }), onclick: () => tokenDialog(store, privileges, token, changed) }, t("nodes.edit")),
    h("button", { "data-focus": `token${token.id}-revoke`, "aria-label": t("token.revoke_of", { name: token.name }), onclick: () => revokeDialog(token, changed) }, t("token.revoke")),
  );
}

function grantText({ node_id, vmid, privileges, ended }: ApiGrant, store: Store): string {
  const names = privileges.join(", ");
  if (node_id === null) return t("token.grant_all", { names });
  const node = store.nodes?.find((view) => view.node.id === node_id)?.node.name ?? String(node_id);
  if (vmid === null) return t("token.grant", { names, place: node });
  if (ended) return t("token.grant_ended", { names, id: vmid, node });
  const guest = store.guests.get(node_id)?.guests.find(({ status }) => status.vmid === vmid);
  return t("token.grant", { names, place: t("token.guest", { name: guest?.status.name ?? "", id: vmid, node }) });
}

function revokeDialog(token: ApiToken, changed: () => void): void {
  openDialog(t("token.revoke_title", { name: token.name }), (close) => {
    const { form } = taskForm(
      [h("p", {}, t("token.revoke_text"))],
      t("token.revoke"),
      async () => {
        await call("DELETE", `/tokens/${token.id}`);
        close();
        changed();
      },
      [cancelButton(close)],
      "danger",
    );
    return [form];
  });
}

/** One action, with what the node answered. */
function actionRow(action: ApiAction, store: Store): HTMLElement {
  const what = action.call.split("/").at(-1)!;
  const undo = action.method === "DELETE" ? "delete" : what;
  const key = `did.${action.vmid === null && !action.call.includes("{vmid}") ? "node" : undo}`;
  const name = isKey(key) ? t(key) : `${action.method} ${action.call}`;
  const node = store.nodes?.find((view) => view.node.id === action.node_id)?.node.name ?? action.node;
  const target = action.vmid === null ? "" : ` ${action.guest} (${action.vmid})`;
  const good = action.status === 200;
  const lost = action.status === 596;
  const outcome = good ? (action.upid === null ? "done" : "accepted") : lost ? "lost" : "refused";
  const tone = good ? "ok" : lost ? "attention" : "error";
  return eventRow(
    tone,
    good ? "done" : "problem",
    moment(action.time),
    h("b", {}, name + target),
    !good && h("p", { class: "warning" }, action.message),
    h(
      "p",
      { class: "hint facts" },
      h("span", { class: tone }, t(`token.${outcome}`)),
      h("span", {}, node),
      h("span", {}, action.token),
      action.options.length > 0 && h("span", {}, action.options.join(", ")),
    ),
  );
}
