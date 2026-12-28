import { call, messageOf } from "./api.ts";
import { deleteCard } from "./delete-dialog.ts";
import { checkbox, h } from "./dom.ts";
import { restoreFocus } from "./form.ts";
import { guestActions, guestKey, jobOfAbsent, lastJob } from "./guest-actions.ts";
import { configSection } from "./guest-form.ts";
import { tasksSection } from "./guest-tasks.ts";
import { describeGuest, type Row } from "./guest-state.ts";
import { copier, networkList, sayOnList } from "./guests-page.ts";
import { bytes, duration, language, percent, t } from "./i18n.ts";
import { privilegeHint } from "./privilege.ts";
import { linksCard } from "./links-card.ts";
import type { Page } from "./shell.ts";
import { snapshotsSection } from "./snapshots.ts";
import { apiId } from "./token-rules.ts";
import type { Store } from "./store.ts";
import type { GuestView, Label, Mode } from "./types.ts";

interface Choices {
  mode: Mode;
  labels: Label[];
}

/** Everything about one VM or container. */
export function guestPage(store: Store, node: number, vmid: number): Page {
  const path = `/nodes/${node}/guests/${vmid}`;
  const said = h("p", { class: "spoken", role: "status" });
  const copy = copier(said);
  const head = h("div", {});
  const sections = h("div", { class: "sections" });
  const element = h("main", {}, h("a", { class: "back", href: "#/guests" }, t("guest.back")), head, said, sections);
  const failure = h("p", { class: "alert", role: "alert", hidden: true });

  // Choices that are not saved yet. A second quick one builds on the first, and they are sent in order.
  let wanted: Choices | null = null;
  let saving = Promise.resolve();
  const choose = (change: (now: Choices) => Choices) => {
    const guest = store.guests.get(node)?.guests.find(({ status }) => status.vmid === vmid);
    const now = wanted ?? guest;
    if (!now) return;
    const mine = change({ mode: now.mode, labels: now.labels });
    wanted = mine;
    failure.hidden = true;
    saving = saving.then(async () => {
      try {
        const saved = await call<GuestView>("PUT", path, mine);
        // The same news comes with the events, but maybe later than this.
        const guest = store.guests.get(node)?.guests.find(({ status }) => status.vmid === vmid);
        if (guest) Object.assign(guest, { mode: saved.mode, labels: saved.labels, state: saved.state });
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
  const config = configSection(store, path);
  const tasks = tasksSection(store, node, vmid);
  const parts: [string, (row: Row) => HTMLElement | null][] = [
    ["facts", (row) => factsCard(row, store)],
    ["links", (row) => (row.guest.status.template ? null : linksCard(row, store, path))],
    ["network", (row) => networkCard(row, copy)],
    ["delete", (row) => deleteCard(row, store, path, `${guestKey(node, vmid)}-delete`)],
    ["options", (row) => (row.guest.status.template ? null : optionsCard(wanted ?? row.guest, choose, failure))],
  ];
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
      const gone = store.nodes !== null && (!view || (guests !== undefined && guests.at !== null));
      const job = jobOfAbsent(store, node, vmid);
      put(head, draw("head", job));
      put(sections, gone && !job ? draw("gone", h("div", { class: "empty" }, h("p", {}, t("guest.gone")))) : []);
      return;
    }
    const focused = document.activeElement?.getAttribute("data-focus");
    const row = { node: view, guest };
    put(head, draw("head", heading(row)));
    snapshots.show(row);
    config.show(row);
    tasks.show(row);
    if (seen === null) {
      const last = lastJob(store, node, vmid);
      before = last?.outcome === "ok" ? last.id : undefined;
    }
    seen = guest.status.name;
    const [facts, links, network, remove, ...others] = parts.map(([name, build]) => draw(name, build(row)));
    put(sections, [...facts!, ...links!, ...(guest.status.template ? [] : [snapshots.element]), ...network!, ...others.flat(), config.element, tasks.element, ...remove!]);
    if (focused) restoreFocus(focused, element);
  };
  show();
  const stop = store.onChange(show);
  // It also reads the addresses again. The answer comes to the store by itself.
  call("GET", path).catch(() => {});
  return { element, close: stop };
}

function heading({ guest }: Row): HTMLElement {
  const { label, tone } = describeGuest(guest);
  return h(
    "div",
    { class: "title" },
    h("h1", {}, guest.status.name),
    h("span", { class: `state ${tone}` }, t(label)),
  );
}

function factsCard(row: Row, store: Store): HTMLElement {
  const { node, guest } = row;
  const { status } = guest;
  const cores = new Intl.NumberFormat(language, { maximumFractionDigits: 2 }).format(status.cores);
  const live = guest.state === "running";
  const facts: [string, string | null][] = [
    [t("guest.id"), String(status.vmid)],
    [t("guest.api_id"), String(apiId(node.node, status.vmid) ?? t("guest.api_none"))],
    [t("guests.kind"), t(`power.${status.kind}`)],
    [t("widget.scope"), node.node.name],
    [t("guest.uptime"), live ? duration(status.uptime) : null],
    [t("server.cpu"), live ? t("guest.cpu_value", { value: percent(status.cpu), cores: t(status.cores === 1 ? "metric.cores.one" : "metric.cores.other", { count: cores }) }) : null],
    [t("server.memory"), live ? t("disk.used", { used: bytes(status.memory_used), total: bytes(status.memory_total) }) : bytes(status.memory_total)],
    [t("guest.lock"), status.lock],
    [t("guests.tags"), status.tags.join(", ") || null],
  ];
  const key = guestKey(node.node.id, status.vmid);
  return h(
    "section",
    { class: "card", "aria-label": t("guest.facts"), "data-focus": `${key}-card`, tabindex: -1 },
    h(
      "dl",
      { class: "values-list" },
      ...facts.filter(([, value]) => value !== null).map(([name, value]) => h("div", {}, h("dt", {}, name), h("dd", {}, value))),
    ),
    guestActions(row, store, { compact: false }),
    privilegeHint(node, ["VM.PowerMgmt", "VM.Console", ...(guest.address_problem === "missing_privilege" ? ["VM.GuestAgent.Audit"] : [])]),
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

function optionsCard(guest: Choices, choose: (change: (now: Choices) => Choices) => void, failure: HTMLElement): HTMLElement {
  const mode = (value: Mode) =>
    checkbox(
      t(`guest.mode_${value}`),
      h("input", {
        type: "radio", name: "guest-mode", value, checked: guest.mode === value, "data-focus": `options-${value}`,
        onchange: () => choose((now) => ({ ...now, mode: value })),
      }),
    );
  const label = (value: Label) =>
    checkbox(
      t(`guest.${value}`),
      h("input", {
        type: "checkbox", checked: guest.labels.includes(value), "data-focus": `options-${value}`,
        onchange: (event) => {
          const { checked } = event.target as HTMLInputElement;
          choose(({ mode, labels }) => {
            const others = labels.filter((one) => one !== value);
            return { mode, labels: checked ? [...others, value] : others };
          });
        },
      }),
    );
  return h(
    "section",
    { class: "card", "aria-label": t("guest.options") },
    h("h2", {}, t("guest.options")),
    h("fieldset", {}, h("legend", {}, t("guest.mode")), mode("always"), mode("on_demand"), h("p", { class: "hint" }, t("guest.mode_hint"))),
    h("fieldset", {}, h("legend", {}, t("guest.labels")), label("dns"), label("dhcp"), h("p", { class: "hint" }, t("guest.labels_hint"))),
    failure,
  );
}
