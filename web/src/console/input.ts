/** Well under the longest message of the server. */
const PART = 32 * 1024;

const encoder = new TextEncoder();

/** What the terminal of Proxmox expects for some bytes: their number, then the bytes. */
function framed(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  const head = encoder.encode(`0:${bytes.length}:`);
  const message = new Uint8Array(head.length + bytes.length);
  message.set(head);
  message.set(bytes, head.length);
  return message;
}

/** Splits a long text, never inside a character. */
export function typed(text: string): Uint8Array<ArrayBuffer>[] {
  const bytes = encoder.encode(text);
  const parts: Uint8Array<ArrayBuffer>[] = [];
  let start = 0;
  while (start < bytes.length) {
    let end = Math.min(start + PART, bytes.length);
    // 10xxxxxx continues the character before.
    while (end < bytes.length && (bytes[end]! & 0xc0) === 0x80) end -= 1;
    parts.push(framed(bytes.subarray(start, end)));
    start = end;
  }
  return parts;
}

/** Each character of `text` is one byte, as for the position of the mouse. */
export function raw(text: string): Uint8Array<ArrayBuffer> {
  return framed(Uint8Array.from(text, (character) => character.charCodeAt(0)));
}
