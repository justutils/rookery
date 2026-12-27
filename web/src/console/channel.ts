type Handler<E> = ((event: E) => void) | null;

/** What a view of the console offers to the page. */
export interface View {
  focus(): void;
  /** Stops taking keys. What is on the screen can stay. */
  end(): void;
  remove(): void;
  buttons: [label: string, action: () => void][];
}

/**
 * The WebSocket after its first message. It keeps what arrives while the code of the
 * view is loading, and gives it to the first one that listens.
 * It has the shape that noVNC wants from a connection.
 */
export class Channel {
  #socket: WebSocket;
  #waiting: MessageEvent[] = [];
  #listener: Handler<MessageEvent> = null;

  constructor(socket: WebSocket) {
    this.#socket = socket;
    socket.onmessage = (event) => {
      if (this.#listener) this.#listener(event);
      else this.#waiting.push(event);
    };
  }

  get onmessage(): Handler<MessageEvent> {
    return this.#listener;
  }
  set onmessage(listener: Handler<MessageEvent>) {
    this.#listener = listener;
    // After the one who listens has finished to get ready, and before the next message.
    queueMicrotask(() => {
      for (const event of this.#waiting.splice(0)) this.#listener?.(event);
    });
  }

  get onopen(): Handler<Event> {
    return this.#socket.onopen;
  }
  set onopen(listener: Handler<Event>) {
    this.#socket.onopen = listener;
  }
  get onclose(): Handler<CloseEvent> {
    return this.#socket.onclose;
  }
  set onclose(listener: Handler<CloseEvent>) {
    this.#socket.onclose = listener;
  }
  get onerror(): Handler<Event> {
    return this.#socket.onerror;
  }
  set onerror(listener: Handler<Event>) {
    this.#socket.onerror = listener;
  }
  get binaryType(): BinaryType {
    return this.#socket.binaryType;
  }
  set binaryType(type: BinaryType) {
    this.#socket.binaryType = type;
  }
  get protocol(): string {
    return this.#socket.protocol;
  }
  get readyState(): number {
    return this.#socket.readyState;
  }

  send(data: Uint8Array<ArrayBuffer> | string): void {
    if (this.#socket.readyState === WebSocket.OPEN) this.#socket.send(data);
  }
  close(): void {
    this.#socket.close();
  }
}
