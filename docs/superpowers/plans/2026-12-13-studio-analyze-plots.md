# Studio Analyze, sub-project 1: plots, implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The live plots can be picked by tag group (all breakers, all buses, all power), expanded in the drawer, opened in their own browser window, and opened with a given tag list by later Analyze tabs.

**Architecture:** Web-only change in `studio/web`. The tag groups come from a join that the browser can already do: the tag prefix is a block id, the open diagram gives the block type, and the registry (`GET /api/blocks`, already in the store) gives the family group. The plot history and the picked tags move from `LivePlots` component state into the store, so the drawer, the expanded view and the pop-out window share one history. The pop-out is a React portal into a window from `window.open`, so it uses the same store and the same live stream.

**Tech Stack:** React 19, TypeScript strict, vitest (jsdom), Playwright (`make web-e2e`).

**Spec:** `docs/superpowers/specs/2026-12-12-studio-analyze-design.md`, Part A. Beads: ferrofire-nohw (Tasks 1, 2), ferrofire-a54j (Tasks 3, 4). Epic ferrofire-18h3.

## Global Constraints

- No server change and no new npm dependency (`npm run licenses` allows only MIT, ISC, Apache-2.0, BSD-2-Clause, BSD-3-Clause, 0BSD).
- Gates for every task: `make web-check` (tsc strict, vitest, licence check). Tasks 2 and 4 also: `make web-e2e`.
- The plot cap stays `MAX_SELECT_SHOWN` = 24 picked tags (`PlotChart.tsx`).
- The plot window stays 120 s (`live.ts` `window`).
- UI text follows Simple English: short labels, no contractions.
- One bead per task is claimed before work and closed with a reason after it. Commit after each task on branch `docs/studio-analyze-design` (rename to `feat/studio-plots` before the PR).

## Review Focus

1. A tag whose prefix is not a block id (version 1 model files, pybennu names such as `load-1_bus-3.active`) must still land in a group, by its leading letters (`load`), not vanish from the picker.
2. A group with more than 24 tags: "Select shown" picks the first 24 and the existing note says how many were left out (Task 2 test).
3. The browser blocks the pop-up: Studio shows a toast and the plots stay in the drawer (Task 4 test).
4. The user closes the pop-out window, or the run stops, or another diagram opens: the plots return to the drawer, and no window stays open with a dead view (Task 4 tests).
5. A new run of the same diagram, or another diagram: the history starts over, and the picked tags of another diagram do not carry over (Task 3 tests).

---

### Task 1: Tag groups

**Files:**
- Create: `studio/web/src/tagGroups.ts`
- Test: `studio/web/src/tagGroups.test.ts`

**Interfaces:**
- Consumes: `TagInfo`, `BlockType` from `api.ts`.
- Produces:
  - `export interface TagGroup { label: string; tags: string[] }`
  - `export function tagGroups(tags: TagInfo[], blocks: { id: string; type: string }[], registry: Pick<BlockType, "name" | "group">[]): TagGroup[]`

Rules:
- The block id of a tag is the text before its first `.`.
- If that id is a block of the diagram, the tag's type is the block type, and its family is the registry group of that type.
- If not, the type is the leading lowercase letters of the id (`bus-3` gives `bus`, `load-1_bus-3` gives `load`), and the tag has no family.
- A tag with no leading letters goes to the type `other`.
- Output: one group for each type, label = the type name, sorted by label. Then one group for each family that covers two or more types, label `all <family>`, sorted by label. Tags keep their input order inside a group. No empty groups.

- [ ] **Step 1: Write the failing tests**

```ts
const tg = (tag: string): TagInfo => ({ tag, kind: "analog", writable: false, min: null, max: null, refused: null });
const reg = [{ name: "breaker", group: "power" }, { name: "bus", group: "power" }, { name: "tank", group: "water" }];
const blocks = [{ id: "br1", type: "breaker" }, { id: "br2", type: "breaker" }, { id: "bus_1", type: "bus" }, { id: "t1", type: "tank" }];

it("groups diagram tags by block type, then by family", () => {
  const g = tagGroups([tg("br1.closed"), tg("bus_1.v_pu"), tg("br2.closed"), tg("t1.level")], blocks, reg);
  expect(g).toEqual([
    { label: "breaker", tags: ["br1.closed", "br2.closed"] },
    { label: "bus", tags: ["bus_1.v_pu"] },
    { label: "tank", tags: ["t1.level"] },
    { label: "all power", tags: ["br1.closed", "bus_1.v_pu", "br2.closed"] },
  ]);
});
it("groups tags with no block by their leading letters", () => {
  expect(tagGroups([tg("load-1_bus-3.active"), tg("bus-3.voltage"), tg("load-2_bus-4.active"), tg("9x.y")], [], reg)).toEqual([
    { label: "bus", tags: ["bus-3.voltage"] },
    { label: "load", tags: ["load-1_bus-3.active", "load-2_bus-4.active"] },
    { label: "other", tags: ["9x.y"] },
  ]);
});
it("gives no family group for a family with one type", () => {
  expect(tagGroups([tg("t1.level")], blocks, reg).map((x) => x.label)).toEqual(["tank"]);
});
it("groups 5000 tags inside a frame budget", () => { /* 5000 tags over 50 blocks, < 50 ms */ });
```

