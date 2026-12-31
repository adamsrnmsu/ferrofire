//! Version 2 model files: a block diagram (blocks, ports, wires) that is validated here and lowered onto the v1
//! `Doc`, so the unchanged `Model::compile` runs it. Errors name blocks by id and ports as `block.port`.

use super::{comp, Doc, Ordered, Syms};
use crate::hint::did_you_mean;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

pub mod boxes;
pub mod devices;
mod fluid;
mod freq;
pub mod help;
mod hw;
mod ibr;
pub mod import;
mod industrial;
pub mod ladder;
pub mod layout;
mod pipes;
mod power;
mod signal;
mod solar;
pub mod tc6;
mod wecc;

pub use boxes::Subsystem;
pub use devices::{Device, DeviceKind, DevicePoint};
pub use hw::{ChannelParam, PointParam};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagram {
    pub version: u32,
    pub dt: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substeps: Option<usize>,
    /// Seconds on the model's own clock per second of the run, for a model that is built to run faster than the real plant. The
    /// solver does not read it: Studio shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "ordered")]
    pub params: Vec<(String, f64)>,
    /// Boxes that group blocks on the canvas; only a drawing reads them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subsystems: Vec<Subsystem>,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub wires: Vec<Wire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<Vec<String>>,
    /// Ladder programs by name; a `plc` block names one in its `program` param.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub programs: BTreeMap<String, ladder::Program>,
    /// The RTUs and FEPs Studio writes a `config.xml` for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<devices::Device>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub ty: String,
    /// The box this block is in.
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Param>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 2]>,
    /// Kept in the file, left out of the compiled model together with every wire that touches it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Param {
    Num(f64),
    Text(String),
    List(Vec<f64>),
    /// A `modbus_device`'s points.
    Points(Vec<PointParam>),
    /// A `sel_ams`'s channels.
    Channels(Vec<ChannelParam>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    pub from: String,
    pub to: String,
}

/// A mapping that keeps file order, as `Vec<(String, f64)>`.
mod ordered {
    use super::Ordered;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[(String, f64)], s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(v.iter().map(|(k, x)| (k, x)))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(String, f64)>, D::Error> {
        Ok(Ordered::<f64>::deserialize(d)?.0)
    }
}

pub fn parse(yaml: &str) -> Result<Diagram, String> {
    let d: Diagram = serde_saphyr::from_str(yaml).map_err(|e| format!("model: {e}"))?;
    match d.version {
        2 => Ok(d),
        v => Err(format!("model: unsupported version {v}")),
    }
}

pub fn to_yaml(d: &Diagram) -> String {
    serde_saphyr::to_string(d).expect("a diagram always serializes")
}

/// The `version` of a model file, read without the v1 schema (which refuses unknown fields).
pub(super) fn sniff_version(yaml: &str) -> Result<u32, String> {
    #[derive(Deserialize)]
    struct V {
        version: u32,
    }
    serde_saphyr::from_str::<V>(yaml)
        .map(|v| v.version)
        .map_err(|e| format!("model: {e}"))
}

