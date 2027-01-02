import { call, messageOf } from "./api.ts";
import { deleteCard } from "./delete-dialog.ts";
import { h, icon } from "./dom.ts";
import { restoreFocus } from "./form.ts";
import { guestAddress, guestKey, guestWork, jobOfAbsent, lastJob, presentRow } from "./guest-actions.ts";
import { configSection } from "./guest-form.ts";
import { kindIcon, memoryShare, meter } from "./guest-row.ts";
import { tasksSection } from "./guest-tasks.ts";
import { describeGuest, type Row } from "./guest-state.ts";
import { copier, networkList, sayOnList } from "./guests-page.ts";
import { bytes, duration, language, percent, t } from "./i18n.ts";
import { ICONS } from "./icons.ts";
import { type Item, itemButton, menuButton } from "./menu.ts";
import { privilegeHint } from "./privilege.ts";
import { agentOf, guestUpdatesSection } from "./guest-updates.ts";
import { linksCard } from "./links-card.ts";
import type { Page } from "./shell.ts";
import { snapshotsSection } from "./snapshots.ts";
import { apiId } from "./token-rules.ts";
import type { Store } from "./store.ts";
import { tabBar } from "./tabs.ts";
import type { GuestView, Label, Mode } from "./types.ts";

const TABS = ["overview", "config", "updates", "snapshots", "tasks", "options"] as const;

interface Choices {
  mode: Mode;
  chosen: GuestView["chosen"];
}

/** Everything about one VM or container. */
export function guestPage(store: Store, node: number, vmid: number, query = ""): Page {
  const path = `/nodes/${node}/guests/${vmid}`;
  const said = h("p", { class: "spoken", role: "status" });
  const copy = copier(said);
  const head = h("div", {});
  const gone = h("div", {});
  const address = guestAddress(node, vmid);
  const tabs = tabBar(t("guest.tabs"), TABS.map((name) => [name, t(`guest.tab_${name}`)]), new URLSearchParams(query).get("tab"), (name) => {
    // Not a new step in the history: going back leaves the page.
    history.replaceState(null, "", name === TABS[0] ? address : `${address}?tab=${name}`);
  });
  const element = h("main", {}, h("a", { class: "back", href: "#/guests" }, icon(ICONS.back), t("guest.back")), head, said, gone, tabs.element);
  const failure = h("p", { class: "alert", role: "alert", hidden: true });

  // Choices that are not saved yet. A second quick one builds on the first, and they are sent in order.
  let wanted: Choices | null = null;
  let saving = Promise.resolve();
  const choose = (change: (now: Choices) => Choices) => {
    const guest = store.guests.get(node)?.guests.find(({ status }) => status.vmid === vmid);
    const now = wanted ?? guest;
    if (!now) return;
    const mine = change({ mode: now.mode, chosen: now.chosen });
    wanted = mine;
    failure.hidden = true;
    saving = saving.then(async () => {
      try {
        const saved = await call<GuestView>("PUT", path, mine);
        // The same news comes with the events, but maybe later than this.
        const guest = store.guests.get(node)?.guests.find(({ status }) => status.vmid === vmid);
        if (guest) Object.assign(guest, { mode: saved.mode, labels: saved.labels, chosen: saved.chosen, state: saved.state });
      } catch (error) {
        failure.textContent = messageOf(error);
        failure.hidden = false;
      }
      if (wanted !== mine) return;
      wanted = null;
      // After an error the controls go back to what is saved.
      if (!failure.hidden) drawn.delete("options");
      show();
    });
  };

  const drawn = new Map<string, { element: HTMLElement; content: string }>();
  const snapshots = snapshotsSection(store, path);
  const updates = guestUpdatesSection(store, path);
  const config = configSection(store, path);
  const tasks = tasksSection(store, node, vmid);
  const draw = (name: string, fresh: HTMLElement | null): HTMLElement[] => {
    if (!fresh) return [];
    const content = fresh.outerHTML;
    const old = drawn.get(name);
    if (old?.content === content) return [old.element];
    if (old?.element.querySelector("details[open]")) fresh.querySelector("details")?.setAttribute("open", "");
    drawn.set(name, { element: fresh, content });
    return [fresh];
  };
  const put = (parent: HTMLElement, wanted: HTMLElement[]) => {
    if (wanted.length === parent.children.length && wanted.every((one, i) => parent.children[i] === one)) return;
    parent.replaceChildren(...wanted);
  };
  tabs.panels.config.append(config.element);
  tabs.panels.updates.append(updates.element);
  tabs.panels.snapshots.append(snapshots.element);
  tabs.panels.tasks.append(tasks.element);
  let seen: string | null = null;
  /** What was over before this guest was seen: an old deletion was of another guest. */
  let before: number | undefined;
  const show = () => {
    const view = store.nodes?.find((view) => view.node.id === node);
    const guests = store.guests.get(node);
    const guest = guests?.guests.find(({ status }) => status.vmid === vmid);
    if (!view || !guest) {
      const last = lastJob(store, node, vmid);
      if (seen !== null && last?.action === "delete" && last.id !== before && last.outcome === "ok") {
        sayOnList(t("delete.done", { name: seen }));
        location.hash = "#/guests";
        return;
      }
      // Until the first list comes, nobody knows.
      const lost = store.nodes !== null && (!view || (guests !== undefined && guests.at !== null));
      const job = jobOfAbsent(store, node, vmid);
      put(head, draw("head", job));
      put(gone, lost && !job ? draw("gone", h("div", { class: "empty" }, h("p", {}, t("guest.gone")))) : []);
      tabs.element.hidden = true;
      return;
    }
    const focused = document.activeElement?.getAttribute("data-focus");
    const row = { node: view, guest };
    put(head, draw("head", heading(row, store)));
    put(gone, []);
    tabs.element.hidden = false;
    snapshots.show(row);
    updates.show(row);
    config.show(row);
    tasks.show(row);
    if (seen === null) {
      const last = lastJob(store, node, vmid);
      before = last?.outcome === "ok" ? last.id : undefined;
    }
    seen = guest.status.name;
    const { template } = guest.status;
    put(tabs.panels.overview, [
      ...draw("facts", factsPart(row)),
      ...draw("network", networkCard(row, copy)),
      ...draw("links", template ? null : linksCard(row, store, path)),
    ]);
    tabs.show("snapshots", !template);
    tabs.show("updates", !template);
    put(tabs.panels.options, [
      ...draw("options", template ? null : optionsPart(wanted ?? row.guest, row.guest.found, agentOf(store, node, vmid) !== undefined, choose, failure)),
      ...draw("delete", deleteCard(row, store, path, `${guestKey(node, vmid)}-delete`)),
    ]);
    if (focused) restoreFocus(focused, element);
  };
  show();
  const stop = store.onChange(show);
  // It also reads the addresses again. The answer comes to the store by itself.
  call("GET", path).catch(() => {});
  return { element, close: stop };
}

