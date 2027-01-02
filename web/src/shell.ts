import { messageOf } from "./api.ts";
import { createPage } from "./create-page.ts";
import { dashboardPage } from "./dashboard.ts";
import { h, icon } from "./dom.ts";
import { finderKey, openFinder } from "./finder.ts";
import { counted, t } from "./i18n.ts";
import { guestPage } from "./guest-page.ts";
import { guestsPage } from "./guests-page.ts";
import { logsPage } from "./logs-page.ts";
import { nodesPage } from "./nodes.ts";
import { ICONS, type IconName } from "./icons.ts";
import { menuButton } from "./menu.ts";
import { settingsPage } from "./settings-page.ts";
import type { Store } from "./store.ts";
import { tokensPage } from "./tokens-page.ts";
import { waiting as waitingUpdates } from "./updates.ts";
import { updatesPage } from "./updates-page.ts";

export interface Page {
  element: HTMLElement;
  close: () => void;
  /** Asks before unsaved changes are lost. False means that the user stays. */
  leave?: () => Promise<boolean>;
}

/** Each page gets what comes after the question mark. */
const PAGES: Record<string, (store: Store, query: string) => Page> = {
  "#/": dashboardPage,
  "#/nodes": nodesPage,
  "#/guests": guestsPage,
  "#/updates": updatesPage,
  "#/logs": logsPage,
  "#/settings": settingsPage,
};

/** The page of an address, and the link of the navigation that it belongs to. */
function pageOf(address: string): { link: string; open: (store: Store, query: string) => Page } | null {
  const guest = /^#\/guests\/(\d+)\/(\d+)$/.exec(address);
  if (guest) return { link: "#/guests", open: (store, query) => guestPage(store, Number(guest[1]), Number(guest[2]), query) };
  if (address === "#/new") return { link: "#/guests", open: createPage };
  if (address === "#/settings/tokens") return { link: "#/settings", open: tokensPage };
  return Object.hasOwn(PAGES, address) ? { link: address, open: PAGES[address]! } : null;
}

/** The navigation, and beside it the page that the address asks for. */
export function openShell(store: Store, logout: () => Promise<void>): { element: HTMLElement; close: () => void } {
  const offline = h("p", { class: "offline", role: "status", hidden: true }, t("app.offline"));
  const failure = h("p", { class: "alert banner", role: "alert", hidden: true });
  const tryLogout = async () => {
    failure.hidden = true;
    if (page?.leave && !(await page.leave())) return;
    try {
      await logout();
    } catch (error) {
      failure.textContent = t("app.logout_failed", { message: messageOf(error) });
      failure.hidden = false;
    }
  };
  const link = (href: string, name: IconName, text: string, ...more: HTMLElement[]) =>
    h("a", { href }, icon(ICONS[name]), h("span", {}, text), ...more);
  const alarms = h("b", { class: "count bad", hidden: true });
  const count = h("b", { class: "count", hidden: true });
  const guests = link("#/guests", "container", t("kind.guests"), alarms);
  const updates = link("#/updates", "updates", t("nav.updates"), count);
  const main = [link("#/", "dashboard", t("nav.dashboard")), link("#/nodes", "node", t("nav.servers")), guests];
  const others = [updates, link("#/logs", "logs", t("nav.logs")), link("#/settings", "settings", t("nav.settings"))];
  const links = [...main, ...others];
  // A phone has no room for these: they are in the menu of the last button.
  const waiting = h("b", { class: "count", hidden: true });
  const more = menuButton(t("app.more"), "nav-more", () => [
    { label: t("find.title"), icon: "search", run: () => openFinder(store) },
    { label: updates.getAttribute("aria-label") ?? t("nav.updates"), icon: "updates", href: "#/updates" },
    { label: t("nav.logs"), icon: "logs", href: "#/logs" },
    { label: t("nav.settings"), icon: "settings", href: "#/settings" },
    { label: t("app.logout"), icon: "logout", run: () => void tryLogout() },
  ], icon(ICONS.more), h("span", {}, t("app.more")), waiting);
  more.classList.add("nav-more");
  const finder = h("button", { class: "finder", "data-focus": "find", onclick: () => openFinder(store) }, icon(ICONS.search), h("span", {}, t("find.title")), h("kbd", { "aria-hidden": "true" }, "/"));
  const onKey = finderKey(store);
  const outlet = h("div", { class: "outlet" });
  const element = h(
    "div",
    { class: "app" },
    h(
      "header",
      { class: "side" },
      h("a", { class: "brand", href: "#/" }, h("img", { src: "/rookery.svg", alt: "", width: 30, height: 30 }), h("span", {}, "Rookery")),
      finder,
      h("nav", { "aria-label": t("nav.label") }, ...main, h("div", { class: "others" }, ...others)),
      h("button", { class: "logout", onclick: tryLogout }, icon(ICONS.logout), h("span", {}, t("app.logout"))),
      more,
    ),
    h("div", { class: "column" }, offline, failure, outlet),
  );

  let page: Page | undefined;
  let shown = "";
  const show = (address: string, query: string) => {
    page?.close();
    const { link: current, open } = pageOf(address)!;
    page = open(store, query);
    shown = address;
    outlet.replaceChildren(page.element);
    for (const link of links) {
      if (link.getAttribute("href") === current) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    }
    more.classList.toggle("current", others.some((link) => link.getAttribute("href") === current));
  };
  const route = async () => {
    const [address = "", query = ""] = location.hash.split("?");
    const wanted = pageOf(address) ? address : "#/";
    if (page?.leave) {
      if (wanted === shown) return;
      const from = shown;
      history.replaceState(null, "", from);
      if (!(await page.leave())) return;
      history.replaceState(null, "", query ? `${wanted}?${query}` : wanted);
    }
    show(wanted, query);
  };

  const refresh = () => {
    offline.hidden = store.connected;
    outlet.classList.toggle("stale", !store.connected);
    const off = [...store.guests.values()].flatMap((node) => node.guests).filter((guest) => guest.state === "alarm").length;
    alarms.textContent = String(off);
    alarms.hidden = off === 0;
    if (off === 0) guests.removeAttribute("aria-label");
    else guests.setAttribute("aria-label", t("nav.guests_alarm", { count: counted("alarm", off) }));
    const machines = waitingUpdates(store.updates, store.guestUpdates);
    count.textContent = String(machines);
    count.hidden = machines === 0;
    const label = machines === 0 ? t("nav.updates") : t("nav.updates_count", { count: machines });
    updates.setAttribute("aria-label", label);
    waiting.textContent = count.textContent;
    waiting.hidden = count.hidden;
  };
  const stop = store.onChange(refresh);
  refresh();
  void route();
  addEventListener("hashchange", route);
  addEventListener("keydown", onKey);
  return {
    element,
    close: () => {
      removeEventListener("hashchange", route);
      removeEventListener("keydown", onKey);
      stop();
      page?.close();
    },
  };
}
