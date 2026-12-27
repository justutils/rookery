import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { cancelButton, openDialog } from "./form.ts";
import { t } from "./i18n.ts";

/** As many as the server sends at once. */
const LINES = 500;

/** Shows what a task writes, and goes on while it runs. */
export function openTaskLog(title: string, node: number, upid: string): void {
  openDialog(title, (close) => {
    const text = h("pre", { class: "log-text", tabindex: 0 }, t("app.working"));
    const state = h("p", { class: "hint", role: "status" });
    let start = 0;
    const read = async () => {
      try {
        const path = `/nodes/${node}/task-log?upid=${encodeURIComponent(upid)}&start=${start}`;
        const { lines, running } = await call<{ lines: string[]; running: boolean }>("GET", path);
        if (!text.isConnected) return;
        const atEnd = text.scrollTop + text.clientHeight >= text.scrollHeight - 4;
        if (start === 0 && lines.length > 0) text.textContent = "";
        if (lines.length > 0) text.append(`${lines.join("\n")}\n`);
        else if (start === 0) text.textContent = running ? "" : t("job.log_empty");
        start += lines.length;
        // Whoever reads above is left there.
        if (atEnd) text.scrollTop = text.scrollHeight;
        state.textContent = running ? t("job.log_running") : "";
        if (lines.length === LINES) void read();
        else if (running) setTimeout(() => text.isConnected && void read(), 2000);
      } catch (error) {
        if (start === 0) text.textContent = "";
        state.textContent = messageOf(error);
      }
    };
    void read();
    return [h("div", {}, text, state, h("div", { class: "buttons" }, cancelButton(close, t("app.close"))))];
  });
}
