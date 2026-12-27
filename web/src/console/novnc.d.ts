/** The part of noVNC that Rookery uses. The package has no types. */
declare module "@novnc/novnc" {
  export default class RFB extends EventTarget {
    constructor(target: HTMLElement, channel: object, options?: { credentials?: { password: string }; shared?: boolean });
    scaleViewport: boolean;
    background: string;
    focus(options?: FocusOptions): void;
    disconnect(): void;
    sendCtrlAltDel(): void;
  }
}
