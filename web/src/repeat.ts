export interface Repeat {
  /** Runs at once, or as soon as someone can see the element. */
  now: () => void;
  close: () => void;
}

/** Runs a read again and again, but only while its element can be seen. */
export function repeatWhileSeen(element: HTMLElement, seconds: number, run: () => void): Repeat {
  let onScreen = false;
  let last = -Infinity;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const check = () => {
    clearTimeout(timer);
    if (!onScreen || document.visibilityState !== "visible") return;
    const wait = last + seconds * 1000 - Date.now();
    if (wait > 0 && wait <= seconds * 1000) {
      timer = setTimeout(check, wait);
      return;
    }
    last = Date.now();
    timer = setTimeout(check, seconds * 1000);
    run();
  };
  const observer = new IntersectionObserver((entries) => {
    onScreen = entries.at(-1)!.isIntersecting;
    check();
  });
  observer.observe(element);
  document.addEventListener("visibilitychange", check);
  return {
    now: () => {
      last = -Infinity;
      check();
    },
    close: () => {
      clearTimeout(timer);
      observer.disconnect();
      document.removeEventListener("visibilitychange", check);
    },
  };
}
