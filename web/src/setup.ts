import { ApiError, call } from "./api.ts";
import { field, h } from "./dom.ts";
import { doorMark } from "./login.ts";
import { taskForm } from "./form.ts";
import { t } from "./i18n.ts";

export function setupPage(done: () => Promise<void>): HTMLElement {
  const code = h("input", {
    type: "text", autocomplete: "off", spellcheck: "false", required: true, autofocus: true,
    class: "mono",
  });
  const password = h("input", {
    type: "password", autocomplete: "new-password", required: true, minlength: 12,
  });
  const repeat = h("input", { type: "password", autocomplete: "new-password", required: true });
  const { form } = taskForm(
    [
      field(t("setup.code"), code),
      field(t("setup.password"), password, t("setup.hint")),
      field(t("setup.repeat"), repeat),
    ],
    t("setup.submit"),
    async () => {
      if (password.value !== repeat.value) throw new ApiError("mismatch", t("setup.mismatch"));
      await call("POST", "/setup", { code: code.value, password: password.value });
      await done();
    },
  );
  return h(
    "main",
    { class: "door" },
    doorMark(),
    h("h1", {}, t("setup.title")),
    h("p", {}, t("setup.intro")),
    h("p", { class: "hint" }, t("setup.where")),
    h("pre", {}, "journalctl -u rookery"),
    form,
  );
}
