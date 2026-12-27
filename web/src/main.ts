import "./style.css";

import { call, messageOf, setCsrf, whenLoggedOut } from "./api.ts";
import { h } from "./dom.ts";
import { follow, type Live } from "./events.ts";
import { language } from "./i18n.ts";
import { loginPage } from "./login.ts";
import { nodesPage } from "./nodes.ts";
import { setupPage } from "./setup.ts";
import type { Session } from "./types.ts";

const app = document.querySelector<HTMLElement>("#app")!;
let live: Live | undefined;

function enter(page: HTMLElement): void {
  live?.close();
  live = undefined;
  for (const dialog of document.querySelectorAll("dialog")) dialog.close();
  app.replaceChildren(page);
  page.querySelector<HTMLElement>("[autofocus]")?.focus();
}

async function start(): Promise<void> {
  const session = await call<Session>("GET", "/session");
  if (!session.configured) return enter(setupPage(start));
  if (!session.authenticated) return enter(loginPage(start));
  setCsrf(session.csrf!);
  const page = nodesPage(async () => {
    await call("POST", "/logout").catch(() => {});
    await start();
  });
  enter(page.element);
  live = follow(page.show, page.setConnected, async () => {
    const current = await call<Session>("GET", "/session");
    if (!current.authenticated) await start();
  });
}

document.documentElement.lang = language;
whenLoggedOut(() => enter(loginPage(start)));
start().catch((error) => {
  app.replaceChildren(h("main", { class: "door" }, h("p", { class: "alert" }, messageOf(error))));
});
