import { createRoot, createSignal, onCleanup } from "solid-js";

/**
 * A once-per-second clock for elapsed timers. Ticks only while something
 * subscribes via `useClock()`, so an idle library view costs nothing.
 */
const [now, setNow] = createRoot(() => createSignal(Date.now()));
let users = 0;
let timer: number | undefined;

export function useClock(): () => number {
  if (users++ === 0) {
    setNow(Date.now());
    timer = window.setInterval(() => setNow(Date.now()), 1000);
  }
  onCleanup(() => {
    if (--users === 0) window.clearInterval(timer);
  });
  return now;
}
