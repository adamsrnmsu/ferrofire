import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { auth, json, node, openEditor, openLadder, pick, plcDiagram, program, programIssues, removeDiagram, stopRun } from "./helpers";

// 2x PNGs for a human to judge against a textbook ladder; written under test-results/ (not committed).
test.use({ deviceScaleFactor: 2 });
test.afterEach(({ request }) => stopRun(request, "tank-start-stop"));

test("the seal-in and timer rungs draw as a ladder", async ({ page }) => {
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await node(page, "plc1").click();
  await page.getByRole("button", { name: "Edit ladder", exact: true }).click();
  const svg = page.getByRole("img", { name: "Ladder diagram" });
  await expect(svg).toBeVisible();
  for (const t of ["Rung 001", "Rung 002"]) await expect(svg).toContainText(t);
  await expect(svg.locator("line.rail")).toHaveCount(2);
  // seal-in: NO start in parallel with NO motor, then NC stop, then the motor coil
  await expect(svg.getByRole("img", { name: "Rung 1, contact stop, normally closed, address %IX0.1" })).toBeVisible();
  await expect(svg.getByRole("img", { name: "Rung 2, timer t1, TON" })).toBeVisible();
  await expect(page.getByLabel("Program text")).toBeHidden(); // the JSON is behind "Advanced: JSON"
  await svg.screenshot({ path: "test-results/ladder-full.png" });
  for (const [name, rung] of [["seal-in", "r0"], ["timer", "r1"]] as const) {
    const boxes = await svg.locator(`g[data-path^="${rung}."]`).evaluateAll((gs) => gs.map((g) => g.getBoundingClientRect().toJSON()));
    const sb = await svg.boundingBox();
    const top = Math.min(...boxes.map((b) => b.top)) - 8;
    const bottom = Math.max(...boxes.map((b) => b.bottom)) + 8;
    await page.screenshot({ path: `test-results/ladder-${name}.png`, clip: { x: sb!.x, y: top, width: sb!.width, height: bottom - top } });
  }
});

test("power flows through the seal-in while the tank example runs", async ({ page, request }) => {
  const base = "/api/diagrams/tank-start-stop/run";
  expect((await request.post(base, { headers: auth, data: {} })).ok()).toBeTruthy();
  const w = await request.post(`${base}/writes`, { headers: json, data: { writes: [{ tag: "start", value: 1 }] } });
  expect(await w.json()).toEqual({ refused: [] });
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await page.getByRole("button", { name: "View ladder plc1" }).click();
  const svg = page.getByRole("group", { name: "Ladder diagram" });
  await expect(page.getByText("Pending changes")).toBeHidden();
  // start pressed: the rail, the seal-in and the motor coil are energized
  await expect(svg.locator("line.lw.on")).not.toHaveCount(0);
  await expect(svg.locator("ellipse.coilbody.on")).toHaveCount(1);
  await expect(svg.locator("line.sym.on")).not.toHaveCount(0);
  // the timer rung is idle (the level has not reached the limit) and its elapsed time is live
  await expect(svg.getByRole("group", { name: "Rung 2, timer t1, TON" })).toContainText(/ET \d+ ms/);
  await svg.screenshot({ path: "test-results/ladder-live.png" });
});