- [ ] **Step 2: Run them and make sure they fail**

Run: `cd studio/web && npx vitest run src/tagGroups.test.ts`. Expected: FAIL, `tagGroups` not found.

- [ ] **Step 3: Implement `tagGroups` in `studio/web/src/tagGroups.ts`**

Build a `Map` from block id to type and from type name to family once, then one pass over the tags. No per-tag scan of `blocks`.

- [ ] **Step 4: Run the tests and make sure they pass**

Run: `cd studio/web && npx vitest run src/tagGroups.test.ts`. Expected: PASS.

- [ ] **Step 5: Commit**

`git commit -m "feat(studio): group live tags by block type and family"`

### Task 2: Group select in the plot tag picker

**Files:**
- Modify: `studio/web/src/PlotChart.tsx` (`PlotTagPicker`, lines 71-129)
- Modify: `studio/web/src/LivePanel.tsx` (`LivePlots`, pass the groups)
- Test: `studio/web/src/plotPicker.test.ts`, `studio/web/e2e/plot-filter.spec.ts`

**Interfaces:**
- Consumes: `tagGroups`, `TagGroup` from Task 1.
- Produces: `PlotTagPicker` takes a new optional prop `groups?: TagGroup[]`.

Behavior: a `<select aria-label="Tag group">` next to the filter box, first option `All tags` (value `""`), then one option for each group, text `<label> (<n>)`. The group narrows `shown` together with the text filter (both must match). "Select shown" and "Picked only" work on the narrowed list as today. Changing the group clears the note. With no `groups` prop, or an empty list, the select is not drawn.

- [ ] **Step 1: Write the failing tests** in `plotPicker.test.ts` with the existing `mount` helper (add a `groups` argument):
  - `it("a group narrows the shown tags and Select shown picks them")`: tags `a.x, b.x, c.x`, group `{ label: "ab", tags: ["a.x", "b.x"] }`. Select the `ab` option, press "Select shown". Expect picked `["a.x", "b.x"]`.
  - `it("the group and the text filter both apply")`: same tags, group `ab`, type `b`. Expect the shown count text `1 of 3`.
  - `it("a group bigger than the cap picks 24 and says how many were left out")`: 30 tags in one group. Expect 24 picked and the existing note `Plotting is capped at 24 tags; 6 shown tags were not added.`
  - `it("draws no group select without groups")`: expect no element with label `Tag group`.
- [ ] **Step 2: Run them and make sure they fail.** Run: `cd studio/web && npx vitest run src/plotPicker.test.ts`. Expected: FAIL on the new tests only.
- [ ] **Step 3: Add the select to `PlotTagPicker`, and in `LivePlots` pass `groups={tagGroups(tags.filter((x) => x.tag in run.values), o.diagram.blocks, state.registry)}`** (memoize on `tags`, `o.diagram.blocks`, `state.registry`).
- [ ] **Step 4: Run them and make sure they pass.** Same command. Expected: PASS.
- [ ] **Step 5: Add a browser test** to `e2e/plot-filter.spec.ts`: `test("picking the bus group plots only bus tags")`. Open `ieee9`, Simulate, open "Tags (", select the option that starts with `bus (`, press "Clear", then "Select shown", then "Run". Expect every legend entry in `.bottom .legend` to start with `bus_`.
- [ ] **Step 6: Run** `make web-check` and `make web-e2e`. Expected: both pass.
- [ ] **Step 7: Commit** `git commit -m "feat(studio): pick plot tags by group"` and close ferrofire-nohw.

### Task 3: Plot history and picked tags in the store

**Files:**
- Modify: `studio/web/src/store.ts` (`State`, `Action`, `initial`, reducer cases `run` and `loaded`)
- Modify: `studio/web/src/LivePanel.tsx` (`LivePlots` reads and writes the store)
- Test: `studio/web/src/store.test.ts`

**Interfaces:**
- Consumes: `Sample`, `push` from `live.ts`.
- Produces:
  - `State.plot: { name: string; hist: Sample[]; picked?: string[] }` (`initial.plot = { name: "", hist: [] }`)
  - `Action` `{ type: "plotTags"; tags: string[] | undefined }`: sets `plot.picked`. `undefined` means the default pick. Later Analyze tabs use this action as "show these tags".

