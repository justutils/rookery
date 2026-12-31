import { ApiError, call, messageOf } from "./api.ts";
import { fieldOf, fileName, filled } from "./create-rules.ts";
import { offerTrust } from "./authority-section.ts";
import { deviceFields } from "./devices-section.ts";
import { checkbox, choice, field, h, icon } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { AUTO, addressFields, bridgeField, type Control, DHCP, diskFields, FIXED, NONE, numberInput, storageChoice, tick } from "./hardware-fields.ts";
import { guestAddress } from "./guest-actions.ts";
import { ICONS } from "./icons.ts";
import { bytes, type Key, t } from "./i18n.ts";
import { askRoot, type Proof } from "./password-dialog.ts";
import { privilegeHint } from "./privilege.ts";
import type { Page } from "./shell.ts";
import type { Store } from "./store.ts";
import type { Authority, CreateOptions, Job, NewGuest, NodeView, OfficialTemplate, Storage, VmTemplate } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

type Kind = NewGuest["type"];

const NEEDS: Record<Kind, string[]> = {
  container: ["VM.Allocate", "Datastore.AllocateSpace", "SDN.Use", "VM.Config.Disk", "VM.Config.CPU", "VM.Config.Memory", "VM.Config.Network", "VM.Config.Options"],
  vm: ["VM.Allocate", "Datastore.AllocateSpace", "SDN.Use", "VM.Config.Disk", "VM.Config.CPU", "VM.Config.Memory", "VM.Config.Network", "VM.Config.Options", "VM.Config.HWType"],
  clone: ["VM.Allocate", "VM.Clone", "Datastore.AllocateSpace", "SDN.Use", "VM.Config.Disk", "VM.Config.CPU", "VM.Config.Memory", "VM.Config.Options", "VM.Config.Cloudinit"],
};

/** One kind of guest: its fields, and what they say. */
interface Form {
  /** Beside the ID and the name. */
  identity: HTMLElement[];
  /** The other groups, with their titles. */
  groups: [Key, HTMLElement[]][];
  advanced: HTMLElement[];
  /** Beside the button. */
  last: HTMLElement[];
  /** What is worth reading again before it is created. */
  summary: () => [Key, string][];
  /** Where an error of the server leads. */
  controls: Record<string, Control>;
  values: () => Record<string, unknown>;
  /** What needs the password of root@pam, in words. */
  special?: () => string[];
  /** Whether its page then shows how to trust the authority. */
  trusts?: () => boolean;
}

