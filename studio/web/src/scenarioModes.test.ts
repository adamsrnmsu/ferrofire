// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import type { TagInfo } from "./api";
import { ScenariosTab } from "./ScenariosTab";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const tag = (t: string, modes?: string[]): TagInfo => ({ tag: t, kind: "analog", writable: true, min: 0, max: 9, refused: null, modes });

it("Tag write: a modes tag gets a mode select that sends the name; switching tag clears the value", async () => {
  const runScenario = vi.fn();
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const props = { tags: [tag("load"), tag("s1.fault", ["ok", "stuck"])], list: [], results: {}, shown: undefined, busy: false, err: undefined, runScenario, rerun: vi.fn(), show: vi.fn(), remove: vi.fn(), plot: vi.fn() };
  await act(() => root.render(createElement(ScenariosTab, props)));
  const q = <T extends Element>(l: string) => host.querySelector<T>(`[aria-label="${l}"]`)!;
  const set = (el: HTMLInputElement | HTMLSelectElement, v: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, v);
      el.dispatchEvent(new Event(el.tagName === "SELECT" ? "change" : "input", { bubbles: true }));
    });
  const click = (text: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === text)!.click());
  await set(q<HTMLInputElement>("Value"), "1.5");
  await set(q<HTMLSelectElement>("Tag"), "s1.fault");
  const sel = q<HTMLSelectElement>("Value");
  expect([...sel.options].map((o) => o.textContent)).toEqual(["mode…", "ok", "stuck"]);
  await click("Add edit");
  expect(host.querySelector('[role="alert"]')!.textContent).toBe("Choose a mode: ok, stuck.");
  await set(sel, "stuck");
  await click("Add edit");
  await click("Run scenario");
  expect(runScenario).toHaveBeenCalledWith([{ kind: "write", tag: "s1.fault", value: "stuck" }]);
  await act(() => root.unmount());
});