// ---- block registry ------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum Dir {
    In,
    Out,
    Terminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum PortKind {
    Signal,
    Electrical,
    Fluid,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Port {
    pub name: &'static str,
    pub dir: Dir,
    pub kind: PortKind,
    /// An input that may be left unwired (an integrator's `reset`).
    pub optional: bool,
}

/// What a parameter holds. `Num`: a number or an expression over the top-level `params`; `Const`: a literal
/// number; `Text`: a string; `Expr`: a string compiled as an expression over `params` and the block's inputs;
/// `List`: a list of numbers; `Points`: a list of a hardware device's points; `Channels`: a list of a SEL AMS's channels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum ParamKind {
    Num,
    Const,
    Text,
    Expr,
    List,
    Points,
    Channels,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ParamSpec {
    pub name: &'static str,
    pub required: bool,
    pub kind: ParamKind,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct BlockType {
    pub name: &'static str,
    /// Where the palette files it: `signal`, `control`, `power`, `frequency`, `ibr`, `water`, `industrial` or `hardware`.
    pub group: &'static str,
    /// One sentence on what the block does.
    pub doc: &'static str,
    /// Variadic blocks (`sum`, `product`, `expression`) list `in1` here and get `in1..inN` per block.
    pub ports: &'static [Port],
    pub params: &'static [ParamSpec],
    /// A drawing hint for the editor: `bar` draws the block as a bar (a bus) instead of a box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<&'static str>,
}

const fn port(name: &'static str, dir: Dir) -> Port {
    Port {
        name,
        dir,
        kind: PortKind::Signal,
        optional: false,
    }
}
const fn spec(name: &'static str, required: bool, kind: ParamKind) -> ParamSpec {
    ParamSpec {
        name,
        required,
        kind,
    }
}

const fn terminal(kind: PortKind, name: &'static str) -> Port {
    Port {
        kind,
        ..port(name, Dir::Terminal)
    }
}
const fn term(name: &'static str) -> Port {
    terminal(PortKind::Electrical, name)
}
const fn fluid(name: &'static str) -> Port {
    terminal(PortKind::Fluid, name)
}
const fn out(name: &'static str) -> Port {
    port(name, Dir::Out)
}
const fn opt_in(name: &'static str) -> Port {
    Port {
        optional: true,
        ..port(name, Dir::In)
    }
}
const T: Port = term("t");
const fn req_const(name: &'static str) -> ParamSpec {
    spec(name, true, ParamKind::Const)
}
const fn opt_const(name: &'static str) -> ParamSpec {
    spec(name, false, ParamKind::Const)
}

const IN: Port = port("in", Dir::In);
const IN1: Port = port("in1", Dir::In);
const IN2: Port = port("in2", Dir::In);
const RESET: Port = Port {
    optional: true,
    ..port("reset", Dir::In)
};
const OUT: Port = port("out", Dir::Out);
const TAG: ParamSpec = spec("tag", true, ParamKind::Text);
const KIND: ParamSpec = spec("kind", false, ParamKind::Text);
const N: ParamSpec = spec("n", true, ParamKind::Const);

const fn req_num(name: &'static str) -> ParamSpec {
    spec(name, true, ParamKind::Num)
}
const fn opt_num(name: &'static str) -> ParamSpec {
    spec(name, false, ParamKind::Num)
}
const fn block(
    name: &'static str,
    group: &'static str,
    doc: &'static str,
    ports: &'static [Port],
    params: &'static [ParamSpec],
) -> BlockType {
    BlockType {
        name,
        group,
        doc,
        ports,
        params,
        shape: None,
    }
}

static REGISTRY: [BlockType; 58] = [
    BlockType {
        name: "constant",
        group: "signal",
        doc: "A fixed value, a number or an expression over the diagram parameters.",
        ports: &[OUT],
        params: &[spec("value", true, ParamKind::Num)],
        shape: None,
    },
    BlockType {
        name: "input",
        group: "signal",
        doc: "A tag the outside world can write, with an optional default and limits.",
        ports: &[OUT],
        params: &[
            TAG,
            KIND,
            spec("default", false, ParamKind::Const),
            spec("min", false, ParamKind::Const),
            spec("max", false, ParamKind::Const),
        ],
        shape: None,
    },
    BlockType {
        name: "output",
        group: "signal",
        doc: "Publishes its input as a tag that can be read.",
        ports: &[IN],
        params: &[TAG, KIND],
        shape: None,
    },
    BlockType {
        name: "gain",
        group: "signal",
        doc: "Multiplies its input by a constant.",
        ports: &[IN, OUT],
        params: &[spec("gain", true, ParamKind::Num)],
        shape: None,
    },
    BlockType {
        name: "sum",
        group: "signal",
        doc: "Adds or subtracts any number of inputs, one sign per input.",
        ports: &[IN1, OUT],
        params: &[spec("signs", true, ParamKind::Text)],
        shape: None,
    },
    BlockType {
        name: "product",
        group: "signal",
        doc: "Multiplies any number of inputs together.",
        ports: &[IN1, OUT],
        params: &[N],
        shape: None,
    },
    BlockType {
        name: "expression",
        group: "signal",
        doc: "Computes an expression over its inputs and the diagram parameters.",
        ports: &[IN1, OUT],
        params: &[spec("expr", true, ParamKind::Expr), N],
        shape: None,
    },
    block(
        "saturation",
        "signal",
        "Clamps its input between a minimum and a maximum.",
        &[IN, OUT],
        &[req_num("min"), req_num("max")],
    ),
    block(
        "deadband",
        "signal",
        "Outputs zero while the input is within a band around zero.",
        &[IN, OUT],
        &[req_num("width")],
    ),
    block(
        "rate_limiter",
        "signal",
        "Limits how fast its output may rise and fall.",
        &[IN, OUT],
        &[req_num("rise"), req_num("fall")],
    ),
    block(
        "plc",
        "control",
        "A ladder-logic controller: scans its program top to bottom every `scan` steps, its %I variables are inputs and its %Q variables outputs.",
        &[],
        &[spec("program", true, ParamKind::Text), opt_const("scan")],
    ),
    block(
        "integrator",
        "control",
        "Integrates its input over time, with optional limits and a reset.",
        &[IN, RESET, OUT],
        &[
            req_num("k"),
            opt_num("init"),
            spec("min", false, ParamKind::Const),
            spec("max", false, ParamKind::Const),
            opt_num("reset_value"),
        ],
    ),
    block(
        "lag",
        "control",
        "A first-order lag with a gain and a time constant.",
        &[IN, OUT],
        &[req_num("k"), req_num("t")],
    ),
    block(
        "lead_lag",
        "control",
        "A lead-lag filter with two time constants.",
        &[IN, OUT],
        &[req_num("t1"), req_num("t2")],
    ),
    block(
        "pid",
        "control",
        "A PID controller with a filtered derivative and output limits.",
        &[IN, OUT],
        &[
            req_num("kp"),
            req_num("ki"),
            req_num("kd"),
            req_num("tf"),
            req_num("min"),
            req_num("max"),
        ],
    ),
    block(
        "switch",
        "signal",
        "Passes the first input when the condition is true, otherwise the second.",
        &[port("cond", Dir::In), IN1, IN2, OUT],
        &[],
    ),
    block(
        "compare",
        "signal",
        "Compares two inputs and outputs true or false.",
        &[IN1, IN2, OUT],
        &[spec("op", true, ParamKind::Text)],
    ),
    block(
        "and",
        "signal",
        "True when every input is true.",
        &[IN1, OUT],
        &[N],
    ),
    block(
        "or",
        "signal",
        "True when any input is true.",
        &[IN1, OUT],
        &[N],
    ),
    block(
        "not",
        "signal",
        "Inverts a true or false input.",
        &[IN, OUT],
        &[],
    ),
    block(
        "lookup1d",
        "signal",
        "Interpolates a table of x and y points at the input.",
        &[IN, OUT],
        &[
            spec("x", true, ParamKind::List),
            spec("y", true, ParamKind::List),
        ],
    ),
    block(
        "unit_delay",
        "signal",
        "Delays its input by one step.",
        &[IN, OUT],
        &[opt_num("init")],
    ),
    block(
        "zoh",
        "signal",
        "Holds its input, sampling it once per period.",
        &[IN, OUT],
        &[req_num("period"), opt_num("init")],
    ),
    BlockType {
        shape: Some("bar"),
        ..block(
            "bus",
            "power",
            "A bus of the power network, with a voltage and an angle.",
            &[T, out("voltage"), out("angle")],
            &[
                req_const("number"),
                spec("type", true, ParamKind::Text),
                opt_const("base_kv"),
                opt_const("vm"),
                opt_const("va"),
                opt_const("vmax"),
                opt_const("vmin"),
                opt_const("gs"),
                opt_const("bs"),
            ],
        )
    },
    block(
        "line",
        "power",
        "A transmission line between two buses.",
        &LINE_PORTS,
        &LINE_PARAMS,
    ),
    block(
        "transformer",
        "power",
        "A transformer between two buses, with an optional tap and phase shift.",
        &LINE_PORTS,
        &XFMR_PARAMS,
    ),
    block(
        "breaker",
        "power",
        "Opens or closes a line or transformer from a true or false signal.",
        &[
            opt_in("closed"),
            out("closed"),
            out("sync_angle"),
            out("sync_slip_hz"),
            out("close_angle"),
        ],
        &[spec("on", true, ParamKind::Text)],
    ),
    block(
        "generator",
        "power",
        "A generator on a bus, with an output set point and its power.",
        &[
            T,
            opt_in("p_set"),
            out("p"),
            out("q"),
            out("online"),
            out("island"),
            out("dw"),
            out("hz"),
        ],
        &[
            opt_const("pg"),
            opt_const("qg"),
            opt_const("vg"),
            opt_const("pmin"),
            opt_const("pmax"),
            opt_const("qmin"),
            opt_const("qmax"),
            opt_const("h_s"),
            spec("cost", false, ParamKind::List),
        ],
    ),
    block(
        "load",
        "power",
        "A load on a bus, with real and reactive power.",
        &[T, opt_in("p"), opt_in("q"), out("p"), out("q")],
        &[opt_const("p_mw"), opt_const("q_mvar")],
    ),
    block(
        "feeder",
        "power",
        "An unbalanced distribution feeder read from a feeder file; it publishes the feeder's own tags and has no ports.",
        &[],
        &[
            spec("file", true, ParamKind::Text),
            opt_const("vmin"),
            opt_const("vmax"),
            opt_const("max_interval"),
        ],
    ),
    block(
        "system_frequency",
        "frequency",
        "The system frequency, driven by the generation and load imbalance.",
        &[out("dw"), out("hz"), out("df_hz"), out("h")],
        &[opt_const("f0"), opt_const("base_mva"), opt_const("d")],
    ),
    block(
        "governor",
        "frequency",
        "A generator governor that responds to a frequency deviation.",
        &[
            port("dw", Dir::In),
            port("p_set", Dir::In),
            opt_in("agc"),
            out("pm"),
        ],
        &[
            opt_num("r"),
            opt_num("tg"),
            req_num("rating_mw"),
            req_const("p_min"),
            req_const("p_max"),
            opt_num("participation"),
        ],
    ),
    block(
        "agc",
        "frequency",
        "Automatic generation control that corrects the frequency deviation over time.",
        &[port("df_hz", Dir::In), out("z")],
        &[
            opt_num("ki"),
            req_num("bias_mw_per_hz"),
            req_const("limit_mw"),
        ],
    ),
    block(
        "pv",
        "ibr",
        "A solar farm: irradiance and temperature in, the DC power it can make out.",
        &[
            port("g", Dir::In),
            opt_in("t_cell"),
            opt_in("t_amb"),
            out("p_dc"),
            out("p_avail"),
            out("status"),
        ],
        &[req_num("kwp"), opt_num("gamma"), opt_num("noct")],
    ),
    block(
        "wind_turbine",
        "ibr",
        "A wind farm: wind speed in, the power it can make out, from a power curve or a lookup table.",
        &[port("v", Dir::In), out("p_dc"), out("p_avail"), out("status")],
        &[
            opt_num("cut_in"),
            opt_num("rated_speed"),
            opt_num("p_rated_mw"),
            req_num("cut_out"),
            spec("curve_v", false, ParamKind::List),
            spec("curve_p", false, ParamKind::List),
            opt_const("upstream"),
            opt_const("spacing_m"),
            opt_const("rotor_m"),
            opt_const("ct"),
            opt_const("wake_k"),
        ],
    ),
    block(
        "battery",
        "ibr",
        "A battery whose state of charge follows the power it gives or takes, within its limits.",
        &[
            port("p", Dir::In),
            out("soc"),
            out("p_dis_avail"),
            out("p_chg_avail"),
            out("status"),
        ],
        &[
            req_num("e_mwh"),
            req_num("p_dis_max_mw"),
            req_num("p_chg_max_mw"),
            opt_num("eta_rt"),
            opt_num("soc_min"),
            opt_num("soc_max"),
            opt_num("soc_init"),
        ],
    ),
    block(
        "sun",
        "ibr",
        "The sun's position from place, day and hour, and the irradiance on a tilted panel (an estimate).",
        &[
            port("hour", Dir::In),
            opt_in("dni"),
            opt_in("dhi"),
            out("g"),
            out("cos_zenith"),
            out("cos_aoi"),
            out("dni"),
            out("dhi"),
        ],
        &[
            req_const("lat"),
            req_const("lon"),
            req_const("day"),
            opt_const("utc_offset"),
            opt_const("tilt"),
            opt_const("azimuth"),
            opt_const("albedo"),
        ],
    ),
    block(
        "inverter",
        "ibr",
        "An inverter that injects P and Q on a bus from a DC source or a set point, within its MVA limit (`mode: wecc` limits the current instead, `mode: forming` has no limit).",
        &[
            T,
            opt_in("p_dc"),
            opt_in("p_set"),
            opt_in("p_hi"),
            opt_in("p_lo"),
            opt_in("q_set"),
            opt_in("enable"),
            out("p"),
            out("q"),
            out("p_avail"),
            out("p_curt"),
            out("status"),
            out("hz"),
            out("v"),
        ],
        &[
            req_num("mbase"),
            opt_num("pmax"),
            opt_num("pmin"),
            opt_num("qmax"),
            opt_num("qmin"),
            opt_num("tg"),
            opt_num("rrpwr"),
            opt_num("rrpwr_dn"),
            spec("priority", false, ParamKind::Text),
            spec("dc_limit", false, ParamKind::Text),
            spec("vv_v", false, ParamKind::List),
            spec("vv_q", false, ParamKind::List),
            opt_num("fw_db_hz"),
            opt_num("fw_k"),
            opt_num("uf_db_hz"),
            opt_num("uf_k"),
            opt_num("olrt"),
            spec("mode", false, ParamKind::Text),
            opt_const("h_v"),
            opt_const("droop"),
            opt_const("v_set"),
            opt_const("imax"),
            opt_const("trv"),
            opt_const("tpord"),
            opt_const("vdip"),
            opt_const("vup"),
            opt_const("kqv"),
            opt_const("dbd1"),
            opt_const("dbd2"),
            opt_const("iqh1"),
            opt_const("iql1"),
            opt_const("vref0"),
            opt_const("dpmax"),
            opt_const("dpmin"),
            opt_const("kp"),
            opt_const("ki"),
            opt_const("kc"),
            opt_const("vref"),
            opt_const("dbd"),
            opt_const("tfltr"),
            opt_const("vfrz"),
            opt_const("ddn"),
            opt_const("dup"),
            opt_const("fdbd1"),
            opt_const("fdbd2"),
        ],
    ),
    block(
        "tank",
        "water",
        "A water tank or pool whose level rises with the flows into it and falls with the flows out.",
        &[
            fluid("w"),
            opt_in("inflow"),
            out("level"),
            out("head"),
            out("full"),
            out("chlorine"),
        ],
        &[
            req_const("area"),
            req_const("depth"),
            req_const("init"),
            opt_const("elev"),
            opt_const("decay"),
        ],
    ),
    block(
        "reservoir",
        "water",
        "A water body of fixed head that never changes, however much flows in or out.",
        &[fluid("w"), opt_in("head"), out("head")],
        &[opt_const("head"), opt_const("chlorine")],
    ),
    block(
        "junction",
        "water",
        "A node of a pipe network, with a demand drawn from it; its head is solved with the flows in the pipes.",
        &[fluid("w"), opt_in("demand"), out("head"), out("pressure")],
        &[opt_const("elev"), opt_const("demand")],
    ),
    block(
        "pipe",
        "water",
        "A pressurized pipe with Hazen-Williams head loss; its flow is positive from a to b.",
        &[fluid("a"), fluid("b"), out("flow")],
        &[req_const("length"), req_const("diameter"), req_const("c")],
    ),
    block(
        "valve",
        "water",
        "A motorised valve between two nodes; it strokes toward its command while powered.",
        &[
            fluid("a"),
            fluid("b"),
            port("cmd", Dir::In),
            opt_in("powered"),
            out("position"),
            out("flow"),
        ],
        &[req_const("cv"), opt_const("stroke_s"), opt_const("init")],
    ),
    block(
        "pump",
        "water",
        "A centrifugal water pump from a to b on a head-flow curve, with a check valve; its speed comes from a signal, as from a motor.",
        &[
            fluid("a"),
            fluid("b"),
            port("speed", Dir::In),
            out("flow"),
            out("p_mw"),
            out("running"),
            out("status"),
        ],
        &[
            req_const("shutoff_head"),
            req_const("rated_head"),
            req_const("rated_flow"),
            opt_const("eta"),
        ],
    ),
    block(
        "dosing",
        "water",
        "Feeds chlorine into a tank at a dose rate in g/s, up to max_rate, while enabled, and totals what it fed.",
        &[
            fluid("w"),
            port("dose", Dir::In),
            opt_in("enable"),
            out("rate"),
            out("total"),
        ],
        &[req_const("max_rate")],
    ),
    block(
        "spillway_gate",
        "water",
        "A motorised gate in a dam that lets water pass downstream, one way. The flow goes with the opening, or runs free over the sill when the water is low.",
        &[
            fluid("a"),
            fluid("b"),
            port("cmd", Dir::In),
            opt_in("powered"),
            out("opening"),
            out("flow"),
        ],
        &[
            req_const("width"),
            req_const("max_open"),
            req_const("crest"),
            opt_const("cd"),
            opt_const("stroke_s"),
            opt_const("init"),
        ],
    ),
    block(
        "weir",
        "water",
        "A fixed crest that overflows downstream whenever the water behind it stands above the crest.",
        &[
            fluid("a"),
            fluid("b"),
            out("flow"),
            out("overtopping"),
        ],
        &[req_const("length"), req_const("crest"), opt_const("cw")],
    ),
    block(
        "turbine",
        "water",
        "A hydro turbine passing water downstream under a gate command and turning the head into power.",
        &[
            fluid("a"),
            fluid("b"),
            port("gate", Dir::In),
            out("flow"),
            out("p_mw"),
            out("head"),
        ],
        &[req_const("q_max"), req_const("h_rated"), opt_const("eta")],
    ),
    block(
        "miter_gate",
        "water",
        "A lock gate that opens or closes on a binary command, and refuses to open against a large head difference.",
        &[
            fluid("a"),
            fluid("b"),
            port("cmd", Dir::In),
            opt_in("powered"),
            out("position"),
            out("open"),
            out("closed"),
            out("blocked"),
            out("flow"),
        ],
        &[
            req_const("cv_open"),
            opt_const("stroke_s"),
            opt_const("max_head"),
            opt_const("init"),
        ],
    ),
    block(
        "vessel",
        "water",
        "A vessel that runs back and forth along a waterway, held at each barrier until its gate is open.",
        &[
            port("open1", Dir::In),
            opt_in("go"),
            out("x"),
            out("dir"),
        ],
        &[
            req_const("n"),
            spec("at", true, ParamKind::List),
            req_const("length"),
            req_const("speed"),
            opt_const("x0"),
            opt_const("dir0"),
        ],
    ),
    block(
        "sensor",
        "industrial",
        "Reads a process value with scale, lag, noise, quantising, a range and a writable fault tag.",
        &[IN, OUT, out("ok"), out("fault")],
        &[
            req_num("min"),
            req_num("max"),
            opt_num("gain"),
            opt_num("offset"),
            opt_num("t"),
            opt_num("step"),
            spec("noise", false, ParamKind::Text),
            opt_num("amplitude"),
            opt_const("seed"),
            opt_num("drift_rate"),
            opt_num("init"),
        ],
    ),
    block(
        "actuator",
        "industrial",
        "Moves a position toward a command with limits, a slew rate, a deadband and a writable fault tag.",
        &[
            port("cmd", Dir::In),
            opt_in("powered"),
            out("position"),
            out("error"),
            out("at_limit"),
            out("ok"),
            out("fault"),
        ],
        &[
            opt_num("min"),
            opt_num("max"),
            opt_num("stroke_s"),
            opt_num("deadband"),
            opt_num("init"),
        ],
    ),
    block(
        "belt",
        "industrial",
        "A motor-driven belt that carries discrete items from a feed to a discharge, with a photo-eye, item counters and writable jam, slip and overload faults.",
        &[
            port("run", Dir::In),
            opt_in("feed"),
            out("speed"),
            out("travel"),
            out("eye"),
            out("exit"),
            out("count_in"),
            out("count_out"),
            out("on_belt"),
            out("blocked"),
            out("jammed"),
            out("tripped"),
            out("fault"),
        ],
        &[
            req_num("length"),
            req_num("max_speed"),
            opt_num("accel_s"),
            opt_const("max_items"),
            opt_num("pitch"),
            opt_num("eye_window"),
            opt_const("slip"),
        ],
    ),
    block(
        "motor",
        "industrial",
        "A motor or variable speed drive: ramps its speed toward a set point while run is true, and trips on undervoltage or a trip signal.",
        &[
            port("run", Dir::In),
            opt_in("speed_set"),
            opt_in("voltage"),
            opt_in("trip"),
            out("speed"),
            out("running"),
            out("tripped"),
        ],
        &[
            opt_const("start_s"),
            opt_const("stop_s"),
            opt_const("min_speed"),
            opt_const("max_speed"),
            opt_const("v_min"),
            opt_const("eta"),
        ],
    ),
    block(
        "modbus_device",
        "hardware",
        "A Modbus TCP device the run exchanges values with: one port per point, plus ok and age_ms. Driven only when hardware is enabled.",
        &[out("ok"), out("age_ms")],
        &[
            spec("endpoint", true, ParamKind::Text),
            opt_const("unit_id"),
            opt_const("period_ms"),
            opt_const("watchdog"),
            spec("points", true, ParamKind::Points),
        ],
    ),
    block(
        "sel_ams",
        "hardware",
        "A SEL Adaptive Multichannel Source on a serial port: magnitude, angle and frequency in for each listed channel, plus ok and age_ms. Driven only when hardware is enabled. Tested against a simulated AMS only.",
        &[out("ok"), out("age_ms")],
        &[
            spec("endpoint", true, ParamKind::Text),
            opt_const("baud"),
            spec("channels", true, ParamKind::Channels),
        ],
    ),
    block(
        "labjack_t4",
        "hardware",
        "A LabJack T4 over Modbus TCP: AIN0 to AIN3 in, DAC0 and DAC1 out, FIO4 to FIO7 each in or out (fioN_dir, default in).",
        &T4_PORTS,
        &[
            spec("endpoint", true, ParamKind::Text),
            opt_const("unit_id"),
            opt_const("period_ms"),
            spec("fio4_dir", false, ParamKind::Text),
            spec("fio5_dir", false, ParamKind::Text),
            spec("fio6_dir", false, ParamKind::Text),
            spec("fio7_dir", false, ParamKind::Text),
        ],
    ),
    block(
        "arduino_modbus",
        "hardware",
        "An Arduino UNO Q running the ferrofire Modbus app: A0 to A3 volts and D2 to D5 in, DAC0 volts and D6 to D9 out; it zeroes its outputs after 1 s without a write.",
        &UNO_PORTS,
        &[
            spec("endpoint", true, ParamKind::Text),
            opt_const("period_ms"),
        ],
    ),
];

const T4_PORTS: [Port; 12] = [
    out("ok"),
    out("age_ms"),
    out("ain0"),
    out("ain1"),
    out("ain2"),
    out("ain3"),
    opt_in("dac0"),
    opt_in("dac1"),
    out("fio4"),
    out("fio5"),
    out("fio6"),
    out("fio7"),
];
const UNO_PORTS: [Port; 15] = [
    out("ok"),
    out("age_ms"),
    out("a0"),
    out("a1"),
    out("a2"),
    out("a3"),
    out("d2"),
    out("d3"),
    out("d4"),
    out("d5"),
    opt_in("dac0"),
    opt_in("d6"),
    opt_in("d7"),
    opt_in("d8"),
    opt_in("d9"),
];

const LINE_PORTS: [Port; 8] = [
    term("a"),
    term("b"),
    out("p_from"),
    out("q_from"),
    out("active"),
    out("sync_angle"),
    out("sync_slip_hz"),
    out("close_angle"),
];
const LINE_PARAMS: [ParamSpec; 4] = [
    req_const("r"),
    req_const("x"),
    opt_const("b"),
    opt_const("rate"),
];
const XFMR_PARAMS: [ParamSpec; 6] = [
    req_const("r"),
    req_const("x"),
    opt_const("b"),
    opt_const("tap"),
    opt_const("shift"),
    opt_const("rate"),
];

pub fn registry() -> &'static [BlockType] {
    &REGISTRY
}

// ---- validation ------------------------------------------------------------------------------------------------

pub fn is_id(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c.is_ascii_lowercase())
        && c.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn find_type(b: &Block) -> Result<&'static BlockType, String> {
    let reg = registry();
    (reg.iter().find(|t| t.name == b.ty)).ok_or_else(|| {
        let hint = did_you_mean(&b.ty, reg.iter().map(|t| t.name));
        format!("block {}: unknown type `{}`{hint}", b.id, b.ty)
    })
}

