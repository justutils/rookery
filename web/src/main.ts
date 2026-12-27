import "./style.css";

import { call, messageOf, setCsrf, whenLoggedOut } from "./api.ts";
import { h } from "./dom.ts";
import { follow, type Live } from "./events.ts";
import { language } from "./i18n.ts";
import { loginPage } from "./login.ts";
import { setupPage } from "./setup.ts";
import { openShell } from "./shell.ts";
import { createStore } from "./store.ts";
import type { Session } from "./types.ts";

const app = document.querySelector<HTMLElement>("#app")!;
let live: Live | undefined;
let closeShell = () => {};

function enter(page: HTMLElement): void {
  live?.close();
  live = undefined;
  closeShell();
  closeShell = () => {};
  for (const dialog of document.querySelectorAll("dialog")) dialog.close();
  app.replaceChildren(page);
  page.querySelector<HTMLElement>("[autofocus]")?.focus();
}

async function start(): Promise<void> {
  const session = await call<Session>("GET", "/session");
  if (!session.configured) return enter(setupPage(start));
  if (!session.authenticated) return enter(loginPage(start));
  setCsrf(session.csrf!);
  const { store, handlers, setConnected } = createStore();
  const shell = openShell(store, async () => {
    await call("POST", "/logout");
    enter(loginPage(start));
  });
  enter(shell.element);
  closeShell = shell.close;
  live = follow(handlers, setConnected, renewSession);
}

/** Asking for the session also renews it. */
async function renewSession(): Promise<void> {
  const session = await call<Session>("GET", "/session");
  if (!session.authenticated) await start();
}

// A page on a wall display stays logged in. A forgotten tab in the background does not.
function renewIfVisible(): void {
  if (live && document.visibilityState === "visible") renewSession().catch(() => {});
}
setInterval(renewIfVisible, 3_600_000);
document.addEventListener("visibilitychange", renewIfVisible);

document.documentElement.lang = language;
whenLoggedOut(() => enter(loginPage(start)));
start().catch((error) => {
  app.replaceChildren(h("main", { class: "door" }, h("p", { class: "alert" }, messageOf(error))));
});
