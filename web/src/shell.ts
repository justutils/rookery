import { messageOf } from "./api.ts";
import { createPage } from "./create-page.ts";
import { dashboardPage } from "./dashboard.ts";
import { h, icon } from "./dom.ts";
import { counted, t } from "./i18n.ts";
import { guestPage } from "./guest-page.ts";
import { guestsPage } from "./guests-page.ts";
import { logsPage } from "./logs-page.ts";
import { nodesPage } from "./nodes.ts";
import { settingsPage } from "./settings-page.ts";
import type { Store } from "./store.ts";
import { tokensPage } from "./tokens-page.ts";
import { serversWithUpdates } from "./updates.ts";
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
  "#/servers": nodesPage,
  "#/guests": guestsPage,
  "#/updates": updatesPage,
  "#/logs": logsPage,
  "#/settings": settingsPage,
};

/** The page of an address, and the link of the top bar that it belongs to. */
function pageOf(address: string): { link: string; open: (store: Store, query: string) => Page } | null {
  const guest = /^#\/guests\/(\d+)\/(\d+)$/.exec(address);
  if (guest) return { link: "#/guests", open: (store) => guestPage(store, Number(guest[1]), Number(guest[2])) };
  if (address === "#/new") return { link: "#/guests", open: createPage };
  if (address === "#/settings/tokens") return { link: "#/settings", open: tokensPage };
  return Object.hasOwn(PAGES, address) ? { link: address, open: PAGES[address]! } : null;
}

const LINES = "M5 6h14M5 12h14M5 18h9";
const SLIDERS = "M4 7h9m5 0h2M4 17h2m5 0h9M13 4.5v5M6 14.5v5";
const DOWNLOAD = "M12 4v11m0 0 4.5-4.5M12 15l-4.5-4.5M5 20h14";

/** The top bar, and below it the page that the address asks for. */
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
  const links = [
    h("a", { href: "#/" }, t("nav.dashboard")),
    h("a", { href: "#/servers" }, t("nav.servers")),
  ];
  const alarms = h("span", { class: "alarms", hidden: true });
  const guests = h("a", { href: "#/guests" }, t("kind.guests"), alarms);
  links.push(guests);
  const count = h("span", { class: "count", hidden: true });
  const updates = h("a", { class: "updates", href: "#/updates" }, icon(DOWNLOAD), count);
  const settings = h("a", { href: "#/settings", "aria-label": t("nav.settings"), title: t("nav.settings") }, icon(SLIDERS));
  const logs = h("a", { href: "#/logs", "aria-label": t("nav.logs"), title: t("nav.logs") }, icon(LINES));
  links.push(updates, logs, settings);
  const outlet = h("div", { class: "outlet" });
  const element = h(
    "div",
    {},
    h(
      "header",
      { class: "bar" },
      h(
        "a",
        { class: "brand", href: "#/" },
        h("img", { src: "/rookery.svg", alt: "", width: 28, height: 28 }),
        h("span", {}, "Rookery"),
      ),
      h("nav", { "aria-label": t("nav.label") }, ...links),
      h("button", { class: "quiet", onclick: tryLogout }, t("app.logout")),
    ),
    offline,
    failure,
    outlet,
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
    const servers = serversWithUpdates(store.updates);
    count.textContent = String(servers);
    count.hidden = servers === 0;
    const label = servers === 0 ? t("nav.updates") : t("nav.updates_count", { count: counted("server", servers) });
    updates.setAttribute("aria-label", label);
    updates.title = label;
  };
  const stop = store.onChange(refresh);
  refresh();
  void route();
  addEventListener("hashchange", route);
  return {
    element,
    close: () => {
      removeEventListener("hashchange", route);
      stop();
      page?.close();
    },
  };
}
