import { expect, test, type APIRequestContext } from "@playwright/test";
import { auth, json, node, openEditor, pick, removeDiagram, stopRun } from "./helpers";

test.describe.configure({ mode: "serial" });
const NAME = "ibrcopy";

test.beforeEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
  const made = await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram: { version: 2, dt: 0.1, blocks: [], wires: [] } } });
  expect(made.ok()).toBeTruthy();
});
test.afterEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
});

const stored = async (request: APIRequestContext) =>
  (await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json()) as { rev: number; diagram: { blocks: { id: string; params?: Record<string, unknown> }[] } };

/** The four ibr palette blocks with the parameters to type into the inspector. */
const IBR = [
  { chip: "pv", id: "pv_1", params: { kwp: 10000 } },
  { chip: "wind turbine", id: "wind_turbine_1", params: { cut_in: 3, rated_speed: 12, p_rated_mw: 3, cut_out: 25 } },
  { chip: "battery", id: "battery_1", params: { e_mwh: 10, p_dis_max_mw: 2, p_chg_max_mw: 2 } },
  { chip: "inverter", id: "inverter_1", params: { mbase: 12 } },
];

const add = (id: string, type: string, params: Record<string, unknown> = {}) => ({ op: "add_block", id, type, params });
const wire = (from: string, to: string) => ({ op: "connect", from, to });
// the grid and the inputs around them: a slack generator, a line to a load bus, one constant for each source
const GRID = [
  add("b1", "bus", { number: 1, type: "slack", base_kv: 13.8 }),
  add("b2", "bus", { number: 2, type: "pq", base_kv: 13.8 }),
  add("g1", "generator", { pg: 20, pmax: 100, pmin: 0, qmax: 100, qmin: -100, vg: 1, h_s: 5 }),
  add("ln", "line", { r: 0.01, x: 0.1, rate: 500 }),
  add("ld", "load", { p_mw: 20, q_mvar: 5 }),
  add("sun", "constant", { value: 1000 }),
  add("wind", "constant", { value: 12 }),
  add("cmd", "constant", { value: 0 }),
  wire("b1.t", "g1.t"),
  wire("b1.t", "ln.a"),
  wire("ln.b", "b2.t"),
  wire("b2.t", "ld.t"),
  wire("sun.out", "pv_1.g"),
  wire("wind.out", "wind_turbine_1.v"),
  wire("cmd.out", "battery_1.p"),
  wire("pv_1.p_dc", "inverter_1.p_dc"),
  wire("b2.t", "inverter_1.t"),
];

test("pv, wind turbine, battery and inverter: dragged in, set in the inspector, wired, valid and live", async ({ page, request }) => {
  await openEditor(page);
  await pick(page, NAME);
  for (const [i, b] of IBR.entries()) {
    await page.locator(".pal").getByRole("button", { name: b.chip, exact: true }).dragTo(page.locator(".react-flow__pane"), { targetPosition: { x: 60 + 250 * (i % 2), y: 60 + 140 * Math.floor(i / 2) } });
    await expect(node(page, b.id)).toBeVisible();
  }
  for (const b of IBR) {
    await node(page, b.id).click({ position: { x: 3, y: 3 } });
    await expect(page.locator(".insp h2")).toHaveText(b.id);
    for (const [name, value] of Object.entries(b.params)) {
      const field = page.locator(".insp").getByLabel(name, { exact: true });
      if (!(await field.isVisible())) await page.locator(".insp details.group", { has: page.getByLabel(name, { exact: true }) }).locator("summary").click();
      await field.fill(String(value));
      await field.blur();
      await expect.poll(async () => (await stored(request)).diagram.blocks.find((x) => x.id === b.id)!.params?.[name]).toBe(value);
      await expect(field).toHaveValue(String(value));
    }
  }

  const wired = await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops: GRID, base_rev: (await stored(request)).rev } });
  expect(wired.ok(), await wired.text()).toBeTruthy();
  const v = (await (await request.post(`/api/diagrams/${NAME}/validate`, { headers: json })).json()) as { issues: { severity?: string; message: string }[] };
  expect(v.issues.filter((i) => i.severity !== "warning")).toEqual([]);

  await expect(node(page, "ln")).toBeVisible();
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  // 10 MWp at 1000 W/m2 and 25 degC (no temperature wired) reaches the bus through the inverter
  await expect
    .poll(async () => (await (await request.get(`/api/diagrams/${NAME}/run`, { headers: auth })).json()).ports["inverter_1.p"], { timeout: 10_000 })
    .toBeCloseTo(10, 1);
});