/// The registry's `group` of a block type, which names the module that lowers it; empty for an unknown type.
fn group(ty: &str) -> &'static str {
    (registry().iter().find(|t| t.name == ty)).map_or("", |t| t.group)
}

/// The ports a block has: the registry's, with `in1` of a variadic block expanded to `in1..inN` and a vessel's
/// `open1` to `open1..openN`.
fn ports_of(d: &Diagram, b: &Block, t: &BlockType) -> Vec<(String, Port)> {
    if ladder::is_plc(t.name) {
        return ladder::program_of(d, b).map_or(vec![], ladder::ext_ports);
    }
    let mut v = vec![];
    for p in t.ports {
        match p.name {
            "in1" if signal::variadic(t.name) => {
                v.extend((1..=signal::arity(b)).map(|i| (format!("in{i}"), *p)))
            }
            "open1" => v.extend((1..=fluid::arity(b)).map(|i| (format!("open{i}"), *p))),
            _ if hw::is_hw(t.name) => return hw::ports(b),
            n => v.push((n.to_string(), *p)),
        }
    }
    v
}

/// The ports of block `b` (variadic inputs expanded), or why its type is unknown.
pub fn block_ports(d: &Diagram, b: &Block) -> Result<Vec<(String, Port)>, String> {
    Ok(ports_of(d, b, find_type(b)?))
}

