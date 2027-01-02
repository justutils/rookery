import { call, messageOf } from "./api.ts";
import { checkbox, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import type { Row } from "./guest-state.ts";
import { counted, t } from "./i18n.ts";
import { networkWarning } from "./power-dialog.ts";
import { lacks } from "./privilege.ts";
import type { GuestReport } from "./types.ts";

/** What an update of this source installs, and what it leaves to the user. */
export function parts({ items, more }: Pick<GuestReport["sources"][number], "items" | "more">): { ready: number; stay: number } {
  const stay = items.filter(({ by_hand }) => by_hand).length;
  return { ready: items.length - stay + more, stay };
}

/** Asks before the agent of a guest installs the updates of one source. */
export function confirmInstall({ node, guest }: Row, source: GuestReport["sources"][number], path: string): void {
  const { ready, stay } = parts(source);
  openDialog(t("agent.install_of", { source: source.title }), (close) => {
    const snapshot = h("input", { type: "checkbox", disabled: true });
    const about = h("p", { class: "hint", role: "status" }, t("app.working"));
    const { form, button } = taskForm(
      [
        h("p", {}, counted("package", ready)),
        ...(stay > 0 ? [h("p", { class: "hint" }, t(stay === 1 ? "agent.stays.one" : "agent.stays.other", { count: stay }))] : []),
        ...guest.labels.map(networkWarning),
        ...(node.node.hosts_panel ? [h("p", { class: "notice" }, t("agent.hosts_panel"))] : []),
        checkbox(t("agent.snapshot"), snapshot),
        about,
        h("p", { class: "hint" }, t("agent.files")),
      ],
      t("agent.install_now"),
      async () => {
        await call("POST", `${path}/updates/install`, { source: source.name, snapshot: snapshot.checked });
        close();
      },
      [cancelButton(close)],
    );
    const can = (why: string | null) => {
      snapshot.disabled = why !== null;
      snapshot.checked = why === null;
      about.textContent = why ?? t("agent.snapshot_hint");
      button.disabled = false;
    };
    // Nobody should install without knowing whether there is a way back.
    button.disabled = true;
    if (lacks(node, "VM.Snapshot")) can(t("action.lacks", { names: "VM.Snapshot" }));
    else {
      void call<{ supported: boolean }>("GET", `${path}/snapshots`).then(
        ({ supported }) => can(supported ? null : t("snapshot.unsupported")),
        (error) => can(messageOf(error)),
      );
    }
    return [form];
  });
}
