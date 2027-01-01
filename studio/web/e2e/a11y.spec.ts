import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { cleanup, views } from "./views.mjs";
import { json, openEditor, pick, plcDiagram, removeDiagram, stopRun, unfold } from "./helpers";

const HW = "a11y-hw";

// The one-line view arranges ieee9 on the server, and the views after it get that layout.
// Put the shipped diagram back when the file is done, so later specs start from it.
let shipped: unknown;
const studio = (playwright: { request: { newContext(o: object): Promise<import("@playwright/test").APIRequestContext> } }) =>
  playwright.request.newContext({ baseURL: test.info().project.use.baseURL, extraHTTPHeaders: json });
test.beforeAll(async ({ playwright }) => {
  const api = await studio(playwright);
  shipped = (await (await api.get("/api/diagrams/ieee9")).json()).diagram;
  await api.dispose();
});
test.afterAll(async ({ playwright }) => { // codespell:ignore afterall
  const api = await studio(playwright);
  await removeDiagram(api, "ieee9");
  expect((await api.post("/api/diagrams", { data: { name: "ieee9", diagram: shipped } })).ok()).toBeTruthy();
  expect((await (await api.get("/api/diagrams/ieee9")).json()).diagram).toEqual(shipped);
  await api.dispose();
});

// Axe, default rule set, on every main view in both themes. Every rule is on, heading-order included.
for (const view of views) {
  for (const theme of ["dark", "light"] as const) {
    test(`axe on ${view.name} (${theme})`, async ({ page }) => {
      test.setTimeout(120_000);
      try {
        await openEditor(page);
        // the view reloads the page; the toggle persists across reloads, so set the theme first
        if ((await page.evaluate(() => document.documentElement.dataset.theme)) !== theme) await page.getByLabel("Toggle theme").click();
        await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
        await view.open(page);
        await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
        const results = await new AxeBuilder({ page }).analyze();
        expect(results.violations.map((v) => ({ id: v.id, impact: v.impact, targets: v.nodes.map((n) => n.target.join(" ")) }))).toEqual([]);
      } finally {
        await cleanup(page);
      }
    });
  }
}

// Analyze with the Scenarios tab open and one outage scenario on it
test("axe on Analyze Scenarios", async ({ page, request }) => {
  test.setTimeout(120_000);
  try {
    await openEditor(page);
    await pick(page, "ieee9");
    await page.getByRole("button", { name: "▶ Run live" }).click();
    await page.getByRole("button", { name: "Analyze", exact: true }).click();
    await page.getByRole("tab", { name: "Scenarios" }).click();
    await page.getByLabel("Element").selectOption("branch-1_4-5");
    await page.getByRole("button", { name: "Add edit" }).click();
    await page.getByRole("button", { name: "Run scenario" }).click();
    await unfold(page);
    await expect(page.getByRole("table", { name: "Bus changes" })).toBeVisible();
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations.map((v) => ({ id: v.id, impact: v.impact, targets: v.nodes.map((n) => n.target.join(" ")) }))).toEqual([]);
  } finally {
    await request.put("/api/diagrams/ieee9/analyze/scenarios", { headers: json, data: { scenarios: [] } });
    await stopRun(request, "ieee9");
  }
});

// the pictures of an analysis: an OPF on the diagram, and the two answers of Safety
for (const theme of ["dark", "light"] as const) {
  test(`axe on the OPF and Safety pictures (${theme})`, async ({ page, request }) => {
    test.setTimeout(120_000);
    const clean = async () => expect((await new AxeBuilder({ page }).analyze()).violations.map((v) => ({ id: v.id, targets: v.nodes.map((n) => n.target.join(" ")) }))).toEqual([]);
    try {
      await openEditor(page);
      if ((await page.evaluate(() => document.documentElement.dataset.theme)) !== theme) await page.getByLabel("Toggle theme").click();
      await pick(page, "ieee9");
      await page.getByRole("button", { name: "▶ Run live" }).click();
      await page.getByRole("button", { name: "Analyze", exact: true }).click();
      await page.getByRole("tab", { name: "OPF" }).click();
      await page.getByRole("radio", { name: "AC" }).check();
      await page.getByRole("button", { name: "Run OPF" }).click();
      await unfold(page);
      await page.getByRole("region", { name: "What one more MW costs at each bus" }).getByRole("button", { name: /^bus-1/ }).click();
      await clean();
      await stopRun(request, "ieee9");
      await pick(page, "tank-start-stop");
      await page.getByRole("button", { name: "Analyze", exact: true }).click();
      await page.getByRole("button", { name: "Find the weak moments" }).click();
      await expect(page.locator(".strips")).toBeVisible();
      await page.getByRole("button", { name: "Find the time left" }).click();
      await expect(page.locator(".lefts")).toBeVisible();
      await unfold(page);
      await clean();
    } finally {
      await stopRun(request, "ieee9");
    }
  });
}

