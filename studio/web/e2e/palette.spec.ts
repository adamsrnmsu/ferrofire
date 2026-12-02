import { expect, test } from "@playwright/test";
import { auth, json, openEditor, pick, removeDiagram } from "./helpers";

test.describe.configure({ mode: "serial" });
const NAME = "palettecopy";

test.beforeEach(async ({ request, page }) => {
  await removeDiagram(request, NAME);
  const made = await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram: { version: 2, dt: 0.1, blocks: [], wires: [] } } });
  expect(made.ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, NAME);
});
test.afterEach(async ({ request }) => removeDiagram(request, NAME));

const groups = (page: import("@playwright/test").Page) => page.locator(".pal .grp").allTextContents();
const search = (page: import("@playwright/test").Page) => page.getByLabel("Search blocks");
const chips = (page: import("@playwright/test").Page) => page.locator(".pal .chip");

test("groups appear in the order power, frequency, ibr, control, signal, water, industrial", async ({ page }) => {
  const g = await groups(page);
  const known = ["power", "frequency", "ibr", "control", "signal", "water", "industrial"].filter((x) => g.includes(x));
  expect(known).toEqual(["power", "frequency", "ibr", "control", "signal", "water", "industrial"]);
  expect(g.slice(0, 7)).toEqual(known);
});

test("a search filters chips by name or doc and hides the other groups", async ({ page }) => {
  const all = await chips(page).count();
  await search(page).fill("water");
  await expect(page.locator(".pal .grp")).toHaveText(["water"]);
  const n = await chips(page).count();
  expect(n).toBeGreaterThan(0);
  expect(n).toBeLessThan(all);
  for (const c of await chips(page).all()) {
    const hay = ((await c.textContent()) + " " + (await c.getAttribute("title"))).toLowerCase().replaceAll("_", " ");
    expect(hay).toContain("water");
  }
});

test("underscore and space match alike: 'lead lag' finds lead_lag", async ({ page }) => {
  await search(page).fill("lead lag");
  await expect(page.locator(".pal .chip", { hasText: "lead lag" })).toHaveCount(1);
  await search(page).fill("lead_lag");
  await expect(page.locator(".pal .chip", { hasText: "lead lag" })).toHaveCount(1);
});

test("no match says so, and clearing the search restores every group", async ({ page }) => {
  const before = await groups(page);
  const count = await chips(page).count();
  await search(page).fill("zzqxnonsense");
  await expect(page.getByText("No block matches.")).toBeVisible();
  await expect(chips(page)).toHaveCount(0);
  await search(page).fill("");
  await expect(page.getByText("No block matches.")).toHaveCount(0);
  expect(await groups(page)).toEqual(before);
  await expect(chips(page)).toHaveCount(count);
});

test("clicking a chip adds a block to the diagram", async ({ page, request }) => {
  await expect(page.locator(".react-flow__node")).toHaveCount(0);
  await page.locator(".pal .chip", { hasText: "lead lag" }).click();
  await expect(page.locator(".react-flow__node")).toHaveCount(1);
  await expect.poll(async () => (await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json()).diagram.blocks.length).toBe(1);
});

test("dragging a chip onto the canvas adds a block", async ({ page }) => {
  await expect(page.locator(".react-flow__node")).toHaveCount(0);
  await page.locator(".pal .chip", { hasText: "lead lag" }).dragTo(page.locator(".react-flow__pane"), { targetPosition: { x: 300, y: 200 } });
  await expect(page.locator(".react-flow__node")).toHaveCount(1);
});
