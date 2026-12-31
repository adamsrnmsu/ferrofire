//! The MCP server: the same workspace and actions as the JSON API, as tools for an AI agent. Served over streamable
//! HTTP at `/mcp` (behind the API's Host, Origin and token checks) and over stdio.

use super::actions::{self, CaseFormat, LessonError, SimError, SimRequest, TimedWrite};
use super::http::{created, edited, new_from_template, template_info, AppState};
use super::run::{publish_interval, RunError};
use super::workspace::{edit_shared, name_ok, Op, Workspace, WsError};
use crate::bundle::Arch;
use crate::model::diagram::layout::{self, ArrangeRequest};
use crate::model::diagram::{help, Diagram};
use crate::templates;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{schemars, tool, tool_handler, tool_router, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone)]
pub struct StudioMcp {
    state: AppState,
    tool_router: ToolRouter<Self>,
}

impl StudioMcp {
    pub fn new(state: AppState) -> Self {
        StudioMcp {
            state,
            tool_router: Self::tool_router(),
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct Name {
    /// Diagram name
    name: String,
}

#[derive(Deserialize, JsonSchema)]
struct CreateArgs {
    /// Diagram name
    name: String,
    /// A whole diagram (version 2) to start from; empty when omitted
    diagram: Option<Value>,
}

#[derive(Deserialize, JsonSchema)]
struct TemplateArgs {
    /// Template name, from list_templates
    template: String,
    /// Name of the new diagram or model
    name: String,
}

#[derive(Deserialize, JsonSchema)]
struct LessonName {
    /// Lesson name, from lessons_list
    name: String,
}

#[derive(Deserialize, JsonSchema)]
struct LessonStep {
    /// Lesson name, from lessons_list
    name: String,
    /// Step number, counting from 0
    step: usize,
}

#[derive(Deserialize, JsonSchema)]
struct LessonHintArgs {
    /// Lesson name, from lessons_list
    name: String,
    /// Step number, counting from 0
    step: usize,
    /// 1 (a nudge), 2 (where to look) or 3 (the exact thing)
    level: usize,
}

#[derive(Deserialize, JsonSchema)]
struct EditArgs {
    /// Diagram name
    name: String,
    /// Edit operations, applied in order and atomically. Each is an object with an `op` field: \
    /// add_block {id, type, params?, at?, in?} (in: the subsystem to put it in), remove_block {id} (a subsystem goes with all that is in it), set_disabled {id, disabled} (a disabled block and its wires stay in the file but are not compiled), \
    /// rename_block {id, to} (the id, its wire ends, `id.port` tags and a breaker's `on`), \
    /// make_subsystem {id, title?, ids: [block or subsystem id], at?} (put blocks of one canvas in one box: a view only, every tag and number stays; ids: [] with in? makes an empty one), \
    /// dissolve_subsystem {id} (take the box away, keep the blocks), rename_subsystem {id, title}, \
    /// set_params {id, params} (null removes a param), \
    /// move {id, at: [x, y]}, connect {from: "block.port", to: "block.port"}, disconnect {from, to}, \
    /// set_model {dt?, substeps?, params?: [[name, value]], publish?: [tag]}, \
    /// arrange {layout, ids?, in?, direction?, coords?} (as arrange_diagram), \
    /// set_program {name, program: {vars, rungs} | {st}} (create or replace a ladder program, or a Structured Text \
    /// one; ST with an error is refused with line and column), \
    /// import_tc6 {xml, into?} (set each LD pou of a PLCopen TC6 file as a program, names lowercased; into: the program name to use, for a file with exactly one LD pou), \
    /// set_devices {devices: [{name, kind: rtu|fep, protocol: dnp3|modbus, points?: [{tag, at?, min?, max?}], polls?: [rtu name], \
    /// listen?, address?, host?, server?, publish?}]} (replaces the RTUs and FEPs; see device_configs)
    ops: Vec<Value>,
    /// Refuse the edit when the diagram is no longer at this revision
    base_rev: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct ArrangeArgs {
    /// Diagram name
    name: String,
    /// `one_line`, `layered`, `flow`, `geographic`, `subsystem` or `force`
    layout: String,
    /// Arrange only these block ids; the rest stay where they are
    ids: Option<Vec<String>>,
    /// The subsystem whose blocks to arrange; without it the outer canvas, where a subsystem counts as one block
    #[serde(rename = "in")]
    within: Option<String>,
    /// `lr` (default) or `tb`, for `layered`
    direction: Option<String>,
    /// For `geographic`: block id or bus number to [x, y]
    coords: Option<std::collections::BTreeMap<String, [f64; 2]>>,
    /// Refuse the arrange when the diagram is no longer at this revision
    base_rev: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct ReplaceArgs {
    /// Diagram name
    name: String,
    /// The whole new diagram (version 2)
    diagram: Value,
    /// Refuse the replacement when the diagram is no longer at this revision
    base_rev: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct WriteArg {
    /// Simulated time in seconds
    t: f64,
    /// Published tag to write
    tag: String,
    /// A number, a bool, or a mode name for a tag that has `modes` (see list_tags)
    value: Value,
}

#[derive(Deserialize, JsonSchema)]
struct SimArgs {
    /// Diagram name
    name: String,
    /// Simulated seconds to run
    seconds: f64,
    /// Timed writes to published input tags
    #[serde(default)]
    writes: Vec<WriteArg>,
    /// Tags to record; every published tag when empty
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
struct ExplainArgs {
    /// Diagram name
    name: String,
    /// Published tag to explain
    tag: String,
}

#[derive(Deserialize, JsonSchema)]
struct ImportArgs {
    /// Name of the new diagram
    name: String,
    /// `py` (PYPOWER) or `m` (MATPOWER)
    format: String,
    /// The case file text
    text: String,
}

#[derive(Deserialize, JsonSchema)]
struct RangeTestArgs {
    /// Host name from range_get
    host: String,
}

#[derive(Deserialize, JsonSchema)]
struct BundleArgs {
    /// Diagram name
    name: String,
    /// `x86_64` or `aarch64`
    arch: String,
}

#[derive(Deserialize, JsonSchema)]
struct RunStartArgs {
    /// Diagram name
    name: String,
    /// Milliseconds between published values (50 to 1000, default 100)
    publish_ms: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct RunWriteArg {
    /// Tag to write
    tag: String,
    /// A number, a bool, or a mode name for a tag that has `modes` (see list_tags)
    value: Value,
}

#[derive(Deserialize, JsonSchema)]
struct RunWriteArgs {
    /// Diagram name
    name: String,
    /// Writes to apply before the next step; each is checked on its own
    writes: Vec<RunWriteArg>,
}

type Out = Result<String, String>;

const NO_RANGE: &str = "no range: start studio with --range <dir>";

fn text(v: Value) -> Out {
    Ok(v.to_string())
}

/// A workspace error as the tool's error text: JSON `{error, current}` for a revision conflict, as over HTTP,
/// so the agent can read the current revision; the message alone otherwise.
fn ws(e: WsError) -> String {
    match e {
        WsError::Conflict { .. } => e.json().to_string(),
        e => e.to_string(),
    }
}

fn lesson_err(e: LessonError) -> String {
    e.to_string()
}

fn run_err(e: RunError) -> String {
    match e {
        RunError::Load(i) => json!({ "issues": [i] }).to_string(),
        e => e.to_string(),
    }
}

fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// Run `f` on a blocking thread, outside the workspace lock.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

impl StudioMcp {
    /// Run `f` on the workspace on a blocking thread: edits write the disk under its lock.
    async fn with_ws<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Workspace) -> Result<T, WsError> + Send + 'static,
    ) -> Result<T, String> {
        let w = self.state.ws.clone();
        blocking(move || f(&mut w.lock().unwrap()))
            .await?
            .map_err(ws)
    }

    fn snapshot(&self, name: &str) -> Result<Diagram, String> {
        Ok(self.state.ws.lock().unwrap().get(name).map_err(ws)?.0)
    }
}

#[tool_router]
impl StudioMcp {
    #[tool(
        description = "List every block type with what it is (about), what it may be wired to (connects), its ports (name, direction, kind) and its params (each with help). Port and param names for edit_diagram come from here."
    )]
    async fn list_block_types(&self) -> Out {
        text(json!(help::catalog()))
    }

    #[tool(
        description = "List the starter templates: name, title, category (power, water, industrial), form (diagram or model), description, source, licence and what to try first. needs_data is true when the data must be fetched first (see create_from_template's notice)."
    )]
    async fn list_templates(&self) -> Out {
        text(json!(templates::all()
            .iter()
            .map(template_info)
            .collect::<Vec<_>>()))
    }

    #[tool(
        description = "Create a diagram or a run-only model from a starter template, named `name`. A `diagram` can be edited, simulated and run; a `model` (kind \"model\") is run-only: list_tags, simulate, run_start, run_write and run_stop work, edit_diagram does not. Returns rev, kind and a notice naming data to fetch first, if any."
    )]
    async fn create_from_template(&self, Parameters(a): Parameters<TemplateArgs>) -> Out {
        let c = new_from_template(&self.state.ws, &a.template, &a.name).map_err(ws)?;
        text(created(&c))
    }

