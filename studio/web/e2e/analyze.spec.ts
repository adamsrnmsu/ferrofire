import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { KIND } from "../src/analyze";
import { json, node, openEditor, pick, stopRun, unfold } from "./helpers";

// 400 MW on bus 5 converges with low voltage and thermal violations (tests/studio_analyze.rs BUS5_LOAD)
const BUS5_LOAD = 400;

test.afterEach(async ({ request }) => {
  await stopRun(request, "ieee9");
  await stopRun(request, "ieee13");
  await stopRun(request, "tank-start-stop");
  for (const n of ["ieee9", "tank-start-stop"]) await request.put(`/api/diagrams/${n}/analyze/scenarios`, { headers: json, data: { scenarios: [] } });
});

async function analyze(page: Page) {
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await unfold(page);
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
  await expect(tab("OPF")).toBeFocused();
  await page.keyboard.press("ArrowRight"); // wraps to the first
  await expect(tab("Buses")).toBeFocused();
  await page.keyboard.press("ArrowLeft"); // wraps to the last
  await expect(tab("OPF")).toBeFocused();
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
  await unfold(page);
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
  await unfold(page);
  await expect(page.getByRole("table", { name: "Buses" }).locator("tbody tr")).toHaveCount(9);
});

test("A diagram with no power model shows the server's reason", async ({ page }) => {
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveText("No power model in this diagram");
});

// ieee13 with vmin 0.99 and vmax 1.0 (tests/fixtures/feeder/ieee13.e2e.yaml) has voltage violations; its fixture has 41 phase nodes
async function analyzeFeeder(page: Page) {
  await openEditor(page);
  // a feeder model has no blocks, so there is no canvas to wait for
  await page.getByLabel("Diagram", { exact: true }).selectOption("ieee13");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  // the first report can come before the feeder has solved: ask again until it says so
  const rows = page.getByRole("table", { name: "Nodes" }).locator("tbody tr");
  await expect(async () => {
    await page.getByRole("button", { name: "Analyze again" }).click();
    await expect(page.getByText("The feeder is still solving")).toHaveCount(0, { timeout: 1000 });
    await unfold(page);
    await expect(rows).toHaveCount(41, { timeout: 1000 });
  }).toPass();
}

test("Analyze shows the ieee13 feeder report", async ({ page }) => {
  await analyzeFeeder(page);
  const tabs = page.getByRole("tablist", { name: "Power views" }).getByRole("tab");
  await expect(tabs).toHaveText(["Nodes", "Elements", "Violations"]);
  await expect(page.getByText("0.990 to 1.000 pu")).toBeVisible();
  await page.getByRole("tab", { name: "Elements" }).click();
  await unfold(page);
  await expect(page.getByRole("table", { name: "Elements" }).locator("tbody tr").first()).toBeVisible();
  // the keys of the tab list work for the feeder views too: the last view is Violations, and it wraps
  await page.getByRole("tab", { name: "Elements" }).focus();
  await page.keyboard.press("End");
  await expect(page.getByRole("tab", { name: "Violations" })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("tab", { name: "Nodes" })).toBeFocused();
});

test("A feeder violation opens its tags in the plot", async ({ page, request }) => {
  await analyzeFeeder(page);
  await page.getByRole("tab", { name: "Violations" }).click();
  const first = page.getByRole("table", { name: "Violations" }).locator("tbody tr").first();
  await expect(first).toBeVisible();
  const [kind = "", element = ""] = await first.locator("td").allTextContents();
  await first.getByRole("button", { name: "plot" }).click();
  await page.getByText("Tags (", { exact: false }).click();
  const picked = (await page.locator(".picker label:has(input:checked)").allTextContents()).map((t) => t.trim()).sort();
  const rep = await (await request.post("/api/diagrams/ieee13/analyze/power", { headers: json, data: {} })).json();
  const v = rep.violations.find((x: { kind: string; element: string }) => x.element === element && x.kind === Object.keys(KIND).find((k) => KIND[k] === kind));
  expect(rep.converged).toBe(true);
  expect(v, `violation ${kind} ${element}`).toBeTruthy();
  expect(v.tags.length).toBeGreaterThan(0);
  expect(picked).toEqual([...v.tags].sort());
});

