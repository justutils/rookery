import { call } from "./api.ts";
import { field, h } from "./dom.ts";
import { taskForm } from "./form.ts";
import { t } from "./i18n.ts";

export function loginPage(done: () => Promise<void>): HTMLElement {
  const password = h("input", {
    type: "password", autocomplete: "current-password", required: true, autofocus: true,
  });
  const { form } = taskForm([field(t("app.password"), password)], t("login.submit"), async () => {
    await call("POST", "/login", { password: password.value });
    await done();
  });
  return h("main", { class: "door" }, h("h1", {}, t("login.title")), form);
}
