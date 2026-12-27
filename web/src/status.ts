import type { Key } from "./i18n/en.ts";
import type { NodeView, View } from "./types.ts";

export type Tone = "ok" | "off" | "error" | "busy";
export type Action = "start" | "reboot" | "shutdown" | "dismiss";

export interface Description {
  label: Key;
  tone: Tone;
  detail: Key | null;
}

export function describe(view: View): Description {
  const label: Key = `state.${view.state}`;
  switch (view.state) {
    case "online":
      return { label, tone: "ok", detail: view.warning && `detail.${view.warning}` };
    case "off":
    case "stopped_by_user":
      return { label, tone: "off", detail: null };
    case "error": {
      const cause = view.reason === "problem" ? view.problem : view.reason;
      return { label, tone: "error", detail: `detail.${cause}` };
    }
    default:
      return { label, tone: "busy", detail: null };
  }
}

export function actions({ node, view }: NodeView): Action[] {
  const start: Action[] = node.mac ? ["start"] : [];
  switch (view.state) {
    case "online":
      return view.warning ? ["reboot", "shutdown", "dismiss"] : ["reboot", "shutdown"];
    case "off":
    case "stopped_by_user":
      return start;
    case "error":
      // With a problem the node answers, so it is on but cannot be managed.
      if (view.reason === "problem") return [];
      return view.reason === "unreachable" ? start : [...start, "dismiss"];
    default:
      return [];
  }
}

export function needsNewCertificate({ view }: NodeView): boolean {
  return (
    view.state === "error" && view.reason === "problem" && view.problem === "fingerprint_changed"
  );
}