/** Creates a VM or a container on one of the servers that are on. */
export function createPage(store: Store, query: string): Page {
  const asked = new URLSearchParams(query);
  const server = choice([], "");
  const serverField = field(t("create.server"), server);
  const nobody = h("div", { class: "empty", hidden: true }, h("p", {}, t("create.no_server")));
  const note = h("p", { class: "hint", role: "status" });
  const lacking = h("div", {});
  const body = h("div", {});
  let kind: Kind = "container";
  const kinds = h(
    "fieldset",
    { class: "kinds" },
    h("legend", {}, t("create.kind")),
    ...(["container", "vm", "clone"] as const).map((one) =>
      h(
        "label",
        {},
        h("input", { type: "radio", name: "kind", value: one, checked: one === kind, onchange: () => {
          kind = one;
          build();
        } }),
        icon(ICONS[one === "clone" ? "copy" : one]),
        h("span", {}, t(`create.kind_${one}`), h("small", {}, t(`create.kind_${one}_hint`))),
      ),
    ),
  );
  const card = h("section", { class: "create", "aria-label": t("create.title") }, kinds, serverField, note, lacking, body);
  const element = h("main", {}, h("a", { class: "back", href: "#/guests" }, icon(ICONS.back), t("guest.back")), h("div", { class: "title" }, h("h1", {}, t("create.title"))), nobody, card);

  let closed = false;
  let options: CreateOptions | null = null;
  let read = "";
  // What several kinds share stays when the kind changes.
  const id = h("input", { type: "number", min: 100, step: 1, required: true });
  const name = h("input", { autocomplete: "off", autocapitalize: "none", spellcheck: "false", required: true, maxlength: 63 });

  const view = (): NodeView | undefined => store.nodes?.find(({ node }) => String(node.id) === server.value);

  const build = () => {
    const node = view();
    if (!options || !node) return;
    const own: Record<Kind, () => Form> = {
      container: () => containerForm(options!, node, () => load(true), () => closed),
      vm: () => vmForm(options!, node),
      clone: () => cloneForm(options!),
    };
    const made = own[kind]();
    const controls: Record<string, Control> = { id, name, ...made.controls };
    const chosen = kind;
    const group = (title: Key, content: HTMLElement[]) => h("fieldset", { class: "group" }, h("legend", {}, t(title)), ...content);
    const facts = h("dl", { class: "pairs" });
    const { form } = taskForm(
      [
        h(
          "div",
          { class: "groups-of-fields" },
          group("create.identity", [h("div", { class: "fields" }, field(t("create.id"), id), field(t("create.name"), name)), ...made.identity]),
          ...made.groups.map(([title, content]) => group(title, content)),
          ...(made.advanced.length > 0 ? [h("details", { class: "help" }, h("summary", {}, t("create.advanced")), ...made.advanced)] : []),
        ),
      ],
      t("create.submit"),
      async () => {
        try {
          const wanted = filled({ type: chosen, vmid: id.valueAsNumber, name: name.value.trim(), ...made.values() });
          const send = async (proof?: Proof) => {
            const job = await call<Job>("POST", `/nodes/${node.node.id}/guests`, proof ? { ...wanted, proof } : wanted);
            const trusts = made.trusts?.() ?? false;
            if (trusts) offerTrust(job.node_id, job.vmid);
            if (!closed) location.hash = guestAddress(job.node_id, job.vmid) + (trusts ? "?tab=config" : "");
          };
          try {
            // Without the password first: the server says what else is wrong before it asks for it.
            await send();
          } catch (error) {
            if (!(error instanceof ApiError) || error.code !== "root_password_needed") throw error;
            askRoot(
              t("root.title", { name: name.value.trim() }),
              made.special?.() ?? [],
              node.node.name,
              { risk: t("root.risk"), submit: t("root.submit") },
              send,
            );
          }
        } catch (error) {
          const control = error instanceof ApiError ? controls[fieldOf(error.code) ?? ""] : undefined;
          control?.closest("details")?.setAttribute("open", "");
          control?.focus();
          throw error;
        }
      },
    );
    const summarize = () => {
      const lines: [string, string][] = [[t("create.server"), node.node.name], [t("create.name"), name.value.trim()], ...made.summary().map(([key, text]): [string, string] => [t(key), text])];
      facts.replaceChildren(...lines.filter(([, text]) => text !== "").flatMap(([label, text]) => [h("dt", {}, label), h("dd", {}, text)]));
    };
    form.addEventListener("input", summarize);
    form.addEventListener("change", summarize);
    summarize();
    form.classList.add("make");
    // The errors and the button come after the fields. Here they are beside them.
    const ending = [...form.children].slice(1);
    form.append(h("aside", { class: "card summary-of", "aria-label": t("create.summary") }, h("h2", {}, t("create.summary")), facts, ...made.last, ...ending));
    lacking.replaceChildren(...[privilegeHint(node, NEEDS[kind])].filter((one) => one !== null));
    body.replaceChildren(form);
  };

  /** Asks the server what it has. `again` keeps what someone typed, and gives the new answer. */
  const load = async (again = false): Promise<CreateOptions | null> => {
    const wanted = server.value;
    read = wanted;
    if (!again) {
      options = null;
      body.replaceChildren();
      lacking.replaceChildren();
      note.textContent = t("create.loading");
    }
    try {
      const found = await call<CreateOptions>("GET", `/nodes/${wanted}/create-options`);
      if (read !== wanted || closed) return null;
      options = found;
      note.textContent = found.problems.length > 0 ? t("create.problem", { text: found.problems.join(" ") }) : "";
      if (!again) {
        id.value = String(found.free_id ?? "");
        build();
      }
      return found;
    } catch (error) {
      if (read === wanted && !closed) note.textContent = messageOf(error);
      return null;
    }
  };
  server.addEventListener("change", () => void load());

  let listed = "";
  const show = () => {
    if (store.nodes === null) return;
    const on = store.nodes.filter(isOn);
    // The chosen one stays while it is off for a moment. What was typed is for it.
    const shown = store.nodes.filter((node) => on.includes(node) || String(node.node.id) === read);
    nobody.hidden = shown.length > 0;
    card.hidden = shown.length === 0;
    const items = shown.map(({ node }): [string, string] => [String(node.id), node.name]);
    if (JSON.stringify(items) === listed) return;
    listed = JSON.stringify(items);
    const selected = items.some(([value]) => value === read) ? read : (asked.get("node") ?? "");
    server.replaceChildren(...choice(items, selected).children);
    if (server.value !== read && items.length > 0) void load();
  };
  show();
  const stop = store.onChange(show);
  return {
    element,
    close: () => {
      closed = true;
      stop();
    },
  };
}

