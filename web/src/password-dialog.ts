import { ApiError } from "./api.ts";
import { checkbox, field, h } from "./dom.ts";
import { cancelButton, openDialog, taskForm } from "./form.ts";
import { t } from "./i18n.ts";

export interface Proof {
  password: string;
  code: string | null;
  codes_work: boolean;
}

/** The password of root@pam, and the one-time code once the server asks for it. */
export function rootFields(server: string) {
  const plain = { autocapitalize: "none", spellcheck: "false" };
  // Not the password of Rookery: the browser must neither fill it in nor keep it.
  const password = h("input", { type: "password", autocomplete: "off", required: true, ...plain });
  const code = h("input", { autocomplete: "one-time-code", inputmode: "numeric", ...plain });
  const note = h("p", { class: "hint", role: "status", hidden: true });
  const codeField = field(t("root.code"), code);
  codeField.hidden = true;
  const works = h("input", { type: "checkbox" });
  const worksField = checkbox(t("root.codes_work"), works);
  worksField.hidden = true;
  return {
    elements: [field(t("root.password", { server }), password, t("root.password_hint")), codeField, worksField, note],
    proof: (): Proof => ({ password: password.value, code: codeField.hidden ? null : code.value, codes_work: works.checked }),
    /** Whether the error only asks for the code. The password stays, so nobody types it twice. */
    asksCode: (error: unknown): boolean => {
      const why = error instanceof ApiError ? error.code : "";
      note.hidden = true;
      if (why === "root_password_wrong") password.select();
      if (why === "root_code_wrong" || why === "root_codes_stopped") {
        works.checked = false;
        works.required = why === "root_codes_stopped";
        worksField.hidden = !works.required;
        code.value = "";
        code.focus();
      }
      if (why !== "root_code_needed") return false;
      codeField.hidden = false;
      code.required = true;
      note.textContent = t("root.code_needed");
      note.hidden = false;
      code.focus();
      return true;
    },
    clear: () => {
      password.value = "";
      code.value = "";
    },
  };
}

/** Asks for what a token cannot do. `send` makes the request with the proof. */
export function askRoot(
  title: string,
  summary: string[],
  server: string,
  words: { risk?: string; submit: string },
  send: (proof: Proof) => Promise<void>,
): void {
  const root = rootFields(server);
  openDialog(
    title,
    (close) => {
      const { form } = taskForm(
        [
          h("ul", {}, ...summary.map((line) => h("li", {}, line))),
          ...(words.risk ? [h("p", { class: "notice" }, words.risk)] : []),
          ...root.elements,
        ],
        words.submit,
        async () => {
          try {
            await send(root.proof());
            close();
          } catch (error) {
            if (!root.asksCode(error)) throw error;
          }
        },
        [cancelButton(close)],
      );
      return [form];
    },
    root.clear,
  );
}
