//! Lowering of the basic signal blocks: each becomes one v1 expression output named `block.out`; an Input block
//! becomes a v1 input named by its tag and an Output block a v1 output named by its tag.

use super::{num, num_text, out_sym, text, Block, Doc, Param};
use crate::model::{Default_, InputDef, Kind, OutDef, Src, StateDef, Toward};
use std::fmt::Display;

/// Most inputs a variadic block takes.
const MAX_N: f64 = 64.0;

/// Block types whose `in1` expands to `in1..inN`.
pub(super) fn variadic(ty: &str) -> bool {
    matches!(ty, "sum" | "product" | "expression" | "and" | "or")
}

/// Inputs of a variadic block (0 when its `signs` or `n` is invalid, which `check` reports).
pub(super) fn arity(b: &Block) -> usize {
    match b.ty.as_str() {
        "sum" => (text(b, "signs"))
            .filter(|s| s.chars().all(|c| c == '+' || c == '-'))
            .map_or(0, str::len),
        t if variadic(t) => (num(b, "n"))
            .filter(|n| n.fract() == 0.0 && (1.0..=MAX_N).contains(n))
            .map_or(0, |n| n as usize),
        _ => 0,
    }
}

fn kind(b: &Block) -> Result<Kind, String> {
    match text(b, "kind") {
        None | Some("analog") => Ok(Kind::Analog),
        Some("binary") => Ok(Kind::Binary),
        Some(o) => Err(format!(
            "block {}: param `kind` is `{o}` (expected analog | binary)",
            b.id
        )),
    }
}

/// Block-specific parameter checks, after the generic ones.
pub(super) fn check(b: &Block) -> Result<(), String> {
    let err = |p: &str, m: &str| Err(format!("block {}: param `{p}` {m}", b.id));
    match b.ty.as_str() {
        "sum" if arity(b) == 0 => err("signs", "must be one or more of + and -"),
        t if variadic(t) && t != "sum" && arity(b) == 0 => {
            err("n", "must be a whole number from 1 to 64")
        }
        "input" | "output" => kind(b).map(drop),
        "compare" if !OPS.contains(&text(b, "op").unwrap_or("")) => {
            err("op", &format!("must be one of {}", OPS.join(" ")))
        }
        "lookup1d" => check_lookup(b),
        _ => check_bounds(b),
    }
}

/// An integrator's bounds must not be reversed (`f64::clamp` panics on that).
fn check_bounds(b: &Block) -> Result<(), String> {
    if b.ty == "integrator" && num(b, "min") > num(b, "max") && num(b, "max").is_some() {
        return Err(format!(
            "block {}: params `min` and `max` need min <= max",
            b.id
        ));
    }
    positive(b)
}

/// Literal time constants and periods divide the model, so they must be above zero.
pub(super) fn positive(b: &Block) -> Result<(), String> {
    let ps: &[&str] = match b.ty.as_str() {
        "lag" => &["t"],
        "lead_lag" => &["t2"],
        "pid" => &["tf"],
        "zoh" => &["period"],
        // a block only has its own
        "sensor" | "actuator" | "belt" | "motor" => &[
            "t",
            "step",
            "drift_rate",
            "stroke_s",
            "length",
            "max_speed",
            "accel_s",
            "pitch",
            "eye_window",
            "start_s",
            "stop_s",
        ],
        _ => &[],
    };
    match ps.iter().find(|p| num(b, p).is_some_and(|v| v <= 0.0)) {
        Some(p) => Err(format!(
            "block {}: param `{p}` must be greater than 0",
            b.id
        )),
        None => Ok(()),
    }
}

pub(super) const OPS: [&str; 6] = ["<", "<=", ">", ">=", "==", "!="];

fn list<'a>(b: &'a Block, k: &str) -> &'a [f64] {
    match b.params.get(k) {
        Some(Param::List(l)) => l,
        _ => &[],
    }
}

fn check_lookup(b: &Block) -> Result<(), String> {
    let (x, y) = (list(b, "x"), list(b, "y"));
    let err = |m: &str| Err(format!("block {}: params `x` and `y` {m}", b.id));
    if x.is_empty() || x.len() != y.len() {
        return err("must be lists of the same, non-zero length");
    }
    match x.windows(2).all(|w| w[0] < w[1]) {
        true => Ok(()),
        false => err("need `x` strictly increasing"),
    }
}

/// Where the token at the start of `rest` ends: a back-quoted name, an identifier, or one other character.
fn token_end(rest: &str, c: char) -> usize {
    if c == '`' {
        rest[1..].find('`').map_or(rest.len(), |i| i + 2)
    } else if c.is_ascii_alphabetic() || c == '_' {
        let in_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
        rest.find(|c: char| !in_word(c)).unwrap_or(rest.len())
    } else {
        c.len_utf8()
    }
}

