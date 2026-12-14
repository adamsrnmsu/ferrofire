import { expect, test, type Page } from "@playwright/test";
import { KIND } from "../src/analyze";
import { json, openEditor, pick, stopRun } from "./helpers";

// 400 MW on bus 5 converges with low voltage and thermal violations (tests/studio_analyze.rs BUS5_LOAD)
const BUS5_LOAD = 400;

test.afterEach(async ({ request }) => {
  await stopRun(request, "ieee9");
  await stopRun(request, "tank-start-stop");
});

async function analyze(page: Page) {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await expect(page.getByRole("table", { name: "Buses" }).locator("tbody tr")).toHaveCount(9);
}

test("Analyze shows the ieee9 report", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Violations" }).click();
  await expect(page.getByText("No violations")).toBeVisible();
  // the tab and its panel point at each other, and Analyze again is not a tab
  await expect(page.getByRole("tab", { name: "Violations" })).toHaveAttribute("aria-controls", "analyze-Violations");
  await expect(page.getByRole("tabpanel", { name: "Violations" })).toBeVisible();
  await expect(page.getByRole("tablist").getByRole("button", { name: "Analyze again" })).toHaveCount(0);
});

test("Left, Right, Home and End move between the Power views", async ({ page }) => {
  await analyze(page);
  const tab = (n: string) => page.getByRole("tab", { name: n });
  await tab("Buses").focus();
  await expect(tab("Buses")).toHaveAttribute("tabindex", "0");
  await expect(tab("Branches")).toHaveAttribute("tabindex", "-1");
  await page.keyboard.press("ArrowRight");
  await expect(tab("Branches")).toBeFocused();
  await expect(tab("Branches")).toHaveAttribute("aria-selected", "true");
  await expect(tab("Branches")).toHaveAttribute("tabindex", "0");
  await expect(tab("Buses")).toHaveAttribute("tabindex", "-1");
  await page.keyboard.press("End");
  await expect(tab("N-1")).toBeFocused();
  await page.keyboard.press("ArrowRight"); // wraps to the first
  await expect(tab("Buses")).toBeFocused();
  await page.keyboard.press("ArrowLeft"); // wraps to the last
  await expect(tab("N-1")).toBeFocused();
  await page.keyboard.press("Home");
  await expect(tab("Buses")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("tabpanel", { name: "Buses" })).toBeVisible();
});

test("Analyze closes when the run stops", async ({ page, request }) => {
  await analyze(page);
  await stopRun(request, "ieee9");
  await expect(page.getByRole("heading", { name: "Analyze" })).toHaveCount(0);
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.getByRole("button", { name: "Analyze", exact: true })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Analyze" })).toHaveCount(0);
});

test("A violation opens its tags in the plot", async ({ page, request }) => {
  await analyze(page);
  const w = await request.post("/api/diagrams/ieee9/run/writes", { headers: json, data: { writes: [{ tag: "bus-5.load_mw", value: BUS5_LOAD }] } });
  expect(w.ok()).toBeTruthy();
  await page.getByRole("tab", { name: "Violations" }).click();
  const rows = page.getByRole("table", { name: "Violations" }).locator("tbody tr");
  // the write lands on a later step, so ask again until the case shows it
  await expect(async () => {
    await page.getByRole("button", { name: "Analyze again" }).click();
    await expect(rows.first()).toBeVisible({ timeout: 1000 });
  }).toPass();
  const first = rows.first();
  const [kind = "", element = ""] = await first.locator("td").allTextContents();
  await first.getByRole("button", { name: "plot" }).click();
  await page.getByText("Tags (", { exact: false }).click();
  const picked = (await page.locator(".picker label:has(input:checked)").allTextContents()).map((t) => t.trim()).sort();
  const rep = await (await request.post("/api/diagrams/ieee9/analyze/power", { headers: json, data: {} })).json();
  const v = rep.violations.find((x: { kind: string; element: string }) => x.element === element && x.kind === Object.keys(KIND).find((k) => KIND[k] === kind));
  expect(v, `violation ${kind} ${element}`).toBeTruthy();
  expect(picked).toEqual([...v.tags].sort());
});

test("N-1 lists the outages", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Run N-1" }).click();
  // 9 branches and the 2 generators that are not on the reference bus
  await expect(page.getByRole("table", { name: "Outages" }).locator("tbody tr")).toHaveCount(11);
  await expect(page.getByRole("table", { name: "Outages" }).locator("thead th")).toContainText(["Islands", "New violations"]);
});

test("A refused N-1 keeps the base report and shows the error", async ({ page }) => {
  await analyze(page);
  await page.route("**/analyze/power", (r) =>
    r.fulfill({ status: 409, contentType: "application/json", body: JSON.stringify({ error: "An N-1 is already running. Try again when it ends." }) }),
  );
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Run N-1" }).click();
  await expect(page.getByRole("alert")).toContainText("An N-1 is already running");
  await page.getByRole("tab", { name: "Buses" }).click();
  await expect(page.getByRole("table", { name: "Buses" }).locator("tbody tr")).toHaveCount(9);
});

test("A diagram with no power model shows the server's reason", async ({ page }) => {
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveText("No power model in this diagram");
});