test("build the seal-in rung and a timer rung by clicking, from an empty program", async ({ page, request }) => {
  await plcDiagram(request, "e2e-ladder");
  await openLadder(page, "e2e-ladder");
  const svg = page.getByRole("img", { name: "Ladder diagram" });
  const slot = (path: string) => svg.locator(`g[data-path="${path}"]`);
  const tool = (name: string) => page.getByRole("button", { name, exact: true });
  const newTag = async (name: string, desc: string, kind?: "out") => {
    await page.getByRole("combobox", { name: "Tag" }).fill(name);
    await page.getByRole("option", { name: "New tag…" }).click();
    if (kind) await page.getByLabel("Kind").selectOption(kind);
    await page.getByLabel("Description").fill(desc);
    await page.getByRole("button", { name: "Create tag" }).click();
  };

  // rung 1: start, wrapped in a branch with motor beside it, then NC stop, then the motor coil
  await slot("r0.s0").click();
  await tool("NO contact").click();
  await newTag("start", "Start button");
  await expect(slot("r0.0")).toHaveAttribute("aria-current", "true");
  // a selected element must be valid ARIA for its role
  expect((await new AxeBuilder({ page }).include("svg.rungs").withRules(["aria-allowed-attr"]).analyze()).violations).toEqual([]);
  await expect(page.getByRole("application", { name: "Ladder editor" })).toBeFocused();
  await page.keyboard.press("b"); // the selected start is wrapped; the new empty leg is selected
  await tool("NO contact").click();
  await newTag("motor", "Motor run", "out");
  await slot("r0.s1").click();
  await tool("NC contact").click();
  await newTag("stop", "Stop button");
  await slot("r0.s2").click();
  await tool("Coil").click();
  await page.getByRole("combobox", { name: "Tag" }).fill("motor");
  await page.getByRole("option", { name: /^motor/ }).click();
  // rung 2: a TON then the alarm coil
  await tool("Add rung").click();
  await tool("TON").click();
  await slot("r1.s1").click();
  await tool("Coil").click();
  await newTag("alarm", "High level alarm", "out");

  const want = {
    vars: [
      { name: "start", address: "%IX0.0", type: "BOOL", desc: "Start button" },
      { name: "motor", address: "%QX0.0", type: "BOOL", desc: "Motor run" },
      { name: "stop", address: "%IX0.1", type: "BOOL", desc: "Stop button" },
      { name: "alarm", address: "%QX0.1", type: "BOOL", desc: "High level alarm" },
    ],
    rungs: [
      [{ parallel: [[{ contact: "start" }], [{ contact: "motor" }]] }, { contact: "stop", nc: true }, { coil: "motor" }],
      [{ timer: "TON", instance: "t1", preset_ms: 1000 }, { coil: "alarm" }],
    ],
  };
  await expect.poll(() => program(request, "e2e-ladder")).toEqual(want);
  expect(await programIssues(request, "e2e-ladder")).toEqual([]);
  await expect(slot("r1.1")).toHaveAttribute("aria-current", "true"); // the new alarm coil
  await expect(page.getByRole("application", { name: "Ladder editor" })).toBeFocused(); // focus returns after the selection: Escape needs it
  await page.keyboard.press("Escape");
  await expect(svg.locator("[aria-current=true]")).toHaveCount(0);
  await svg.screenshot({ path: "test-results/ladder-built.png" });
  for (const [name, rung] of [["seal-in", "r0"], ["timer", "r1"]] as const) {
    const boxes = await svg.locator(`g[data-path^="${rung}."]`).evaluateAll((gs) => gs.map((g) => g.getBoundingClientRect().toJSON()));
    const sb = await svg.boundingBox();
    const top = Math.min(...boxes.map((b) => b.top)) - 8;
    const bottom = Math.max(...boxes.map((b) => b.bottom)) + 8;
    await page.screenshot({ path: `test-results/ladder-built-${name}.png`, clip: { x: sb!.x, y: top, width: sb!.width, height: bottom - top } });
  }
  // the preset edits in place
  await slot("r1.0").click();
  await page.getByLabel("Preset (ms or TIME tag)").fill("3000");
  await page.getByLabel("Preset (ms or TIME tag)").press("Enter");
  await expect.poll(async () => ((await program(request, "e2e-ladder")) as typeof want).rungs[1]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: 3000 });
  await request.delete("/api/diagrams/e2e-ladder", { headers: json });
});

test("type a rung as Instruction List, apply it, the drawing shows it", async ({ page, request }) => {
  await plcDiagram(request, "e2e-ladder-il");
  const vars = [{ name: "start", type: "BOOL" }, { name: "lamp", type: "BOOL" }];
  const set = await request.post("/api/diagrams/e2e-ladder-il/ops", { headers: json, data: { ops: [{ op: "set_program", name: "main", program: { vars, rungs: [] } }] } });
  expect(set.ok(), await set.text()).toBeTruthy();
  await openLadder(page, "e2e-ladder-il");
  const svg = page.getByRole("img", { name: "Ladder diagram" });
  await page.getByText("Advanced: Instruction List").click();
  const il = page.locator("details", { hasText: "Advanced: Instruction List" });
  await il.getByLabel("Instruction List").fill("LD start\nST lamp");
  // drawn while typed, nothing saved yet
  await expect(svg.getByRole("img", { name: /coil lamp/ })).toBeVisible();
  await expect(page.getByRole("button", { name: "Add rung", exact: true })).toBeDisabled();
  expect(await program(request, "e2e-ladder-il")).toEqual({ vars, rungs: [] });
  await il.getByRole("button", { name: "Apply" }).click();
  await expect.poll(() => program(request, "e2e-ladder-il")).toEqual({ vars, rungs: [[{ contact: "start" }, { coil: "lamp" }]] });
  await expect(il.getByLabel("Instruction List")).toHaveValue("RUNG\nLD start\nST lamp");
  await expect(page.getByRole("button", { name: "Add rung", exact: true })).toBeEnabled();
  await expect(svg.getByRole("img", { name: /coil lamp/ })).toBeVisible();
  await removeDiagram(request, "e2e-ladder-il");
});