    #[tool(
        description = "Suggestions with no AI. With `type` (and optionally `port`): what people wire after that block type in the shipped templates and lessons, `type.port` with a count, most common first. With kind=param and diagram, block, param: the names an expression parameter can use (diagram params, the block's inputs, published tags); empty for other parameters."
    )]
    async fn suggest(&self, Parameters(a): Parameters<super::suggest::Args>) -> Out {
        text(super::suggest::answer(&self.state.ws, &self.state.cfg.dir, &a).map_err(ws)?)
    }

    #[tool(
        description = "List the guided lessons: name, title, goal, number of steps, kind (build, or run_only for a lesson on a run-only model) and whether any number in it is marked unverified."
    )]
    async fn lessons_list(&self) -> Out {
        text(json!(actions::lessons_list()))
    }

    #[tool(
        description = "A lesson as a learner sees it: its steps (what to do, why, the checks, how many hints), its sources and how it is scored. No reference solution and no hint text."
    )]
    async fn lesson_get(&self, Parameters(a): Parameters<LessonName>) -> Out {
        text(json!(actions::lesson_get(&a.name).map_err(lesson_err)?))
    }

    #[tool(
        description = "Start a lesson: creates the working copy `lesson-<name>` (a diagram, or a model for a run-only lesson) for the learner to build in (edit it like any diagram). Refused when that name is taken, so earlier work is never overwritten."
    )]
    async fn lesson_start(&self, Parameters(a): Parameters<LessonName>) -> Out {
        let s = actions::lesson_start(&self.state.ws, &a.name).map_err(lesson_err)?;
        self.state.runs.forget_writes(&s.diagram);
        text(json!(s))
    }

    #[tool(
        description = "A hint for a lesson step, level 1 (a nudge), 2 (where to look) or 3 (the exact thing)."
    )]
    async fn lesson_hint(&self, Parameters(a): Parameters<LessonHintArgs>) -> Out {
        let hint = actions::lesson_hint(&a.name, a.step, a.level).map_err(lesson_err)?;
        text(json!({ "hint": hint }))
    }

    #[tool(
        description = "Check the learner's diagram `lesson-<name>` against a step: one result per check with ok, the blocks it concerns and a detail when red. A step that tells the learner to write tags also has a result per write, red until it was made with run_write or simulate. A missing tag is a red check, not an error."
    )]
    async fn lesson_check(&self, Parameters(a): Parameters<LessonStep>) -> Out {
        let diagram = actions::lesson_diagram(&a.name);
        let (src, _) = (self.state.ws.lock().unwrap())
            .source(&diagram)
            .map_err(ws)?;
        let (dir, wrote) = (self.state.cfg.dir.clone(), self.state.runs.wrote(&diagram));
        let results = blocking(move || actions::lesson_check(src, &dir, &a.name, a.step, &wrote))
            .await?
            .map_err(lesson_err)?;
        text(json!({ "results": results }))
    }

    #[tool(
        description = "The edit operations that solve a lesson step (the reference). Apply them with edit_diagram. The only way the reference is revealed: use it when the learner asks to be shown."
    )]
    async fn lesson_show(&self, Parameters(a): Parameters<LessonStep>) -> Out {
        text(json!({ "ops": actions::lesson_show(&a.name, a.step).map_err(lesson_err)? }))
    }

    #[tool(
        description = "The computed starting diagram of a lesson step (the lesson's start plus every earlier step's reference). Returns it without changing the learner's diagram; replace_diagram applies it."
    )]
    async fn lesson_reset(&self, Parameters(a): Parameters<LessonStep>) -> Out {
        text(json!({ "diagram": actions::lesson_reset(&a.name, a.step).map_err(lesson_err)? }))
    }

    #[tool(
        description = "Score the learner's diagram `lesson-<name>` against the lesson's reference and any published benchmark; says whether it beats the reference by more than the lesson's margin."
    )]
    async fn lesson_score(&self, Parameters(a): Parameters<LessonName>) -> Out {
        actions::lesson_can_score(&a.name).map_err(lesson_err)?;
        let d = self.snapshot(&actions::lesson_diagram(&a.name))?;
        let dir = self.state.cfg.dir.clone();
        let s = blocking(move || actions::lesson_score(&d, &dir, &a.name))
            .await?
            .map_err(lesson_err)?;
        text(json!(s))
    }

    #[tool(
        description = "List the files in the workspace (diagrams and run-only models) with their revision, block count (0 for a model) and kind (diagram or model)."
    )]
    async fn list_diagrams(&self) -> Out {
        text(json!(self.state.ws.lock().unwrap().list()))
    }

    #[tool(description = "Get a diagram and its current revision.")]
    async fn get_diagram(&self, Parameters(a): Parameters<Name>) -> Out {
        let (diagram, rev) = self.state.ws.lock().unwrap().get(&a.name).map_err(ws)?;
        text(json!({ "ports": actions::ports(&diagram), "diagram": diagram, "rev": rev }))
    }

    #[tool(
        description = "Create a diagram (empty unless a whole diagram is given). Returns its revision."
    )]
    async fn create_diagram(&self, Parameters(a): Parameters<CreateArgs>) -> Out {
        let d = a.diagram.map(parse::<Diagram>).transpose()?;
        let rev = self.with_ws(move |w| w.create(&a.name, d)).await?;
        text(json!({ "rev": rev }))
    }

    #[tool(
        description = "Apply a list of edit operations to a diagram, atomically. Checks structure only (a half-built diagram is fine); use validate to check it fully. Returns the new revision."
    )]
    async fn edit_diagram(&self, Parameters(a): Parameters<EditArgs>) -> Out {
        if let Some(m) = super::http::unknown_layout_in(&a.ops) {
            return Err(m);
        }
        let ops = a
            .ops
            .into_iter()
            .map(parse::<Op>)
            .collect::<Result<Vec<_>, _>>()?;
        let w = self.state.ws.clone();
        let e = blocking(move || edit_shared(&w, &a.name, a.base_rev, &ops))
            .await?
            .map_err(ws)?;
        text(edited(&e))
    }

    #[tool(
        description = "Lay out a diagram's blocks automatically (one revision): one_line (power: buses as bars, generators above, loads below), layered (control: inputs left to outputs right, or direction tb), flow, geographic (needs coords: {block id or bus number: [x, y]}), subsystem (by kind of block: grid, water, controls), force. ids limits it to those blocks; the others stay put. Returns the new revision and `moved`: [{id, from, to}], from null for a block that had no position."
    )]
    async fn arrange_diagram(&self, Parameters(a): Parameters<ArrangeArgs>) -> Out {
        if let Some(m) = layout::unknown_layout(&a.layout) {
            return Err(m);
        }
        let req = parse::<ArrangeRequest>(json!({
            "layout": a.layout, "ids": a.ids, "in": a.within, "direction": a.direction, "coords": a.coords,
        }))?;
        let w = self.state.ws.clone();
        let e = blocking(move || edit_shared(&w, &a.name, a.base_rev, &[Op::Arrange(req)]))
            .await?
            .map_err(ws)?;
        text(edited(&e))
    }

    #[tool(
        description = "Replace a whole diagram with a new version 2 diagram. Returns the new revision."
    )]
    async fn replace_diagram(&self, Parameters(a): Parameters<ReplaceArgs>) -> Out {
        let d = parse::<Diagram>(a.diagram)?;
        let rev = self
            .with_ws(move |w| w.replace(&a.name, a.base_rev, d))
            .await?;
        text(json!({ "rev": rev }))
    }

    #[tool(description = "Delete a diagram and its file.")]
    async fn delete_diagram(&self, Parameters(a): Parameters<Name>) -> Out {
        self.with_ws(move |w| w.delete(&a.name)).await?;
        text(json!({}))
    }

    #[tool(
        description = "List a diagram's published tags in publish order: kind (analog or binary), whether it is writable, its min and max (null when unlimited), its `modes` names when it has them (value 0, 1, 2 ...) and, when not writable, why. Fails with the issues when the diagram does not load."
    )]
    async fn list_tags(&self, Parameters(a): Parameters<Name>) -> Out {
        let (src, _) = self.state.ws.lock().unwrap().source(&a.name).map_err(ws)?;
        let dir = self.state.cfg.dir.clone();
        match blocking(move || actions::tags(src, &dir)).await? {
            Ok(tags) => text(json!({ "tags": tags })),
            Err(i) => Err(json!({ "issues": [i] }).to_string()),
        }
    }

    #[tool(
        description = "Start a live run of a diagram: the model steps in real time (1.0x) on the server, whatever else is connected, until run_stop, the diagram's deletion or the server exits. One run per diagram, four at a time. Uses the diagram as it is now. Returns the tags (kind, writable, min, max, modes) that run_write accepts."
    )]
    async fn run_start(&self, Parameters(a): Parameters<RunStartArgs>) -> Out {
        let (src, rev) = self.state.ws.lock().unwrap().source(&a.name).map_err(ws)?;
        let (runs, dir) = (self.state.runs.clone(), self.state.cfg.dir.clone());
        let publish = publish_interval(a.publish_ms);
        let ws = self.state.ws.clone();
        let tags = blocking(move || {
            let alive = || ws.lock().unwrap().source(&a.name).is_ok();
            // no tool arms hardware: a run started here never opens a device
            runs.start(&a.name, src, rev, &dir, publish, false, alive)
        })
        .await?
        .map_err(run_err)?;
        text(json!({ "tags": tags }))
    }

    #[tool(
        description = "Write tags of a running diagram (switch a breaker, move a setpoint). Each write is checked on its own against the tag's kind, writability and limits; a tag with `modes` also takes a mode name; the refused ones come back as `refused` with their reasons, and the run goes on."
    )]
    async fn run_write(&self, Parameters(a): Parameters<RunWriteArgs>) -> Out {
        let writes: Vec<_> = a.writes.into_iter().map(|w| (w.tag, w.value)).collect();
        let refused = self.state.runs.write(&a.name, &writes).map_err(run_err)?;
        text(json!({ "refused": refused }))
    }

    #[tool(description = "Stop the live run of a diagram.")]
    async fn run_stop(&self, Parameters(a): Parameters<Name>) -> Out {
        let runs = self.state.runs.clone();
        blocking(move || runs.stop(&a.name, "stopped"))
            .await?
            .map_err(run_err)?;
        text(json!({}))
    }

    #[tool(
        description = "The latest values of a running diagram: simulated time `t`, every tag in `values`, every block output port in `ports` (keyed block.port), step time and overruns. Fails when the diagram is not running."
    )]
    async fn run_status(&self, Parameters(a): Parameters<Name>) -> Out {
        match self.state.runs.status(&a.name) {
            Some(e) => text(json!(e)),
            None => Err(RunError::NotRunning.to_string()),
        }
    }

    #[tool(
        description = "Check that a diagram loads. Returns issues (empty when valid), each naming the block and port at fault when it can; an issue with severity \"warning\" (an unused ladder program) does not stop the model loading."
    )]
    async fn validate(&self, Parameters(a): Parameters<Name>) -> Out {
        let d = self.snapshot(&a.name)?;
        let dir = self.state.cfg.dir.clone();
        text(json!({ "issues": blocking(move || actions::validate(&d, &dir)).await? }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The field-device config.xml of every RTU and FEP of a diagram (set them with edit_diagram set_devices), as {configs: {device: xml}}. Each is checked as `ferrofire field-device --strict` loads it; an error names the device and tag."
    )]
    async fn device_configs(&self, Parameters(a): Parameters<Name>) -> Out {
        let d = self.snapshot(&a.name)?;
        let dir = self.state.cfg.dir.clone();
        let configs = blocking(move || actions::device_configs(&d, &dir)).await??;
        text(json!({ "configs": configs }))
    }

    #[tool(
        description = "Simulate a diagram for some seconds and return the time axis and one series per tag. A write to a tag with `modes` also takes a mode name. Refused writes are listed in `refused`."
    )]
    async fn simulate(&self, Parameters(a): Parameters<SimArgs>) -> Out {
        let (src, _) = self.state.ws.lock().unwrap().source(&a.name).map_err(ws)?;
        let dir = self.state.cfg.dir.clone();
        let req = SimRequest {
            seconds: a.seconds,
            writes: a
                .writes
                .into_iter()
                .map(|w| TimedWrite {
                    t: w.t,
                    tag: w.tag,
                    value: w.value,
                })
                .collect(),
            tags: a.tags,
        };
        let runs = self.state.runs.clone();
        let sim = blocking(move || {
            let trace = actions::simulate(src, &dir, &req)?;
            runs.simulated(&a.name, &req);
            Ok(trace)
        });
        match sim.await? {
            Ok(trace) => text(json!(trace)),
            Err(SimError::Load(issues)) => Err(json!({ "issues": issues }).to_string()),
            Err(SimError::Bad(m)) => Err(m),
        }
    }

    #[tool(
        description = "Explain how a published tag is computed: the blocks and wires behind it."
    )]
    async fn explain(&self, Parameters(a): Parameters<ExplainArgs>) -> Out {
        let (d, _) = self.state.ws.lock().unwrap().source(&a.name).map_err(ws)?;
        let dir = self.state.cfg.dir.clone();
        let text_ = blocking(move || actions::explain(d, &dir, &a.tag)).await??;
        text(json!({ "text": text_ }))
    }

    #[tool(
        description = "Import a MATPOWER (.m) or PYPOWER (.py) case as a new diagram. Returns its revision and what the import left out."
    )]
    async fn import_case(&self, Parameters(a): Parameters<ImportArgs>) -> Out {
        if !name_ok(&a.name) {
            return Err(ws(WsError::BadName(a.name)));
        }
        let fmt = parse::<CaseFormat>(json!(a.format))?;
        let (d, warnings) = blocking(move || actions::import(&a.text, fmt)).await??;
        let rev = self.with_ws(move |w| w.create(&a.name, Some(d))).await?;
        text(json!({ "rev": rev, "warnings": warnings }))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The SCEPTRE range Studio holds: hosts with roles, interfaces and endpoints, edges, ingest issues and the health of each host. Read-only. An error means no range was loaded (start studio with --range <dir>)."
    )]
    async fn range_get(&self) -> Out {
        text(self.state.range.shown().ok_or(NO_RANGE)?)
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The logged events of the range after number since: {events, values, last}. Each event has a number n and a kind: status (the state of a host changed, with detail), write (a write in the ledger of a field device, or one that Studio sent to the provider; it comes again with the same seq when its state or its source changes, so read the last one), contact (the address from contacted the decoy host by the protocol via, count times; it comes again with a new count) or moved (a provider tag that changed after the write write_seq; observed, not proof of cause). The source of a write is studio (Studio sent it, no ledger has it), hmi (the OPC UA gateway has the matching write), control (a control port, not SCADA), changed (the gateway wrote that point at that place in the order with another value), no_source (the gateway has no such write) or unknown (Studio cannot say, or not yet: it needs about 3 seconds and the ledger of the gateway). values holds the last value of each tag. For the next call pass last as since. Studio keeps the last 500 events, and records them only while it is connected and a Studio page listens: without both, nothing new appears. Read-only; it opens no socket. An error means no range was loaded (start studio with --range <dir>)."
    )]
    async fn range_events(&self, Parameters(a): Parameters<super::range_http::Since>) -> Out {
        self.state.range.get().ok_or(NO_RANGE)?;
        text(super::range_http::events_after(
            &self.state.range.hub,
            a.since,
        ))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "Sync check of the range: the ingest issues and the drift items found from the files alone: a config that does not point at the provider the range names, and a value that a Modbus register cannot carry (yes_no_value, outside_register, gateway_scale). Read-only; it opens no socket."
    )]
    async fn range_sync(&self) -> Out {
        let r = self.state.range.get().ok_or(NO_RANGE)?;
        text(json!(super::range_http::report(&r, None, false)))
    }

    #[tool(
        annotations(read_only_hint = true),
        description = "The read-only test of one range host: Studio reaches each of its endpoints, the provider answers QUERY, every configured tag is served, the device reports its status. Every step that has its inputs runs. Each step has status (pass, fail, not_run), title, endpoint, ms, summary, kind (why it failed), items (failing tags with the reason) and endpoints (each one reached or not). Writes nothing. An error means no range, an unknown host, or Studio is not connected (the person presses Connect in the Range view first, or starts studio with --range-connect)."
    )]
    async fn range_test(&self, Parameters(a): Parameters<RangeTestArgs>) -> Out {
        let r = self.state.range.get().ok_or(NO_RANGE)?;
        let hub = self.state.range.hub.clone();
        let v = blocking(move || {
            super::range_http::test_host(&hub, &r, &a.host, super::range_test::Poll::Off)
        })
        .await?;
        text(v.map_err(|(_, e)| e.to_string())?)
    }

    #[tool(
        description = "Bundle a diagram or run-only model into a standalone executable for x86_64 or aarch64, with the config.xml of each of its devices beside it (bundles/<name>.<device>.xml). Returns the file's path and its download url."
    )]
    async fn bundle(&self, Parameters(a): Parameters<BundleArgs>) -> Out {
        let arch = Arch::parse(&a.arch)?;
        let (d, _) = self.state.ws.lock().unwrap().source(&a.name).map_err(ws)?;
        let (dir, bases, name) = (
            self.state.cfg.dir.clone(),
            self.state.cfg.bases.clone(),
            a.name,
        );
        let out = blocking(move || actions::bundle(&name, d, &dir, arch, &bases)).await??;
        let file = out.file_name().unwrap_or_default().to_string_lossy();
        text(json!({ "path": format!("bundles/{file}"), "url": format!("/api/bundles/{file}") }))
    }
}

