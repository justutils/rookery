import { call, messageOf } from "./api.ts";
import { field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";
import { rootFields } from "./password-dialog.ts";
import type { PveNode } from "./types.ts";

interface Notes {
  text: string;
  digest: string | null;
}

/** The notes of a node, as Proxmox has them. Only root can save them. */
export function openNotes(node: PveNode): void {
  const root = rootFields(node.name);
  openDialog(
    t("notes.title", { name: node.name }),
    (close) => {
      const working = h("p", { class: "hint", role: "status" }, t("app.working"));
      const place = h("div", {}, working, h("div", { class: "buttons" }, cancelButton(close, t("app.close"))));
      call<Notes>("GET", `/nodes/${node.id}/notes`).then(
        ({ text, digest }) => {
          const area = h("textarea", { rows: 12, maxlength: 64 * 1024, spellcheck: "false" }, text);
          const proof = h("div", { class: "proof", hidden: true }, h("p", { class: "notice" }, t("notes.root")), ...root.elements);
          const password = proof.querySelector("input")!;
          password.required = false;
          const { form, button } = taskForm(
            [field(t("notes.text"), area, t("notes.hint")), proof],
            t("form.save"),
            async () => {
              try {
                await call("PUT", `/nodes/${node.id}/notes`, { text: area.value, digest, proof: root.proof() });
                close();
              } catch (error) {
                if (!root.asksCode(error)) throw error;
              }
            },
            [cancelButton(close, t("app.close"))],
          );
          // The password is asked only to who wrote something.
          const adapt = () => {
            const changed = area.value !== text;
            proof.hidden = !changed;
            password.required = changed;
            button.hidden = !changed;
          };
          area.addEventListener("input", adapt);
          adapt();
          place.replaceChildren(form);
          area.focus();
        },
        (error) => working.replaceWith(h("p", { class: "alert", role: "alert" }, messageOf(error))),
      );
      return [place];
    },
    root.clear,
  );
}
