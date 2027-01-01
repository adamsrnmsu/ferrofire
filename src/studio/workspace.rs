//! The diagrams of one directory (`<name>.yaml` each): edit operations, atomic autosave, a revision per change and
//! a broadcast of every change. Ops check structure only (ids, types, wire ends), never full validation, so a
//! half-built diagram stays editable.

use super::actions::{self, PortInfo, Source};
use crate::model::diagram::layout::{self, ArrangeRequest};
use crate::model::diagram::{
    block_ports, boxes, devices, is_id,
    ladder::{self, Program},
    parse, tc6, terminal_clash, to_yaml, Block, Device, Diagram, Dir, Param, Port, Subsystem, Wire,
};
use crate::templates::{self, Form, Template};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    AddBlock {
        id: String,
        #[serde(rename = "type")]
        ty: String,
        #[serde(default)]
        params: BTreeMap<String, Param>,
        at: Option<[f64; 2]>,
        /// The box to put it in.
        #[serde(rename = "in", default)]
        within: Option<String>,
    },
    /// Remove a block, or a box with all that is in it.
    RemoveBlock {
        id: String,
    },
    /// Put blocks and boxes of one canvas in a new box; with no `ids`, make an empty box in `in`.
    MakeSubsystem {
        id: String,
        title: Option<String>,
        #[serde(default)]
        ids: Vec<String>,
        #[serde(rename = "in", default)]
        within: Option<String>,
        at: Option<[f64; 2]>,
    },
    /// Take a box away; what was in it stays.
    DissolveSubsystem {
        id: String,
    },
    /// Change the name people read. The id, and so every tag, stays.
    RenameSubsystem {
        id: String,
        title: String,
    },
    /// Leave the block and its wires out of the compiled model; the file keeps them.
    SetDisabled {
        id: String,
        disabled: bool,
    },
    /// Change a block's id everywhere the diagram names it.
    RenameBlock {
        id: String,
        to: String,
    },
    /// `None` removes the param.
    SetParams {
        id: String,
        params: BTreeMap<String, Option<Param>>,
    },
    Move {
        id: String,
        at: [f64; 2],
    },
    Connect {
        from: String,
        to: String,
    },
    Disconnect {
        from: String,
        to: String,
    },
    SetModel {
        dt: Option<f64>,
        substeps: Option<usize>,
        params: Option<Vec<(String, f64)>>,
        publish: Option<Vec<String>>,
    },
    /// Lay blocks out again; the fields are the request's, next to `op`.
    Arrange(ArrangeRequest),
    /// Create or replace the ladder program `name`; never deletes one.
    SetProgram {
        name: String,
        program: Program,
    },
    /// Each `pou` with an LD body in `xml`, set as `SetProgram` would. With `into`, the file must have exactly one
    /// such pou and it is set as the program `into` instead (a plc block's program keeps its name).
    ImportTc6 {
        xml: String,
        #[serde(default)]
        into: Option<String>,
    },
    /// Replace the RTUs and FEPs. A point keeps the number it had; a new one gets the next free number.
    SetDevices {
        devices: Vec<Device>,
    },
}

/// A block an arrange moved: where it was (`None`: it had no position) and where it is now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Moved {
    pub id: String,
    pub from: Option<[f64; 2]>,
    pub to: [f64; 2],
}

/// What an edit did: the new revision and, when an arrange ran, the blocks it moved.
#[derive(Debug, Clone, PartialEq)]
pub struct Edited {
    pub rev: u64,
    pub moved: Option<Vec<Moved>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Changed,
    Deleted,
    Error,
}

/// What a workspace file is: a version 2 diagram (canvas, edits) or a version 1 run-only model (run, tags, plots).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Diagram,
    Model,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub name: String,
    pub rev: u64,
    pub kind: EventKind,
    /// What the file is.
    pub form: Kind,
    pub diagram: Option<Diagram>,
    /// The ports of `diagram`'s blocks, so a client need not know what a block type has.
    pub ports: Option<BTreeMap<String, Vec<PortInfo>>>,
    pub error: Option<String>,
    /// The text of a run-only model, and its `dt`.
    pub text: Option<String>,
    pub dt: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub name: String,
    pub rev: u64,
    /// 0 for a model.
    pub blocks: usize,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WsError {
    BadName(String),
    NotFound(String),
    Exists(String),
    Conflict {
        current: u64,
    },
    Invalid(String),
    /// A well-formed request the layout cannot satisfy.
    Layout(String),
    NoTemplate(String),
    /// A run-only model has no canvas: the message says what to do instead.
    RunOnly(String),
    Io(String),
}

impl WsError {
    /// The JSON body both the HTTP API and MCP return: `{error}`, plus `current` for a revision conflict.
    pub fn json(&self) -> serde_json::Value {
        let mut body = serde_json::json!({ "error": self.to_string() });
        if let Self::Conflict { current } = self {
            body["current"] = (*current).into();
        }
        body
    }
}

