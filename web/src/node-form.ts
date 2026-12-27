import { call } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";
import type { Mode, PveNode, SavedNode } from "./types.ts";

interface Probe {
  host: string;
  port: number;
  fingerprint: string;
}

const TOKEN_COMMANDS = `pveum role add Rookery --privs "Sys.Audit Sys.PowerMgmt Sys.Syslog VM.Audit Datastore.Audit"
pveum user add rookery@pve
pveum acl modify / --users rookery@pve --roles Rookery
pveum user token add rookery@pve panel --privsep 1
pveum acl modify / --tokens 'rookery@pve!panel' --roles Rookery`;

export function addNode(): void {
  openDialog(t("form.add_title"), (close) => {
    const host = hostInput();
    host.autofocus = true;
    const body = h("div");
    const { form } = taskForm(
      [field(t("form.host"), host, t("form.host_hint"))],
      t("form.continue"),
      async () => {
        const probe = await call<Probe>("POST", "/nodes/probe", { host: host.value });
        body.replaceChildren(details(null, probe, close));
        body.querySelector<HTMLInputElement>("input[type=checkbox]")?.focus();
      },
      [cancelButton(close)],
    );
    body.append(form);
    return [body];
  });
}

/** Edits a node. `newCertificate` starts from the check of its changed certificate. */
export function editNode(node: PveNode, newCertificate: boolean): void {
  openDialog(t("form.edit_title", { name: node.name }), (close) => {
    const body = h("div");
    body.append(details(node, null, close, newCertificate));
    return [body];
  });
}

function hostInput(value = ""): HTMLInputElement {
  return h("input", {
    type: "text", autocomplete: "off", autocapitalize: "none", spellcheck: "false",
    required: true, value,
  });
}

export function addressOf({ host, port }: { host: string; port: number }): string {
  const name = host.includes(":") ? `[${host}]` : host;
  return port === 8006 ? name : `${name}:${port}`;
}

function details(
  node: PveNode | null,
  found: Probe | null,
  close: () => void,
  newCertificate = false,
): HTMLElement {
  const text = (value = "", props = {}) =>
    h("input", { type: "text", autocomplete: "off", spellcheck: "false", value, ...props });
  const host = hostInput(addressOf(node ?? found!));
  const name = text(node?.name, { required: true, maxlength: 60 });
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
      h(
        "details",
        { class: "help", open: Boolean(node?.broadcast || node?.hosts_panel) },
        h("summary", {}, t("form.advanced")),
        field(t("form.broadcast"), broadcast, t("form.broadcast_hint")),
        checkbox(t("form.hosts_panel"), hostsPanel),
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
      };
      const result = node
        ? await call<SavedNode>("PUT", `/nodes/${node.id}`, input)
        : await call<SavedNode>("POST", "/nodes", input);
      if (result.missing_privileges.length === 0) return close();
      form.replaceWith(missing(result, close));
    },
    [cancelButton(close)],
  );
  if (newCertificate) {
    readCertificate().catch((error: Error) => fail(error.message));
  }
  return form;
}

function missing({ missing_privileges }: SavedNode, close: () => void): HTMLElement {
  return h(
    "div",
    {},
    h("h3", {}, t("form.missing_title")),
    h("p", {}, t("form.missing_text")),
    h("ul", {}, ...missing_privileges.map((item) => h("li", {}, t("form.missing_item", { ...item })))),
    h("div", { class: "buttons" }, cancelButton(close, t("app.close"))),
  );
}
