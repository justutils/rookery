import { ApiError, call } from "./api.ts";
import { append } from "./grid.ts";
import type { Dashboard, Widget } from "./types.ts";
import { newWidget } from "./widget-form.ts";

/** The server refuses more. */
export const MOST_WIDGETS = 60;

const ofServer = ({ kind }: Widget) => kind === "server";

/**
 * Whether a new server would be missing among the others. A dashboard that nobody has changed,
 * or a widget for all the servers, shows it anyway.
 */
export function wantsWidget(widgets: Widget[] | null | undefined): boolean {
  const servers = widgets?.filter(ofServer) ?? [];
  return servers.length > 0 && servers.every(({ node, group }) => node !== null || group !== null) && widgets!.length < MOST_WIDGETS;
}

/** Adds the widget of a new server, drawn like the last of the others. */
export function withServer(widgets: Widget[], node: number): Widget[] {
  if (!wantsWidget(widgets) || widgets.some((widget) => ofServer(widget) && widget.node === node)) return widgets;
  const { w, h, range, style, hidden } = widgets.findLast(ofServer)!;
  return append(widgets, newWidget("server", { node, w, h, range, style, hidden }));
}

export async function addServerWidget(node: number): Promise<void> {
  for (let attempt = 1; ; attempt++) {
    const { revision, widgets } = await call<Dashboard>("GET", "/dashboard");
    const now = widgets && withServer(widgets, node);
    if (now === widgets) return;
    try {
      await call<Dashboard>("PUT", "/dashboard", { revision, widgets: now });
      return;
    } catch (error) {
      // Another device has just saved: its layout is the one to add to.
      if (attempt === 3 || !(error instanceof ApiError && error.code === "changed_elsewhere")) throw error;
    }
  }
}
