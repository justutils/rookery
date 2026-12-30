import { ApiError, call, messageOf } from "./api.ts";
import { trustPart } from "./authority-section.ts";
import { deviceList } from "./devices-section.ts";
import { diskList } from "./disks-section.ts";
import { checkbox, field, h } from "./dom.ts";
import { taskForm } from "./form.ts";
import { lastJob } from "./guest-actions.ts";
import type { Row } from "./guest-state.ts";
import { t } from "./i18n.ts";
import { cardList } from "./networks-section.ts";
import { lacks } from "./privilege.ts";
import { drawer, type Section } from "./section.ts";
import type { Store } from "./store.ts";
import type { Authority, Configuration, GuestSettings } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

/** The configuration of a guest. What someone is typing is never replaced. */
export function configSection(store: Store, path: string): Section {
  const note = h("p", { class: "hint", role: "status" });
  const body = h("div", {});
  const hardware = h("div", { class: "hardware-parts" });
  const drawHardware = drawer(hardware);
  const element = h("section", { class: "config", "aria-label": t("config.title") }, note, h("div", { class: "halves" }, body, hardware));
  let editor: Editor | null = null;
  let read = "";
  let present: Row | null = null;
  let known: Configuration | null = null;
  let authority: Authority | null = null;

  /** Disks and cards have no fields here, so they always follow the server. */
  const showHardware = (row: Row) => {
    if (!known) return;
    const job = lastJob(store, row.node.node.id, row.guest.status.vmid);
    const busy = job !== undefined && job.step !== "done";
    drawHardware(diskList(row, known, path, busy), cardList(row, known, path, busy, accept), deviceList(row, known, path, busy, accept),
      authority && known.hardware && !row.guest.status.template && trustPart(row.node.node.id, row.guest.status.vmid, known.system, authority));
  };
  const accept = (found: Configuration) => {
    known = found;
    if (present) showHardware(present);
    if (present && !editor?.isTouched()) show(found, present);
  };

  const show = (configuration: Configuration, row: Row) => {
    editor = buildEditor(configuration, row, path, (saved) => {
      known = saved;
      showHardware(present ?? row);
      show(saved, present ?? row);
    }, () => void load(read, true));
    body.replaceChildren(editor.element);
    editor.allow(row);
  };
  const load = async (reason: string, discard = false) => {
    read = reason;
    try {
      const found = await call<Configuration>("GET", `${path}/config`);
      if (read !== reason || !present) return;
      note.textContent = "";
      accept(found);
      if (discard) show(found, present);
    } catch (error) {
      if (read === reason) note.textContent = messageOf(error);
    }
    if (present) editor?.allow(present);
  };

  // Without it the rest of the page is the same.
  call<Authority | null>("GET", "/settings/authority").then((found) => {
    authority = found;
    if (present) showHardware(present);
  }, () => {});

  return {
    element,
    show: (row) => {
      present = row;
      const on = isOn(row.node);
      const job = lastJob(store, row.node.node.id, row.guest.status.vmid);
      const reason = `${on} ${row.guest.status.running} ${job?.id} ${job?.step === "done"}`;
      if (!on) {
        read = "";
        note.textContent = t("guest.node_off");
      } else if (reason !== read) {
        if (!editor) note.textContent = t("config.loading");
        void load(reason);
      }
      editor?.allow(row);
      showHardware(row);
    },
  };
}

interface Editor {
  element: HTMLElement;
  isTouched: () => boolean;
  /** Opens and closes the fields, by the state of the server and the privileges. */
  allow: (row: Row) => void;
}

