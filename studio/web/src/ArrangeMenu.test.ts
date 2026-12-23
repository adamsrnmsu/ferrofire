import { act, createElement, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ArrangeMenu, GeographicDialog } from "./ArrangeMenu";
import { StoreProvider, useStore } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({ connect: () => () => {} }));

const dg = { version: 2, dt: 0.01, blocks: [{ id: "p", type: "gain" }, { id: "q", type: "gain" }], wires: [] };
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
let picked: string[];
const click = (el: Element) => act(async () => el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const byText = (t: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.startsWith(t))!;
const posted = () => h.api.mock.calls.filter((c) => c[0] === "POST" && String(c[1]).endsWith("/ops")).map((c) => c[2].ops[0]);

const Open = () => {
  const [coords, setCoords] = useState(false); // the app holds it
  const s = useStore();
  if (!s.state.open && s.state.registry.length === 0) void s.open("a");
  if (!s.state.open) return null;
  return createElement(
    "div",
    null,
    createElement(ArrangeMenu, { picked, subsystems: false, onSubsystems() {}, onGeographic: () => setCoords(true) }),
    coords && createElement(GeographicDialog, { picked, onClose: () => setCoords(false) }),
  );
};
const mount = async () => {
  await act(async () => root.render(createElement(StoreProvider, null, createElement(Open))));
  await act(async () => {});
};

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string) => {
    if (p === "/api/blocks") return [{ name: "gain", group: "math", doc: "", ports: [], params: [] }];
    if (p === "/api/diagrams") return [{ name: "a", rev: 1, blocks: 2 }];
    if (p.endsWith("/validate")) return { issues: [] };
    if (m === "POST") return { rev: 2, moved: [] };
    return { diagram: dg, rev: 1, ports: {} };
  });
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("ArrangeMenu", () => {
  it("Escape closes the menu and keeps focus on the button", async () => {
    picked = [];
    await mount();
    document.body.append(host);
    await click(byText("Arrange"));
    const item = host.querySelector<HTMLElement>("[role=menuitem]")!;
    item.focus();
    await act(async () => void item.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(host.querySelector("[role=menu]")).toBeNull();
    expect(document.activeElement).toBe(byText("Arrange"));
    host.remove();
  });
  it("lists the layouts in order, layered in both directions", async () => {
    picked = [];
    await mount();
    expect(byText("Arrange").textContent).toBe("Arrange ▾");
    await click(byText("Arrange"));
    expect([...host.querySelectorAll("[role=menuitem]")].map((b) => b.textContent)).toEqual([
      "One-line", "Layered (left to right)", "Layered (top to bottom)", "Process flow", "Geographic...", "By subsystem", "Force-directed",
    ]);
    await click(byText("Layered (top"));
    expect(posted()).toEqual([{ op: "arrange", layout: "layered", direction: "tb" }]);
  });

  it("with two blocks picked, arranges just those", async () => {
    picked = ["p", "q"];
    await mount();
    expect(byText("Arrange").textContent).toBe("Arrange selection ▾");
    await click(byText("Arrange"));
    await click(byText("One-line"));
    expect(posted()).toEqual([{ op: "arrange", layout: "one_line", ids: ["p", "q"] }]);
  });

  it("Geographic... asks for coordinates and posts them", async () => {
    picked = [];
    await mount();
    await click(byText("Arrange"));
    await click(byText("Geographic"));
    const ta = host.querySelector("textarea")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(ta, "p, 1, 2\nq 3 4");
      ta.dispatchEvent(new Event("input", { bubbles: true }));
    });
    // the menu button is first, the dialog's Arrange the last
    await click([...host.querySelectorAll("button")].filter((b) => b.textContent === "Arrange").at(-1)!);
    expect(posted()).toEqual([{ op: "arrange", layout: "geographic", coords: { p: [1, 2], q: [3, 4] } }]);
  });
});
