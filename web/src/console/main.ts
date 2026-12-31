import "../style.css";
import "./console.css";

import { ApiError, call, messageOf, setCsrf, toError } from "../api.ts";
import { h } from "../dom.ts";
import { cancelButton, openDialog } from "../form.ts";
import { language, t } from "../i18n.ts";
import type { GuestView, NodeView, Outcome, PveNode } from "../types.ts";
import { outcomeText } from "../updates.ts";
import { askReopen } from "../upgrade-dialog.ts";
import { Channel, type View } from "./channel.ts";

type Hello = { screen: "terminal"; kept?: boolean } | { screen: "vnc"; password: string } | { error: { code: string; message: string } };
type State = "connecting" | "connected" | "disconnected" | "ended_state";

const asked = new URLSearchParams(location.search);
/** The page shows a guest, or the installation of the updates of a node. */
const upgrading = asked.has("upgrade");
const guest = `/nodes/${Number(asked.get("node"))}/guests/${Number(asked.get("guest"))}`;
const place = upgrading ? `/nodes/${Number(asked.get("node"))}/upgrade/terminal` : `${guest}/console`;
const valid = [asked.get("node"), upgrading ? "0" : asked.get("guest")].every((id) => /^\d+$/.test(id ?? ""));

const title = h("h1", {});
const said = h("span", { class: "state", role: "status" });
const buttons = h("div", { class: "buttons" });
const again = h("button", { class: "primary", onclick: () => void connect() }, t("console.again"));
const reason = h("p", { class: "alert", role: "alert", hidden: true });
const hint = h("p", { class: "hint", hidden: true }, t("console.press_enter"));
/** Whether the node keeps the installation. */
const note = h("p", { hidden: true });
const back = h("a", { class: "button", href: "/#/updates" }, t("nav.updates"));
const stage = h("div", { class: "stage" });
document.documentElement.lang = language;
document.querySelector("#app")!.replaceChildren(
  h("header", { class: "console-bar" }, h("a", { class: "brand", href: "/" }, "Rookery"), title, said, hint, buttons),
  reason,
  note,
  h("main", {}, stage),
);

const TONES: Record<State, string> = { connecting: "busy", connected: "ok", disconnected: "error", ended_state: "ok" };
let view: View | null = null;
let known: GuestView | null = null;
let node: PveNode | null = null;

function confirmRestart(send: () => void): void {
  openDialog(t("console.ctrl_alt_del_title", { name: known?.status.name ?? "" }), (close) => [
    h("p", {}, t("console.ctrl_alt_del_text")),
    ...(known?.labels ?? []).map((label) => h("p", { class: "notice" }, t(`warning.${label}`))),
    h(
      "div",
      { class: "buttons" },
      cancelButton(close),
      h("button", { type: "button", class: "danger", onclick: () => { close(); send(); } }, t("console.ctrl_alt_del")),
    ),
  ]);
}

function show(state: State, why: string | null = null): void {
  said.textContent = t(`console.${state}`);
  said.className = `state ${TONES[state]}`;
  reason.textContent = why;
  reason.hidden = why === null;
  const own = state === "connected" ? view!.buttons.map(([label, onclick]) => h("button", { onclick }, label)) : [];
  buttons.replaceChildren(...own, ...(state === "disconnected" && valid ? [again] : []), ...(upgrading ? [back] : []));
  if (state !== "connected") note.hidden = true;
  if (state !== "connected") hint.hidden = true;
}

/** Another login gives the password too, and so does who finds an installation again. */
function showLocked(text: string, label: string): void {
  show("disconnected", text);
  const open = async () => {
    try {
      if (!node) await readNode();
      if (node) askReopen(node, () => void connect());
    } catch (error) {
      reason.textContent = why(error);
    }
  };
  again.replaceWith(h("button", { class: "primary", onclick: () => void open() }, label));
}

function showOutcome(outcome: Outcome): void {
  if (outcome.result === "interrupted") return showLocked(outcomeText(outcome), t("upgrade.reopen"));
  show("ended_state");
  note.textContent = outcomeText(outcome);
  note.className = "notice";
  note.hidden = false;
}

