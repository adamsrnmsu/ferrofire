import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RangeFrame } from "./RangeFrame";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => vi.unstubAllGlobals());

describe("RangeFrame", () => {
  it("still draws its children when the browser refuses storage", async () => {
    const deny = () => {
      throw new Error("denied");
    };
    vi.stubGlobal("localStorage", { getItem: deny, setItem: deny });
    const host = document.createElement("div");
    await act(async () => createRoot(host).render(createElement(RangeFrame, null, createElement("p", null, "inside"))));
    expect(host.textContent).toContain("inside");
  });
});
