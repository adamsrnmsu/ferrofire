# Authoring a lesson

This is a prompt. Follow it end to end, in order, to add one lesson under `data/lessons/<name>/lesson.yaml`. Do not skip
the checks at the end. A lesson that was not run is not finished.

## Rules that never bend

- **Paraphrase.** Numbers and equations from a source are cited facts. The words, figures and code are ours. Copy no
  prose, no figure and no code from a source.
- **Cite or mark.** Every number a check or step relies on has a `sources` entry (`cite`, `locator`, `licence`). If you
  did not read the number in a source, set `unverified: true`. The panel shows that mark. Never claim a number you did
  not read.
- **Fails before, passes after.** Each `build` step's checks must fail on the step's starting diagram and pass on the
  reference. `observe` steps are exempt from the first half (the learner runs and reads, nothing to build).
- **Never change a published model.** `data/models/*.yaml` and the bytes of a template stay as they are. A lesson changes a
  template only by `ops` over a copy.
- **No outputs driven, no devices.** Lessons run simulations only.

## Procedure

1. **Pick a system** a novice can picture, small enough that every step is one idea. Prefer an existing template
   (`ferrofire template list`), since the learner starts from `start: {kind: template, template: <t>}`. Use
   `start: {kind: empty}` only for a lesson that builds from nothing.
2. **Find open sources.** Search for the standard, paper or public dataset behind the system. Read its licence or
   terms before using anything. If the terms are unclear, cite numbers only and say so in `licence`.
3. **Extract each number** with its page, table or clause (the `locator`). Write the key and entry under `sources`.
   Anything you could not find in a source you actually read gets `unverified: true`.
4. **Build the reference** with the studio MCP tools. `lesson_start` only starts a lesson that is already registered
   (step 8), so for the first draft use `create_from_template` (or `create_diagram` for `start: {kind: empty}`) to get
   the working diagram, then `edit_diagram` for each step, `simulate` to see the numbers, `validate` to confirm it loads. The ops you
   apply to get from one step to the next are the step's `show` list.
5. **Write the steps.** One idea each, in plain language. Per step: `title`, `say` (what to do and why), `kind`
   (`build`, the default, or `observe`), `show` (ops that reveal the answer), `checks`, `hints` and `learn`.
6. **Write three hints per step**, in this order: a nudge, where to look, the exact thing.
7. **Write the checks** (see the schema). Prefer structural checks (`has_block`, `wired`, `validates`) for building
   steps and `assert` for behaviour. Give each a `text` the learner can read, `blocks` to highlight, and the `source`
   key for any cited number.
8. **Register it.** Add the lesson to `TABLE` in `src/lessons.rs` (an `include_str!` of its `lesson.yaml`), add its name
   to `six_lessons_ship` in `tests/lessons.rs` (rename it if the count changes), and add it to the Lessons
   table in `docs/studio.md` (`studio_md_lists_every_lesson` enforces this). A lesson directory missing from `TABLE` fails
   `every_lesson_directory_is_registered`.
9. **Run it.** `ferrofire lesson check <name>` replays the reference through every step and prints each check.
   Then `make test-one T=lessons`, which also checks that the step start fails, the sources are cited or marked,
   and (with a `score`) that `improved` beats the reference by more than the margin.
10. **Record the result** in the lesson's header comment: what you read, what is `unverified`, and what the model
   leaves out.

## Run-only lessons

If the start template has form `model` (the shipped `pump-station-trip`), there is no canvas.
Write no `show` ops and no structural checks (`has_block`, `wired`); use `assert` checks (and `validates`) only. The
learner runs the model and reads numbers.

## Schema

`data/lessons/<name>/lesson.yaml` rejects unknown keys. Top level:

- `name` : `^[a-z0-9][a-z0-9_-]{0,63}$`, equal to the directory name.
- `title`, `goal` : plain language.
- `start` : `{kind: empty}` or `{kind: template, template: <name>}` with an optional `remove` list of block ids.
- `sources` : map of key to an entry with `cite`, `locator`, and optional `licence` and `unverified`.
- `steps` : list of steps (below).
- `score` : optional `{metric: {tag, stat, simulate}, better: lower|higher, published?: {value, tol, source}, margin?}`
  where `margin` is a fraction (default 0.01).
- `improved` : optional list of ops applied after the last reference: a solution that beats it.

A step has `title`, `say`, `kind` (`build` or `observe`), `show` (list of ops), `checks`, `hints` (exactly three
strings) and `learn`. When `say` tells the learner to write a tag, add `learner_writes: true` to an `observe` step: the
checks run their own `writes`, so without it the step passes for a learner who did nothing. Check then also asks for each
value the checks write.

A check has `text`, optional `blocks` (ids to highlight) and `source` (a `sources` key), and exactly one of:

- `validates` : the learner's diagram loads.
- `has_block` : a block `type` and an optional `min` count.
- `wired` : `{from: "type.port", to: "type.port"}`.
- `assert` : `{simulate: {seconds, writes?}, tag, stat, op, value, tol?}`.

`stat` is `final`, `min`, `max`, `mean_last(s)` or `settle_s(band)`. `op` is `lt`, `le`, `gt`, `ge`, `eq` or `approx`.
`tol` is absolute unless written with `%`. `settle_s(band)` is the last time `|x - final| > band * |final|` (absolute
band when `|final|` is near 0), 0 if never outside. `mean_last(s)` is the mean over the final `s` seconds.
A missing tag is a red check with detail `tag X not published`, never an error.
