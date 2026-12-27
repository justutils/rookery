import type { NodeView } from "./types.ts";

export interface Live {
  close: () => void;
}

/** Follows the list of nodes. The browser reconnects by itself, except after a refusal. */
export function follow(
  onNodes: (nodes: NodeView[]) => void,
  onConnection: (connected: boolean) => void,
  onRefused: () => Promise<void>,
): Live {
  let source: EventSource;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let closed = false;

  const open = () => {
    source = new EventSource("/api/events");
    source.addEventListener("nodes", (event) => {
      onConnection(true);
      onNodes(JSON.parse((event as MessageEvent<string>).data) as NodeView[]);
    });
    source.addEventListener("error", async () => {
      onConnection(false);
      if (source.readyState !== EventSource.CLOSED) return;
      await onRefused().catch(() => {});
      if (!closed) retry = setTimeout(open, 5000);
    });
  };
  open();
  return {
    close: () => {
      closed = true;
      clearTimeout(retry);
      source.close();
    },
  };
}
