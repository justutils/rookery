import { messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { t } from "./i18n.ts";

export interface Submit {
  /** Shows an error above the buttons, or clears it. */
  fail: (message: string | null) => void;
  form: HTMLFormElement;
}

/** A form that runs one task at a time and shows its error. */
export function taskForm(
  content: HTMLElement[],
  submitLabel: string,
  task: () => Promise<void>,
  extra: HTMLElement[] = [],
  tone = "primary",
): Submit {
  const alert = h("p", { class: "alert", role: "alert", hidden: true });
  const button = h("button", { class: tone, type: "submit" }, submitLabel);
  const fail = (message: string | null) => {
    alert.textContent = message;
    alert.hidden = message === null;
  };
  const form = h(
    "form",
    {
      onsubmit: async (event) => {
        event.preventDefault();
        if (button.disabled) return;
        fail(null);
        button.disabled = true;
        button.textContent = t("app.working");
        try {
          await task();
        } catch (error) {
          fail(messageOf(error));
        } finally {
          button.disabled = false;
          button.textContent = submitLabel;
        }
      },
    },
    ...content,
    alert,
    h("div", { class: "buttons" }, ...extra, button),
  );
  return { fail, form };
}

/** Opens a dialog. It removes itself from the page when it closes. */
export function openDialog(title: string, build: (close: () => void) => HTMLElement[]): void {
  const heading = h("h2", { id: "dialog-title" }, title);
  const dialog = h("dialog", { "aria-labelledby": "dialog-title", onclose: () => dialog.remove() });
  dialog.append(heading, ...build(() => dialog.close()));
  document.body.append(dialog);
  dialog.showModal();
}

export function cancelButton(close: () => void, label = t("app.cancel")): HTMLElement {
  return h("button", { type: "button", onclick: close }, label);
}
