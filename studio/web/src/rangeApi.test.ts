import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import { rangeApi } from "./rangeApi";

let calls: { url: string; init: RequestInit }[];
let reply: { status: number; body: unknown };
beforeEach(() => {
  calls = [];
  reply = { status: 200, body: {} };
  sessionStorage.setItem("ff-token", "tok");
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    calls.push({ url, init });
    return new Response(JSON.stringify(reply.body), { status: reply.status });
  });
});
afterEach(() => vi.unstubAllGlobals());

describe("rangeApi", () => {
  it("get asks /api/range with the token", async () => {
    reply.body = { name: "r" };
    expect(await rangeApi.get()).toEqual({ name: "r" });
    expect(calls[0]!.url).toBe("/api/range");
    expect((calls[0]!.init.headers as Record<string, string>)["Authorization"]).toBe("Bearer tok");
  });
  it("armStatus asks GET /api/range/arm", async () => {
    reply.body = { armed: false, hosts: [], expires_ms: 0, now_ms: 5 };
    expect((await rangeApi.armStatus()).now_ms).toBe(5);
    expect(calls[0]!.url).toBe("/api/range/arm");
    expect(calls[0]!.init.method).toBe("GET");
  });
  it("get gives null for 404, no range", async () => {
    reply = { status: 404, body: { error: "no range" } };
    expect(await rangeApi.get()).toBeNull();
  });
  it("get passes other errors on", async () => {
    reply = { status: 500, body: { error: "boom" } };
    await expect(rangeApi.get()).rejects.toBeInstanceOf(ApiError);
  });
  it("connect and disconnect post", async () => {
    await rangeApi.connect();
    await rangeApi.disconnect();
    expect(calls.map((c) => [c.init.method, c.url])).toEqual([["POST", "/api/range/connect"], ["POST", "/api/range/disconnect"]]);
  });
  it("events asks for the rest after a number", async () => {
    await rangeApi.events(12);
    expect(calls[0]!.url).toBe("/api/range/events?since=12");
  });
  it("test posts to the host, encoded", async () => {
    await rangeApi.test("a b");
    expect([calls[0]!.init.method, calls[0]!.url]).toEqual(["POST", "/api/range/a%20b/test"]);
    await rangeApi.test("a b", true);
    expect(calls[1]!.url).toBe("/api/range/a%20b/test?poll=true");
    await rangeApi.test("a b", true, true);
    expect(calls[2]!.url).toBe("/api/range/a%20b/test?poll=true&iec104=true");
  });
  it("sync gets /api/range/sync", async () => {
    await rangeApi.sync();
    expect(calls[0]!.url).toBe("/api/range/sync");
  });
});