/** The name, the state and the main buttons. */
function heading(row: Row, store: Store): HTMLElement {
  const { node, guest } = row;
  const { status } = guest;
  const { label, tone } = describeGuest(guest);
  const key = guestKey(node.node.id, status.vmid);
  const { busy, power, console, notes } = guestWork(row, store);
  // What is dangerous is one step further, unless it is all there is.
  const isApart = ({ tone, apart }: Item) => tone === "danger" || apart === true;
  const [apart, near] = power.length > 1 ? [power.filter(isApart), power.filter((item) => !isApart(item))] : [[], power];
  const reasons = [...new Set([...near, ...(console ? [console] : [])].map(({ refused }) => refused).filter((one) => !!one))];
  return h(
    "div",
    { class: "who", "data-focus": `${key}-card`, tabindex: -1 },
    kindIcon(status, guest.state === "running" ? "on" : ""),
    h(
      "div",
      { class: "who-name" },
      h("h1", {}, status.name),
      h(
        "p",
        { class: "facts" },
        busy ?? h("span", { class: `state ${tone}` }, t(label)),
        h("span", {}, String(status.vmid)),
        h("span", {}, t(`power.${status.kind}`)),
        h("span", {}, node.node.name),
      ),
    ),
    h(
      "div",
      { class: "actions" },
      console && itemButton({ ...console, tone: "primary" }),
      ...near.map(itemButton),
      apart.length > 0 && menuButton(t("app.actions_of", { name: status.name }), `${key}-more`, () => guestWork(presentRow(row, store), store).power.filter(isApart)),
    ),
    h(
      "div",
      { class: "row-notes" },
      ...reasons.map((reason) => h("p", { class: "hint" }, reason)),
      privilegeHint(node, ["VM.PowerMgmt", "VM.Console", ...(guest.address_problem === "missing_privilege" ? ["VM.GuestAgent.Audit"] : [])]),
      ...notes,
    ),
  );
}