test("force an input mid-run: F shows and the coil lights; clear it", async ({ page, request }) => {
  const base = "/api/diagrams/tank-start-stop/run";
  expect((await request.post(base, { headers: auth, data: {} })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await page.getByRole("button", { name: "View ladder plc1" }).click();
  const svg = page.getByRole("group", { name: "Ladder diagram" });
  await expect(svg.locator("ellipse.coilbody.on")).toHaveCount(0);
  // start sits in the first leg of the seal-in: one click forces it on
  await svg.locator('g[data-path="r0.0.0.0"] .forcehit').click();
  await expect(svg.getByRole("button", { name: "Release force on start" })).toBeVisible();
  await expect(svg.locator("ellipse.coilbody.on")).toHaveCount(1);
  await svg.screenshot({ path: "test-results/ladder-forced.png" });
  await svg.getByRole("button", { name: "Release force on start" }).click();
  await expect(svg.locator("g.fmark")).toHaveCount(0);
  // the keyboard does the same: Enter forces, Enter on the F releases, Space on a coil forces
  const start = svg.getByRole("button", { name: "Force start: not forced" }).first();
  await start.focus();
  await page.keyboard.press("Enter");
  await expect(svg.locator("g.fmark")).toHaveCount(1);
  // the box is selected: its ring is drawn under the F badge, which is filled
  const css = (sel: string, prop: string) => svg.locator(sel).first().evaluate((e, p) => getComputedStyle(e).getPropertyValue(p), prop);
  expect(await css(".forcehit:focus-visible", "outline-style")).toBe("none");
  expect(await css(".forcehit:focus-visible", "stroke")).not.toBe("none");
  expect(await css(".fbox", "fill")).not.toBe("none");
  await page.keyboard.press("Tab");
  await expect(svg.getByRole("button", { name: "Release force on start" })).toBeFocused();
  expect((await new AxeBuilder({ page }).include("dialog").analyze()).violations).toEqual([]);
  await page.keyboard.press("Enter");
  await expect(svg.locator("g.fmark")).toHaveCount(0);
  await expect(start).toBeFocused();
  // a coil forces too: the alarm output, read as on
  await svg.locator('g[data-path="r1.2"] .forcehit').press("Space");
  await expect(svg.getByRole("button", { name: "Release force on alarm" })).toBeVisible();
  // with the dialog closed the live panel counts it and clears it
  await page.getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.locator(".pill.forced")).toHaveText("1 forced");
  await page.getByRole("button", { name: "Clear all forces" }).click();
  await expect(page.locator(".pill.forced")).toHaveCount(0);
  expect((await request.delete(base, { headers: json })).ok()).toBeTruthy();
});

test("export a program and import it back; a file outside the subset is refused", async ({ page, request }) => {
  await plcDiagram(request, "e2e-ladder-io");
  const xml = await (await request.get("/api/diagrams/tank-start-stop/programs/start_stop/tc6", { headers: auth })).text();
  await openLadder(page, "e2e-ladder-io");
  const dl = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export", exact: true }).click();
  expect((await dl).suggestedFilename()).toBe("main.xml");
  const input = page.locator('input[type="file"]');
  await input.setInputFiles({ name: "empty.xml", mimeType: "text/xml", buffer: bytes('<project xmlns="http://www.plcopen.org/xml/tc6_0201"><types><pous/></types></project>') });
  await expect(page.locator(".err")).toContainText("empty.xml is outside the supported ladder subset: ");
  expect(await program(request, "e2e-ladder-io")).toEqual({ vars: [], rungs: [] });
  await input.setInputFiles({ name: "tank.xml", mimeType: "text/xml", buffer: bytes(xml) });
  await expect(page.getByRole("dialog", { name: "Ladder main" })).toBeVisible();
  await expect(page.getByRole("img", { name: "Ladder diagram" })).toContainText("Rung 001");
});

// Playwright wants a Buffer; this project carries no node types, so reach it through globalThis
const bytes = (s: string) => (globalThis as unknown as { Buffer: { from(s: string): never } }).Buffer.from(s);

test("the ladder opens from the header, the plc node and the block menu", async ({ page, request }) => {
  await plcDiagram(request, "ladder-entries");
  try {
    await openEditor(page);
    await pick(page, "ladder-entries");
    const dialog = page.getByRole("application", { name: "Ladder editor" });
    // header
    await page.getByRole("button", { name: "Ladder", exact: true }).click();
    await expect(dialog).toBeVisible();
    await page.getByRole("button", { name: "Close", exact: true }).click();
    await expect(dialog).toBeHidden();
    // node button
    await page.getByRole("button", { name: "Edit ladder plc1" }).click();
    await expect(dialog).toBeVisible();
    await page.getByRole("button", { name: "Close", exact: true }).click();
    await expect(dialog).toBeHidden();
    // block menu
    await node(page, "plc1").click({ button: "right" });
    await page.getByRole("menuitem", { name: "Edit ladder" }).click();
    await expect(dialog).toBeVisible();
  } finally {
    await removeDiagram(request, "ladder-entries");
  }
});

test("the Ladder header button is absent on a diagram without a plc", async ({ page }) => {
  await openEditor(page);
  await pick(page, "ieee9");
  await expect(page.getByRole("button", { name: "Ladder", exact: true })).toHaveCount(0);
});

test("edit a rung during a run, apply it, and the new rung acts", async ({ page, request }) => {
  await plcDiagram(request, "e2e-online");
  const set = await request.post("/api/diagrams/e2e-online/ops", { headers: json, data: { ops: [{ op: "set_program", name: "main", program: { vars: [{ name: "lamp", type: "BOOL" }, { name: "idle", type: "BOOL" }], rungs: [[{ contact: "idle" }, { coil: "idle" }]] } }] } });
  expect(set.ok(), await set.text()).toBeTruthy();
  expect((await request.post("/api/diagrams/e2e-online/run", { headers: auth, data: {} })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, "e2e-online");
  await page.getByRole("button", { name: "View ladder plc1" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("group", { name: "Ladder diagram" })).toBeVisible();
  await dialog.getByRole("button", { name: "Add rung", exact: true }).click();
  await expect(dialog.getByText("Pending changes")).toBeVisible();
  // a new coil on rung 2: it has no contact, so it is true once the run has it
  await dialog.locator('g[data-path="r1.s0"]').click();
  await dialog.getByRole("button", { name: "Coil", exact: true }).click();
  await page.getByRole("combobox", { name: "Tag" }).fill("lamp");
  await page.getByRole("option", { name: /^lamp/ }).click();
  await expect(dialog.getByRole("img", { name: /coil lamp/ })).toBeVisible();
  await expect(dialog.locator("ellipse.coilbody.on")).toHaveCount(0);
  for (const scheme of ["dark", "light"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [w, h] of [[1280, 800], [390, 800]] as const) {
      await page.setViewportSize({ width: w, height: h });
      await page.screenshot({ path: `../../target/shots/online-pending-${scheme}-${w}.png` });
    }
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  expect((await new AxeBuilder({ page }).include(".ladder-pending").analyze()).violations).toEqual([]);
  await dialog.getByRole("button", { name: "Apply to run" }).press("Enter");
  await expect(dialog.getByText("Pending changes")).toBeHidden();
  await expect(dialog.locator("ellipse.coilbody.on")).toHaveCount(1);
  await page.screenshot({ path: "../../target/shots/online-applied-1280.png" });
  await stopRun(request, "e2e-online");
});

test("write Structured Text, see a type error at its line, fix it and Apply", async ({ page, request }) => {
  await plcDiagram(request, "e2e-st");
  await openLadder(page, "e2e-st");
  await page.getByRole("button", { name: "Write as Structured Text" }).click();
  const box = page.getByRole("textbox", { name: "Structured Text" });
  await expect(box).toHaveValue(/^PROGRAM main/);
  const good = await box.inputValue();
  expect(await programIssues(request, "e2e-st")).toEqual([]); // the template needs no wire
  const apply = page.getByRole("dialog").getByRole("button", { name: "Apply", exact: true }).first();

  await box.fill(good.replace("motor := start;", "motor := 1;"));
  await apply.click();
  await expect(page.getByRole("alert")).toContainText("line 6, column");
  await expect(page.locator(".st-gutter .bad")).toHaveText("6");
  await expect(box).toBeFocused();
  await expect(box).toHaveValue(/motor := 1;/);
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    expect((await new AxeBuilder({ page }).include(".dialog.ladder").analyze()).violations).toEqual([]);
    await page.screenshot({ path: `test-results/st-error-${scheme}.png` });
  }

  const fixed = good.replace("motor := start;", "motor := NOT start;");
  await box.fill(fixed);
  await apply.click();
  await expect(page.getByRole("alert")).toBeHidden();
  await expect(apply).toBeDisabled();
  expect(await program(request, "e2e-st")).toMatchObject({ rungs: [], st: fixed });
  expect(await programIssues(request, "e2e-st")).toEqual([]);

  // a run reports the block's variables, which the table shows
  const started = await request.post("/api/diagrams/e2e-st/run", { headers: json, data: {} });
  expect(started.ok(), await started.text()).toBeTruthy();
  // the run swaps the Inspector (and the dialog it opened) for the live panel
  await page.getByRole("button", { name: "View ladder plc1" }).click();
  const row = page.getByRole("table", { name: "Program values" }).getByRole("row", { name: "motor 1" });
  await expect(row).toBeVisible();
  // the Inspector's table rules must not stretch this one
  const table = page.getByRole("table", { name: "Program values" });
  expect((await table.boundingBox())!.width).toBeLessThan(300);
  await page.screenshot({ path: "test-results/st-run.png" });
  await stopRun(request, "e2e-st");
});
