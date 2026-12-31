// The main studio views, shared by gallery.mjs (screenshots) and a11y.spec.ts (axe).
// `open(page)` expects the editor already loaded (token in the URL), resets it by reloading, and leaves the view in its
// final state; every wait is on state, none on a timer. `cleanup(page)` removes what a view made.
import { expect } from "@playwright/test";

const auth = { Authorization: "Bearer e2e", "Content-Type": "application/json" };
const api = (page, method, path, body) =>
  page.evaluate(
    async ([m, p, b, h]) => {
      const r = await fetch(p, { method: m, headers: h, body: b ? JSON.stringify(b) : undefined });
      return r.status === 204 ? null : r.json().catch(() => null);
    },
    [method, path, body, auth],
  );

const FAULT = "fault-ui-view";
const FAULT_DIAGRAM = {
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

const diagramSelect = (page) => page.getByLabel("Diagram", { exact: true });

async function pick(page, name, fresh = true) {
  if (fresh) await page.reload();
  await expect(diagramSelect(page)).toBeVisible();
  await expect(diagramSelect(page).locator("option", { hasText: name })).toHaveCount(1);
  await diagramSelect(page).selectOption(name);
  await expect(page.locator(".react-flow__renderer")).toBeVisible();
  await expect(page.locator(".react-flow__node").first()).toBeVisible();
  await settled(page);
}

/** Wait (bounded) until every node (or `sel`) has the same transform on two reads in a row. */
async function settled(page, sel = ".react-flow__node") {
  let last = "";
  await expect
    .poll(async () => {
      const now = await page.evaluate((s) => JSON.stringify([...document.querySelectorAll(s)].map((n) => [n.dataset.id, n.style.transform])), sel);
      const same = now === last;
      last = now;
      return same;
    })
    .toBe(true);
}

const canvas = (page) => page.locator(".react-flow").first();
const inspector = (page) => page.locator("aside.insp");
const drawer = (page) => page.locator(".drawer");
const plot = (page) => page.getByRole("img", { name: "Analog tags" });
const HW = "gallery-hw";

export const views = [
  {
    id: "ieee9-one-line",
    name: "ieee9 one-line",
    async open(page) {
      await pick(page, "ieee9");
      await page.getByRole("button", { name: /^Arrange/ }).click();
      await page.getByRole("menuitem", { name: "One-line" }).click();
      await expect(page.locator(".toast", { hasText: "Arranged" })).toBeVisible();
      await settled(page); // Arrange refits the canvas itself
    },
    crops: [{ name: "canvas", locator: canvas }],
  },
  {
    id: "ieee9-inspector",
    name: "ieee9 inspector",
    async open(page) {
      await pick(page, "ieee9");
      await page.getByRole("button", { name: "Fit View" }).click(); // the one-line view before this one leaves ieee9 too wide to open whole
      await settled(page, ".react-flow__viewport");
      await page.locator('.react-flow__node[data-id="gen_1"]').click();
      await expect(inspector(page)).toContainText("gen_1");
    },
    crops: [{ name: "inspector", locator: inspector }],
  },
  {
    id: "ieee9-load-step",
    name: "ieee9 load step",
    async open(page) {
      await pick(page, "ieee9");
      await page.getByRole("button", { name: "Simulate" }).click();
      await page.getByLabel("Seconds", { exact: true }).fill("30");
      await page.getByRole("button", { name: "+ write" }).click();
      await page.getByLabel("Write time").fill("5");
      await page.getByLabel("Write tag").selectOption("bus-5.load_mw");
      await page.getByLabel("Write value").fill("175");
      await page.getByText(/^Tags \(/).click();
      await page.getByRole("checkbox", { name: "freq.df_hz" }).uncheck();
      await page.getByText(/^Tags \(/).click();
      await page.getByRole("button", { name: "Run", exact: true }).click();
      await expect(plot(page).locator("path[stroke]").first()).toBeVisible();
    },
    crops: [
      { name: "run-panel", locator: drawer },
      { name: "plot", locator: plot },
    ],
  },
  {
    id: "ieee9-plot-filter",
    name: "ieee9 plot tag filter",
    async open(page) {
      await pick(page, "ieee9");
      await page.getByRole("button", { name: "Simulate" }).click();
      await page.getByText(/^Tags \(/).click();
      await page.getByLabel("Filter plot tags").fill("bus");
    },
    crops: [{ name: "run-panel", locator: drawer }],
  },
  {
    id: "block-menu",
    name: "block menu",
    async open(page) {
      await pick(page, "ieee9");
      await page.getByRole("button", { name: "Fit View" }).click(); // the one-line view before this one leaves ieee9 too wide to open whole
      await settled(page, ".react-flow__viewport");
      await page.locator('.react-flow__node[data-id="gen_1"]').click({ button: "right" });
      await expect(page.getByRole("menu", { name: "Block gen_1" })).toBeVisible();
    },
    crops: [{ name: "menu", locator: (page) => page.getByRole("menu", { name: "Block gen_1" }) }],
  },
  {
    id: "plc-node",
    name: "plc node with ladder button",
    async open(page) {
      await pick(page, "tank-start-stop");
      await expect(page.getByRole("button", { name: "Edit ladder plc1" })).toBeVisible();
      await expect(page.getByRole("button", { name: "Ladder", exact: true })).toBeVisible();
    },
    crops: [{ name: "canvas", locator: canvas }],
  },
  {
    id: "lock-and-dam",
    name: "lock-and-dam",
    async open(page) {
      await pick(page, "lock-and-dam");
    },
    crops: [{ name: "canvas", locator: canvas }],
  },
  {
    id: "fault-live",
    name: "fault live",
    async open(page) {
      await api(page, "DELETE", `/api/diagrams/${FAULT}`);
      await api(page, "POST", "/api/diagrams", { name: FAULT, diagram: FAULT_DIAGRAM });
      await pick(page, FAULT);
      await page.getByRole("button", { name: "▶ Run live" }).click();
      await expect(page.locator(".pill.live")).toBeVisible();
      await page.getByRole("combobox", { name: "s1.fault" }).selectOption("fail_high");
      await expect(page.locator(".react-flow__node .fault")).toHaveText(/fail_high/);
    },
    crops: [{ name: "controls", locator: inspector }, { name: "canvas", locator: canvas }],
  },
  {
    id: "lock-and-dam-live",
    name: "lock-and-dam live",
    async open(page) {
      await pick(page, "lock-and-dam");
      await page.getByRole("button", { name: "▶ Run live" }).click();
      await expect(page.locator(".pill.live")).toBeVisible();
      await page.getByLabel("Filter controls").fill("fill");
      const v = page.locator('input[aria-label="fill_valve.cmd"]').first();
      await v.fill("1");
      await v.press("Tab");
      // the valve strokes open: wait for its position to show a number above zero
      await expect
        .poll(async () => (await api(page, "GET", "/api/diagrams/lock-and-dam/run"))?.values?.["fill_valve.position"] ?? 0, { timeout: 30_000 })
        .toBeGreaterThan(0.05);
      // let the chamber start filling (init 5) so the plot shows a rising trace
      await expect
        .poll(async () => (await api(page, "GET", "/api/diagrams/lock-and-dam/run"))?.values?.["chamber.level"] ?? 0, { timeout: 60_000 })
        .toBeGreaterThan(5.001);
    },
    crops: [
      { name: "controls", locator: inspector },
      { name: "plots", locator: drawer },
    ],
  },
  {
    id: "lock-and-dam-past",
    name: "lock-and-dam past",
    async open(page) {
      await api(page, "DELETE", "/api/diagrams/lock-and-dam/run");
      await pick(page, "lock-and-dam");
      await page.getByRole("button", { name: "▶ Run live" }).click();
      await page.getByLabel("Speed").fill("8");
      await expect(page.locator(".lockview")).toContainText("waits at the lower gate");
      await page.getByLabel("Moment of the run").fill("20");
      await expect(page.locator(".timebar")).toContainText("You are looking at the past.");
    },
    crops: [
      { name: "lock", locator: (page) => page.locator(".lockview") },
      { name: "time", locator: (page) => page.locator(".timebar") },
    ],
  },
  {
    id: "hardware-dialog",
    name: "hardware dialog",
    async open(page) {
      // a diagram with a LabJack block; the dialog's first two steps touch no device
      await api(page, "DELETE", `/api/diagrams/${HW}`);
  await api(page, "DELETE", "/api/range/arm");
  await api(page, "POST", "/api/range/disconnect", {});
      await api(page, "POST", "/api/diagrams", {
        name: HW,
        diagram: {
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
        },
      });
      await pick(page, HW);
      await page.getByRole("button", { name: "Hardware mode" }).click();
      const dlg = page.getByRole("dialog", { name: "Hardware mode" });
      await expect(dlg.getByRole("heading", { name: "Warning" })).toBeVisible();
      await dlg.getByRole("button", { name: "Next" }).click();
      await expect(dlg.getByRole("heading", { name: "Devices" })).toBeVisible();
    },
    crops: [{ name: "dialog", locator: (page) => page.getByRole("dialog", { name: "Hardware mode" }) }],
  },
  {
    id: "feeder-inside",
    name: "inside a feeder",
    async open(page) {
      await page.reload();
      await expect(diagramSelect(page).locator("option", { hasText: "ieee13" })).toHaveCount(1);
      await diagramSelect(page).selectOption("ieee13");
      await page.getByRole("button", { name: "Look inside the feeder" }).click();
      await page.getByRole("button", { name: "▶ Run live" }).click();
      await expect(page.locator(".fbus .pu").first()).toHaveText(/^\d/);
      await page.getByLabel("Find a bus").fill("675");
      await page.getByRole("button", { name: "Find", exact: true }).click();
      await expect(page.getByLabel("The picked part")).toContainText("Bus 675");
    },
    crops: [{ name: "canvas", locator: canvas }],
  },
  {
    id: "range",
    name: "range network",
    async open(page) {
      await openRange(page);
      await page.locator('.react-flow__node[data-id="e2e-dead"]').click(); // the seeded drift is on the dead host
      await page.getByRole("tab", { name: "Sync" }).click();
      await expect(page.getByRole("region", { name: "Tags the provider does not serve" })).toContainText("ghost.level");
    },
    crops: [{ name: "canvas", locator: (page) => page.getByLabel("Range network") }],
  },
  {
    id: "range-arm",
    name: "range arm dialog",
    async open(page) {
      await openRange(page);
      await page.getByRole("tab", { name: "Arm" }).click();
      await page.getByRole("button", { name: "Arm range writes" }).click();
      await expect(page.getByRole("dialog", { name: "Arm range writes" })).toBeVisible();
    },
    crops: [{ name: "dialog", locator: (page) => page.getByRole("dialog", { name: "Arm range writes" }) }],
  },
];

/** Reload, switch to Range mode, Connect, select e2e-fd and wait for it to answer. */
export async function openRange(page) {
  await page.reload();
  await expect(diagramSelect(page)).toBeVisible();
  await page.getByRole("button", { name: "Range", exact: true }).click();
  await page.getByRole("button", { name: "Connect", exact: true }).first().click();
  const fd = page.locator('.react-flow__node[data-id="e2e-fd"]');
  await expect(fd).toContainText("ok");
  await fd.click();
}

/** Leave the studio as found: stop any live run, close the dialog, delete the diagram the hardware view made. */
export async function cleanup(page) {
  await api(page, "DELETE", "/api/diagrams/lock-and-dam/run");
  await api(page, "DELETE", "/api/diagrams/ieee9/run");
  await api(page, "DELETE", "/api/diagrams/ieee13/run");
  await api(page, "DELETE", `/api/diagrams/${FAULT}/run`);
  await api(page, "DELETE", `/api/diagrams/${FAULT}`);
  await api(page, "DELETE", `/api/diagrams/${HW}/run`);
  await api(page, "DELETE", `/api/diagrams/${HW}`);
  await api(page, "DELETE", "/api/range/arm");
  await api(page, "POST", "/api/range/disconnect", {});
}