Rules in the reducer:
- `run` with a run of the open diagram: `plot.hist = push(plot.hist, run)`. If `plot.name` is not the run's diagram, start from `{ name: run.name, hist: [], picked: undefined }` first.
- `run` with a stopped or undefined run: keep `plot` (the last view stays readable until the next run).
- `loaded` that opens another diagram: reset `plot` to `{ name: <new name>, hist: [] }`.

- [ ] **Step 1: Write the failing tests** in `store.test.ts`:
  - `it("run events build the plot history")`: two `run` actions at t=1 and t=2. Expect `plot.hist.map((s) => s.t)` to equal `[1, 2]`.
  - `it("a run that starts over starts the history over")`: t=5, then t=1. Expect `[1]`.
  - `it("plotTags sets the pick and undefined restores the default")`.
  - `it("opening another diagram drops its history and pick")`.
  - `it("a run of another diagram does not touch the plot")`.
- [ ] **Step 2: Run them and make sure they fail.** Run: `cd studio/web && npx vitest run src/store.test.ts`. Expected: FAIL on the new tests.
- [ ] **Step 3: Implement the reducer changes, and change `LivePlots`** to read `state.plot.hist` and `state.plot.picked`, and to dispatch `plotTags` from the picker. Remove its `useState` for `hist` and `picked` and the `useEffect` that pushed samples.
- [ ] **Step 4: Run** `make web-check` and the existing `e2e/plot-filter.spec.ts` and `e2e/live.spec.ts` with `make web-e2e`. Expected: all pass, with no change in behavior.
- [ ] **Step 5: Commit** `git commit -m "refactor(studio): keep the live plot history in the store"`

### Task 4: Expand and pop-out

**Files:**
- Create: `studio/web/src/PlotWindow.tsx`
- Modify: `studio/web/src/LivePanel.tsx` (`LivePlots`), `studio/web/src/theme.css` (`.bottom.full`)
- Test: `studio/web/src/PlotWindow.test.ts`, `studio/web/e2e/plot-window.spec.ts`

**Interfaces:**
- Consumes: `State.plot` from Task 3.
- Produces: `export function PlotWindow({ title, onClose, children }: { title: string; onClose(): void; children: React.ReactNode }): React.ReactPortal | null`

Behavior:
- `LivePlots` keeps a local `view: "drawer" | "full" | "window"`.
- The bar gets two buttons: `Expand plots` / `Shrink plots` (toggles `drawer` and `full`), and `Open plots in a new window`.
- `full` adds the class `full` to `.bottom`. CSS: `.bottom.full { height: 70vh; }`.
- `window` renders the plot content inside `PlotWindow`. The drawer then shows "Plots are open in another window." and a `Bring back` button that sets `drawer`.
- `PlotWindow` calls `window.open("", "ferrofire-plots", "width=1200,height=700")` once on mount.
  - If it returns `null`, it calls `onClose` and Studio shows the toast "The browser blocked the plot window."
  - It copies every `link[rel="stylesheet"]` and `style` element of the page into the new window's head, copies `document.documentElement.dataset.theme`, sets the window title to `title`, and portals `children` into a `div` in the new body.
  - It calls `onClose` on the new window's `pagehide`. On unmount it closes the window.
- The title is `Plots: <diagram name>`.
- `LivePlots` unmounts when the run ends or another diagram opens (`App.tsx:264`), so the window closes then.

- [ ] **Step 1: Write the failing tests** in `PlotWindow.test.ts` with a stubbed `window.open` that returns a jsdom document window:
  - `it("portals the children into the new window and copies the styles and the theme")`.
  - `it("calls onClose when the browser blocks the window")` (stub returns `null`).
  - `it("calls onClose when the user closes the window")` (dispatch `pagehide` on the stub).
  - `it("closes the window on unmount")` (expect the stub's `close` called).
- [ ] **Step 2: Run them and make sure they fail.** Run: `cd studio/web && npx vitest run src/PlotWindow.test.ts`. Expected: FAIL, module not found.
- [ ] **Step 3: Implement `PlotWindow` and the `LivePlots` view states and buttons.**
- [ ] **Step 4: Run them and make sure they pass.** Same command. Expected: PASS.
- [ ] **Step 5: Write the browser test** `e2e/plot-window.spec.ts`:
  - `test("Open plots in a new window streams the same plot, and closing it brings the plot back")`. Open `ieee9`, Simulate, Run. Click `Open plots in a new window` and get the new page from `page.context().waitForEvent("page")`. In the new page, expect `svg path[stroke]` count > 0, and that the time axis moves (read the last tick text twice, 2 s apart). Close the new page. Expect `.bottom svg path[stroke]` in the main page again.
  - `test("Expand plots makes the drawer taller")`: compare the `.bottom` bounding box height before and after.
- [ ] **Step 6: Run** `make web-check` and `make web-e2e`. Expected: both pass.
- [ ] **Step 7: Commit** `git commit -m "feat(studio): expand the live plots or open them in their own window"` and close ferrofire-a54j.
