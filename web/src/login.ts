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
  return h("main", { class: "door" }, doorMark(), h("h1", {}, t("login.title")), form);
}

/** The mark above the pages that come before the others. */
export const doorMark = () => h("div", { class: "brand" }, h("img", { src: "/rookery.svg", alt: "", width: 36, height: 36 }), h("span", {}, "Rookery"));
