import { call, messageOf } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";
import { groupsOf } from "./node-scope.ts";
import { addServerWidget, wantsWidget } from "./server-widget.ts";
import type { Store } from "./store.ts";
import { TOKEN_COMMANDS } from "./token-commands.ts";
import type { Mode, PveNode, SavedNode } from "./types.ts";

interface Probe {
  host: string;
  port: number;
  fingerprint: string;
}

export function addNode(store: Store): void {
  openDialog(t("form.add_title"), (close) => {
    const host = hostInput();
    host.autofocus = true;
    const body = h("div");
    const { form } = taskForm(
      [field(t("form.host"), host, t("form.host_hint"))],
      t("form.continue"),
      async () => {
        const probe = await call<Probe>("POST", "/nodes/probe", { host: host.value });
        body.replaceChildren(details(null, probe, groupsOf(store.nodes ?? []), close, false, wantsWidget(store.dashboard?.widgets)));
        body.querySelector<HTMLInputElement>("input[type=checkbox]")?.focus();
      },
      [cancelButton(close)],
    );
    body.append(form);
    return [body];
  });
}

/** Edits a node. `newCertificate` starts from the check of its changed certificate. */
export function editNode(store: Store, node: PveNode, newCertificate: boolean): void {
  openDialog(t("form.edit_title", { name: node.name }), (close) => {
    const body = h("div");
    body.append(details(node, null, groupsOf(store.nodes ?? []), close, newCertificate));
    return [body];
  });
}

function hostInput(value = ""): HTMLInputElement {
  return h("input", {
    type: "text", autocomplete: "off", autocapitalize: "none", spellcheck: "false",
    required: true, value,
  });
}

/** The web page of Proxmox on that server. */
export function panelAddress({ host, port }: PveNode): string {
  return `https://${host.includes(":") ? `[${host}]` : host}:${port}/`;
}

export function addressOf({ host, port }: { host: string; port: number }): string {
  const name = host.includes(":") ? `[${host}]` : host;
  return port === 8006 ? name : `${name}:${port}`;
}

