import type { Dashboard, GuestUpdates, Job, NodeGuests, NodeView, Readings, SavedView, Settings, UpdateSummary } from "./types.ts";

/** What the server says, shared by the open page and its widgets. */
export interface Store {
  /** Null until the server says which ones there are. */
  nodes: NodeView[] | null;
  readings: Map<number, Readings>;
  guests: Map<number, NodeGuests>;
  jobs: Job[];
  settings: Settings;
  updates: UpdateSummary[];
  guestUpdates: GuestUpdates[];
  dashboard: Dashboard | null;
  views: SavedView[];
  connected: boolean;
  /** Runs after every change. It returns how to stop. */
  onChange: (run: () => void) => () => void;
  /** Takes a layout that this page has just saved or read. */
  setDashboard: (dashboard: Dashboard) => void;
}

export interface StoreFeed {
  store: Store;
  handlers: Record<string, (data: unknown) => void>;
  setConnected: (connected: boolean) => void;
}

export function createStore(): StoreFeed {
  const listeners = new Set<() => void>();
  const changed = () => {
    for (const run of [...listeners]) run();
  };
  const store: Store = {
    nodes: null,
    readings: new Map(),
    guests: new Map(),
    jobs: [],
    settings: { node_off: "ask" },
    updates: [],
    guestUpdates: [],
    dashboard: null,
    views: [],
    connected: true,
    onChange: (run) => {
      listeners.add(run);
      return () => listeners.delete(run);
    },
    setDashboard: (dashboard) => {
      // An event that was on its way can be older than the answer to a save.
      if (store.dashboard && dashboard.revision < store.dashboard.revision) return;
      store.dashboard = dashboard;
      changed();
    },
  };
  const handlers = {
    nodes: (data: unknown) => {
      store.nodes = data as NodeView[];
      for (const id of store.guests.keys()) {
        if (!store.nodes.some(({ node }) => node.id === id)) store.guests.delete(id);
      }
      changed();
    },
    readings: (data: unknown) => {
      const { node_id, readings } = data as { node_id: number; readings: Readings | null };
      if (readings) store.readings.set(node_id, readings);
      else store.readings.delete(node_id);
      changed();
    },
    guests: (data: unknown) => {
      const guests = data as NodeGuests;
      store.guests.set(guests.node_id, guests);
      changed();
    },
    jobs: (data: unknown) => {
      store.jobs = data as Job[];
      changed();
    },
    settings: (data: unknown) => {
      store.settings = data as Settings;
      changed();
    },
    updates: (data: unknown) => {
      store.updates = data as UpdateSummary[];
      changed();
    },
    guest_updates: (data: unknown) => {
      store.guestUpdates = data as GuestUpdates[];
      changed();
    },
    dashboard: (data: unknown) => store.setDashboard(data as Dashboard),
    views: (data: unknown) => {
      store.views = data as SavedView[];
      changed();
    },
    ping: () => {},
  };
  return {
    store,
    handlers,
    setConnected: (connected) => {
      if (store.connected === connected) return;
      store.connected = connected;
      changed();
    },
  };
}
