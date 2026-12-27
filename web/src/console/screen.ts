import RFB from "@novnc/novnc";

import { t } from "../i18n.ts";
import type { Channel, View } from "./channel.ts";

interface Events {
  connected(): void;
  refused(reason: string): void;
  /** Asks before the keys that can restart the VM. */
  confirmRestart(send: () => void): void;
}

export function openScreen(target: HTMLElement, channel: Channel, password: string, events: Events): View {
  const rfb = new RFB(target, channel, { credentials: { password } });
  rfb.scaleViewport = true;
  rfb.background = "#101617";
  rfb.addEventListener("connect", () => events.connected());
  rfb.addEventListener("securityfailure", () => events.refused(t("console.refused")));
  rfb.addEventListener("credentialsrequired", () => {
    events.refused(t("console.refused"));
    rfb.disconnect();
  });
  return {
    focus: () => rfb.focus(),
    end: () => {},
    remove: () => target.replaceChildren(),
    buttons: [
      [
        t("console.ctrl_alt_del"),
        () =>
          events.confirmRestart(() => {
            rfb.sendCtrlAltDel();
            rfb.focus();
          }),
      ],
      [t("console.full_screen"), () => void target.requestFullscreen().then(() => rfb.focus(), () => {})],
    ],
  };
}