function details(
  node: PveNode | null,
  found: Probe | null,
  groups: string[],
  close: () => void,
  newCertificate = false,
  /** Whether to offer a widget for the new server. */
  offerWidget = false,
): HTMLElement {
  const text = (value = "", props = {}) =>
    h("input", { type: "text", autocomplete: "off", spellcheck: "false", value, ...props });
  const host = hostInput(addressOf(node ?? found!));
  const name = text(node?.name, { required: true, maxlength: 60 });
  // The list of the browser takes any other text too.
  const group = text(node?.group ?? "", { maxlength: 60, list: "groups" });
  const known = h("datalist", { id: "groups" }, ...groups.map((value) => h("option", { value })));
  const tokenId = text(node?.token_id, {
    required: true, placeholder: "rookery@pve!panel", autocapitalize: "none",
  });
  const secret = h("input", {
    type: "password", autocomplete: "off", required: node === null,
  });
  // Proxmox shows the ID and the secret apart, but scripts often keep "ID=SECRET".
  tokenId.addEventListener("change", () => {
    const [id, value] = tokenId.value.split("=", 2);
    if (!value) return;
    tokenId.value = id!.trim();
    secret.value = value.trim();
  });
  const mac = text(node?.mac ?? "", { placeholder: "02:00:00:00:00:01" });
  const broadcast = text(node?.broadcast ?? "", { placeholder: "192.0.2.255", inputmode: "decimal" });
  const hostsPanel = h("input", { type: "checkbox", checked: node?.hosts_panel });

  const prefix = h("input", { type: "number", min: 1, max: 999, step: 1, required: node !== null, value: node?.api_prefix ?? "" });
  const apiName = text(node?.api_name ?? "", { placeholder: node?.pve_node, autocapitalize: "none" });
  const moved = h("p", { class: "notice", role: "status", hidden: true }, t("form.api_moved"));
  const warn = () => {
    const now = [prefix.value, apiName.value.trim()];
    moved.hidden = node === null || (now[0] === String(node.api_prefix) && now[1] === (node.api_name ?? ""));
  };
  for (const input of [prefix, apiName]) input.addEventListener("input", warn);

  const widget = h("input", { type: "checkbox", checked: true });

  const saved = node ? addressOf(node) : null;
  const certificate = h("div");
  let probe = found;
  const showCertificate = () => {
    if (!probe) return certificate.replaceChildren();
    certificate.replaceChildren(
      h("h3", {}, t("form.certificate")),
      h("p", { class: "mono fingerprint" }, probe.fingerprint),
      h("p", { class: "hint" }, t("form.certificate_hint"), " ", h("code", {}, "pvenode cert info")),
      checkbox(t("form.confirm"), h("input", { type: "checkbox", required: true })),
    );
  };
  showCertificate();
  const readCertificate = async () => {
    probe = await call<Probe>("POST", "/nodes/probe", { host: host.value });
    host.value = addressOf(probe);
    showCertificate();
    certificate.scrollIntoView({ block: "nearest" });
    certificate.querySelector("input")?.focus();
  };
  // What was confirmed for one address says nothing about another.
  host.addEventListener("input", () => {
    probe = null;
    showCertificate();
    // The server refuses to send the saved secret to another address.
    secret.required = host.value.trim() !== saved;
  });

  const mode: Mode = node?.mode ?? "on_demand";
  const modeOption = (value: Mode) =>
    checkbox(
      t(`form.mode_${value}`),
      h("input", { type: "radio", name: "mode", value, checked: mode === value }),
    );

  const { form, fail } = taskForm(
    [
      field(t("form.host"), host, node ? undefined : t("form.host_hint")),
      certificate,
      field(t("form.name"), name),
      field(t("form.group"), group, t("form.group_hint")),
      known,
      h(
        "details",
        { class: "help" },
        h("summary", {}, t("form.token_help")),
        h("p", { class: "hint" }, t("form.token_help_text")),
        h("pre", {}, TOKEN_COMMANDS),
      ),
      field(t("form.token_id"), tokenId),
      field(t("form.token_secret"), secret, node ? t("form.token_keep") : undefined),
      h(
        "fieldset",
        {},
        h("legend", {}, t("form.mode")),
        modeOption("on_demand"),
        modeOption("always"),
      ),
      field(t("form.mac"), mac, t("form.mac_hint")),
      ...(offerWidget ? [checkbox(t("form.widget"), widget)] : []),
      h(
        "details",
        { class: "help", open: Boolean(node?.broadcast || node?.hosts_panel) },
        h("summary", {}, t("form.advanced")),
        field(t("form.broadcast"), broadcast, t("form.broadcast_hint")),
        checkbox(t("form.hosts_panel"), hostsPanel),
        field(t("form.api_prefix"), prefix, t("form.api_prefix_hint")),
        field(t("form.api_name"), apiName, t("form.api_name_hint")),
        moved,
      ),
    ],
    t("form.save"),
    async () => {
      if (!probe && host.value.trim() !== saved) return readCertificate();
      const input = {
        name: name.value,
        host: host.value,
        fingerprint: probe?.fingerprint,
        token_id: tokenId.value,
        token_secret: secret.value || undefined,
        mode: new FormData(form).get("mode"),
        mac: mac.value.trim() || null,
        broadcast: broadcast.value.trim() || null,
        hosts_panel: hostsPanel.checked,
        api_prefix: prefix.value ? Number(prefix.value) : undefined,
        api_name: apiName.value.trim(),
        group: group.value,
      };
      const result = node
        ? await call<SavedNode>("PUT", `/nodes/${node.id}`, input)
        : await call<SavedNode>("POST", "/nodes", input);
      let failure: string | null = null;
      if (offerWidget && widget.checked) {
        // The server is saved by now, so trying the form again would add it twice.
        await addServerWidget(result.node.id).catch((error) => (failure = messageOf(error)));
      }
      if (result.missing_privileges.length === 0 && failure === null) return close();
      form.replaceWith(leftover(result, failure, close));
    },
    [cancelButton(close)],
  );
  if (newCertificate) {
    readCertificate().catch((error: Error) => fail(error.message));
  }
  return form;
}

/** What did not work after the server was saved. */
function leftover({ missing_privileges }: SavedNode, failure: string | null, close: () => void): HTMLElement {
  const missing = missing_privileges.length > 0;
  return h(
    "div",
    {},
    failure !== null && h("p", { class: "alert", role: "alert" }, t("form.widget_failed", { message: failure })),
    missing && h("h3", {}, t("form.missing_title")),
    missing && h("p", {}, t("form.missing_text")),
    missing && h("ul", {}, ...missing_privileges.map((item) => h("li", {}, t("form.missing_item", { ...item })))),
    h("div", { class: "buttons" }, cancelButton(close, t("app.close"))),
  );
}