impl fmt::Display for WsError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::BadName(n) => {
                write!(f, "bad diagram name `{n}` (use [a-z0-9][a-z0-9_-]{{0,63}})")
            }
            Self::NotFound(n) => write!(f, "no diagram `{n}`"),
            Self::Exists(n) => write!(f, "diagram `{n}` already exists"),
            Self::NoTemplate(n) => write!(
                f,
                "no template `{n}` (see list_templates or GET /api/templates)"
            ),
            Self::RunOnly(n) => write!(
                f,
                "run-only model `{n}` has no canvas: run, simulate and read its tags, or edit {n}.yaml"
            ),
            Self::Conflict { current } => {
                write!(f, "stale base_rev: the diagram is at revision {current}")
            }
            Self::Invalid(m) | Self::Layout(m) | Self::Io(m) => f.write_str(m),
        }
    }
}

pub type Shared = Arc<Mutex<Workspace>>;

/// Most substeps one tick may be split into: each costs a full pass over the model, so this bounds the work a
/// single `set_model` can ask of every later run (a stiff tank needs `dt * k / area + 1`, far below this).
const MAX_SUBSTEPS: usize = 10_000;

/// What identifies a file's content cheaply: its mtime and size. Known gap: a hand edit that keeps the size and lands
/// inside one mtime tick of the previous write is missed until the next change (hash the content to close it).
type Sig = (SystemTime, u64);

fn sig(m: &Metadata) -> Option<Sig> {
    Some((m.modified().ok()?, m.len()))
}

struct Entry {
    d: Diagram,
    rev: u64,
}

/// A version 1 file, kept as text: the engine loads it when it runs.
struct ModelEntry {
    text: String,
    rev: u64,
}

/// What `create_from_template` made.
#[derive(Debug, PartialEq)]
pub struct Created {
    pub rev: u64,
    pub kind: Kind,
    /// Data the template needs that is not in the directory yet, and how to get it.
    pub notice: Option<String>,
}

pub struct Workspace {
    dir: PathBuf,
    entries: BTreeMap<String, Entry>,
    models: BTreeMap<String, ModelEntry>,
    /// mtime and size of every `*.yaml` already read or written, so the poll reloads only what changed on disk.
    seen: HashMap<String, Sig>,
    /// Files whose last version on disk does not parse, with why: edits refuse to save over them.
    broken: HashMap<String, String>,
    /// Highest revision each name has reached, kept across delete so a recreated diagram never reuses a revision.
    high: HashMap<String, u64>,
    tx: broadcast::Sender<Event>,
}

pub(crate) use crate::templates::name_ok;

/// Write `text` to `path` through a temp file beside it, so a crash never leaves a half-written file.
pub(super) fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    // unique per process and per call: another process may save the same file at the same moment
    static TMP: AtomicU64 = AtomicU64::new(0);
    let file = path.file_name().unwrap().to_string_lossy();
    let n = TMP.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{file}.{}.{n}.tmp", std::process::id()));
    let saved = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?; // on disk before the rename
        std::fs::rename(&tmp, path)
    })();
    if saved.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    saved
}

fn io(e: impl fmt::Display) -> WsError {
    WsError::Io(e.to_string())
}

fn bad(m: impl Into<String>) -> WsError {
    WsError::Invalid(m.into())
}

fn finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn block<'a>(d: &'a mut Diagram, id: &str) -> Result<&'a mut Block, WsError> {
    (d.blocks.iter_mut().find(|b| b.id == id)).ok_or_else(|| bad(format!("no block `{id}`")))
}

/// The port a wire end `block.port` names; `source` is the `from` end.
fn end(d: &Diagram, s: &str, source: bool) -> Result<Port, WsError> {
    let (id, pn) = s
        .split_once('.')
        .ok_or_else(|| bad(format!("`{s}` is not block.port")))?;
    let b =
        (d.blocks.iter().find(|b| b.id == id)).ok_or_else(|| bad(format!("no block `{id}`")))?;
    let named: Vec<Port> = block_ports(d, b)
        .map_err(bad)?
        .into_iter()
        .filter(|(n, _)| n == pn)
        .map(|(_, p)| p)
        .collect();
    if named.is_empty() {
        return Err(bad(format!("block {id} has no port `{pn}`")));
    }
    (named
        .iter()
        .find(|p| p.dir == Dir::Terminal || (p.dir == Dir::Out) == source))
    .copied()
    .ok_or_else(|| {
        bad(format!(
            "{s} is not {} port",
            if source { "an output" } else { "an input" }
        ))
    })
}

