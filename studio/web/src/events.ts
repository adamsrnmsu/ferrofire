import { eventsUrl, type RunEvent, type WsEvent } from "./api";
import type { Stamped } from "./rangeApi";

export type StudioEvent =
  | { type: "change" | "deleted" | "error"; event: WsEvent }
  | { type: "run"; run: RunEvent }
  | { type: "range"; range: Stamped };

/**
 * Listen to `/api/events`. `onReset` fires on `resync` and on every open, the first included: the caller
 * reloads whatever it shows, because events may have been missed. Returns a function that closes the stream.
 */
export function connect(onEvent: (e: StudioEvent) => void, onReset: () => void, onDrop: () => void = () => {}): () => void {
  let es: EventSource;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let wait = 1000;
  const open = () => {
    es = new EventSource(eventsUrl());
    listen(es, onEvent, () => {
      wait = 1000;
      onReset();
    }, onReset, () => {
      onDrop();
      // CLOSED: the browser gave up (an HTTP error, say) and will not retry, so open a new stream with backoff
      if (es.readyState === CLOSED) {
        timer = setTimeout(open, wait);
        wait = Math.min(wait * 2, 30_000);
      }
    });
  };
  open();
  return () => {
    clearTimeout(timer);
    es.close();
  };
}

const CLOSED = 2; // EventSource.CLOSED

function listen(es: EventSource, onEvent: (e: StudioEvent) => void, onOpen: () => void, onReset: () => void, onDrop: () => void) {
  // nothing is replayed on connect, so every open (the first too) reloads what the caller shows
  es.addEventListener("open", onOpen);
  es.addEventListener("resync", () => onReset());
  for (const type of ["change", "deleted", "error"] as const) {
    es.addEventListener(type, (m) => {
      // a connection error is also named "error", but it is a plain Event with no data; the browser reconnects
      const data = (m as MessageEvent).data;
      if (typeof data === "string" && data !== "") onEvent({ type, event: JSON.parse(data) as WsEvent });
      else if (type === "error") onDrop();
    });
  }
  es.addEventListener("run", (m) => onEvent({ type: "run", run: JSON.parse((m as MessageEvent).data) as RunEvent }));
  es.addEventListener("range", (m) => onEvent({ type: "range", range: JSON.parse((m as MessageEvent).data) as Stamped }));
}
