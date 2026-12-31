import "@xterm/xterm/css/xterm.css";

import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";

import type { Channel, View } from "./channel.ts";
import { raw, typed } from "./input.ts";

/** Proxmox closes a terminal that says nothing for long. */
const ALIVE = 30_000;

/** `said` gets what Rookery itself says, which is text. The terminal sends bytes. */
export function openTerminal(target: HTMLElement, channel: Channel, said = (_text: string) => {}): View {
  const terminal = new Terminal({
    cursorBlink: true,
    fontFamily: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace',
    fontSize: 14,
    scrollback: 5000,
    theme: { background: "#101617" },
  });
  const fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(target);
  // Copy and paste stay to the browser. Without a selection, Ctrl+C stops a program.
  terminal.attachCustomKeyEventHandler((event) => {
    if (event.type !== "keydown" || event.altKey || !(event.ctrlKey || event.metaKey)) return true;
    const key = event.key.toLowerCase();
    return !(key === "v" || (key === "c" && terminal.hasSelection()));
  });

  terminal.onData((text) => typed(text).forEach((part) => channel.send(part)));
  terminal.onBinary((text) => channel.send(raw(text)));
  const size = () => channel.send(`1:${terminal.cols}:${terminal.rows}:`);
  terminal.onResize(size);
  const watcher = new ResizeObserver(() => fit.fit());
  watcher.observe(target);
  fit.fit();
  size();
  const alive = setInterval(() => channel.send("2"), ALIVE);
  channel.onmessage = ({ data }) => {
    if (typeof data === "string") said(data);
    else terminal.write(new Uint8Array(data as ArrayBuffer));
  };

  return {
    focus: () => terminal.focus(),
    end: () => {
      clearInterval(alive);
      terminal.options.disableStdin = true;
      terminal.options.cursorBlink = false;
    },
    remove: () => {
      watcher.disconnect();
      terminal.dispose();
    },
    buttons: [],
  };
}
