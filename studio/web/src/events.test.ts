import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { connect, type StudioEvent } from "./events";

class FakeES {
  static all: FakeES[] = [];
  handlers = new Map<string, ((e: Event) => void)[]>();
  closed = false;
  readyState = 0;
  constructor(public url: string) {
    FakeES.all.push(this);
  }
  addEventListener(t: string, h: (e: Event) => void) {
    this.handlers.set(t, [...(this.handlers.get(t) ?? []), h]);
  }
  close() {
    this.closed = true;
  }
  emit(t: string, data?: string) {
    const e = data === undefined ? new Event(t) : new MessageEvent(t, { data });
    this.handlers.get(t)?.forEach((h) => h(e));
  }
}

beforeEach(() => {
  FakeES.all = [];
  sessionStorage.clear();
  vi.stubGlobal("EventSource", FakeES);
});
afterEach(() => vi.unstubAllGlobals());

const ev = { name: "a", rev: 2, kind: "changed", diagram: null, ports: null, error: null };

describe("events", () => {
  it("change, deleted, error and run are dispatched", () => {
    const got: StudioEvent[] = [];
    connect((e) => got.push(e), () => {});
    const es = FakeES.all[0]!;
    es.emit("change", JSON.stringify(ev));
    es.emit("deleted", JSON.stringify({ ...ev, kind: "deleted" }));
    es.emit("error", JSON.stringify({ ...ev, kind: "error", error: "bad" }));
    es.emit("run", JSON.stringify({ name: "a", t: 1 }));
    expect(got.map((g) => g.type)).toEqual(["change", "deleted", "error", "run"]);
    expect(got[0]).toEqual({ type: "change", event: ev });
    expect(got[3]).toEqual({ type: "run", run: { name: "a", t: 1 } });
  });

  it("ignores a connection error, which has no data", () => {
    const got: StudioEvent[] = [];
    connect((e) => got.push(e), () => {});
    FakeES.all[0]!.emit("error");
    expect(got).toEqual([]);
  });

  it("a connection error calls onDrop, an error event with data does not", () => {
    const onDrop = vi.fn();
    connect(() => {}, () => {}, onDrop);
    const es = FakeES.all[0]!;
    es.emit("error", JSON.stringify({ ...ev, kind: "error", error: "bad" }));
    expect(onDrop).not.toHaveBeenCalled();
    es.emit("error");
    expect(onDrop).toHaveBeenCalledTimes(1);
  });

  it("every open reloads", () => {
    const onReset = vi.fn();
    connect(() => {}, onReset);
    const es = FakeES.all[0]!;
    es.emit("open");
    expect(onReset).toHaveBeenCalledTimes(1); // nothing is replayed, so the first open reloads too
    es.emit("open"); // the browser reconnected
    expect(onReset).toHaveBeenCalledTimes(2);
  });

  it("resync reloads", () => {
    const onReset = vi.fn();
    connect(() => {}, onReset);
    FakeES.all[0]!.emit("resync", "");
    expect(onReset).toHaveBeenCalledTimes(1);
  });

  it("opens with the token and closes on request", () => {
    sessionStorage.setItem("ff-token", "t");
    const close = connect(() => {}, () => {});
    expect(FakeES.all[0]!.url).toBe("/api/events?token=t");
    close();
    expect(FakeES.all[0]!.closed).toBe(true);
  });
});

describe("events reopen", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("a CLOSED stream is reopened with a growing delay, and an open resets the delay", () => {
    const onReset = vi.fn();
    connect(() => {}, onReset);
    const drop = (i: number) => {
      const es = FakeES.all[i]!;
      es.readyState = 2;
      es.emit("error");
    };
    drop(0);
    expect(FakeES.all.length).toBe(1);
    vi.advanceTimersByTime(999);
    expect(FakeES.all.length).toBe(1);
    vi.advanceTimersByTime(1);
    expect(FakeES.all.length).toBe(2);
    drop(1);
    vi.advanceTimersByTime(1999);
    expect(FakeES.all.length).toBe(2);
    vi.advanceTimersByTime(1);
    expect(FakeES.all.length).toBe(3);
    FakeES.all[2]!.emit("open");
    expect(onReset).toHaveBeenCalledTimes(1);
    drop(2);
    vi.advanceTimersByTime(1000);
    expect(FakeES.all.length).toBe(4);
  });

  it("the delay stops growing at 30 s", () => {
    connect(() => {}, () => {});
    for (let i = 0; i < 8; i++) {
      FakeES.all[i]!.readyState = 2;
      FakeES.all[i]!.emit("error");
      vi.advanceTimersByTime(30_000);
    }
    expect(FakeES.all.length).toBe(9);
    FakeES.all[8]!.readyState = 2;
    FakeES.all[8]!.emit("error");
    vi.advanceTimersByTime(29_999);
    expect(FakeES.all.length).toBe(9);
    vi.advanceTimersByTime(1);
    expect(FakeES.all.length).toBe(10);
  });

  it("a connecting stream is left to the browser, and close stops a pending reopen", () => {
    const close = connect(() => {}, () => {});
    FakeES.all[0]!.emit("error"); // readyState 0: the browser retries by itself
    vi.advanceTimersByTime(60_000);
    expect(FakeES.all.length).toBe(1);
    FakeES.all[0]!.readyState = 2;
    FakeES.all[0]!.emit("error");
    close();
    vi.advanceTimersByTime(60_000);
    expect(FakeES.all.length).toBe(1);
    expect(FakeES.all[0]!.closed).toBe(true);
  });
});

describe("eventsUrl", () => {
  it("encodes the token", () => {
    sessionStorage.setItem("ff-token", "a&b#c+d%");
    connect(() => {}, () => {});
    expect(FakeES.all[0]!.url).toBe("/api/events?token=a%26b%23c%2Bd%25");
  });
});

describe("events range", () => {
  it("a range event is dispatched with its number", () => {
    const got: StudioEvent[] = [];
    connect((e) => got.push(e), () => {});
    FakeES.all[0]!.emit("range", JSON.stringify({ kind: "values", values: { a: 1 }, n: 3 }));
    expect(got).toEqual([{ type: "range", range: { kind: "values", values: { a: 1 }, n: 3 } }]);
  });
});