fn check_ids(d: &Diagram) -> Result<(), String> {
    let mut seen = vec![];
    for b in &d.blocks {
        if !is_id(&b.id) {
            return Err(format!("block `{}`: id must match [a-z][a-z0-9_]*", b.id));
        }
        if seen.contains(&b.id.as_str()) {
            return Err(format!("block {}: duplicate id", b.id));
        }
        seen.push(&b.id);
    }
    Ok(())
}

/// Compile `src` as an expression over `names` (their values are never used).
fn check_expr(src: &str, names: &[String]) -> Result<(), String> {
    let mut syms = Syms::default();
    for n in names {
        // a repeated name is a top-level param shadowed by an input name: the first slot is as good as any
        syms.add(n, "").ok();
    }
    comp(&syms, src, "expression").map(drop)
}

fn expects(k: ParamKind) -> &'static str {
    match k {
        ParamKind::Num => "a number or an expression",
        ParamKind::Const => "a number",
        ParamKind::List => "a list of numbers",
        ParamKind::Points => "a list of points",
        ParamKind::Channels => "a list of channels ({ch, scale, max})",
        ParamKind::Text | ParamKind::Expr => "text",
    }
}

fn check_param(b: &Block, s: &ParamSpec, p: &Param, names: &[String]) -> Result<(), String> {
    let expr = |t: &str, names: &[String]| {
        check_expr(t, names).map_err(|e| format!("block {}: param `{}`: {e}", b.id, s.name))
    };
    match (s.kind, p) {
        (ParamKind::Num | ParamKind::Const, Param::Num(_))
        | (ParamKind::List, Param::List(_))
        | (ParamKind::Points, Param::Points(_))
        | (ParamKind::Channels, Param::Channels(_))
        | (ParamKind::Text, Param::Text(_)) => Ok(()),
        (ParamKind::Num, Param::Text(t)) => expr(t, names),
        (ParamKind::Expr, Param::Text(t)) => {
            let ins = (1..=signal::arity(b)).map(|i| format!("in{i}"));
            expr(t, &names.iter().cloned().chain(ins).collect::<Vec<_>>())
        }
        // `points: []` parses as an empty number list (the untagged `List` comes first)
        (ParamKind::Points | ParamKind::Channels, Param::List(l)) if l.is_empty() => Err(format!(
            "block {}: param `{}` must not be empty",
            b.id, s.name
        )),
        (k, _) => Err(format!(
            "block {}: param `{}` must be {}",
            b.id,
            s.name,
            expects(k)
        )),
    }
}

