export interface Live {
  close: () => void;
}

/** The server sends something at least every 20 seconds. */
const SILENCE = 45_000;
const RETRY = 5_000;

/** Follows what the server sends, by the name of each event, and reconnects after errors, refusals and silence. */
export function follow(
  handlers: Record<string, (data: unknown) => void>,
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
    for (const [name, handle] of Object.entries(handlers)) {
      current.addEventListener(name, (event) => {
        heard();
        onConnection(true);
        handle(JSON.parse((event as MessageEvent<string>).data));
      });
    }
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
