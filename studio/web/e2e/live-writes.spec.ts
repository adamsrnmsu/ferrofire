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
    await expect(sel.locator("option")).toHaveText(["ok", "stuck", "fail_high", "fail_low", "drift", "no_reading"]);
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

test("a sensor taken out leaves a gap in a plot that goes on over a reload, and the canvas marks what was switched", async ({ page, request }) => {
  await removeDiagram(request, SENSOR);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: SENSOR, diagram } })).ok()).toBeTruthy();
  const url = `/api/diagrams/${SENSOR}/run`;
  // from outside, as a script or an RTU does it
  const fault = async (value: string) => expect((await request.post(`${url}/writes`, { headers: json, data: { writes: [{ tag: "s1.fault", value }] } })).ok()).toBeTruthy();
  const line = () => page.getByRole("img", { name: "Analog tags" }).locator("path[stroke]").first().getAttribute("d"); // meas, not the fault tag
  try {
    expect((await request.post(url, { headers: json, data: {} })).ok()).toBeTruthy();
    await openEditor(page);
    await pick(page, SENSOR);
    await expect.poll(async () => (await line())?.split("L").length ?? 0).toBeGreaterThan(20);
    await expect(page.locator(".node.switched, .node.changed")).toHaveCount(0);
    await fault("no_reading");
    await expect(node(page, "s1").locator(".node.switched .hitword")).toHaveText("switched");
    await expect(node(page, "o").locator(".node.changed .hitword")).toHaveText("changed");
    await expect(node(page, "c").locator(".hitword")).toHaveCount(0);
    await expect(page.locator(".ripple")).toHaveText("switched: s1.faultchanged because of it: 1 blockShow");
    await expect(page.locator(".gap text")).toHaveText("meas: no reading");
    await page.waitForTimeout(500); // the gap has to be wider than one sample
    await fault("ok");
    const before = (await line())!.split("L").length;
    await page.reload();
    await expect(page.getByLabel("Diagram", { exact: true })).toHaveValue(SENSOR);
    // the samples of before the reload, the gap and the good reading after it, in one plot
    await expect.poll(async () => (await line())?.split("L").length ?? 0).toBeGreaterThan(before);
    await expect.poll(async () => (await line())?.match(/M/g)?.length).toBe(2);
    await expect(page.locator(".gap text")).toHaveText("meas: no reading");
    // and the marks go away
    await expect(page.locator(".hitword, .ripple")).toHaveCount(0, { timeout: 15_000 });
  } finally {
    await stopRun(request, SENSOR);
    await removeDiagram(request, SENSOR);
  }
});

test("a page that opens on a run shows the whole diagram above the plots, until the user moves the view", async ({ page, request }) => {
  await removeDiagram(request, SENSOR);
  const tall = { version: 2, dt: 0.1, wires: [], blocks: Array.from({ length: 8 }, (_, i) => ({ id: `c${i}`, type: "constant", params: { value: i }, at: [0, i * 110] })) };
  tall.blocks.push({ id: "o", type: "output", params: { tag: "o" }, at: [220, 0] } as never);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: SENSOR, diagram: { ...tall, wires: [{ from: "c0.out", to: "o.in" }] } } })).ok()).toBeTruthy();
  const url = `/api/diagrams/${SENSOR}/run`;
  const above = async () => {
    const [n, d] = [await node(page, "c7").boundingBox(), await page.locator(".drawer").boundingBox()];
    return !!n && !!d && n.y + n.height <= d.y;
  };
  try {
    expect((await request.post(url, { headers: json, data: {} })).ok()).toBeTruthy();
    await openEditor(page);
    await pick(page, SENSOR);
    await expect.poll(above).toBe(true);
    // a panel that takes a part of the canvas: the diagram goes to the middle of what is left
    const off = async () => {
      const [a, b, c] = [(await node(page, "c0").boundingBox())!, (await node(page, "o").boundingBox())!, (await page.locator(".react-flow").first().boundingBox())!];
      return Math.abs((a.x + b.x + b.width) / 2 - (c.x + c.width / 2));
    };
    const wide = (await page.locator(".react-flow").first().boundingBox())!.width;
    await page.getByRole("button", { name: "Analyze", exact: true }).click();
    await expect.poll(async () => (await page.locator(".react-flow").first().boundingBox())!.width).toBeLessThan(wide - 50);
    await expect.poll(off).toBeLessThan(5);
    await page.getByRole("button", { name: "Close", exact: true }).click();
    // a view the user chose stays when a run starts
    await page.getByRole("button", { name: "■ Stop" }).click();
    await page.getByRole("button", { name: "Close plots" }).click();
    await page.locator(".react-flow__controls-zoomin").click();
    await page.locator(".react-flow__controls-zoomin").click();
    const width = async () => (await node(page, "c0").boundingBox())!.width;
    await expect.poll(async () => { const a = await width(); await page.waitForTimeout(100); return (await width()) - a; }).toBe(0);
    const w = await width();
    await page.getByRole("button", { name: "▶ Run live" }).click();
    await expect(page.locator(".drawer")).toBeVisible();
    await page.waitForTimeout(300);
    expect(await width()).toBe(w);
  } finally {
    await stopRun(request, SENSOR);
    await removeDiagram(request, SENSOR);
  }
});