// Tab from the page start reaches each main control within a bound. Observed worst case 14 presses (Toggle theme, after the Range button was added), plus 4.
const MAX = 18;
const controls: [string, (p: Page) => ReturnType<Page["locator"]>][] = [
  ["Diagram", (p) => p.getByLabel("Diagram", { exact: true })],
  ["Arrange", (p) => p.getByRole("button", { name: /^Arrange/ })],
  ["Simulate", (p) => p.getByRole("button", { name: "Simulate" })],
  ["Run live", (p) => p.getByRole("button", { name: "▶ Run live" })],
  ["Hardware mode", (p) => p.getByRole("button", { name: "Hardware mode" })],
  ["Toggle theme", (p) => p.getByLabel("Toggle theme")],
  ["Search blocks", (p) => p.getByLabel("Search blocks")],
];

test.describe("keyboard", () => {
  test.afterEach(async ({ request }) => {
    await stopRun(request, "lock-and-dam");
    await stopRun(request, "ieee9");
    await removeDiagram(request, HW);
  });

  test("Tab reaches each main control within the bound", async ({ page, request }) => {
    // a diagram with a LabJack block, so the Hardware mode control shows (no device is touched; the diagram is never run)
    await removeDiagram(request, HW);
    const diagram = {
      version: 2,
      dt: 0.05,
      blocks: [
        { id: "t", type: "labjack_t4", params: { endpoint: "127.0.0.1:5020" } },
        { id: "v", type: "constant", params: { value: 2.5 } },
        { id: "o", type: "output", params: { tag: "yy", kind: "analog" } },
      ],
      wires: [
        { from: "t.ain0", to: "o.in" },
        { from: "v.out", to: "t.dac0" },
      ],
    };
    expect((await request.post("/api/diagrams", { headers: json, data: { name: HW, diagram } })).ok()).toBeTruthy();
    await openEditor(page);
    await page.getByLabel("Diagram", { exact: true }).selectOption(HW);
    await expect(page.locator(".react-flow__node").first()).toBeVisible();
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    const seen: Record<string, number> = {};
    for (let i = 1; i <= MAX; i++) {
      await page.keyboard.press("Tab");
      for (const [name, loc] of controls) {
        if (!(name in seen) && (await loc(page).evaluate((el) => el === document.activeElement))) seen[name] = i;
      }
    }
    console.log("tab presses", JSON.stringify(seen));
    expect(Object.keys(seen).sort()).toEqual(controls.map(([n]) => n).sort());
  });

  test("Enter or Space opens Arrange, Simulate and Run live", async ({ page }) => {
    await openEditor(page);
    await page.getByLabel("Diagram", { exact: true }).selectOption("lock-and-dam");
    await expect(page.locator(".react-flow__node").first()).toBeVisible();

    const arrange = page.getByRole("button", { name: /^Arrange/ });
    await arrange.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("menuitem", { name: "One-line" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menuitem", { name: "One-line" })).toHaveCount(0);

    await page.getByRole("button", { name: "Simulate" }).focus();
    await page.keyboard.press("Space");
    await expect(page.getByLabel("Seconds", { exact: true })).toBeVisible();

    await page.getByRole("button", { name: "▶ Run live" }).focus();
    await page.keyboard.press("Enter");
    await expect(page.locator(".pill.live")).toBeVisible();
  });
});

test("on a plc diagram the Ladder button is reached within the Tab bound too", async ({ page, request }) => {
  const name = "a11y-plc";
  await plcDiagram(request, name);
  try {
    await openEditor(page);
    await page.getByLabel("Diagram", { exact: true }).selectOption(name);
    await expect(page.locator(".react-flow__node").first()).toBeVisible();
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    const all: typeof controls = [...controls.filter(([n]) => n !== "Hardware mode"), ["Ladder", (p) => p.getByRole("button", { name: "Ladder", exact: true })]];
    const seen: Record<string, number> = {};
    for (let i = 1; i <= MAX; i++) {
      await page.keyboard.press("Tab");
      for (const [n, loc] of all) {
        if (!(n in seen) && (await loc(page).evaluate((el) => el === document.activeElement))) seen[n] = i;
      }
    }
    console.log("tab presses (plc)", JSON.stringify(seen));
    expect(Object.keys(seen).sort()).toEqual(all.map(([n]) => n).sort());
  } finally {
    await removeDiagram(request, name);
  }
});
