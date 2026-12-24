import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Device } from "./api";
import { changed, DevicesDialog, freeListen, freeName, removed } from "./DevicesDialog";

const calls: string[] = [];
const saved: [string, string][] = [];
vi.mock("./api", async (real) => ({
  ...(await real<typeof import("./api")>()),
  api: async (method: string, path: string) => {
    calls.push(`${method} ${path}`);
    if (path.endsWith("/tags"))
      return {
        tags: [
          { tag: "tank.level", kind: "analog", writable: false },
          { tag: "start", kind: "binary", writable: true },
        ],
      };
    return { configs: { rtu1: "<a/>", fep1: "<b/>" } };
  },
  saveText: (text: string, name: string) => saved.push([name, text]),
}));
const edit = vi.fn(async () => {});
let open: object;
vi.mock("./store", () => ({ useStore: () => ({ state: { open }, edit }), say: String }));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  calls.length = saved.length = 0;
  edit.mockClear();
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const show = (devices: Device[], issues: object[] = []) => {
  open = { name: "d", rev: 1, diagram: { devices }, issues };
  return act(async () => root.render(createElement(DevicesDialog, { onClose() {} })));
};
const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent!.trim() === label) as HTMLButtonElement;
const click = (label: string) => act(async () => button(label).click());
const box = (tag: string) => [...host.querySelectorAll<HTMLLabelElement>("label.devtag")].find((l) => l.textContent!.startsWith(tag))!.querySelector("input")!;
const type = (el: HTMLInputElement | HTMLSelectElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, value);
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
  });
const input = (label: string) => host.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
const sent = () => (edit.mock.calls[0] as unknown as [{ op: string; devices: Device[] }[]])[0][0]!;

const rtu: Device = { name: "rtu1", kind: "rtu", protocol: "modbus", points: [{ tag: "gone", at: 0 }] };
const fep: Device = { name: "fep1", kind: "fep", protocol: "dnp3", polls: ["rtu1"] };

describe("DevicesDialog", () => {
  it("adds an RTU with every published tag and a FEP that polls it, and saves them in one op", async () => {
    await show([]);
    expect(calls).toEqual(["GET /api/diagrams/d/devices/tags"]);
    expect(button("Save").disabled).toBe(true);
    await click("+ RTU");
    await click("Add all published");
    await type(input("Maximum of tank.level"), "5");
    await click("+ FEP");
    await act(async () => box("rtu1").click());
    expect(button("Download all").disabled).toBe(true); // what is not saved cannot be downloaded
    await click("Save");
    expect(sent()).toEqual({
      op: "set_devices",
      devices: [
        { name: "rtu1", kind: "rtu", protocol: "modbus", points: [{ tag: "tank.level", max: 5 }, { tag: "start" }] },
        { name: "fep1", kind: "fep", protocol: "dnp3", polls: ["rtu1"] },
      ],
    });
  });

  it("filters the tags, marks one that is gone and keeps the numbers of those left", async () => {
    await show([rtu], [{ block: null, port: null, severity: "warning", message: "device `rtu1`: tag `gone` does not exist" }, { block: null, port: null, severity: "warning", message: "program `x` is not used by any plc block" }]);
    expect([...host.querySelectorAll('[aria-label="Device warnings"] li')].map((l) => l.textContent)).toEqual(["device `rtu1`: tag `gone` does not exist"]);
    expect(box("gone").checked).toBe(true);
    await type(input("Filter tags"), "STA");
    expect([...host.querySelectorAll("label.devtag .mono")].map((e) => e.textContent)).toEqual(["start"]);
    await act(async () => box("start").click());
    await click("Save");
    expect(sent().devices[0]!.points).toEqual([{ tag: "gone", at: 0 }, { tag: "start" }]);
  });

  it("downloads one config or all of them", async () => {
    await show([rtu, fep]);
    await click("Download rtu1.xml");
    expect(saved).toEqual([["rtu1.xml", "<a/>"]]);
    saved.length = 0;
    await click("Download all");
    expect(saved.map((s) => s[0])).toEqual(["rtu1.xml", "fep1.xml"]);
    expect(calls).toContain("POST /api/diagrams/d/devices/configs");
  });

  it("a rename through another device's name leaves what a FEP polls alone", async () => {
    await show([{ ...rtu, points: [] }, { ...rtu, name: "rtu2", points: [] }, { ...fep, polls: ["rtu2"] }]);
    const name = () => [...host.querySelectorAll("label.fld")].find((l) => l.textContent === "Name")!.querySelector("input")!;
    for (const text of ["rtu", "rtu2"]) await type(name(), text);
    expect(name().value).toBe("rtu2");
    expect(host.querySelector('[role="alert"]')!.textContent).toContain("still rtu");
    await type(name(), "rtu2b");
    await click("Save");
    expect(sent().devices.map((d) => d.name)).toEqual(["rtu2b", "rtu2", "fep1"]);
    expect(sent().devices[2]!.polls).toEqual(["rtu2"]);
  });

  it("takes names that differ only in case as one", async () => {
    await show([rtu, { ...rtu, name: "other" }]);
    const name = () => [...host.querySelectorAll("label.fld")].find((l) => l.textContent === "Name")!.querySelector("input")!;
    await type(name(), "Other");
    expect(host.querySelector('[role="alert"]')!.textContent).toContain("Another device");
    await type(name(), "RTU1");
    expect(host.querySelector('[role="alert"]')).toBeNull();
  });

  it("gives each new device a port of its own", async () => {
    await show([]);
    for (const add of ["+ RTU", "+ RTU", "+ FEP", "+ FEP"]) await click(add);
    await click("Save");
    expect(sent().devices.map((d) => d.listen)).toEqual([undefined, "tcp://0.0.0.0:503", undefined, "tcp://0.0.0.0:20001"]);
    expect(freeListen([{ ...rtu, listen: "tcp://10.0.0.1:20000" }], "dnp3")).toBe("tcp://0.0.0.0:20001");
  });

  it("keeps unsaved edits when the diagram changes under them, and says so", async () => {
    await show([rtu]);
    await click("+ FEP");
    open = { name: "d", rev: 2, diagram: { devices: [] }, issues: [] };
    await act(async () => root.render(createElement(DevicesDialog, { onClose() {} })));
    expect(button("fep1 FEP")).toBeDefined();
    expect(host.querySelector('[role="status"]')!.textContent).toContain("changed");
  });

  it("a rename and a removal follow into what a FEP polls", () => {
    expect(changed([rtu, fep], 0, { name: "a" })[1]!.polls).toEqual(["a"]);
    expect(changed([rtu, fep], 0, { protocol: "dnp3" })[1]).toBe(fep);
    expect(removed([rtu, fep], 0)).toEqual([{ ...fep, polls: [] }]);
    expect(removed([rtu, fep], 1)).toEqual([rtu]);
    expect(freeName([rtu], "rtu")).toBe("rtu2");
    expect(freeName([rtu], "fep")).toBe("fep1");
    expect(freeName([{ ...rtu, name: "RTU1" }], "rtu")).toBe("rtu2");
  });
});