fn connect(d: &mut Diagram, from: &str, to: &str) -> Result<(), WsError> {
    let (f, t) = (end(d, from, true)?, end(d, to, false)?);
    if f.kind != t.kind {
        let why = terminal_clash(f, t).unwrap_or_else(|| "port kinds differ".into());
        return Err(bad(format!("{from} -> {to}: {why}")));
    }
    if d.wires
        .iter()
        .any(|w| w.to == to && (t.dir == Dir::In || w.from == from))
    {
        return Err(bad(format!("{to} is already wired")));
    }
    d.wires.push(Wire {
        from: from.into(),
        to: to.into(),
    });
    Ok(())
}

/// `id` can be given to a new block of `d`.
fn free_id(d: &Diagram, id: &str) -> Result<(), WsError> {
    if !is_id(id) {
        return Err(bad(format!("block `{id}`: id must match [a-z][a-z0-9_]*")));
    }
    let taken = d.blocks.iter().map(|b| &b.id);
    if taken
        .chain(d.subsystems.iter().map(|s| &s.id))
        .any(|x| x == id)
    {
        return Err(bad(format!("block {id}: duplicate id")));
    }
    Ok(())
}

fn add_block(d: &mut Diagram, b: Block) -> Result<(), WsError> {
    free_id(d, &b.id)?;
    if b.at.is_some_and(|a| !finite(&a)) {
        return Err(bad(format!("block {}: position must be finite", b.id)));
    }
    block_ports(d, &b).map_err(bad)?; // known type
    boxes::check_in(d, b.within.as_deref()).map_err(|e| bad(format!("block {}: {e}", b.id)))?;
    d.blocks.push(b);
    Ok(())
}

fn remove_block(d: &mut Diagram, id: &str) -> Result<(), WsError> {
    if let Some(inside) = boxes::cut(d, id) {
        return inside.iter().try_for_each(|b| remove_block(d, b));
    }
    block(d, id)?;
    d.blocks.retain(|b| b.id != id);
    let p = format!("{id}.");
    d.wires
        .retain(|w| !w.from.starts_with(&p) && !w.to.starts_with(&p));
    Ok(())
}

/// `name` with its `<id>.` prefix changed to `to.`, when what follows is one of `ids`' `ports`.
fn retag(name: &str, id: &str, to: &str, ports: &[String]) -> Option<String> {
    let port = name.strip_prefix(id)?.strip_prefix('.')?;
    ports
        .iter()
        .any(|p| p == port)
        .then(|| format!("{to}.{port}"))
}

/// The params of `b` that name block `id`: a `tag` made of it (`id.port`) and a breaker's `on`.
fn rename_params(b: &mut Block, id: &str, to: &str, ports: &[String]) {
    if let Some(Param::Text(t)) = b.params.get_mut("tag") {
        if let Some(new) = retag(t, id, to, ports) {
            *t = new;
        }
    }
    if b.ty == "breaker" {
        if let Some(Param::Text(on)) = b.params.get_mut("on") {
            if on == id {
                *on = to.into();
            }
        }
    }
}

/// The wire ends `id.port` become `to.port`.
fn rename_ends(d: &mut Diagram, id: &str, to: &str) {
    for w in &mut d.wires {
        for end in [&mut w.from, &mut w.to] {
            if let Some((_, port)) = end.split_once('.').filter(|e| e.0 == id) {
                *end = format!("{to}.{port}");
            }
        }
    }
}

fn rename_block(d: &mut Diagram, id: &str, to: &str) -> Result<(), WsError> {
    let b = block(d, id)?.clone();
    if id == to {
        return Ok(());
    }
    free_id(d, to)?;
    // the names a tag can be made of: the block's ports, and the fault tag of an industrial device
    let mut ports: Vec<String> = block_ports(d, &b)
        .map_err(bad)?
        .into_iter()
        .map(|p| p.0)
        .collect();
    ports.push("fault".into());
    block(d, id)?.id = to.into();
    d.blocks
        .iter_mut()
        .for_each(|b| rename_params(b, id, to, &ports));
    rename_ends(d, id, to);
    let listed = d.devices.iter_mut().flat_map(|x| &mut x.points);
    for t in (d.publish.iter_mut().flatten()).chain(listed.map(|p| &mut p.tag)) {
        if let Some(new) = retag(t, id, to, &ports) {
            *t = new;
        }
    }
    Ok(())
}

fn set_params(
    d: &mut Diagram,
    id: &str,
    params: &BTreeMap<String, Option<Param>>,
) -> Result<(), WsError> {
    let b = block(d, id)?;
    for (k, v) in params {
        match v {
            Some(v) => b.params.insert(k.clone(), v.clone()),
            None => b.params.remove(k),
        };
    }
    // a variadic block whose ports shrank loses the wires to the ports that are gone
    let b = block(d, id)?.clone();
    let live: Vec<String> = block_ports(d, &b)
        .map_err(bad)?
        .into_iter()
        .map(|(n, _)| format!("{id}.{n}"))
        .collect();
    let p = format!("{id}.");
    let gone = |e: &String| e.starts_with(&p) && !live.contains(e);
    d.wires.retain(|w| !gone(&w.from) && !gone(&w.to));
    Ok(())
}