/// `src` with each `inK` replaced by the symbol wired to input K; back-quoted names are left alone.
fn subst(src: &str, ins: &[String]) -> String {
    let (mut out, mut rest) = (String::new(), src);
    while let Some(c) = rest.chars().next() {
        let (word, tail) = rest.split_at(token_end(rest, c));
        let k = word
            .strip_prefix("in")
            .and_then(|n| n.parse::<usize>().ok());
        match k.and_then(|k| ins.get(k.wrapping_sub(1))) {
            Some(sym) => out += &format!("({sym})"),
            None => out += word,
        }
        rest = tail;
    }
    out
}

/// The terms of a sum or product: `0 + (a) - (b)` or `1 * (a) * (b)`.
fn chain(first: &str, ops: impl Iterator<Item = impl Display>, ins: &[String]) -> String {
    ops.zip(ins).fold(first.to_string(), |acc, (op, x)| {
        format!("{acc} {op} ({x})")
    })
}

fn expression(b: &Block, ins: &[String]) -> String {
    match b.ty.as_str() {
        "constant" => num_text(b, "value"),
        "gain" => format!("{} * ({})", num_text(b, "gain"), ins[0]),
        "sum" => chain("0", text(b, "signs").unwrap_or("").chars(), ins),
        "product" => chain("1", std::iter::repeat('*'), ins),
        "expression" => subst(text(b, "expr").unwrap_or(""), ins),
        _ => shaping(b, ins),
    }
}

fn shaping(b: &Block, ins: &[String]) -> String {
    let u = &ins[0];
    match b.ty.as_str() {
        "saturation" => format!(
            "clamp(({u}), {}, {})",
            num_text(b, "min"),
            num_text(b, "max")
        ),
        "deadband" => {
            let w = num_text(b, "width");
            format!("(abs({u}) <= {w} ? 0 : ({u}) - sign({u}) * {w})")
        }
        "lookup1d" => lookup(b, u),
        _ => logic(b, ins),
    }
}

/// Piecewise-linear through (x, y), ends held.
// ponytail: O(n) ternary chain, fine below ~50 points; a sorted-array node if tables grow.
fn lookup(b: &Block, u: &str) -> String {
    let (x, y) = (list(b, "x"), list(b, "y"));
    let seg = |i: usize| {
        let slope = format!("({:?}) / ({:?})", y[i + 1] - y[i], x[i + 1] - x[i]);
        format!(
            "({u}) <= ({:?}) ? ({:?}) + {slope} * (({u}) - ({:?})) : ",
            x[i + 1],
            y[i],
            x[i]
        )
    };
    let last = format!("({:?})", y[y.len() - 1]);
    let first = format!("({u}) <= ({:?}) ? ({:?}) : ", x[0], y[0]);
    format!(
        "({first}{}{last})",
        (0..x.len() - 1).map(seg).collect::<String>()
    )
}

fn logic(b: &Block, ins: &[String]) -> String {
    match b.ty.as_str() {
        "switch" => format!("(({}) != 0 ? ({}) : ({}))", ins[0], ins[1], ins[2]),
        "compare" => format!(
            "(({}) {} ({}))",
            ins[0],
            text(b, "op").unwrap_or(""),
            ins[1]
        ),
        "and" => chain("1", std::iter::repeat("&&"), ins),
        "or" => chain("0", std::iter::repeat("||"), ins),
        _ => format!("!({})", ins[0]),
    }
}

/// An optional numeric parameter as expression text.
fn opt_text(b: &Block, k: &str, default: &str) -> String {
    match b.params.contains_key(k) {
        true => num_text(b, k),
        false => default.into(),
    }
}

/// How fast a `follow` state tracks its target: at once, so it is a one-step delay.
pub(super) const INSTANT: &str = "1e300";

fn push_state(doc: &mut Doc, name: &str, init: String, ode: Option<Src>, toward: Option<Toward>) {
    let def = StateDef {
        ode,
        toward,
        init: Src::S(init),
        min: None,
        max: None,
        units: None,
    };
    doc.states.0.push((name.into(), def));
}

/// A state with `x' = f`.
pub(super) fn ode(doc: &mut Doc, name: &str, init: String, f: String) {
    push_state(doc, name, init, Some(Src::S(f)), None);
}

/// A state that moves toward `target` by at most `rate` per second.
pub(super) fn follow(doc: &mut Doc, name: &str, init: String, target: String, rate: String) {
    let t = Toward {
        target: Src::S(target),
        rate: Src::S(rate),
    };
    push_state(doc, name, init, None, Some(t));
}

fn state_of(b: &Block) -> String {
    format!("{}.x", b.id)
}

