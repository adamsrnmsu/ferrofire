//! The Safety part of Analyze: `prove` and `margin` on the model that is open. They run the model offline, so nothing here
//! writes to a run or to a range.

use super::actions::{load_source, tags_of, Source, TagInfo};
use super::devices::{configs, servable};
use super::http::{blocking, body, n1_slot, refuse, ApiErr, AppState, Res};
use crate::fd::config::aliases;
use crate::margin;
use crate::model::diagram::devices::{Device, DeviceKind, DevicePoint};
use crate::model::Model;
use crate::power::analyze::free_threads;
use crate::prove::{self, Ask, Limit, Rtu};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A question ends with a message after this long.
const BUDGET: Duration = Duration::from_secs(30);
/// The strip of a rule has this many cells at most.
const MOMENTS: usize = 60;
/// The most rules of one question.
const RULES: usize = 20;
/// The longest run that can be asked for, in seconds of plant time.
const LONGEST: f64 = 86_400.0;
/// A larger file is no config.xml.
const CONFIG_BYTES: u64 = 1 << 20;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/diagrams/{name}/safety", get(look))
        .route("/api/diagrams/{name}/safety/prove", post(prove))
        .route("/api/diagrams/{name}/safety/margin", post(margin))
}

// ---- the RTUs ----------------------------------------------------------------------------------------------------

/// The RTUs that a write goes through.
struct Rtus {
    all: Vec<Rtu>,
    /// `devices` of the diagram, `files` beside it, or `made` for the question: one RTU that can write every input and open or
    /// shut every power device. The inputs are then published, as in a range that has such an RTU.
    from: &'static str,
    /// What was left out, and why.
    left: Vec<String>,
}

/// The first of these that gives an RTU: the devices of the diagram, the config files beside it, one made up.
fn rtus(m: &mut Model, src: &Source, dir: &std::path::Path) -> Rtus {
    let mut left = vec![];
    let own = |left: &mut Vec<String>| match src {
        Source::Diagram(d) if !d.devices.is_empty() => {
            let made = configs(m, &d.devices).map_err(|e| left.push(e));
            let made = made.unwrap_or_default().into_iter();
            made.map(|(name, xml)| (dir.join(name + ".xml"), xml))
                .collect()
        }
        _ => vec![],
    };
    let mine = own(&mut left);
    let files = beside(m, dir, &mut left);
    for (from, found) in [("devices", mine), ("files", files)] {
        let all = alone(found, &mut left);
        if !all.is_empty() {
            return Rtus { all, from, left };
        }
    }
    m.publish_inputs();
    Rtus {
        all: alone(any(m, &mut left), &mut left),
        from: "made",
        left,
    }
}

/// The RTUs that `prove` can run.
fn alone(found: Vec<(PathBuf, String)>, left: &mut Vec<String>) -> Vec<Rtu> {
    let one = |(path, xml): (PathBuf, String)| {
        let r = Rtu::of(&path.to_string_lossy(), &xml);
        r.map_err(|e| left.push(e)).ok()
    };
    found.into_iter().filter_map(one).collect()
}

/// The config files in `dir` of RTUs that write tags of `m`, by name.
fn beside(m: &Model, dir: &std::path::Path, left: &mut Vec<String>) -> Vec<(PathBuf, String)> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let small = |p: &PathBuf| {
        p.metadata()
            .is_ok_and(|f| f.is_file() && f.len() <= CONFIG_BYTES)
    };
    let mut paths: Vec<PathBuf> = (files.map(|f| f.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "xml") && small(p))
        .collect();
    paths.sort();
    let mut out = vec![];
    for path in paths {
        let Ok(xml) = std::fs::read_to_string(&path) else {
            continue;
        };
        let outputs = aliases(&xml).map_or(vec![], |a| a.outputs);
        let (known, other): (Vec<_>, Vec<_>) = outputs.into_iter().partition(|t| m.writable(t));
        match (known.is_empty(), other.first()) {
            (true, _) => {}
            (false, None) => out.push((path, xml)),
            (false, Some(t)) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                left.push(format!("{file}: the model takes no write to `{t}`"));
            }
        }
    }
    out
}

/// One RTU that can write what an operator can: every input but the faults, and what is in service in the power model.
fn any(m: &Model, left: &mut Vec<String>) -> Vec<(PathBuf, String)> {
    let inputs: HashSet<&str> = m.input_tags().collect();
    let command = |t: &str| match inputs.contains(t) {
        true => !t.ends_with(".fault"),
        false => t.ends_with(".active"),
    };
    let tags = servable(m, tags_of(m)).into_iter();
    let points: Vec<DevicePoint> = (tags.filter(|t| t.writable && command(&t.tag)))
        .map(|t| DevicePoint::of(&t.tag))
        .collect();
    if points.is_empty() {
        return vec![];
    }
    let rtu = Device {
        name: "rtu".into(),
        kind: DeviceKind::Rtu,
        protocol: "dnp3".into(),
        listen: None,
        address: None,
        host: None,
        server: None,
        publish: None,
        polls: vec![],
        points,
    };
    let made = configs(m, &[rtu]).map_err(|e| left.push(e));
    let made = made.unwrap_or_default().into_values();
    made.map(|xml| (PathBuf::from("rtu.xml"), xml)).collect()
}

/// The model file of a name, its RTUs and its tags.
struct Plant {
    path: String,
    rtus: Rtus,
    tags: Vec<TagInfo>,
    /// Device name -> block, for the canvas.
    blocks: HashMap<String, String>,
}