const textOf = (control: HTMLSelectElement) => control.selectedOptions[0]?.text ?? "";

function sizes(cores: HTMLInputElement, memory: HTMLInputElement, disk: HTMLInputElement | null): [Key, string][] {
  return [["config.cores", cores.value], ["config.memory", memory.value], ...(disk ? [["create.disk", disk.value] as [Key, string]] : [])];
}

function keysField() {
  const keys = h("textarea", { rows: 3, autocomplete: "off", autocapitalize: "none", spellcheck: "false" });
  return { keys, element: field(t("create.keys"), keys, t("create.keys_hint")) };
}

function containerForm(options: CreateOptions, node: NodeView, again: () => Promise<CreateOptions | null>, closed: () => boolean): Form {
  const template = choice([], "");
  template.required = true;
  const templateNote = h("p", { class: "hint", role: "status" });
  const fill = (found: CreateOptions, selected: string) => {
    const items = found.templates.map(({ id }): [string, string] => [id, fileName(id)]);
    template.replaceChildren(...choice(items, selected).children);
    if (items.length === 0) templateNote.textContent = t("create.no_template");
  };
  fill(options, "");
  const follow = async (upid: string, storage: string, file: string) => {
    templateNote.textContent = t("create.downloading", { name: file });
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 1000));
      if (closed()) return;
      try {
        const path = `/nodes/${node.node.id}/task-state?upid=${encodeURIComponent(upid)}`;
        const { outcome, message } = await call<{ outcome: string; message: string }>("GET", path);
        if (outcome === "running") continue;
        if (outcome === "failed") {
          templateNote.textContent = t("create.download_failed", { name: file, message });
          return;
        }
      } catch (error) {
        templateNote.textContent = messageOf(error);
        return;
      }
      const found = await again();
      if (!found) return;
      templateNote.textContent = t("create.downloaded", { name: file });
      fill(found, `${storage}:vztmpl/${file}`);
      return;
    }
  };
  const download = h(
    "button",
    { type: "button", onclick: () => openDownload(node, options.template_storages, (...task) => void follow(...task)) },
    t("create.download"),
  );
  const templateField = field(t("create.template"), template);
  templateField.append(templateNote, h("div", { class: "actions" }, download));

  const password = h("input", { type: "password", autocomplete: "new-password" });
  const repeat = h("input", { type: "password", autocomplete: "new-password" });
  const check = () => repeat.setCustomValidity(repeat.value === password.value ? "" : t("setup.mismatch"));
  password.addEventListener("input", check);
  repeat.addEventListener("input", check);
  const { keys, element: keysElement } = keysField();
  const { storage, disk, element: disks } = diskFields(options.containers, 8);
  const cores = numberInput(1, 1, false);
  const memory = numberInput(512, 16);
  const swap = numberInput(512, 0);
  const { bridge, element: bridgeElement } = bridgeField(options, node);
  const vlan = h("input", { type: "number", min: 1, max: 4094, step: 1 });
  const v4 = addressFields("v4", [DHCP(), FIXED(), NONE()], "dhcp");
  const v6 = addressFields("v6", [NONE(), DHCP(), AUTO(), FIXED()], "none");
  const [boot, start, nesting, privileged] = [tick(false), tick(true), tick(true), tick(false)];
  const hardware = deviceFields({ devices: [], features: [] });
  const trust = tick(false);
  const trustField = h("div", { hidden: true });
  call<Authority | null>("GET", "/settings/authority").then((found) => {
    if (!found) return;
    trustField.append(checkbox(t("authority.trust", { name: found.name }), trust), h("p", { class: "hint" }, t("authority.trust_hint")));
    trustField.hidden = false;
  }, () => {});
  return {
    identity: [templateField],
    groups: [
      ["create.access", [
        h("div", { class: "fields" }, field(t("create.password"), password, t("create.password_hint")), field(t("setup.repeat"), repeat)),
        keysElement,
      ]],
      ["create.resources", [
        disks,
        h("div", { class: "fields" }, field(t("config.cores"), cores, t("config.cores_all")), field(t("config.memory"), memory)),
      ]],
      ["create.net", [bridgeElement, v4.element]],
    ],
    advanced: [
      h("div", { class: "fields" }, field(t("config.swap"), swap), field(t("create.vlan"), vlan)),
      v6.element,
      checkbox(t("create.nesting"), nesting),
      h("p", { class: "hint" }, t("create.root_only")),
      checkbox(t("create.privileged"), privileged),
      ...hardware.elements,
    ],
    last: [checkbox(t("config.boot"), boot), checkbox(t("create.start_container"), start), trustField],
    summary: () => [["create.template", textOf(template)], ...sizes(cores, memory, disk), ["create.net", bridge.value]],
    controls: {
      template, password, keys, no_way_in: password, storage, disk, cores, memory, bridge, vlan,
      address: v4.address, gateway: v4.gateway, address6: v6.address, gateway6: v6.gateway, device: hardware.devices, features: privileged,
    },
    values: () => ({
      template: template.value, password: password.value, ssh_keys: keys.value, storage: storage.value,
      disk_gib: disk.valueAsNumber, cores: cores.valueAsNumber, memory: memory.valueAsNumber, swap: swap.valueAsNumber,
      net: filled({ bridge: bridge.value, vlan: vlan.valueAsNumber, v4: v4.value(), v6: v6.value() }),
      start_at_boot: boot.checked, start: start.checked, nesting: nesting.checked,
      privileged: privileged.checked, ...hardware.value(),
    }),
    trusts: () => trust.checked,
    special: () => {
      const { devices, features } = hardware.value();
      const lines = [...devices.map((path) => t("root.device", { path })), ...features.map((one) => t(`devices.${one}`))];
      return privileged.checked ? [t("root.privileged"), ...lines] : lines;
    },
  };
}

