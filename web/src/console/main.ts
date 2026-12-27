import "../style.css";
import "./console.css";

import { ApiError, call, messageOf, toError } from "../api.ts";
import { h } from "../dom.ts";
import { cancelButton, openDialog } from "../form.ts";
import { language, t } from "../i18n.ts";
import type { GuestView } from "../types.ts";
import { Channel, type View } from "./channel.ts";

type Hello = { screen: "terminal" } | { screen: "vnc"; password: string } | { error: { code: string; message: string } };
type State = "connecting" | "connected" | "disconnected";

const asked = new URLSearchParams(location.search);
const guest = `/nodes/${Number(asked.get("node"))}/guests/${Number(asked.get("guest"))}`;
const valid = [asked.get("node"), asked.get("guest")].every((id) => /^\d+$/.test(id ?? ""));

const title = h("h1", {});
const said = h("span", { class: "state", role: "status" });
const buttons = h("div", { class: "buttons" });
const again = h("button", { class: "primary", onclick: () => void connect() }, t("console.again"));
const reason = h("p", { class: "alert", role: "alert", hidden: true });
const hint = h("p", { class: "hint", hidden: true }, t("console.press_enter"));
const stage = h("div", { class: "stage" });
document.documentElement.lang = language;
document.querySelector("#app")!.replaceChildren(
  h("header", { class: "console-bar" }, h("a", { class: "brand", href: "/" }, "Rookery"), title, said, hint, buttons),
  reason,
  h("main", {}, stage),
);

const TONES: Record<State, string> = { connecting: "busy", connected: "ok", disconnected: "error" };
let view: View | null = null;
let known: GuestView | null = null;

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
  buttons.replaceChildren(...own, ...(state === "disconnected" && valid ? [again] : []));
  if (state !== "connected") hint.hidden = true;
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
    await call("GET", `${guest}/console`);
  } catch (error) {
    return show("disconnected", why(error));
  }
  const socket = new WebSocket(`wss://${location.host}/api${guest}/console`);
  socket.binaryType = "arraybuffer";
  let failure: string | null = null;
  socket.addEventListener("close", (event) => {
    view?.end();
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
        if (socket.readyState !== WebSocket.OPEN) return;
        view = openTerminal(stage, channel);
        show("connected");
        hint.hidden = false;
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

if (valid) {
  void connect();
  call<GuestView>("GET", guest).then(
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
