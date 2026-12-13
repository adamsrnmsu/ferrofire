import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PlotWindow } from "./PlotWindow";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let child: Window & { close: ReturnType<typeof vi.fn> };
const mount = (onClose: () => void) => {
  const root = createRoot(host);
  act(() => root.render(createElement(PlotWindow, { title: "Plots: ieee9", onClose, children: createElement("p", { id: "inside" }, "hi") })));
  return root;
};

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  document.head.insertAdjacentHTML("beforeend", '<link rel="stylesheet" href="/a.css"><style>.x{color:red}</style>');
  document.documentElement.dataset["theme"] = "dark";
  const doc = document.implementation.createHTMLDocument("");
  child = Object.assign(doc.defaultView ?? new EventTarget(), { document: doc, close: vi.fn() }) as never;
  if (!doc.defaultView) {
    // jsdom gives no window to a bare document: use a small stand-in with events
    const et = new EventTarget();
    child = Object.assign(et, { document: doc, close: vi.fn() }) as never;
  }
  vi.spyOn(window, "open").mockReturnValue(child);
});
afterEach(() => {
  vi.restoreAllMocks();
  host.remove();
  document.head.querySelectorAll("link[href='/a.css'], style").forEach((e) => e.remove());
  delete document.documentElement.dataset["theme"];
});

describe("PlotWindow", () => {
  it("portals the children into the new window and copies the styles and the theme", () => {
    mount(() => {});
    expect(window.open).toHaveBeenCalledWith("", "ferrofire-plots", "width=1200,height=700");
    expect(child.document.getElementById("inside")?.textContent).toBe("hi");
    expect(child.document.title).toBe("Plots: ieee9");
    expect(child.document.head.querySelector("link[rel=stylesheet]")?.getAttribute("href")).toBe("/a.css");
    expect(child.document.head.querySelector("style")?.textContent).toBe(".x{color:red}");
    expect(child.document.documentElement.dataset["theme"]).toBe("dark");
  });

  it("calls onClose when the browser blocks the window", () => {
    vi.mocked(window.open).mockReturnValue(null);
    const onClose = vi.fn();
    mount(onClose);
    expect(onClose).toHaveBeenCalledWith(true);
  });

  it("calls onClose when the user closes the window", () => {
    const onClose = vi.fn();
    mount(onClose);
    act(() => void child.dispatchEvent(new Event("pagehide")));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes the window on unmount", () => {
    const root = mount(() => {});
    act(() => root.unmount());
    expect(child.close).toHaveBeenCalled();
  });
});