function openDownload(node: NodeView, storages: Storage[], started: (upid: string, storage: string, name: string) => void): void {
  openDialog(t("create.download"), (close) => {
    const hint = privilegeHint(node, "Datastore.AllocateTemplate");
    const text = h("p", { role: "status" }, t("app.working"));
    const body = h("div", {}, text, h("div", { class: "buttons" }, cancelButton(close)));
    const path = `/nodes/${node.node.id}/official-templates`;
    const build = (all: OfficialTemplate[]) => {
      if (all.length === 0 || storages.length === 0) {
        text.textContent = t(storages.length === 0 ? "create.download_nowhere" : "create.download_none");
        return;
      }
      const sections = [...new Set(all.map(({ section }) => section))].sort((a, b) => Number(b === "system") - Number(a === "system") || a.localeCompare(b));
      const template = h(
        "select",
        { required: true },
        ...sections.map((section) =>
          h(
            "optgroup",
            { label: section === "system" ? t("create.section_system") : section },
            ...all.filter((one) => one.section === section).map((one) => h("option", { value: one.name }, one.headline || one.name)),
          ),
        ),
      );
      const storage = storageChoice(storages);
      const { form } = taskForm(
        [h("p", {}, t("create.download_hint")), field(t("create.template"), template), field(t("create.download_to"), storage)],
        t("create.download_start"),
        async () => {
          const wanted = { storage: storage.value, name: template.value };
          const { upid } = await call<{ upid: string }>("POST", path, wanted);
          started(upid, wanted.storage, wanted.name);
          close();
        },
        [cancelButton(close)],
      );
      body.replaceChildren(form);
      template.focus();
    };
    call<OfficialTemplate[]>("GET", path).then(build, (error) => {
      text.textContent = messageOf(error);
    });
    return [...(hint ? [hint] : []), body];
  });
}