function buildEditor(
  { digest, settings, pending, sockets }: Configuration,
  { guest }: Row,
  path: string,
  saved: (configuration: Configuration) => void,
  reload: () => void,
): Editor {
  const container = guest.status.kind === "container";
  const text = (value: string, props = {}) => h("input", { autocomplete: "off", value, ...props });
  const number = (value: number | null, min: number, props = {}) => h("input", { type: "number", min, step: 1, value, ...props });
  const name = text(settings.name, { required: true, autocapitalize: "none", spellcheck: "false" });
  const cores = number(settings.cores, 1, { required: !container });
  const memory = number(settings.memory, 16, { required: true });
  const swap = number(settings.swap, 0, { required: true });
  const boot = h("input", { type: "checkbox", checked: settings.start_at_boot });
  const tags = text(settings.tags.join(", "), { autocapitalize: "none", spellcheck: "false" });
  const notes = h("textarea", { rows: 4 }, settings.notes);

  const values = (): GuestSettings => ({
    name: name.value.trim(),
    cores: cores.value === "" ? null : cores.valueAsNumber,
    memory: memory.valueAsNumber,
    swap: container ? swap.valueAsNumber : null,
    start_at_boot: boot.checked,
    notes: notes.value,
    tags: tags.value.split(/[\s,;]+/).filter((tag) => tag !== ""),
  });
  // The browser changes the ends of the lines, so the start is what the fields say.
  const start = JSON.stringify(values());

  const reverts: [HTMLButtonElement, HTMLInputElement | HTMLTextAreaElement][] = [];
  const isTouched = () => JSON.stringify(values()) !== start;
  const allowReverts = () => {
    for (const [revert, control] of reverts) {
      revert.disabled = control.disabled || isTouched();
      revert.title = isTouched() ? t("config.cancel_first") : "";
    }
  };
  const revertButton = (label: string, name: string, control: HTMLInputElement | HTMLTextAreaElement) => {
    const revert = h("button", { type: "button", class: "revert", "aria-label": `${t("config.cancel")}: ${label}` }, t("config.cancel"));
    revert.addEventListener("click", async () => {
      fail(null);
      revert.disabled = true;
      try {
        saved(await call<Configuration>("POST", `${path}/config/revert`, { digest, field: name }));
      } catch (error) {
        again.hidden = !(error instanceof ApiError && error.code === "config_changed");
        fail(messageOf(error));
        allowReverts();
      }
    });
    reverts.push([revert, control]);
    return revert;
  };
  const labelled = (label: string, control: HTMLInputElement | HTMLTextAreaElement, name: string, options: string[], hint?: string) => {
    const element = field(label, control, hint);
    if (options.some((option) => pending.includes(option))) {
      element.querySelector("label")!.append(h("span", { class: "waits" }, t("config.after_restart")));
      element.append(revertButton(label, name, control));
    }
    return element;
  };
  const coresHint = () => {
    if (container) return t("config.cores_all");
    const count = cores.valueAsNumber || 0;
    return sockets !== null && sockets > 1 ? t("config.sockets", { sockets, cores: count, total: sockets * count }) : undefined;
  };
  const coresField = labelled(t("config.cores"), cores, "cores", ["cores", "sockets"], coresHint());
  cores.addEventListener("input", () => {
    const hint = coresField.querySelector(".hint");
    if (hint) hint.textContent = coresHint() ?? "";
  });

  const again = h("button", { type: "button", hidden: true, onclick: reload }, t("config.reload"));
  const { form, button, fail } = taskForm(
    [
      h(
        "div",
        { class: "fields" },
        labelled(t("config.name"), name, "name", ["name", "hostname"]),
        coresField,
        labelled(t("config.memory"), memory, "memory", ["memory"]),
        ...(container ? [labelled(t("config.swap"), swap, "swap", ["swap"])] : []),
        labelled(t("config.tags"), tags, "tags", ["tags"], t("config.tags_hint")),
      ),
      checkbox(t("config.boot"), boot),
      labelled(t("config.notes"), notes, "notes", ["description"]),
    ],
    t("config.save"),
    async () => {
      again.hidden = true;
      try {
        // Without the notes changed by the browser, they are not a change.
        const now = values();
        if (now.notes === JSON.parse(start).notes) now.notes = settings.notes;
        const answer = await call<Configuration>("PUT", `${path}/config`, { digest, settings: now });
        saved(answer);
      } catch (error) {
        again.hidden = !(error instanceof ApiError && error.code === "config_changed");
        throw error;
      }
    },
    [again],
  );
  form.addEventListener("input", allowReverts);
  const lacking = h("p", { class: "hint", hidden: true });
  const needs: [HTMLInputElement | HTMLTextAreaElement, string][] = [
    [name, container ? "VM.Config.Network" : "VM.Config.Options"],
    [cores, "VM.Config.CPU"],
    [memory, "VM.Config.Memory"],
    [swap, "VM.Config.Memory"],
    [boot, "VM.Config.Options"],
    [tags, "VM.Config.Options"],
    [notes, "VM.Config.Options"],
  ];
  const element = h(
    "div",
    {},
    form,
    lacking,
  );
  return {
    element,
    isTouched,
    allow: ({ node }) => {
      const on = isOn(node);
      for (const [control, privilege] of needs) control.disabled = !on || lacks(node, privilege);
      allowReverts();
      if (button.textContent === t("config.save")) button.disabled = !on || needs.every(([, privilege]) => lacks(node, privilege));
      const names = [...new Set(needs.map(([, privilege]) => privilege))].filter((privilege) => lacks(node, privilege));
      lacking.hidden = names.length === 0;
      lacking.textContent = t("action.lacks", { names: names.join(", ") });
    },
  };
}