fn check_params(b: &Block, t: &BlockType, names: &[String]) -> Result<(), String> {
    let known = t.params.iter().map(|s| s.name);
    if let Some(k) = b
        .params
        .keys()
        .find(|k| !known.clone().any(|n| n == k.as_str()))
    {
        let hint = did_you_mean(k, known);
        return Err(format!("block {}: unknown param `{k}`{hint}", b.id));
    }
    for s in t.params {
        match b.params.get(s.name) {
            Some(p) => check_param(b, s, p, names)?,
            None if s.required => {
                return Err(format!(
                    "block {}: missing required param `{}`",
                    b.id, s.name
                ))
            }
            None => {}
        }
    }
    check_kind(b)
}

/// The checks of the module that lowers `b`.
fn check_kind(b: &Block) -> Result<(), String> {
    match b.ty.as_str() {
        t if power::is_power(t) => power::check(b),
        t if freq::is_freq(t) => freq::check(b),
        t if ibr::is_ibr(t) => ibr::check(b),
        t if fluid::is_fluid(t) => fluid::check(b),
        t if industrial::is_industrial(t) => industrial::check(b),
        t if hw::is_hw(t) => hw::check(b),
        _ => signal::check(b),
    }
}

/// A wire end `block.port` resolved to the block's port.
/// `source`: the wire's `from` end, which prefers an output port when a block has an input of the same name.
fn end<'a>(
    d: &'a Diagram,
    w: &Wire,
    s: &str,
    source: bool,
) -> Result<(&'a Block, String, Port), String> {
    let err = |m: String| Err(format!("wire {} -> {}: {m}", w.from, w.to));
    let Some((id, pn)) = s.split_once('.') else {
        return err(format!("`{s}` is not block.port"));
    };
    let Some(b) = d.blocks.iter().find(|b| b.id == id) else {
        return err(format!("no block `{id}`"));
    };
    let ports = ports_of(d, b, find_type(b)?);
    let named = |n: &String| n == pn;
    let fits = |p: &Port| p.dir == Dir::Terminal || (p.dir == Dir::Out) == source;
    let hit = ports.iter().find(|(n, p)| named(n) && fits(p));
    match hit.or_else(|| ports.iter().find(|(n, _)| named(n))) {
        Some((n, p)) => Ok((b, n.clone(), *p)),
        None => err(format!("block {id} has no port `{pn}`")),
    }
}