function vmForm(options: CreateOptions, node: NodeView): Form {
  const images = options.images.map(({ id }): [string, string] => [id, fileName(id)]);
  const iso = choice([...images, ["", t("create.no_iso")]], images[0]?.[0] ?? "");
  const os = choice([["linux", t("create.os_linux")], ["other", t("create.os_other")]], "linux");
  const { storage, disk, element: disks } = diskFields(options.vms, 32);
  const cores = numberInput(2, 1);
  const memory = numberInput(2048, 16);
  const { bridge, element: bridgeElement } = bridgeField(options, node);
  const vlan = h("input", { type: "number", min: 1, max: 4094, step: 1 });
  const [boot, start, uefi] = [tick(false), tick(true), tick(false)];
  return {
    identity: [
      h("div", { class: "fields" }, field(t("create.iso"), iso, images.length === 0 ? t("create.iso_hint") : undefined), field(t("create.os"), os)),
    ],
    groups: [
      ["create.resources", [disks, h("div", { class: "fields" }, field(t("config.cores"), cores), field(t("config.memory"), memory))]],
      ["create.net", [bridgeElement]],
    ],
    advanced: [field(t("create.vlan"), vlan), checkbox(t("create.uefi"), uefi)],
    last: [checkbox(t("config.boot"), boot), checkbox(t("create.start"), start)],
    summary: () => [["create.iso", textOf(iso)], ...sizes(cores, memory, disk), ["create.net", bridge.value]],
    controls: { template: iso, storage, disk, cores, memory, bridge, vlan },
    values: () => ({
      iso: iso.value || null, os: os.value, storage: storage.value, disk_gib: disk.valueAsNumber,
      cores: cores.valueAsNumber, memory: memory.valueAsNumber, bridge: bridge.value, vlan: vlan.valueAsNumber,
      uefi: uefi.checked, start_at_boot: boot.checked, start: start.checked,
    }),
  };
}

function cloneForm(options: CreateOptions): Form {
  const template = choice(options.vm_templates.map((one) => [String(one.vmid), `${one.name}, ${one.vmid}`]), "");
  template.required = true;
  const chosen = (): VmTemplate | undefined => options.vm_templates.find(({ vmid }) => String(vmid) === template.value);
  const full = options.vms.map((one): [string, string] => [
    one.name, t("create.copy_full", { name: one.name, free: bytes(Math.max(0, one.total - one.used)) }),
  ]);
  const copy = choice([["", t("create.copy_linked")], ...full], "");
  const cores = numberInput(null, 1, false);
  const memory = numberInput(null, 16, false);
  const grow = numberInput(null, 1, false);
  const growField = field(t("create.grow"), grow, " ");
  const user = h("input", { autocomplete: "off", autocapitalize: "none", spellcheck: "false" });
  const { keys, element: keysElement } = keysField();
  const same: [string, string] = ["none", t("create.address_template")];
  const v4 = addressFields("v4", [same, DHCP(), FIXED()], "none");
  const v6 = addressFields("v6", [same, DHCP(), AUTO(), FIXED()], "none");
  const cloud = h("div", { class: "cloud" }, field(t("create.user"), user, t("create.as_template")), keysElement, v4.element, v6.element);
  const [boot, start] = [tick(false), tick(true)];
  const show = () => {
    const now = chosen();
    cloud.hidden = !now?.cloud_init;
    // Without its only part, the group says nothing.
    cloud.closest("fieldset")?.toggleAttribute("hidden", cloud.hidden);
    growField.hidden = !now?.disk;
    growField.querySelector(".hint")!.textContent = t("create.grow_hint", { size: now?.disk?.size ?? "" });
    // What is hidden must not stop the form.
    for (const control of cloud.querySelectorAll<Control>("input, select, textarea")) control.disabled = cloud.hidden;
  };
  template.addEventListener("change", show);
  show();
  return {
    identity: [
      h(
        "div",
        { class: "fields" },
        field(t("create.template"), template, options.vm_templates.length === 0 ? t("create.no_vm_template") : undefined),
        field(t("create.copy"), copy),
      ),
    ],
    groups: [
      ["create.resources", [
        h(
          "div",
          { class: "fields" },
          field(t("config.cores"), cores, t("create.as_template")),
          field(t("config.memory"), memory, t("create.as_template")),
          growField,
        ),
      ]],
      ["create.access", [cloud]],
    ],
    advanced: [],
    last: [checkbox(t("config.boot"), boot), checkbox(t("create.start"), start)],
    summary: () => [["create.template", textOf(template)], ["create.copy", textOf(copy)], ...sizes(cores, memory, null)],
    controls: {
      template, storage: copy, disk: grow, cores, memory, user, keys, address: v4.address, gateway: v4.gateway,
      address6: v6.address, gateway6: v6.gateway,
    },
    values: () => {
      const now = chosen();
      return {
        template: Number(template.value), full: copy.value || null, cores: cores.valueAsNumber, memory: memory.valueAsNumber,
        grow: now?.disk && grow.value !== "" ? { disk: now.disk.name, gib: grow.valueAsNumber } : null,
        cloud: now?.cloud_init ? { user: user.value.trim(), ssh_keys: keys.value, v4: v4.value(), v6: v6.value() } : null,
        start_at_boot: boot.checked, start: start.checked,
      };
    },
  };
}