fn move_block(d: &mut Diagram, id: &str, at: [f64; 2]) -> Result<(), WsError> {
    if !finite(&at) {
        return Err(bad("position must be finite"));
    }
    if !boxes::shift(d, id, at) {
        block(d, id)?.at = Some(at);
    }
    Ok(())
}

fn disconnect(d: &mut Diagram, from: &str, to: &str) -> Result<(), WsError> {
    let n = d.wires.len();
    d.wires.retain(|w| !(w.from == from && w.to == to));
    if d.wires.len() == n {
        return Err(bad(format!("no wire {from} -> {to}")));
    }
    Ok(())
}

fn set_model(
    d: &mut Diagram,
    dt: Option<f64>,
    substeps: Option<usize>,
    params: &Option<Vec<(String, f64)>>,
    publish: &Option<Vec<String>>,
) -> Result<(), WsError> {
    if let Some(dt) = dt {
        if !(dt.is_finite() && dt > 0.0) {
            return Err(bad("dt must be a positive number"));
        }
        d.dt = dt;
    }
    if substeps.is_some_and(|n| !(1..=MAX_SUBSTEPS).contains(&n)) {
        return Err(bad(format!("substeps must be from 1 to {MAX_SUBSTEPS}")));
    }
    d.substeps = substeps.or(d.substeps);
    if let Some(p) = params {
        d.params = p.clone();
    }
    if let Some(p) = publish {
        d.publish = Some(p.clone());
    }
    Ok(())
}

fn arrange(d: &mut Diagram, req: &ArrangeRequest) -> Result<Vec<Moved>, WsError> {
    let v = boxes::view(d, req.within.as_deref()).map_err(WsError::Layout)?;
    let to = layout::arrange_at(&v.d, req).map_err(WsError::Layout)?;
    // by index, which stays unambiguous when a hand-edited file repeats an id
    let mut place = |i: usize, to| match v.blocks.get(i) {
        Some(&b) => d.blocks[b].at.replace(to),
        None => d.subsystems[v.boxes[i - v.blocks.len()]].at.replace(to),
    };
    Ok(to
        .into_iter()
        .map(|(i, to)| Moved {
            from: place(i, to),
            id: v.d.blocks[i].id.clone(),
            to,
        })
        .collect())
}

fn make_subsystem(d: &mut Diagram, s: Subsystem, ids: &[String]) -> Result<(), WsError> {
    free_id(d, &s.id)?;
    if s.at.is_some_and(|a| !finite(&a)) {
        return Err(bad("position must be finite"));
    }
    boxes::make(d, s, ids).map_err(bad)
}

/// The ops on a box.
fn box_op(d: &mut Diagram, op: &Op) -> Result<(), WsError> {
    match op {
        Op::MakeSubsystem {
            id,
            title,
            ids,
            within,
            at,
        } => {
            let s = Subsystem {
                id: id.clone(),
                title: title.clone(),
                within: within.clone(),
                at: *at,
            };
            make_subsystem(d, s, ids)
        }
        Op::DissolveSubsystem { id } => boxes::dissolve(d, id).map_err(bad),
        Op::RenameSubsystem { id, title } => boxes::rename(d, id, title).map_err(bad),
        _ => unreachable!("box_op: {op:?}"),
    }
}

fn apply(d: &mut Diagram, op: &Op) -> Result<Option<Vec<Moved>>, WsError> {
    match op {
        Op::Arrange(req) => arrange(d, req).map(Some),
        Op::SetProgram { .. } | Op::ImportTc6 { .. } => program_op(d, op).map(|()| None),
        Op::SetDisabled { .. } | Op::RenameBlock { .. } => id_op(d, op).map(|()| None),
        Op::SetDevices { devices } => set_devices(d, devices.clone()).map(|()| None),
        Op::MakeSubsystem { .. } | Op::DissolveSubsystem { .. } | Op::RenameSubsystem { .. } => {
            box_op(d, op).map(|()| None)
        }
        _ => block_op(d, op).map(|()| None),
    }
}

/// The ops on a block that is already there, by its id alone.
fn id_op(d: &mut Diagram, op: &Op) -> Result<(), WsError> {
    match op {
        Op::SetDisabled { id, disabled } => block(d, id).map(|b| b.disabled = *disabled),
        Op::RenameBlock { id, to } => rename_block(d, id, to),
        _ => unreachable!("id_op: {op:?}"),
    }
}

fn program_op(d: &mut Diagram, op: &Op) -> Result<(), WsError> {
    match op {
        Op::SetProgram { name, program } => set_program(d, name, program.clone()),
        Op::ImportTc6 { xml, into } => {
            let found = tc6::import_as(xml, into.as_deref()).map_err(bad)?;
            (found.into_iter()).try_for_each(|(n, p)| set_program(d, &n, p))
        }
        _ => unreachable!("program_op: {op:?}"),
    }
}

