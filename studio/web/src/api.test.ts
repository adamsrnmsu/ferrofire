import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiError, eventsUrl, linked, token } from "./api";

beforeEach(() => {
  sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});
afterEach(() => vi.unstubAllGlobals());

const reply = (status: number, body: unknown) =>
  vi.fn(async () => new Response(JSON.stringify(body), { status }));

describe("token", () => {
  it("reads ?token once, stores it and strips it from the URL", () => {
    window.history.replaceState(null, "", "/ieee9?token=abc&x=1#h");
    expect(token()).toBe("abc");
    expect(sessionStorage.getItem("ff-token")).toBe("abc");
    expect(window.location.pathname + window.location.search + window.location.hash).toBe("/ieee9?x=1#h");
    expect(token()).toBe("abc"); // from sessionStorage now
    expect(window.location.search).toBe("?x=1");
  });

  it("is null when there is none", () => {
    expect(token()).toBeNull();
    expect(eventsUrl()).toBe("/api/events");
  });
});

describe("linked", () => {
  it("reads what the link names once and leaves the rest of the address", () => {
    window.history.replaceState(null, "", "/?diagram=net1&range=&x=1");
    expect(linked()).toEqual({ diagram: "net1", range: true });
    expect(window.location.search).toBe("?x=1");
    expect(linked()).toEqual({ diagram: undefined, range: false });
  });

  it("reads the part after # too, and leaves one that names nothing to show", () => {
    window.history.replaceState(null, "", "/?x=1#diagram=net%201");
    expect(linked()).toEqual({ diagram: "net 1", range: false });
    expect(window.location.search + window.location.hash).toBe("?x=1");
    window.history.replaceState(null, "", "/#range");
    expect(linked()).toEqual({ diagram: undefined, range: true });
    window.history.replaceState(null, "", "/#part");
    expect(linked()).toEqual({ diagram: undefined, range: false });
    expect(window.location.hash).toBe("#part");
  });
});

describe("api", () => {
  it("sends Bearer on fetch", async () => {
    sessionStorage.setItem("ff-token", "abc");
    const f = reply(200, { ok: 1 });
    vi.stubGlobal("fetch", f);
    expect(await api("GET", "/api/diagrams")).toEqual({ ok: 1 });
    const init = (f.mock.calls[0] as unknown as [string, RequestInit])[1];
    expect(init.headers).toEqual({ Authorization: "Bearer abc" });
    expect(init.body).toBeUndefined();
  });

  it("sends JSON on writes and none of Authorization without a token", async () => {
    const f = reply(200, {});
    vi.stubGlobal("fetch", f);
    await api("POST", "/api/x", { a: 1 });
    const init = (f.mock.calls[0] as unknown as [string, RequestInit])[1];
    expect(init.headers).toEqual({ "Content-Type": "application/json" });
    expect(init.body).toBe('{"a":1}');
    await api("DELETE", "/api/x");
    expect((f.mock.calls[1] as unknown as [string, RequestInit])[1].headers).toEqual({ "Content-Type": "application/json" });
  });

  it("throws ApiError with the status, the message and the current rev", async () => {
    vi.stubGlobal("fetch", reply(409, { error: "stale", current: 7 }));
    const e = await api("POST", "/api/x", {}).catch((x: unknown) => x);
    expect(e).toBeInstanceOf(ApiError);
    expect(e).toMatchObject({ status: 409, error: "stale", current: 7 });
  });

  it("copes with an error that is not JSON", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response("<html>", { status: 502, statusText: "Bad Gateway" })));
    await expect(api("GET", "/api/x")).rejects.toMatchObject({ status: 502, error: "Bad Gateway" });
  });

  it("eventsUrl carries ?token", () => {
    sessionStorage.setItem("ff-token", "abc");
    expect(eventsUrl()).toBe("/api/events?token=abc");
  });
});