/// Why a wire with a terminal at an end is refused, or `None` for two terminals of one kind.
pub(crate) fn terminal_clash(from: Port, to: Port) -> Option<String> {
    let name = |k| match k {
        PortKind::Fluid => "a fluid",
        _ => "an electrical",
    };
    match (from.dir, to.dir) {
        (Dir::Terminal, Dir::Terminal) if from.kind == to.kind => None,
        (Dir::Terminal, Dir::Terminal) => {
            Some("a fluid terminal cannot be wired to an electrical terminal".into())
        }
        _ => {
            let t = if from.dir == Dir::Terminal { from } else { to };
            Some(format!(
                "{} terminal cannot be wired to a signal port",
                name(t.kind)
            ))
        }
    }
}

/// A signal wire checked: the input port it drives and (the output port's wire name, its v1 symbol); `None` for an
/// electrical wire, which `power` checks.
type Driver = (String, (String, String));
fn check_wire(d: &Diagram, w: &Wire) -> Result<Option<Driver>, String> {
    let err = |m: String| Err(format!("wire {} -> {}: {m}", w.from, w.to));
    let (fb, fname, from) = end(d, w, &w.from, true)?;
    let (_, _, to) = end(d, w, &w.to, false)?;
    match (from.dir, to.dir) {
        (Dir::Terminal, _) | (_, Dir::Terminal) => match terminal_clash(from, to) {
            Some(m) => err(m),
            None => Ok(None),
        },
        (Dir::Out, Dir::In) => Ok(Some((w.to.clone(), (w.from.clone(), out_sym(fb, &fname))))),
        (Dir::Out, _) => err(format!("{} is not an input port", w.to)),
        _ => err(format!("{} is not an output port", w.from)),
    }
}