async function outage(page: Page) {
  await page.getByRole("tab", { name: "Scenarios" }).click();
  await page.getByLabel("Element").selectOption("branch-1_4-5");
  await page.getByRole("button", { name: "Add edit" }).click();
  await page.getByRole("button", { name: "Run scenario" }).click();
}

test("An outage scenario shows the change against the base", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Scenarios" }).click();
  await page.getByLabel("Edit", { exact: true }).selectOption("Outage");
  await page.getByLabel("Element").selectOption("branch-1_4-5");
  await page.getByRole("button", { name: "Add edit" }).click();
  await page.getByRole("button", { name: "Run scenario" }).click();
  await unfold(page);
  await expect(page.getByRole("table", { name: "Bus changes" }).locator("tbody tr")).toHaveCount(9);
  await expect(page.getByRole("button", { name: "Remove branch-1_4-5 out", exact: true })).toBeVisible();
  await expect(page.getByText("Loading is against RATE_A.")).toBeVisible();
});

test("A scenario that does not converge shows the banner and no change table", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Scenarios" }).click();
  await page.getByLabel("Edit", { exact: true }).selectOption("Load growth");
  await page.getByLabel("Load factor").fill("1000");
  await page.getByRole("button", { name: "Add edit" }).click();
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "Power flow did not converge" })).toBeVisible();
  await expect(page.getByText("No change table: the scenario did not converge.")).toBeVisible();
  await expect(page.getByRole("table", { name: "Bus changes" })).toHaveCount(0);
});

test("A stale branch pick does not leak into a generator edit", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Scenarios" }).click();
  await page.getByLabel("Element").selectOption("branch-1_4-5");
  await page.getByLabel("Edit", { exact: true }).selectOption("Generator out");
  await page.getByRole("button", { name: "Add edit" }).click();
  await expect(page.locator("form li")).toHaveCount(1);
  await expect(page.locator("form li")).not.toContainText("branch-1_4-5");
});

test("The scenario list outlives a reload", async ({ page }) => {
  await analyze(page);
  await outage(page);
  await unfold(page);
  await expect(page.getByRole("table", { name: "Bus changes" })).toBeVisible();
  await page.reload();
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("tab", { name: "Scenarios" }).click();
  const remove = page.getByRole("button", { name: "Remove branch-1_4-5 out", exact: true });
  await expect(remove).toBeVisible();
  await remove.click();
  await expect(page.getByText("No scenarios yet")).toBeVisible();
  await page.reload();
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("tab", { name: "Scenarios" }).click();
  await expect(page.getByText("No scenarios yet")).toBeVisible();
});

test("An N-1 row runs as a scenario", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Run N-1" }).click();
  await unfold(page);
  await page.getByRole("button", { name: "Run branch-1_4-5 out as a scenario" }).click();
  await expect(page.getByRole("tab", { name: "Scenarios" })).toHaveAttribute("aria-selected", "true");
  await unfold(page);
  await expect(page.getByRole("table", { name: "Bus changes" }).locator("tbody tr")).toHaveCount(9);
});

test("A tag write on tank-start-stop previews from the initial state", async ({ page, request }) => {
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await page.getByRole("tab", { name: "Scenarios" }).click();
  // no power model: only the tag write is offered
  await expect(page.getByLabel("Edit", { exact: true }).locator("option")).toHaveText(["Tag write"]);
  await page.getByLabel("Tag", { exact: true }).selectOption("start");
  await page.getByLabel("Value").fill("true");
  await page.getByRole("button", { name: "Add edit" }).click();
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Preview from the initial state")).toBeVisible();
  await expect(page.locator(".pt", { hasText: "tank.level" })).toBeVisible();
  const run = await (await request.get("/api/diagrams/tank-start-stop/run", { headers: json })).json();
  expect(run.values.motor).toBe(0);
});

async function lowVoltage(page: Page, request: APIRequestContext) {
  const w = await request.post("/api/diagrams/ieee9/run/writes", { headers: json, data: { writes: [{ tag: "bus-5.load_mw", value: BUS5_LOAD }] } });
  expect(w.ok()).toBeTruthy();
  await expect(async () => {
    await page.getByRole("button", { name: "Analyze again" }).click();
    await expect(page.getByRole("table", { name: "Violations" }).locator("tbody tr").first()).toBeVisible({ timeout: 1000 });
  }).toPass();
}