impl Plant {
    /// Off the async threads: it reads files and compiles the model.
    fn open(st: &AppState, name: &str) -> Result<Plant, ApiErr> {
        let (src, _) = st.ws.lock().unwrap().source(name)?;
        let dir = &st.cfg.dir;
        let mut m = load_source(&src, dir).map_err(|i| wrong(&i.message))?;
        Ok(Plant {
            path: (dir.join(format!("{name}.yaml"))).to_string_lossy().into(),
            rtus: rtus(&mut m, &src, dir),
            tags: tags_of(&m),
            blocks: src.blocks(),
        })
    }

    /// What every answer says about the RTUs.
    fn about(&self) -> Value {
        let name = |r: &Rtu| {
            let stem = std::path::Path::new(&r.path).file_stem();
            stem.map(|s| s.to_string_lossy().into_owned())
        };
        let names: Vec<_> = self.rtus.all.iter().map(name).collect();
        json!({"from": self.rtus.from, "names": names, "left": self.rtus.left})
    }
}

fn wrong(msg: &str) -> ApiErr {
    refuse(StatusCode::UNPROCESSABLE_ENTITY, msg)
}

/// One core stays free for a run.
fn cost() -> Limit {
    Limit {
        threads: free_threads(),
        until: Some(Instant::now() + BUDGET),
    }
}

/// A time that a run can have.
fn seconds(what: &str, s: f64) -> Result<f64, ApiErr> {
    match s > 0.0 && s <= LONGEST {
        true => Ok(s),
        false => Err(refuse(
            StatusCode::BAD_REQUEST,
            &format!("{what} must be more than 0 and at most {LONGEST} s"),
        )),
    }
}

// ---- the questions -----------------------------------------------------------------------------------------------

/// The tags of the model and the RTUs that a question will use.
async fn look(State(st): State<AppState>, Path(name): Path<String>) -> Res {
    let p = blocking(move || Plant::open(&st, &name)).await??;
    let (tags, blocks) = (&p.tags, &p.blocks);
    Ok(Json(
        json!({"tags": tags, "blocks": blocks, "rtus": p.about()}),
    ))
}

#[derive(Deserialize)]
struct ProveReq {
    rules: Vec<String>,
    /// Seconds of plant time.
    seconds: f64,
}

/// `prove` for each rule, in order: its JSON, or `{never, error}` for a rule that cannot be asked. The numbers of the rules over
/// a run with no write come with them. It takes the N-1 slot.
// ponytail: one search for each rule, each with the same runs. Judge all the rules in one run if that gets slow.
async fn prove(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: ProveReq = body(&b)?;
    let length = seconds("The time", r.seconds)?;
    if r.rules.len() > RULES {
        let msg = format!("At most {RULES} rules can be asked at once.");
        return Err(refuse(StatusCode::BAD_REQUEST, &msg));
    }
    let slot = n1_slot(&st.runs, true)?;
    let v = blocking(move || {
        let _slot = slot;
        judge(&Plant::open(&st, &name)?, &r.rules, length)
    })
    .await??;
    Ok(Json(v))
}

fn judge(p: &Plant, rules: &[String], length: f64) -> Result<Value, ApiErr> {
    if p.rtus.all.is_empty() {
        return Err(wrong(
            "Nobody can write a tag of this model, so there is no write to try.",
        ));
    }
    let mut ask = Ask {
        model: &p.path,
        inputs: p.rtus.from == "made",
        rtus: &p.rtus.all,
        never: "",
        length,
        every: None,
        moments: Some(MOMENTS),
        limit: cost(),
    };
    let quiet = prove::quiet_run(ask, rules).map_err(|e| wrong(&e))?;
    let mut results = vec![];
    for rule in rules {
        ask.never = rule;
        let error = |e| json!({"never": rule, "error": e});
        results.push(prove::answer(ask).unwrap_or_else(error));
    }
    Ok(json!({"results": results, "quiet": quiet, "rtus": p.about()}))
}

#[derive(Deserialize)]
struct MarginReq {
    event: String,
    limit: String,
    action: String,
    /// Seconds between two polls of the HMI; none leaves the person out.
    hmi_poll: Option<f64>,
    /// Seconds after the event: one hour when absent.
    horizon: Option<f64>,
}

/// `margin` with its curve. Only the RTUs that can write the action count. It takes the N-1 slot.
async fn margin(State(st): State<AppState>, Path(name): Path<String>, b: Bytes) -> Res {
    let r: MarginReq = body(&b)?;
    let hmi_poll = (r.hmi_poll.map(|s| seconds("The HMI poll", s))).transpose()?;
    let horizon = seconds("The time", r.horizon.unwrap_or(3600.0))?;
    let slot = n1_slot(&st.runs, true)?;
    let v = blocking(move || {
        let _slot = slot;
        let p = Plant::open(&st, &name)?;
        let tag = r.action.split('=').next().unwrap_or_default();
        let can = |x: &&Rtu| aliases(&x.xml).is_ok_and(|a| a.outputs.iter().any(|t| t == tag));
        let able = p.rtus.all.iter().filter(can);
        let rtus: Vec<_> = able.map(|x| (x.path.clone(), x.xml.clone())).collect();
        let ask = margin::Ask {
            model: &p.path,
            inputs: p.rtus.from == "made",
            event: &r.event,
            limit: &r.limit,
            action: &r.action,
            rtus: &rtus,
            opc: None,
            hmi_poll,
            horizon,
            cost: cost(),
        };
        let mut v = margin::answer(&ask).map_err(|e| wrong(&e))?;
        v["rtus"] = p.about();
        Ok::<_, ApiErr>(v)
    })
    .await??;
    Ok(Json(v))
}
