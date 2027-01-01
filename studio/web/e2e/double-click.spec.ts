import { expect, test } from "@playwright/test";
import { json, node, openEditor, pick, removeDiagram, stopRun } from "./helpers";

const NAME = "dblclick";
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

test.describe.configure({ mode: "serial" });
test.beforeEach(async ({ request, page }) => {
  await removeDiagram(request, NAME);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, NAME);
});
test.afterEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
});

const viewport = (page: import("@playwright/test").Page) => page.locator(".react-flow__viewport").getAttribute("style");

test("double-click on a sensor focuses its first visible parameter; the canvas does not zoom; a plain click does not take focus", async ({ page }) => {
  await node(page, "s1").click();
  await expect(page.locator(".insp h2")).toHaveText("s1");
  await expect(page.locator(".insp table input").first()).not.toBeFocused();
  const before = await viewport(page);
  await node(page, "s1").dblclick();
  const first = page.locator(".insp table input").first();
  await expect(first).toBeFocused();
  await expect(first).toBeInViewport();
  await expect(page.getByLabel("Filter parameters")).toBeVisible();
  expect(await viewport(page)).toBe(before);
  await expect(page.locator(".insp [role=status]")).toHaveText(/^Editing s1\s?$/);
  // the filter narrows the long table; clearing it restores every row
  const shownRows = () => page.locator(".insp table tr:not([hidden]) input");
  const rows = await shownRows().count();
  await page.getByLabel("Filter parameters").fill("fault");
  expect(await shownRows().count()).toBeLessThan(rows);
  await page.getByLabel("Filter parameters").fill("");
  await expect(shownRows()).toHaveCount(rows);
});

test("with Lessons open a double-click shows the inspector", async ({ page }) => {
  await page.getByRole("button", { name: "Lessons", exact: true }).click();
  await expect(page.getByLabel("Lessons", { exact: true })).toBeVisible();
  await node(page, "s1").dblclick();
  await expect(page.getByLabel("Lessons", { exact: true })).toHaveCount(0);
  await expect(page.locator(".insp h2")).toHaveText("s1");
  await expect(page.locator(".insp table input").first()).toBeFocused();
});

test("during a live run it selects and says to stop the run", async ({ page }) => {
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  // the canvas gets smaller when the plots open, and a double-click in that moment misses the block
  await expect(async () => {
    await node(page, "s1").dblclick();
    await expect(page.getByText("Stop the run to edit parameters.")).toBeVisible({ timeout: 500 });
  }).toPass({ timeout: 5000 });
});

test("Enter on a focused node goes to its parameters", async ({ page }) => {
  await node(page, "s1").focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".insp table input").first()).toBeFocused();
});