test("Suggest fixes lists a fix and tries it as a scenario", async ({ page, request }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Violations" }).click();
  await lowVoltage(page, request);
  // the live case still settles after the write: a fix made for an earlier state may not clear the violation, so ask again
  await expect(async () => {
    await page.getByRole("tab", { name: "Power", exact: true }).click();
    await page.getByRole("button", { name: "Suggest fixes" }).click();
    await page.getByRole("button", { name: "Try as scenario" }).first().click();
    await expect(page.getByRole("tab", { name: "Scenarios" })).toHaveAttribute("aria-selected", "true");
    await expect(page.getByRole("table", { name: "Cleared violations" })).toBeVisible({ timeout: 2000 });
  }).toPass({ timeout: 40000 });
});

test("An N-1 row with violations offers fixes", async ({ page, request }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Violations" }).click();
  await lowVoltage(page, request);
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Run N-1" }).click();
  await unfold(page);
  const row = page.getByRole("table", { name: "Outages" }).locator("tbody tr", { has: page.getByRole("button", { name: /^Suggest fixes with/ }) }).first();
  const outage = (await row.locator("td").first().textContent()) ?? "";
  await row.getByRole("button", { name: /^Suggest fixes with/ }).click();
  await expect(page.getByRole("heading", { name: `Fixes with ${outage} out` })).toBeVisible();
});

test("The DC screen lists outages and checks one with AC", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Fast DC screen" }).click();
  await unfold(page);
  const rows = page.getByRole("table", { name: "DC screen" }).locator("tbody tr");
  await expect(rows).toHaveCount(9);
  await expect(rows.filter({ hasText: "Splits the grid" }).first()).toBeVisible();
  await page.getByRole("button", { name: "Check branch-1_4-5 out with AC" }).click();
  await expect(page.getByRole("tab", { name: "Scenarios" })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByText("branch-1_4-5 out").first()).toBeVisible();
});

test("A branch shows its sensitivity", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Branches" }).click();
  await page.getByRole("button", { name: "Sensitivity of branch-1_4-5" }).click();
  await expect(page.getByRole("heading", { name: "Sensitivity of branch-1_4-5" })).toBeVisible();
  await expect(page.getByText(/^Flow [\d.]+ MW from bus \d to bus \d$/)).toBeVisible();
  await unfold(page);
  for (const t of ["Buses", "Generators", "Outages"]) await expect(page.getByRole("table", { name: t })).toBeVisible();
});

test("short circuit shows every bus", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Short circuit" }).click();
  await unfold(page);
  await expect(page.getByRole("table", { name: "Short circuit" }).locator("tbody tr")).toHaveCount(9);
  await expect(page.getByText(/^Typical values used for/)).toBeVisible();
});

test("the Stability view draws the PV and QV curves", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "Stability" }).click();
  await expect(page.getByRole("button", { name: "QV curve" })).toBeDisabled();
  await page.getByRole("button", { name: "PV curve" }).click();
  await expect(page.getByText(/^Load can grow by \d+ MW \(\d+ percent\) before the voltage collapses\. The weakest bus is bus-\d+\.$/)).toBeVisible();
  await expect(page.getByText("Generator limits are not used. The real margin can be smaller.")).toBeVisible();
  await expect(page.getByRole("img", { name: "PV curve" })).toBeVisible();
  await expect(page.getByLabel("QV bus").locator("option")).toHaveCount(6); // the PQ buses of ieee9
  await page.getByRole("button", { name: "QV curve" }).click();
  await expect(page.getByRole("img", { name: /^QV curve of bus-/ })).toBeVisible();
  await expect(page.getByText(/before the voltage collapses\.$|has no reactive power margin\.$/).last()).toBeVisible();
});

test("the OPF view runs the cheapest dispatch", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "OPF" }).click();
  await page.getByRole("button", { name: "Run OPF" }).click();
  await unfold(page);
  await expect(page.getByText(/^Total cost: \d+\.\d\d \$\/h\. Solved in \d+ iterations\.$/)).toBeVisible();
  await expect(page.getByRole("table", { name: "Dispatch" }).locator("tbody tr")).toHaveCount(3);
});