/// Input port `block.port` -> its driver; every signal input must have exactly one wire.
fn drivers(d: &Diagram) -> Result<Drivers, String> {
    let mut drv = HashMap::new();
    for w in &d.wires {
        let Some((to, from)) = check_wire(d, w)? else {
            continue;
        };
        if let Some((old, _)) = drv.insert(to, from) {
            return Err(format!(
                "wire {} -> {}: input {} is already driven by {old}",
                w.from, w.to, w.to
            ));
        }
    }
    for b in &d.blocks {
        let wired = |n: &String| drv.contains_key(&format!("{}.{n}", b.id));
        let loose = (ports_of(d, b, find_type(b)?).into_iter())
            .find(|(n, p)| p.dir == Dir::In && !p.optional && !wired(n));
        if let Some((n, _)) = loose {
            return Err(format!("block {}: input `{n}` is not connected", b.id));
        }
    }
    Ok(drv)
}

/// Input port `block.port` -> (output wire name, v1 symbol).
type Drivers = HashMap<String, (String, String)>;

// ---- lowering --------------------------------------------------------------------------------------------------

/// A parameter as expression text (a number is parenthesised so a minus sign binds).
fn num_text(b: &Block, k: &str) -> String {
    match b.params.get(k) {
        Some(Param::Num(x)) => format!("({x:?})"),
        Some(Param::Text(s)) => format!("({s})"),
        _ => unreachable!("validated: `{k}` is a required number or expression"),
    }
}
pub(crate) fn text<'a>(b: &'a Block, k: &str) -> Option<&'a str> {
    match b.params.get(k) {
        Some(Param::Text(s)) => Some(s),
        _ => None,
    }
}
fn num(b: &Block, k: &str) -> Option<f64> {
    match b.params.get(k) {
        Some(Param::Num(x)) => Some(*x),
        _ => None,
    }
}