#[tool_handler(
    router = self.tool_router,
    instructions = "Edit block diagrams (the ferrofire v2 model format) and simulate them. Workflow: \
call list_block_types first (block type names, port names and params come from it; never guess them); \
create_diagram; edit_diagram with a list of ops (add_block, connect, set_params, ...); validate until it returns \
no issues with an error (a severity \"warning\" issue is advice); simulate to see signals over time; bundle for a standalone executable; run_start steps a diagram in real time, run_write changes its tags while it runs. \
Published tags come from `output` blocks (or set_model publish); writes (run_write, simulate writes) target `input` \
blocks' tags. bundle works for the host architecture only unless the server was started with \
--base-x86-64/--base-aarch64. An edit is atomic: all its ops \
apply or none do. Pass base_rev (from get_diagram) to avoid overwriting a person's concurrent edit. Wire ends are \
\"block.port\"; block and diagram ids match ^[a-z0-9][a-z0-9_-]{0,63}$."
)]
impl ServerHandler for StudioMcp {}

/// The `/mcp` route, to merge into `http::router_with`. Stateless, one JSON reply per request. rmcp's own Host and
/// Origin checks are off because the router's guard has already applied ours.
pub fn route(state: AppState) -> axum::Router {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .disable_allowed_hosts()
        .disable_allowed_origins();
    let service = StreamableHttpService::new(
        move || Ok(StudioMcp::new(state.clone())),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    axum::Router::new().nest_service("/mcp", service)
}

/// Serve MCP on stdin/stdout until the client closes it. Nothing else may write to stdout.
pub async fn serve_stdio(state: AppState) -> Result<(), String> {
    let running = StudioMcp::new(state)
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| e.to_string())?;
    running
        .waiting()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
