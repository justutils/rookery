import { messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { t } from "./i18n.ts";

export interface Submit {
  /** Shows an error above the buttons, or clears it. */
  fail: (message: string | null) => void;
  form: HTMLFormElement;
  button: HTMLButtonElement;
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
  return { fail, form, button };
}

/** Opens a dialog. It removes itself from the page when it closes. */
export function openDialog(title: string, build: (close: () => void) => HTMLElement[], closing = () => {}): void {
  const opener = document.activeElement?.getAttribute("data-focus");
  const heading = h("h2", { id: "dialog-title" }, title);
  const dialog = h("dialog", { "aria-labelledby": "dialog-title", onclose: closed });
  function closed() {
    closing();
    dialog.remove();
    if (opener) restoreFocus(opener);
  }
  dialog.append(heading, ...build(() => dialog.close()));
  document.body.append(dialog);
  dialog.showModal();
}

/**
 * Gives the keyboard back its place when the focused control was replaced.
 * Keys look like "3-edit". Without that control, its card takes the focus.
 */
export function restoreFocus(key: string, root: ParentNode = document): void {
  if (document.activeElement && document.activeElement !== document.body) return;
  for (const candidate of [key, `${key.split("-")[0]}-card`, "add"]) {
    const element = root.querySelector<HTMLElement>(`[data-focus="${candidate}"]`);
    if (element) return element.focus();
  }
}

export function cancelButton(close: () => void, label = t("app.cancel")): HTMLElement {
  return h("button", { type: "button", onclick: close }, label);
}
