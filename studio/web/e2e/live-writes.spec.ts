import { expect, test } from "@playwright/test";
import { json, node, openEditor, pick, removeDiagram, stopRun } from "./helpers";

test.describe.configure({ mode: "serial" });
test.afterEach(({ request }) => stopRun(request, "lock-and-dam"));

const level = async (page: import("@playwright/test").Page) =>
  Number(/level=([\d.]+)/.exec((await node(page, "chamber").locator(".vals").textContent()) ?? "")?.[1] ?? "NaN");

test("a number control writes, the event log records it and the chamber fills", async ({ page }) => {
  await openEditor(page);
  await pick(page, "lock-and-dam");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await page.getByLabel("Filter controls").fill("fill");
  const v0 = await level(page);
  expect(v0).toBeGreaterThan(0);
  // the one deliberate fixed wait in the suite: proving nothing happens has no event to wait for,
  // so the level is sampled across 3 s with no write issued
  await page.waitForTimeout(3000);
  expect(await level(page)).toBeLessThanOrEqual(v0 + 0.01);
  const cmd = page.getByRole("spinbutton", { name: "fill_valve.cmd" });
  await cmd.fill("1");
  await cmd.press("Tab");
  await expect(page.getByLabel("Event log")).toContainText("write fill_valve.cmd = 1");
  await expect.poll(() => level(page), { timeout: 30_000 }).toBeGreaterThan(v0);
});

test("stop returns to the run button", async ({ page }) => {
  await openEditor(page);
  await pick(page, "lock-and-dam");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await page.getByRole("button", { name: "■ Stop" }).click();
  await expect(page.locator(".pill.live")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "▶ Run live" })).toBeVisible();
});

const SENSOR = "fault-ui";
const diagram = {
  version: 2,
  dt: 0.1,
  blocks: [
    { id: "c", type: "constant", params: { value: 5 }, at: [0, 0] },
    { id: "s1", type: "sensor", params: { min: 0, max: 10 }, at: [220, 0] },
    { id: "o", type: "output", params: { tag: "meas" }, at: [440, 0] },
  ],
  wires: [
    { from: "c.out", to: "s1.in" },
    { from: "s1.out", to: "o.in" },
  ],
};

test("a sensor's fault tag is a mode select, and the node shows a badge while it is not ok", async ({ page, request }) => {
  await removeDiagram(request, SENSOR);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: SENSOR, diagram } })).ok()).toBeTruthy();
  try {
    await openEditor(page);
    await pick(page, SENSOR);
    await node(page, "s1").click();
    await expect(page.getByText("Fault tag s1.fault")).toContainText("1 stuck");
    await page.getByRole("button", { name: "▶ Run live" }).click();
    await expect(page.locator(".pill.live")).toBeVisible();
    await expect(node(page, "s1").locator(".fault")).toHaveCount(0);
    const sel = page.getByRole("combobox", { name: "s1.fault" });
    await expect(sel.locator("option")).toHaveText(["ok", "stuck", "fail_high", "fail_low", "drift"]);
    await sel.selectOption("fail_high");
    await expect(page.getByLabel("Event log")).toContainText("write s1.fault = 2");
    await expect(node(page, "s1").locator(".fault")).toHaveText(/fail_high/);
    await sel.selectOption("ok");
    await expect(node(page, "s1").locator(".fault")).toHaveCount(0);
  } finally {
    await stopRun(request, SENSOR);
    await removeDiagram(request, SENSOR);
  }
});