test("the OPF view runs the AC OPF when AC is chosen", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "OPF" }).click();
  await expect(page.getByRole("radio", { name: "DC" })).toBeChecked();
  await page.getByRole("radio", { name: "DC" }).press("ArrowRight");
  await expect(page.getByRole("radio", { name: "AC" })).toBeChecked();
  await page.getByRole("button", { name: "Run OPF" }).click();
  await unfold(page);
  await expect(page.getByText(/^AC OPF: losses, reactive power and voltage limits\. Branch losses \d+\.\d\d MW\.$/)).toBeVisible();
  await expect(page.getByRole("table", { name: "Dispatch" }).locator("thead th")).toHaveCount(9);
  await expect(page.getByRole("table", { name: "Prices" }).locator("tbody tr")).toHaveCount(9);
});

test("the OPF answers first, colours the diagram, and a result marks its block", async ({ page }) => {
  await analyze(page);
  await expect(page.getByLabel("Colours of the result")).toContainText("Voltage (pu)");
  await page.getByRole("tab", { name: "OPF" }).click();
  // no OPF yet, so nothing of the other views is left on the blocks
  await expect(page.getByLabel("Colours of the result")).toHaveCount(0);
  await page.getByRole("radio", { name: "AC" }).check();
  await page.getByRole("button", { name: "Run OPF" }).click();
  await expect(page.getByText(/^The cheapest way to carry this load costs \d+\.\d\d \$\/h\.$/)).toBeVisible();
  await expect(page.getByRole("table", { name: "Dispatch" })).toHaveCount(0); // folded
  await expect(page.getByLabel("Colours of the result")).toContainText("Price ($/MWh)");
  await expect(page.getByLabel("Colours of the result")).toContainText("Line loading");
  // the price on the block is the price in the panel, and all the buses are in view
  const row = page.getByRole("region", { name: "What one more MW costs at each bus" }).getByRole("button", { name: /^bus-9/ });
  const price = ((await row.locator(".rt").textContent()) ?? "").replace(" $/MWh", "");
  await expect(node(page, "bus_9").locator(".spot")).toHaveText(price);
  for (const id of ["bus_1", "bus_5", "bus_9"]) await expect(node(page, id)).toBeInViewport();
  await row.click();
  await expect(row).toHaveAttribute("aria-pressed", "true");
  await expect(node(page, "bus_9").locator(".node.picked")).toBeVisible();
  await page.getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.locator(".node.paint")).toHaveCount(0);
});

test("a result that colours only the lines still shows the buses, clear of the key", async ({ page }) => {
  await analyze(page);
  await page.getByRole("tab", { name: "N-1" }).click();
  await page.getByRole("button", { name: "Run N-1" }).click();
  await expect(page.getByLabel("Colours of the result")).toContainText("Fullest line when this part goes out");
  const clear = async (id: string) => {
    const [n, k] = [(await node(page, id).boundingBox())!, (await page.getByLabel("Colours of the result").boundingBox())!];
    return n.y > k.y + k.height;
  };
  for (const id of ["bus_5", "bus_6", "bus_3"]) await expect.poll(() => clear(id)).toBe(true);
});

test("Safety needs no run: it compares two rules and finds the time to act", async ({ page }) => {
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await page.getByRole("button", { name: "Analyze", exact: true }).click();
  await expect(page.getByRole("tab", { name: "Safety" })).toHaveAttribute("aria-selected", "true");
  await page.getByLabel("Rule name").fill("Wrong");
  await page.getByLabel("Rule", { exact: true }).fill("no_such_tag > 1");
  await page.getByRole("button", { name: "Add rule" }).click();
  await page.getByRole("button", { name: "Find the weak moments" }).click();
  // the rule that cannot be read says why, and the others have their answer
  await expect(page.locator(".strip [role=alert]")).toContainText("no_such_tag");
  await expect(page.getByRole("button", { name: /one write is enough: \d+ of \d+ moments$/ }).first()).toBeVisible();
  await expect(page.getByText(/one write is enough, at \d+ of \d+ moments\./)).toBeVisible();
  await page.getByRole("button", { name: "Find the time left" }).click();
  await expect(page.getByRole("region", { name: "Time to act" }).locator(".answer")).toHaveText(/^(A person|Nobody)/);
  await expect(page.locator(".limitline")).toBeVisible();
});
