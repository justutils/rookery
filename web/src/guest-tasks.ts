import { call, messageOf } from "./api.ts";
import { h } from "./dom.ts";
import { lastJob } from "./guest-actions.ts";
import { t } from "./i18n.ts";
import { drawer, type Section } from "./section.ts";
import type { Store } from "./store.ts";
import { taskRow } from "./task-row.ts";
import type { Task } from "./types.ts";
import { isOn } from "./widgets/scope.ts";

const SHOWN = 5;

/** The latest tasks of a guest, whoever started them. */
export function tasksSection(store: Store, node: number, vmid: number): Section {
  const element = h("section", { class: "card", "aria-label": t("logs.guest_tasks") });
  const draw = drawer(element);
  let tasks: Task[] | null = null;
  let failure: string | null = null;
  let read = "";
  const section: Section = {
    element,
    show: ({ node: view, guest }) => {
      const on = isOn(view);
      const job = lastJob(store, node, vmid);
      const reason = `${on} ${guest.status.running} ${job?.id} ${job?.step}`;
      if (on && reason !== read) {
        read = reason;
        call<Task[]>("GET", `/nodes/${node}/task-list?vmid=${vmid}`).then(
          (found) => {
            tasks = found.slice(0, SHOWN);
            failure = null;
          },
          (error) => {
            failure = messageOf(error);
          },
        ).then(() => section.show({ node: view, guest }));
      }
      draw(
        h(
          "div",
          { class: "section-head" },
          h("h2", {}, t("logs.guest_tasks")),
          h("a", { href: `#/logs?tab=tasks&node=${node}&vmid=${vmid}` }, t("logs.all_tasks")),
        ),
        !on && h("p", { class: "hint" }, t("logs.off")),
        failure !== null && on && h("p", { class: "alert", role: "alert" }, failure),
        tasks?.length === 0 && h("p", { class: "hint" }, t("feed.empty")),
        tasks !== null && tasks.length > 0 && h("ul", { class: "feed" }, ...tasks.map((task) => taskRow(task, view, { open: true }))),
      );
    },
  };
  return section;
}