/// The v1 symbol of output port `port` of block `b`: an Input block is its tag, anything else `id.port`.
fn out_sym(b: &Block, port: &str) -> String {
    match (b.ty.as_str(), text(b, "tag")) {
        ("input", Some(tag)) => tag.to_string(),
        _ => format!("{}.{port}", b.id),
    }
}

/// The lowered doc with no blocks yet: header, params.
fn empty_doc(d: &Diagram) -> Doc {
    Doc {
        version: 1,
        dt: d.dt,
        substeps: d.substeps.unwrap_or(1),
        params: Ordered(d.params.clone()),
        ..Doc::default()
    }
}

/// The symbols wired to the input ports of `b`, in port order (an unwired optional port is skipped).
fn inputs(
    d: &Diagram,
    b: &Block,
    drv: &HashMap<String, (String, String)>,
) -> Result<Vec<String>, String> {
    let ports = ports_of(d, b, find_type(b)?);
    let wired = (ports.iter()).filter(|(_, p)| p.dir == Dir::In);
    Ok(wired
        .filter_map(|(n, _)| drv.get(&format!("{}.{n}", b.id)).map(|d| d.1.clone()))
        .collect())
}

/// Every block id, type and parameter checked.
fn check_blocks(d: &Diagram) -> Result<(), String> {
    let names: Vec<String> = d.params.iter().map(|p| p.0.clone()).collect();
    d.blocks.iter().try_for_each(|b| {
        check_params(b, find_type(b)?, &names)?;
        match ladder::is_plc(&b.ty) {
            true => ladder::check(d, b),
            false => Ok(()),
        }
    })?;
    ibr::check_wires(d)?;
    hw::check_all(d)
}

/// Blocks `signal::lower` handles: every one that no other module lowers.
fn is_signal(ty: &str) -> bool {
    matches!(group(ty), "signal" | "control") && !ladder::is_plc(ty)
}

/// `d` as it compiles: without its disabled blocks, the wires that touch them and the `publish` entries that only a
/// disabled output block had.
pub(crate) fn enabled(d: &Diagram) -> Cow<'_, Diagram> {
    let (off, on): (Vec<&Block>, Vec<&Block>) = d.blocks.iter().partition(|b| b.disabled);
    if off.is_empty() {
        return Cow::Borrowed(d);
    }
    let on_end = |end: &str| {
        let id = end.split_once('.').map_or(end, |e| e.0);
        !off.iter().any(|b| b.id == id)
    };
    let has_tag =
        |bs: &[&Block], t: &str| (bs.iter()).any(|b| b.ty == "output" && text(b, "tag") == Some(t));
    let kept = |t: &&String| has_tag(&on, t) || !has_tag(&off, t);
    Cow::Owned(Diagram {
        blocks: on.iter().map(|&b| b.clone()).collect(),
        wires: (d.wires.iter())
            .filter(|w| on_end(&w.from) && on_end(&w.to))
            .cloned()
            .collect(),
        publish: (d.publish.as_ref()).map(|p| p.iter().filter(kept).cloned().collect()),
        ..d.clone()
    })
}

/// The block behind each bennu device name of the diagram's power case (`bus-2`, `branch-1_7-8`, `generator-1_bus-1`,
/// `load-1_bus-5`): what a write to one of its tags belongs to. Empty without a case.
pub fn device_blocks(d: &Diagram) -> HashMap<String, String> {
    power::device_blocks(d).unwrap_or_default()
}

/// `enabled(d)`, its blocks checked. The ids come first: a disabled block that shares an id must not take the other one's
/// wires.
fn checked(d: &Diagram) -> Result<Cow<'_, Diagram>, String> {
    check_ids(d)?;
    boxes::check(d)?;
    if d.time_scale.is_some_and(|x| x <= 0.0) {
        return Err("diagram: time_scale must be a number above 0".into());
    }
    let on = enabled(d);
    check_blocks(&on)?;
    Ok(on)
}

pub(super) fn lower(d: &Diagram, run: bool) -> Result<Doc, String> {
    // every compile of a diagram comes through here, so this is the one place disabled blocks are dropped
    let d = &*checked(d)?;
    let drv = drivers(d)?;
    let mut doc = empty_doc(d);
    for b in d.blocks.iter().filter(|b| is_signal(&b.ty)) {
        signal::lower(b, &inputs(d, b, &drv)?, &mut doc);
    }
    let outs = (d.blocks.iter().filter(|b| b.ty == "output")).filter_map(|b| text(b, "tag"));
    let mut order = publish_order(d, outs.map(String::from).collect())?;
    order.extend(power::lower(d, &drv, &mut doc)?);
    lower_devices(d, &drv, &mut doc)?;
    ladder::lower(d, &drv, &mut doc, run)?;
    doc.publish_order = Some(order);
    Ok(doc)
}

/// The blocks that carry no power-flow state: frequency, ibr, water and hardware.
fn lower_devices(d: &Diagram, drv: &Drivers, doc: &mut Doc) -> Result<(), String> {
    freq::lower(d, drv, doc)?;
    ibr::lower(d, drv, doc)?;
    fluid::lower(d, drv, doc)?;
    industrial::lower(d, drv, doc)?;
    hw::lower(d, drv, doc)
}

/// `publish` (each entry must be an Output block's tag) or, absent, every Output tag in block order.
fn publish_order(d: &Diagram, tags: Vec<String>) -> Result<Vec<String>, String> {
    let Some(p) = &d.publish else { return Ok(tags) };
    match p.iter().find(|t| !tags.contains(t)) {
        Some(bad) => Err(format!(
            "publish: `{bad}` is not the tag of an output block"
        )),
        None => Ok(p.clone()),
    }
}