fn block_op(d: &mut Diagram, op: &Op) -> Result<(), WsError> {
    match op {
        Op::AddBlock {
            id,
            ty,
            params,
            at,
            within,
        } => add_block(
            d,
            Block {
                id: id.clone(),
                ty: ty.clone(),
                within: within.clone(),
                params: params.clone(),
                at: *at,
                disabled: false,
            },
        ),
        Op::RemoveBlock { id } => remove_block(d, id),
        Op::SetParams { id, params } => set_params(d, id, params),
        Op::Move { id, at } => move_block(d, id, *at),
        Op::Connect { from, to } => connect(d, from, to),
        Op::Disconnect { from, to } => disconnect(d, from, to),
        Op::SetModel {
            dt,
            substeps,
            params,
            publish,
        } => set_model(d, *dt, *substeps, params, publish),
        _ => unreachable!("block_op: {op:?}"),
    }
}

/// `ops` applied in order to `d`; the blocks an arrange moved, if one ran.
pub fn apply_ops(d: &mut Diagram, ops: &[Op]) -> Result<Option<Vec<Moved>>, WsError> {
    let mut moved: Option<Vec<Moved>> = None;
    for op in ops {
        let Some(m) = apply(d, op)? else {
            continue;
        };
        // two arranges in one edit: keep each block's first `from` and last `to`
        let all = moved.get_or_insert_with(Vec::new);
        for x in m {
            match all.iter_mut().find(|y| y.id == x.id) {
                Some(y) => y.to = x.to,
                None => all.push(x),
            }
        }
    }
    // a block a later arrange put back where it started did not move
    if let Some(m) = &mut moved {
        m.retain(|x| x.from != Some(x.to));
    }
    Ok(moved)
}

/// `Workspace::edit` with the work (a layout can take a while) done on a snapshot, outside the lock; the lock is
/// taken again only to commit. If the diagram changed in between, the edit is refused with a `Conflict`, unless the
/// caller gave no `base_rev` (it asked for last-write-wins): then it is redone on the new snapshot, a few times.
pub fn edit_shared(
    ws: &Shared,
    name: &str,
    base_rev: Option<u64>,
    ops: &[Op],
) -> Result<Edited, WsError> {
    for _ in 0..if base_rev.is_none() { 4 } else { 1 } {
        match try_edit(ws, name, base_rev, ops) {
            Err(WsError::Conflict { .. }) if base_rev.is_none() => {}
            r => return r,
        }
    }
    // An edit without a base revision must land: after losing the race this often, apply it under the lock (a layout then
    // holds it, as before the layout moved off the lock).
    let mut w = ws.lock().unwrap();
    let (mut d, rev) = w.snapshot(name, None)?;
    let moved = apply_ops(&mut d, ops)?;
    w.commit_edit(name, rev, d, moved)
}

/// One optimistic edit: snapshot and lay out off the lock, then commit under it (`Conflict` when another edit landed first).
fn try_edit(ws: &Shared, name: &str, base_rev: Option<u64>, ops: &[Op]) -> Result<Edited, WsError> {
    let (mut d, rev) = ws.lock().unwrap().snapshot(name, base_rev)?;
    let moved = apply_ops(&mut d, ops)?;
    ws.lock().unwrap().commit_edit(name, rev, d, moved)
}

fn set_devices(d: &mut Diagram, new: Vec<Device>) -> Result<(), WsError> {
    let new = devices::number(new, &d.devices);
    devices::check(&new).map_err(bad)?;
    d.devices = new;
    Ok(())
}

fn set_program(d: &mut Diagram, name: &str, p: Program) -> Result<(), WsError> {
    if !is_id(name) {
        return Err(bad(format!("bad program name `{name}`")));
    }
    ladder::check_st(&p).map_err(|e| bad(format!("{name}: {e}")))?;
    d.programs.insert(name.into(), p);
    Ok(())
}

/// A new whole diagram, checked. Devices that differ from `old` are checked and numbered as `set_devices` would; the
/// stored ones pass, so that Undo of another edit works on a hand-written list `set_devices` would refuse.
fn checked(mut d: Diagram, old: Vec<Device>) -> Result<Diagram, WsError> {
    check(&d)?;
    if d.devices != old {
        let new = std::mem::replace(&mut d.devices, old);
        set_devices(&mut d, new)?;
    }
    Ok(d)
}

