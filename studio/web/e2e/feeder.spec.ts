import { expect, test, type Page } from "@playwright/test";
import { json, node, openEditor, pick, removeDiagram, settled, stopRun } from "./helpers";

// Look inside a feeder block: the way in and out, the picture of the file, and what a run puts on it.
const NAME = "feeder-inside";
const make = async (request: import("@playwright/test").APIRequestContext, file: string) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
  const diagram = { version: 2, dt: 0.05, blocks: [{ id: "town", type: "feeder", params: { file }, at: [0, 0] }], wires: [] };
  expect((await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram } })).ok()).toBeTruthy();
};
const inside = (page: Page) => page.getByRole("region", { name: "Inside town" });
const bus = (page: Page, name: string) => page.locator(".fbus", { has: page.locator(".id", { hasText: new RegExp(`^${name}$`) }) });
const back = (page: Page) => page.getByRole("button", { name: "← Back" });

test.afterEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
});

test("double-click, Open, the right-click menu, Enter and the panel all go in; Back and the name go out", async ({ page, request }) => {
  await make(request, "ieee13.feeder.json");
  await openEditor(page);
  await pick(page, NAME);
  const town = node(page, "town");
  const ways: (() => Promise<void>)[] = [
    () => town.dblclick({ position: { x: 20, y: 12 } }),
    () => town.getByRole("button", { name: "Look inside town" }).click(),
    async () => {
      await town.click({ button: "right", position: { x: 20, y: 12 } });
      await page.getByRole("menuitem", { name: "Look inside" }).click();
    },
    async () => {
      await town.focus();
      await page.keyboard.press("Enter");
    },
    async () => {
      await town.click({ position: { x: 20, y: 12 } });
      await page.locator("aside.insp").getByRole("button", { name: "Look inside" }).click();
    },
  ];
  for (const [i, go] of ways.entries()) {
    await go();
    await expect(inside(page).locator(".fbus")).toHaveCount(16);
    await (i % 2 ? inside(page).getByRole("button", { name: NAME }) : back(page)).click();
    await expect(town).toBeVisible();
    await settled(page, ".react-flow__viewport");
  }
});

test("a run colours the buses, and an open switch puts out what is behind it", async ({ page, request }) => {
  await make(request, "ieee13.feeder.json");
  await openEditor(page);
  await pick(page, NAME);
  await node(page, "town").getByRole("button", { name: "Look inside town" }).click();
  await expect(inside(page)).toContainText("16 buses, 15 loads, 11 lines, 3 regulators, 2 transformers, 2 capacitors, 1 switch");
  await expect(inside(page)).toContainText("For looking only");
  await expect(bus(page, "675").locator(".pu")).toHaveText("");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(bus(page, "675").locator(".pu")).toHaveText(/^1\.0\d\d/);
  await expect(bus(page, "675")).not.toHaveClass(/dark|idle/);

  await page.getByLabel("Filter controls").fill("branch_671692.active");
  await page.getByRole("switch", { name: "branch_671692.active", exact: true }).click();
  for (const b of ["692", "675"]) await expect(bus(page, b).locator(".pu")).toHaveText("dark");
  await expect(bus(page, "671").locator(".pu")).toHaveText(/^1\.0\d\d/);
  await expect(page.locator(".flink", { hasText: "671692" })).toContainText("open");
  await page.locator('.react-flow__edge[data-id="branch_671692"]').focus();
  await page.keyboard.press("Enter");
  await expect(page.getByLabel("The picked part")).toContainText("switch 671692 · open");
});

test("the 123 bus feeder is one picture, and the search goes to a bus of it", async ({ page, request }) => {
  await make(request, "ieee123.feeder.json");
  await openEditor(page);
  await pick(page, NAME);
  await node(page, "town").getByRole("button", { name: "Look inside town" }).click();
  await expect(inside(page).locator(".fbus")).toHaveCount(132);
  const box = page.getByLabel("Find a bus");
  await box.fill("nowhere");
  await box.press("Enter");
  await expect(inside(page).getByRole("status")).toHaveText("No bus has “nowhere” in its name.");
  await box.fill("76");
  await box.press("Enter");
  await expect(page.getByLabel("The picked part")).toContainText("Bus 76");
  await expect(bus(page, "76").locator(".id")).toBeInViewport();
});

test("a run-only feeder model can be looked into, and a missing file says so", async ({ page, request }) => {
  await openEditor(page);
  await page.getByLabel("Diagram", { exact: true }).selectOption("ieee13");
  await page.getByRole("button", { name: "Look inside the feeder" }).click();
  await expect(page.locator(".fbus")).toHaveCount(16);
  await back(page).click();
  await expect(page.getByLabel("Model text")).toBeVisible();

  await make(request, "gone.feeder.json");
  await openEditor(page);
  await pick(page, NAME);
  await node(page, "town").getByRole("button", { name: "Look inside town" }).click();
  await expect(inside(page).getByRole("alert")).toContainText("gone.feeder.json");
});