function showLost(kept: boolean): void {
  show("disconnected", t(kept ? "upgrade.lost" : "upgrade.lost_not_kept"));
}

function why(error: unknown): string {
  return error instanceof ApiError && error.code === "login_required" ? t("console.login") : messageOf(error);
}

/** Only when someone asks: a login could be left open on the screen. */
async function connect(): Promise<void> {
  view?.remove();
  view = null;
  show("connecting");
  try {
    // A browser does not say why a WebSocket was refused, so this asks first.
    await call("GET", place);
  } catch (error) {
    if (error instanceof ApiError && error.code === "upgrade_other_login") return showLocked(why(error), t("upgrade.password"));
    if (error instanceof ApiError && error.code === "upgrade_lost") return showLocked(why(error), t("upgrade.reopen"));
    return show("disconnected", why(error));
  }
  const socket = new WebSocket(`wss://${location.host}/api${place}`);
  socket.binaryType = "arraybuffer";
  let failure: string | null = null;
  let outcome: Outcome | null = null;
  let kept = false;
  // One that has ended closes before the code of the terminal is here.
  if (upgrading) socket.addEventListener("message", ({ data }) => {
    if (typeof data === "string") outcome = (JSON.parse(data) as { outcome?: Outcome }).outcome ?? outcome;
  });
  socket.addEventListener("close", (event) => {
    view?.end();
    if (outcome) return showOutcome(outcome);
    if (upgrading && failure === null && event.reason !== "login_required") return showLost(kept);
    const ended = event.reason === "login_required" ? t("console.login") : t("console.ended");
    show("disconnected", failure ?? ended);
  });
  socket.onmessage = async ({ data }) => {
    const hello = JSON.parse(data as string) as Hello;
    if ("error" in hello) {
      failure = messageOf(toError(hello.error));
      return;
    }
    const channel = new Channel(socket);
    try {
      if (hello.screen === "terminal") {
        const { openTerminal } = await import("./terminal.ts");
        const open = socket.readyState === WebSocket.OPEN;
        if (!open && !outcome) return;
        view = openTerminal(stage, channel);
        if (!open) return view.end();
        show("connected");
        hint.hidden = upgrading;
        if (upgrading) {
          kept = hello.kept === true;
          note.textContent = t(kept ? "upgrade.kept" : "upgrade.not_kept");
          note.className = kept ? "hint" : "notice";
          note.hidden = false;
        }
      } else {
        const { openScreen } = await import("./screen.ts");
        if (socket.readyState !== WebSocket.OPEN) return;
        view = openScreen(stage, channel, hello.password, {
          connected: () => show("connected"),
          confirmRestart,
          refused: (reason) => {
            failure = reason;
          },
        });
      }
      view.focus();
    } catch (error) {
      failure = messageOf(error);
      socket.close();
    }
  };
}

async function readNode(): Promise<void> {
  const { csrf } = await call<{ csrf: string | null }>("GET", "/session");
  if (csrf) setCsrf(csrf);
  const nodes = await call<NodeView[]>("GET", "/nodes");
  node = nodes.find((view) => view.node.id === Number(asked.get("node")))?.node ?? null;
  if (node) document.title = `${(title.textContent = t("upgrade.page", { name: node.name }))} · Rookery`;
}

if (valid) {
  // The buttons need the node, and whoever only looks does not wait for it.
  if (upgrading) void readNode().catch(() => {}).then(connect);
  else void connect();
  if (!upgrading) call<GuestView>("GET", guest).then(
    (guest) => {
      const { status } = guest;
      known = guest;
      title.textContent = status.name;
      document.title = `${status.name} · Rookery`;
    },
    // The console says by itself what is wrong.
    () => {},
  );
  // Using a console keeps the login, as using the other pages does.
  setInterval(() => {
    if (document.visibilityState === "visible") call("GET", "/session").catch(() => {});
  }, 3_600_000);
} else {
  show("disconnected", t("console.address"));
}