/// A whole diagram checked as ops would build it.
fn check(d: &Diagram) -> Result<(), WsError> {
    if d.version != 2 {
        return Err(bad(format!("unsupported version {}", d.version)));
    }
    boxes::check(d).map_err(bad)?;
    let mut t = Diagram {
        blocks: vec![],
        wires: vec![],
        ..d.clone()
    };
    for b in &d.blocks {
        add_block(&mut t, b.clone())?;
    }
    for (name, p) in &d.programs {
        ladder::check_st(p).map_err(|e| bad(format!("{name}: {e}")))?;
    }
    (d.wires.iter()).try_for_each(|w| connect(&mut t, &w.from, &w.to))
}

enum Loaded {
    Diagram(Diagram),
    Model(String),
}

#[derive(Deserialize)]
struct Version {
    version: u32,
    #[serde(default)]
    dt: Option<f64>,
}

impl Workspace {
    pub fn open(dir: &Path) -> Result<Workspace, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut w = Workspace {
            dir: dir.to_path_buf(),
            entries: BTreeMap::new(),
            models: BTreeMap::new(),
            seen: HashMap::new(),
            broken: HashMap::new(),
            high: HashMap::new(),
            tx: broadcast::channel(256).0,
        };
        w.rescan();
        Ok(w)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }

    pub fn list(&self) -> Vec<Summary> {
        let diagrams = self.entries.iter().map(|(n, e)| Summary {
            name: n.clone(),
            rev: e.rev,
            blocks: e.d.blocks.len(),
            kind: Kind::Diagram,
        });
        let models = self.models.iter().map(|(n, e)| Summary {
            name: n.clone(),
            rev: e.rev,
            blocks: 0,
            kind: Kind::Model,
        });
        let mut all: Vec<Summary> = diagrams.chain(models).collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// The text and revision of a run-only model.
    pub fn model(&self, name: &str) -> Result<(String, u64), WsError> {
        if !name_ok(name) {
            return Err(WsError::BadName(name.into()));
        }
        (self.models.get(name))
            .map(|e| (e.text.clone(), e.rev))
            .ok_or_else(|| WsError::NotFound(name.into()))
    }

    /// The `dt` a run-only model says, if it parses and has one.
    pub fn model_dt(&self, name: &str) -> Option<f64> {
        let (text, _) = self.model(name).ok()?;
        serde_saphyr::from_str::<Version>(&text).ok()?.dt
    }

    pub fn model_text(&self, name: &str) -> Result<String, WsError> {
        self.model(name).map(|m| m.0)
    }

    /// What a run, a simulation or a tag list reads: the diagram or the model of that name, and its revision.
    pub fn source(&self, name: &str) -> Result<(Source, u64), WsError> {
        match self.model(name) {
            Ok((text, rev)) => Ok((
                Source::Model {
                    name: name.into(),
                    text,
                },
                rev,
            )),
            Err(WsError::NotFound(_)) => {
                let (d, rev) = self.get(name)?;
                Ok((Source::Diagram(d), rev))
            }
            Err(e) => Err(e),
        }
    }

    pub fn get(&self, name: &str) -> Result<(Diagram, u64), WsError> {
        let e = self.entry(name)?;
        Ok((e.d.clone(), e.rev))
    }

    fn entry(&self, name: &str) -> Result<&Entry, WsError> {
        if !name_ok(name) {
            return Err(WsError::BadName(name.into()));
        }
        if self.models.contains_key(name) {
            return Err(WsError::RunOnly(name.into()));
        }
        self.entries
            .get(name)
            .ok_or_else(|| WsError::NotFound(name.into()))
    }

    /// The revision a diagram gets when it is (re)created or reloaded: one past the highest it ever had.
    fn next_rev(&self, name: &str) -> u64 {
        self.high.get(name).map_or(1, |h| h + 1)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.yaml"))
    }

    fn emit(
        &self,
        name: &str,
        rev: u64,
        kind: EventKind,
        diagram: Option<Diagram>,
        error: Option<String>,
    ) {
        let form = if self.models.contains_key(name) {
            Kind::Model
        } else {
            Kind::Diagram
        };
        // no subscriber is not an error
        self.tx
            .send(Event {
                name: name.into(),
                rev,
                kind,
                form,
                ports: diagram.as_ref().map(actions::ports),
                diagram,
                error,
                text: self.models.get(name).map(|m| m.text.clone()),
                dt: self.model_dt(name),
            })
            .ok();
    }

    /// Write `text` to `<name>.yaml` (temp file, then rename) and note its mtime as seen.
    fn save(&mut self, name: &str, text: &str, rev: u64) -> Result<(), WsError> {
        let path = self.path(name);
        write_atomic(&path, text).map_err(io)?;
        self.high.insert(name.into(), rev);
        if let Some(s) = std::fs::metadata(&path).ok().and_then(|m| sig(&m)) {
            self.seen.insert(name.into(), s);
        }
        self.broken.remove(name);
        Ok(())
    }

    /// Write `d`, record it at `rev` and broadcast it.
    fn commit(&mut self, name: &str, d: Diagram, rev: u64) -> Result<u64, WsError> {
        self.save(name, &to_yaml(&d), rev)?;
        self.emit(name, rev, EventKind::Changed, Some(d.clone()), None);
        self.entries.insert(name.into(), Entry { d, rev });
        Ok(rev)
    }

    pub fn create(&mut self, name: &str, d: Option<Diagram>) -> Result<u64, WsError> {
        self.free(name)?;
        let d = d.unwrap_or(Diagram {
            subsystems: vec![],
            version: 2,
            dt: 0.05,
            substeps: None,
            time_scale: None,
            params: vec![],
            blocks: vec![],
            wires: vec![],
            publish: None,
            programs: Default::default(),
            devices: vec![],
        });
        let d = checked(d, vec![])?;
        let rev = self.next_rev(name);
        self.commit(name, d, rev)
    }

    /// `BadName` for a name no file may have, `Exists` when a diagram, a model or a file has it.
    fn free(&self, name: &str) -> Result<(), WsError> {
        if !name_ok(name) {
            return Err(WsError::BadName(name.into()));
        }
        let taken = self.entries.contains_key(name) || self.models.contains_key(name);
        if taken || self.path(name).exists() {
            return Err(WsError::Exists(name.into()));
        }
        Ok(())
    }

    /// A new run-only model: `yaml` must be a version 1 file.
    pub fn create_model(&mut self, name: &str, yaml: &str) -> Result<u64, WsError> {
        self.free(name)?;
        let v = serde_saphyr::from_str::<Version>(yaml).map_err(|e| bad(e.to_string()))?;
        if v.version != 1 {
            return Err(bad(format!(
                "a run-only model is version 1, not {}",
                v.version
            )));
        }
        let rev = self.next_rev(name);
        self.save(name, yaml, rev)?;
        self.models.insert(
            name.into(),
            ModelEntry {
                text: yaml.into(),
                rev,
            },
        );
        self.emit(name, rev, EventKind::Changed, None, None);
        Ok(rev)
    }

    /// New from a template: a diagram or a run-only model named `name`. Nothing is written when the name is bad or
    /// taken.
    pub fn create_from_template(&mut self, t: &Template, name: &str) -> Result<Created, WsError> {
        self.free(name)?;
        let files = templates::instantiate(t, name).map_err(bad)?;
        let (main, extras) = files.split_first().expect("a manifest lists a file");
        templates::put_new(&self.dir, extras).map_err(WsError::Io)?;
        let (kind, rev) = self
            .create_text(name, t.manifest.form, &main.1)
            .inspect_err(|_| {
                for (f, _) in extras {
                    let _ = std::fs::remove_file(self.dir.join(f));
                }
            })?;
        let notice = templates::missing_data(t, &self.dir, name);
        Ok(Created { rev, kind, notice })
    }

    fn create_text(&mut self, name: &str, form: Form, text: &str) -> Result<(Kind, u64), WsError> {
        match form {
            Form::Diagram => {
                let d = parse(text).map_err(bad)?;
                Ok((Kind::Diagram, self.create(name, Some(d))?))
            }
            Form::Model => Ok((Kind::Model, self.create_model(name, text)?)),
        }
    }

    /// The diagram and its revision for an edit based on `base_rev`, after a look at the disk: a hand edit that
    /// landed since the last poll is loaded first, and one that does not parse refuses the edit.
    fn current(&mut self, name: &str, base_rev: Option<u64>) -> Result<(Diagram, u64), WsError> {
        self.entry(name)?;
        let path = self.path(name);
        let on_disk = std::fs::metadata(&path).ok().filter(Metadata::is_file);
        if let Some(s) = on_disk.as_ref().and_then(sig) {
            if self.seen.insert(name.into(), s) != Some(s) {
                self.reload(name, &path);
            }
        }
        if let Some(why) = self.broken.get(name) {
            return Err(bad(format!(
                "{name}.yaml on disk does not parse ({why}): fix or remove it first"
            )));
        }
        let e = self.entry(name)?;
        match base_rev {
            Some(b) if b != e.rev => Err(WsError::Conflict { current: e.rev }),
            _ => Ok((e.d.clone(), e.rev)),
        }
    }

    /// The first half of an edit done outside the lock: see `edit_shared`.
    pub fn snapshot(
        &mut self,
        name: &str,
        base_rev: Option<u64>,
    ) -> Result<(Diagram, u64), WsError> {
        self.current(name, base_rev)
    }

    /// The second half: save `d`, made from `snapshot`'s diagram at `rev`, unless the diagram moved on since.
    pub fn commit_edit(
        &mut self,
        name: &str,
        rev: u64,
        d: Diagram,
        moved: Option<Vec<Moved>>,
    ) -> Result<Edited, WsError> {
        self.current(name, Some(rev))?;
        let rev = self.commit(name, d, rev + 1)?;
        Ok(Edited { rev, moved })
    }

    pub fn edit(
        &mut self,
        name: &str,
        base_rev: Option<u64>,
        ops: &[Op],
    ) -> Result<Edited, WsError> {
        let (mut d, rev) = self.current(name, base_rev)?;
        let moved = apply_ops(&mut d, ops)?;
        let rev = self.commit(name, d, rev + 1)?;
        Ok(Edited { rev, moved })
    }

    pub fn replace(
        &mut self,
        name: &str,
        base_rev: Option<u64>,
        d: Diagram,
    ) -> Result<u64, WsError> {
        let (old, rev) = self.current(name, base_rev)?;
        let d = checked(d, old.devices)?;
        self.commit(name, d, rev + 1)
    }

    pub fn delete(&mut self, name: &str) -> Result<(), WsError> {
        let rev = match self.models.get(name) {
            Some(m) => m.rev,
            None => self.entry(name)?.rev,
        };
        match std::fs::remove_file(self.path(name)) {
            // already gone (removed by hand since the last poll): the goal is met
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
            _ => {}
        }
        // a diagram without a scenario file is the usual case
        std::fs::remove_file(self.dir.join("scenarios").join(format!("{name}.yaml"))).ok();
        self.broken.remove(name);
        self.emit(name, rev, EventKind::Deleted, None, None);
        self.entries.remove(name);
        self.models.remove(name);
        self.seen.remove(name);
        Ok(())
    }

    /// Reload what changed on disk since it was last read or written; the names that changed or vanished.
    /// A file that no longer parses keeps the last good diagram and emits an `Error` event.
    pub fn rescan(&mut self) -> Vec<String> {
        let mut changed = vec![];
        let mut on_disk = vec![];
        // An unreadable directory or entry says nothing about which files exist: keep everything as it is.
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return changed;
        };
        for f in files {
            let Ok(f) = f else {
                return changed;
            };
            let p = f.path();
            let Some(name) = (p.extension().is_some_and(|e| e == "yaml"))
                .then(|| p.file_stem()?.to_str().map(String::from))
                .flatten()
                .filter(|n| name_ok(n))
            else {
                continue;
            };
            on_disk.push(name.clone());
            let Some(s) = f.metadata().ok().and_then(|m| sig(&m)) else {
                continue;
            };
            if self.seen.insert(name.clone(), s) == Some(s) {
                continue;
            }
            if self.reload(&name, &p) {
                changed.push(name);
            }
        }
        let gone: Vec<(String, u64)> = (self.entries.iter())
            .map(|(n, e)| (n, e.rev))
            .chain(self.models.iter().map(|(n, e)| (n, e.rev)))
            .filter(|(n, _)| !on_disk.contains(n))
            .map(|(n, rev)| (n.clone(), rev))
            .collect();
        for (n, rev) in gone {
            self.emit(&n, rev, EventKind::Deleted, None, None);
            self.entries.remove(&n);
            self.models.remove(&n);
            self.seen.remove(&n);
            self.broken.remove(&n);
            changed.push(n);
        }
        changed
    }

    /// Read `name` from `p`: a diagram or a model replaces the entry (true), a file that does not parse is remembered as
    /// broken and announced.
    fn reload(&mut self, name: &str, p: &Path) -> bool {
        match Self::load(p) {
            Ok(loaded) => {
                let rev = self.next_rev(name);
                self.high.insert(name.into(), rev);
                self.broken.remove(name);
                self.adopt(name, rev, loaded);
                true
            }
            Err(e) => {
                let rev = match self.models.get(name) {
                    Some(m) => m.rev,
                    None => self.entries.get(name).map_or(0, |e| e.rev),
                };
                let msg = format!("{name}.yaml: {e}");
                self.emit(name, rev, EventKind::Error, None, Some(msg));
                self.broken.insert(name.into(), e);
                false
            }
        }
    }

    /// Hold what was read from disk as a diagram or a model, whichever it was before, and say so.
    fn adopt(&mut self, name: &str, rev: u64, loaded: Loaded) {
        match loaded {
            Loaded::Diagram(d) => {
                self.models.remove(name);
                self.emit(name, rev, EventKind::Changed, Some(d.clone()), None);
                self.entries.insert(name.into(), Entry { d, rev });
            }
            Loaded::Model(text) => {
                self.entries.remove(name);
                self.models.insert(name.into(), ModelEntry { text, rev });
                self.emit(name, rev, EventKind::Changed, None, None);
            }
        }
    }

    /// A version 2 file is a diagram, a version 1 file a run-only model; another version is an error.
    fn load(p: &Path) -> Result<Loaded, String> {
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        match serde_saphyr::from_str::<Version>(&text)
            .map_err(|e| e.to_string())?
            .version
        {
            2 => parse(&text).map(Loaded::Diagram),
            1 => Ok(Loaded::Model(text)),
            v => Err(format!("unsupported version {v}")),
        }
    }
}