test("a block that was switched out of sight comes into view, and Show brings it back", async ({ page, request }) => {
  await removeDiagram(request, SENSOR);
  const input = (id: string, x: number) => [{ id, type: "input", params: { tag: `${id}.cmd`, kind: "analog", default: 0 }, at: [x, 0] }, { id: `o${id}`, type: "output", params: { tag: `${id}.out` }, at: [x + 220, 0] }];
  const wide = { version: 2, dt: 0.1, blocks: [...input("a", 0), ...input("m", 2500), ...input("b", 5000)], wires: ["a", "m", "b"].map((id) => ({ from: `${id}.out`, to: `o${id}.in` })) };
  expect((await request.post("/api/diagrams", { headers: json, data: { name: SENSOR, diagram: wide } })).ok()).toBeTruthy();
  const url = `/api/diagrams/${SENSOR}/run`;
  const set = async (value: number, ...tags: string[]) => expect((await request.post(`${url}/writes`, { headers: json, data: { writes: tags.map((tag) => ({ tag, value })) } })).ok()).toBeTruthy();
  const inside = async (id: string) => {
    const [n, c] = [await node(page, id).boundingBox(), await page.locator(".react-flow").first().boundingBox()];
    return !!n && !!c && n.x >= c.x && n.x + n.width <= c.x + c.width;
  };
  try {
    expect((await request.post(url, { headers: json, data: {} })).ok()).toBeTruthy();
    await openEditor(page);
    await pick(page, SENSOR);
    await expect(page.locator(".drawer")).toBeVisible();
    await expect.poll(async () => [await inside("a"), await inside("b")]).toEqual([false, false]);
    await set(1, "a.cmd");
    await expect.poll(() => inside("a")).toBe(true);
    // a view the user chose stays, and the button goes to the switched block
    await page.locator(".react-flow__pane").first().hover({ position: { x: 300, y: 200 } });
    await page.mouse.down();
    await page.mouse.move(700, 300, { steps: 5 });
    await page.mouse.up();
    await set(1, "b.cmd");
    await expect(page.locator(".ripple .switched")).toHaveText("switched: b.cmd");
    await page.waitForTimeout(500);
    expect(await inside("b")).toBe(false);
    await page.locator(".ripple").getByRole("button", { name: "Show" }).click();
    await expect.poll(() => inside("b")).toBe(true);
    await expect(node(page, "b").locator(".hitword")).toHaveText("switched");
    // two that are far apart: both in view, and the words on them still large enough to read
    await set(2, "a.cmd", "m.cmd", "b.cmd");
    await expect(page.locator(".ripple .switched")).toHaveText("switched: a.cmd, b.cmd, m.cmd");
    await page.locator(".ripple").getByRole("button", { name: "Show" }).click();
    await expect.poll(async () => [await inside("a"), await inside("b")]).toEqual([true, true]);
    await expect.poll(async () => (await node(page, "a").locator(".hitword").boundingBox())!.height).toBeGreaterThan(11);
  } finally {
    await stopRun(request, SENSOR);
    await removeDiagram(request, SENSOR);
  }
});