/// Blocks with state: add their states to `doc` and return the output expression; `None` for any other block.
fn dynamic(b: &Block, ins: &[String], doc: &mut Doc) -> Option<String> {
    let (x, u) = (state_of(b), ins.first().cloned().unwrap_or_default());
    let n = |k| num_text(b, k);
    Some(match b.ty.as_str() {
        "rate_limiter" => {
            let rate = format!("(({u}) > {x} ? {} : {})", n("rise"), n("fall"));
            follow(doc, &x, "0".into(), format!("({u})"), rate);
            x
        }
        "integrator" => {
            let (min, max) = (num(b, "min"), num(b, "max"));
            let f = format!("{} * ({u})", n("k"));
            ode(doc, &x, opt_text(b, "init", "0"), f);
            let s = doc.states.0.last_mut().expect("just pushed");
            (s.1.min, s.1.max) = (min, max);
            let reset =
                (ins.get(1)).map(|r| (x.clone(), r.clone(), opt_text(b, "reset_value", "0")));
            doc.resets.extend(reset);
            x
        }
        "lag" => {
            ode(
                doc,
                &x,
                "0".into(),
                format!("({} * ({u}) - {x}) / {}", n("k"), n("t")),
            );
            x
        }
        "lead_lag" => {
            ode(doc, &x, "0".into(), format!("(({u}) - {x}) / {}", n("t2")));
            format!("{x} + ({} / {}) * (({u}) - {x})", n("t1"), n("t2"))
        }
        "pid" => pid(b, &u, doc),
        _ => return discrete(b, &u, doc),
    })
}

/// Anti-windup by conditional integration: the integral holds while the unclamped output is past a limit and the
/// error pushes further. The derivative is filtered with time constant `tf`.
fn pid(b: &Block, e: &str, doc: &mut Doc) -> String {
    let (i, d) = (format!("{}.i", b.id), format!("{}.d", b.id));
    let n = |k| num_text(b, k);
    let dpart = format!("({} * ({e}) - {d}) / {}", n("kd"), n("tf"));
    let raw = format!("{} * ({e}) + {i} + {dpart}", n("kp"));
    let (lo, hi) = (n("min"), n("max"));
    let wound = format!("(({raw}) > {hi} && ({e}) > 0) || (({raw}) < {lo} && ({e}) < 0)");
    ode(
        doc,
        &i,
        "0".into(),
        format!("({wound}) ? 0 : {} * ({e})", n("ki")),
    );
    ode(doc, &d, "0".into(), dpart);
    format!("clamp({raw}, {lo}, {hi})")
}

/// `unit_delay` and `zoh`.
fn discrete(b: &Block, u: &str, doc: &mut Doc) -> Option<String> {
    let x = state_of(b);
    let init = opt_text(b, "init", "0");
    let target = match b.ty.as_str() {
        "unit_delay" => format!("({u})"),
        "zoh" => {
            let (c, p) = (format!("{}.c", b.id), num_text(b, "period"));
            ode(doc, &c, "0".into(), "1".into());
            // ponytail: ticks assume the model steps at the file's `dt`; a different `--dt` shifts the sampling.
            // the 1e-9 keeps an accumulated clock of 0.4999999999999999 from missing its tick
            let tick = format!(
                "floor(({c} + {:?}) / {p} + 1e-9) != floor({c} / {p} + 1e-9)",
                doc.dt
            );
            format!("(({tick}) ? ({u}) : {x})")
        }
        _ => return None,
    };
    follow(doc, &x, init, target, INSTANT.into());
    Some(x)
}

fn input_def(b: &Block) -> InputDef {
    let kind = kind(b).expect("validated");
    InputDef {
        ty: kind,
        is_bool: false,
        default: num(b, "default").map(Default_::N),
        min: num(b, "min"),
        max: num(b, "max"),
        units: None,
        modes: None,
    }
}

pub(super) fn out_def(ty: Kind, expr: String) -> OutDef {
    OutDef {
        ty,
        expr: Some(Src::S(expr)),
        units: None,
    }
}

/// Add block `b`, whose input ports are wired to the symbols `ins`, to `doc`.
pub(super) fn lower(b: &Block, ins: &[String], doc: &mut Doc) {
    match b.ty.as_str() {
        "input" => doc.inputs.0.push((out_sym(b, "out"), input_def(b))),
        "output" => {
            let tag = text(b, "tag").expect("validated").to_string();
            let ty = kind(b).expect("validated");
            let mut def = out_def(ty, ins[0].clone());
            if tag == ins[0] {
                // wired from the symbol of its own name (a tank's `level`): republish it, no second symbol
                def.expr = None;
            }
            doc.outputs.0.push((tag, def));
        }
        _ => {
            let e = dynamic(b, ins, doc).unwrap_or_else(|| expression(b, ins));
            doc.outputs
                .0
                .push((out_sym(b, "out"), out_def(Kind::Analog, e)));
        }
    }
}
