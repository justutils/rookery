import type { NodeView } from "./types.ts";

export interface Live {
  close: () => void;
}

/** The server sends something at least every 20 seconds. */
const SILENCE = 45_000;
const RETRY = 5_000;

/** Follows the list of nodes, and reconnects after errors, refusals and silence. */
export function follow(
  onNodes: (nodes: NodeView[]) => void,
  onConnection: (connected: boolean) => void,
  onRefused: () => Promise<void>,
): Live {
  let source: EventSource;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let watchdog: ReturnType<typeof setTimeout> | undefined;
  let closed = false;

  // A connection can die without an error, for example when a VPN drops.
  const heard = () => {
    clearTimeout(watchdog);
    watchdog = setTimeout(() => {
      onConnection(false);
      source.close();
      open();
    }, SILENCE);
  };
  const open = () => {
    heard();
    const current = new EventSource("/api/events");
    source = current;
    current.addEventListener("nodes", (event) => {
      heard();
      onConnection(true);
      onNodes(JSON.parse((event as MessageEvent<string>).data) as NodeView[]);
    });
    current.addEventListener("ping", heard);
    current.addEventListener("error", async () => {
      onConnection(false);
      // Otherwise the browser reconnects by itself.
      if (current.readyState !== EventSource.CLOSED) return;
      clearTimeout(watchdog);
      await onRefused().catch(() => {});
      if (!closed) retry = setTimeout(open, RETRY);
    });
  };
  open();
  return {
    close: () => {
      closed = true;
      clearTimeout(retry);
      clearTimeout(watchdog);
      source.close();
    },
  };
}