/** What it uses now as tiles, then what does not change. */
function factsPart({ node, guest }: Row): HTMLElement {
  const { status } = guest;
  const cores = new Intl.NumberFormat(language, { maximumFractionDigits: 2 }).format(status.cores);
  const live = guest.state === "running" && !status.template;
  const coresText = t(status.cores === 1 ? "metric.cores.one" : "metric.cores.other", { count: cores });
  const tile = (name: string, value: string, hint: string, bar: HTMLElement | null = null) =>
    h("div", { class: "tile" }, h("h3", {}, name), h("p", { class: "value" }, h("span", {}, value), " ", hint && h("span", { class: "hint" }, hint)), bar);
  const facts: [string, string | null][] = [
    [t("guest.id"), String(status.vmid)],
    [t("guest.api_id"), String(apiId(node.node, status.vmid) ?? t("guest.api_none"))],
    [t("guests.kind"), t(`power.${status.kind}`)],
    [t("widget.scope"), node.node.name],
    [t("server.memory"), live ? null : bytes(status.memory_total)],
    [t("guest.lock"), status.lock],
    [t("guests.tags"), status.tags.join(", ") || null],
  ];
  return h(
    "section",
    { class: "overview", "aria-label": t("guest.facts") },
    live && h(
      "div",
      { class: "tiles" },
      tile(t("server.cpu"), percent(status.cpu), t("guest.of_cores", { cores: coresText }), meter(status.cpu, 1)),
      tile(t("server.memory"), percent(memoryShare(status)), t("disk.used", { used: bytes(status.memory_used), total: bytes(status.memory_total) }), meter(memoryShare(status), 2)),
      tile(t("guest.uptime"), duration(status.uptime), ""),
    ),
    h(
      "dl",
      { class: "values-list" },
      ...facts.filter(([, value]) => value !== null).map(([name, value]) => h("div", {}, h("dt", {}, name), h("dd", {}, value))),
    ),
  );
}

function networkCard({ node, guest }: Row, copy: (text: string) => void): HTMLElement {
  return h(
    "section",
    { class: "card", "aria-label": t("guest.network") },
    h("h2", {}, t("guest.network")),
    networkList(guest, guestKey(node.node.id, guest.status.vmid), copy),
  );
}

function optionsPart(guest: Choices, found: Label[], agent: boolean, choose: (change: (now: Choices) => Choices) => void, failure: HTMLElement): HTMLElement {
  const option = (name: string, title: string, hint: string, checked: boolean, change: (on: boolean) => void) =>
    h(
      "label",
      { class: "option" },
      h("span", {}, title, h("small", {}, hint)),
      h("input", { type: "checkbox", role: "switch", checked, "data-focus": `options-${name}`, onchange: (event) => change((event.target as HTMLInputElement).checked) }),
    );
  const label = (value: Label) => {
    const chosen = guest.chosen[value];
    const hint = chosen !== undefined && agent ? "guest.label_chosen" : chosen === undefined && found.includes(value) ? "guest.label_found" : null;
    return [
      option(value, t(`guest.${value}`), [t("guest.labels_hint"), ...(hint ? [t(hint)] : [])].join(" "), chosen ?? found.includes(value), (on) =>
        choose(({ mode, chosen }) => ({ mode, chosen: { ...chosen, [value]: on } }))),
      chosen !== undefined && agent && h("button", {
        type: "button", "data-focus": `options-${value}-follow`, "aria-label": `${t("guest.label_follow")}: ${t(`guest.${value}`)}`,
        onclick: () => choose(({ mode, chosen: { [value]: _, ...chosen } }) => ({ mode, chosen })),
      }, t("guest.label_follow")),
    ];
  };
  return h(
    "section",
    { class: "options", "aria-label": t("guest.options") },
    option("mode", t("guest.alarm_off"), t("guest.mode_hint"), guest.mode === "always", (on) => choose((now) => ({ ...now, mode: on ? "always" : "on_demand" }))),
    ...label("dns"),
    ...label("dhcp"),
    failure,
  );
}
