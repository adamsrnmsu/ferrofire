//! Tiny expression language for model files (spec section 3.1). Pratt parser -> tree, resolved to value slots at
//! compile time; evaluation is allocation-free.
//!
//! numbers, identifiers `[A-Za-z_][A-Za-z0-9_.]*` or back-quoted tags (`` `bus-3`.voltage ``), `+ - * / % ^`,
//! unary `- !`, `< <= > >= == !=` (1/0), `&& ||`, `c ? a : b`, `if(c,a,b)`,
//! functions `min max abs sqrt exp ln pow clamp sign step floor sin cos gauss`.

use crate::hint::did_you_mean;
use std::collections::HashMap;
use std::sync::Arc;

/// A binary operator, looked up once at parse time.
pub type BinFn = fn(f64, f64) -> f64;
/// A function of up to three arguments (unused slots are 0).
pub type Func = fn(&[f64; 3]) -> f64;

#[derive(Clone, Debug)]
pub enum Node {
    Num(f64),
    Var(usize),
    Neg(Box<Node>),
    Not(Box<Node>),
    Bin(BinFn, Box<Node>, Box<Node>),
    Tern(Box<Node>, Box<Node>, Box<Node>),
    Call(Func, Vec<Node>),
    /// Sum over `units` (member slot, weight, value slot) of those whose member slot equals `island`'s value:
    /// weight (mode 0), the value (mode 1), or weight * (value - reference) (mode 2), in unit order.
    Island {
        mode: u8,
        island: usize,
        reference: usize,
        units: Arc<[Unit]>,
    },
}

/// One island member: (member slot, weight, value slot).
pub type Unit = (usize, f64, usize);

/// Island sums already found in one evaluation pass, by (unit list, mode, island, reference). Units in the same
/// island share one sum: it is found once and not once for each unit. Clear it before each pass.
#[derive(Default)]
pub struct IslandMemo(HashMap<(usize, u8, u64, u64), f64>);

impl IslandMemo {
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// An output expression that remembers the slot values it read. `eval_in` runs the tree again only when one of them
/// changed (bit for bit), so an output of unchanged inputs costs a few compares. Every input is a slot and every function
/// is pure, so time, a counter or a random draw is cached only while its slot is the same.
pub struct Cached {
    node: Node,
    /// Slots the expression reads; `None` when it has more than `MAX_WATCHED`: always evaluated (large island sums use the
    /// pass memo).
    vars: Option<Box<[usize]>>,
    seen: Vec<f64>,
    out: f64,
    ready: bool,
}

/// Most slots an expression may read and still be compared before each pass. Past this, the compares cost about as much
/// as the tree walk they save, and island sums (one slot per unit) stay on the PR #160 pass memo.
const MAX_WATCHED: usize = 8;

impl Cached {
    pub fn new(node: Node) -> Self {
        let mut vars = vec![];
        node.vars(&mut vars);
        vars.sort_unstable();
        vars.dedup();
        Cached {
            node,
            vars: (vars.len() <= MAX_WATCHED).then(|| vars.into()),
            seen: vec![],
            out: 0.0,
            ready: false,
        }
    }

    /// The expression, to read which slots it uses.
    pub fn node(&self) -> &Node {
        &self.node
    }

    pub fn eval_in(&mut self, v: &[f64], memo: &mut IslandMemo) -> f64 {
        if let Some(vars) = &self.vars {
            let same = vars
                .iter()
                .zip(&self.seen)
                .all(|(&i, s)| v[i].to_bits() == s.to_bits());
            if self.ready && same {
                return self.out;
            }
            self.seen.clear();
            self.seen.extend(vars.iter().map(|&i| v[i]));
        }
        self.out = self.node.eval_in(v, memo);
        self.ready = true;
        self.out
    }
}

/// Internal name of `Node::Island` in lowered text: `__island_sum(mode, island, reference, (member, weight, value)...)`
/// with the triples flattened. The model parser rejects it in user-written text.
pub const ISLAND_SUM: &str = "__island_sum";

fn b(x: bool) -> f64 {
    x as u8 as f64
}

/// Functions by name: (name, arity, implementation).
const FUNCS: [(&str, usize, Func); 14] = [
    ("min", 2, |a| a[0].min(a[1])),
    ("max", 2, |a| a[0].max(a[1])),
    ("abs", 1, |a| a[0].abs()),
    ("sqrt", 1, |a| a[0].sqrt()),
    ("exp", 1, |a| a[0].exp()),
    ("ln", 1, |a| a[0].ln()),
    ("pow", 2, |a| a[0].powf(a[1])),
    ("clamp", 3, |a| a[0].max(a[1]).min(a[2])), // clamp(x, lo, hi)
    ("sign", 1, |a| b(a[0] > 0.0) - b(a[0] < 0.0)),
    ("step", 1, |a| b(a[0] >= 0.0)),
    ("floor", 1, |a| a[0].floor()),
    ("sin", 1, |a| a[0].sin()),
    ("cos", 1, |a| a[0].cos()),
    ("gauss", 2, |a| gauss(a[0], a[1])),
];

/// SplitMix64 finaliser, constants and shifts as in Vigna's public-domain `splitmix64.c` (prng.di.unimi.it/splitmix64.c,
/// read 2026-12-01; Steele, Lea, Flood, OOPSLA 2014).
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Approximately standard normal, a pure function of `floor(seed)` and `floor(n)`: the Irwin-Hall sum of twelve uniforms
/// minus 6 (mean 0, variance 1, support [-6, 6]; en.wikipedia.org/wiki/Irwin-Hall_distribution, "approximate the standard
/// Normal distribution"). Uniforms come from a counter-based SplitMix64 stream, so only integer ops and exact `+`
/// are used: the same bits on every platform. NaN floors to 0 and infinities saturate (Rust's `as` casts).
fn gauss(seed: f64, n: f64) -> f64 {
    let mut state = mix(mix(seed.floor() as i64 as u64) ^ (n.floor() as i64 as u64));
    let mut sum = 0.0;
    for _ in 0..12 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        sum += (mix(state) >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0);
    }
    sum - 6.0
}

/// Binary operators: (symbol, precedence, right-associative, implementation).
const BINDINGS: [(&str, u8, bool, BinFn); 14] = [
    ("||", 2, false, |x, y| b(x != 0.0 || y != 0.0)),
    ("&&", 3, false, |x, y| b(x != 0.0 && y != 0.0)),
    ("==", 4, false, |x, y| b(x == y)),
    ("!=", 4, false, |x, y| b(x != y)),
    ("<", 5, false, |x, y| b(x < y)),
    ("<=", 5, false, |x, y| b(x <= y)),
    (">", 5, false, |x, y| b(x > y)),
    (">=", 5, false, |x, y| b(x >= y)),
    ("+", 6, false, |x, y| x + y),
    ("-", 6, false, |x, y| x - y),
    ("*", 7, false, |x, y| x * y),
    ("/", 7, false, |x, y| x / y),
    ("%", 7, false, |x, y| x % y),
    ("^", 9, true, f64::powf),
];

#[derive(Debug)]
pub struct ParseError {
    pub pos: usize,
    pub msg: String,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "at column {}: {}", self.pos + 1, self.msg)
    }
}

fn err_at(pos: usize, msg: impl Into<String>) -> ParseError {
    ParseError {
        pos,
        msg: msg.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Sym(&'static str),
    End,
}

const SYMS: [&str; 20] = [
    "<=", ">=", "==", "!=", "&&", "||", "+", "-", "*", "/", "%", "^", "<", ">", "!", "?", ":", "(",
    ")", ",",
];

/// First index at or after `i` whose byte fails `keep`.
fn skip(b: &[u8], mut i: usize, keep: impl Fn(u8) -> bool) -> usize {
    while i < b.len() && keep(b[i]) {
        i += 1;
    }
    i
}

/// End of an optional exponent (`e`, `E`, optional sign, digits) starting at `i`; `i` itself when there is none.
fn exponent_end(b: &[u8], i: usize) -> usize {
    if !matches!(b.get(i), Some(b'e' | b'E')) {
        return i;
    }
    let mut j = i + 1;
    if matches!(b.get(j), Some(b'+' | b'-')) {
        j += 1;
    }
    let k = skip(b, j, |c| c.is_ascii_digit());
    if k > j {
        k
    } else {
        i
    }
}

fn starts_number(b: &[u8], i: usize) -> bool {
    b[i].is_ascii_digit() || (b[i] == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
}

fn lex_number(src: &str, start: usize) -> Result<(Tok, usize), ParseError> {
    let b = src.as_bytes();
    let end = exponent_end(b, skip(b, start, |c| c.is_ascii_digit() || c == b'.'));
    let v = src[start..end]
        .parse::<f64>()
        .map_err(|_| err_at(start, format!("bad number `{}`", &src[start..end])))?;
    Ok((Tok::Num(v), end))
}

fn starts_ident(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '`'
}

fn is_ident_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.'
}

/// Identifier: runs of [A-Za-z0-9_.] and back-quoted segments (tags containing `-`).
fn lex_ident(src: &str, start: usize) -> Result<(Tok, usize), ParseError> {
    let b = src.as_bytes();
    let (mut name, mut i) = (String::new(), start);
    while i < b.len() {
        if b[i] == b'`' {
            let end = src[i + 1..]
                .find('`')
                .ok_or_else(|| err_at(i, "unterminated back-quote"))?;
            name.push_str(&src[i + 1..i + 1 + end]);
            i += end + 2;
        } else if is_ident_byte(b[i]) {
            name.push(b[i] as char);
            i += 1;
        } else {
            break;
        }
    }
    Ok((Tok::Ident(name), i))
}

fn lex_symbol(src: &str, i: usize) -> Result<(Tok, usize), ParseError> {
    let s = SYMS
        .iter()
        .find(|s| src[i..].starts_with(**s))
        .ok_or_else(|| {
            err_at(
                i,
                format!("unexpected `{}`", src[i..].chars().next().unwrap()),
            )
        })?;
    Ok((Tok::Sym(s), i + s.len()))
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, ParseError> {
    let b = src.as_bytes();
    let (mut i, mut out) = (0, vec![]);
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let (tok, next) = if starts_number(b, i) {
            lex_number(src, i)?
        } else if starts_ident(c) {
            lex_ident(src, i)?
        } else {
            lex_symbol(src, i)?
        };
        out.push((tok, i));
        i = next;
    }
    out.push((Tok::End, src.len()));
    Ok(out)
}

struct P<'a> {
    t: Vec<(Tok, usize)>,
    i: usize,
    syms: &'a HashMap<String, usize>,
    /// How many `ternary` and `bin` calls the cursor is in.
    depth: usize,
    /// How many binary operators were read.
    ops: usize,
}

/// The parser, `eval` and the drop of a `Node` all recurse, and a stack overflow ends the process. The text can come from anybody
/// (a rule or a model in Studio), so an expression has at most this many levels and binary operators. A tree is no higher than the
/// two together. Structured text of 256 operators comes here as 256 brackets in each other, and a bracket is two levels.
const MAX_DEPTH: usize = 1024;
const MAX_OPS: usize = 2048;

/// (precedence, right-assoc, op) of a binary operator symbol.
fn binding(s: &str) -> Option<(u8, bool, BinFn)> {
    BINDINGS
        .iter()
        .find(|b| b.0 == s)
        .map(|&(_, prec, right, f)| (prec, right, f))
}

impl P<'_> {
    fn peek(&self) -> &Tok {
        &self.t[self.i].0
    }
    fn pos(&self) -> usize {
        self.t[self.i].1
    }
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, ParseError> {
        Err(err_at(self.pos(), msg))
    }
    fn eat(&mut self, s: &str) -> bool {
        if matches!(self.peek(), Tok::Sym(x) if *x == s) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, s: &str) -> Result<(), ParseError> {
        if self.eat(s) {
            Ok(())
        } else {
            self.err(format!("expected `{s}`"))
        }
    }

    /// One level down. Every way down goes through here.
    fn deeper(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<Node, ParseError>,
    ) -> Result<Node, ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.err("too many levels of brackets, signs and choices");
        }
        let n = parse(self);
        self.depth -= 1;
        n
    }

    fn ternary(&mut self) -> Result<Node, ParseError> {
        self.deeper(Self::choice)
    }

    fn choice(&mut self) -> Result<Node, ParseError> {
        let c = self.bin(0)?;
        if self.eat("?") {
            let a = self.ternary()?;
            self.expect(":")?;
            let b = self.ternary()?;
            return Ok(Node::Tern(c.into(), a.into(), b.into()));
        }
        Ok(c)
    }

    fn bin(&mut self, min: u8) -> Result<Node, ParseError> {
        self.deeper(|p| p.chain(min))
    }

    fn chain(&mut self, min: u8) -> Result<Node, ParseError> {
        let mut lhs = self.unary()?;
        while let Tok::Sym(s) = self.peek().clone() {
            let Some((prec, right, op)) = binding(s) else {
                break;
            };
            if prec < min {
                break;
            }
            self.ops += 1;
            if self.ops > MAX_OPS {
                return self.err(format!("more than {MAX_OPS} operators"));
            }
            self.i += 1;
            let rhs = self.bin(if right { prec } else { prec + 1 })?;
            lhs = Node::Bin(op, lhs.into(), rhs.into());
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Node, ParseError> {
        // unary binds looser than `^` (-2^2 = -4) but tighter than `*`
        if self.eat("-") {
            return Ok(Node::Neg(self.bin(8)?.into()));
        }
        if self.eat("!") {
            return Ok(Node::Not(self.bin(8)?.into()));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Node, ParseError> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Num(v) => {
                self.i += 1;
                Ok(Node::Num(v))
            }
            Tok::Sym("(") => {
                self.i += 1;
                let e = self.ternary()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Ident(name) => {
                self.i += 1;
                self.ident(&name, pos)
            }
            _ => self.err("expected a value"),
        }
    }

    /// A name: a call when `(` follows, else a variable.
    fn ident(&mut self, name: &str, pos: usize) -> Result<Node, ParseError> {
        if *self.peek() == Tok::Sym("(") {
            self.i += 1;
            return self.call(name, pos);
        }
        match self.syms.get(name) {
            Some(&slot) => Ok(Node::Var(slot)),
            None => {
                let hint = did_you_mean(name, self.syms.keys().map(String::as_str));
                Err(err_at(pos, format!("unknown identifier `{name}`{hint}")))
            }
        }
    }

    /// Comma-separated arguments up to the closing `)`.
    fn args(&mut self) -> Result<Vec<Node>, ParseError> {
        let mut args = vec![];
        if self.eat(")") {
            return Ok(args);
        }
        loop {
            args.push(self.ternary()?);
            if self.eat(")") {
                return Ok(args);
            }
            self.expect(",")?;
        }
    }

    fn call(&mut self, name: &str, pos: usize) -> Result<Node, ParseError> {
        let args = self.args()?;
        if name == "if" {
            let [c, x, y]: [Node; 3] = args
                .try_into()
                .map_err(|_| err_at(pos, "if() takes 3 arguments"))?;
            return Ok(Node::Tern(c.into(), x.into(), y.into()));
        }
        if name == ISLAND_SUM {
            return island_node(args).ok_or_else(|| err_at(pos, "bad island sum"));
        }
        let &(_, n, f) = FUNCS
            .iter()
            .find(|f| f.0 == name)
            .ok_or_else(|| err_at(pos, format!("unknown function `{name}`")))?;
        if args.len() != n {
            let got = args.len();
            return Err(err_at(
                pos,
                format!("{name}() takes {n} argument(s), got {got}"),
            ));
        }
        Ok(Node::Call(f, args))
    }
}

/// Parse `src`, resolving identifiers through `syms` (name -> slot).
pub fn compile(src: &str, syms: &HashMap<String, usize>) -> Result<Node, ParseError> {
    let mut p = P {
        t: lex(src)?,
        i: 0,
        syms,
        depth: 0,
        ops: 0,
    };
    let n = p.ternary()?;
    if *p.peek() != Tok::End {
        return p.err("unexpected trailing input");
    }
    Ok(n)
}

fn slot_of(n: &Node) -> Option<usize> {
    if let Node::Var(i) = n {
        return Some(*i);
    }
    None
}

fn const_of(n: &Node) -> Option<f64> {
    match n {
        Node::Num(x) => Some(*x),
        Node::Neg(a) => const_of(a).map(|x| -x),
        _ => None,
    }
}

fn island_node(args: Vec<Node>) -> Option<Node> {
    let [mode, island, reference, rest @ ..] = &args[..] else {
        return None;
    };
    let (chunks, tail) = rest.as_chunks::<3>();
    tail.is_empty().then_some(())?;
    let units = chunks
        .iter()
        .map(|u| Some((slot_of(&u[0])?, const_of(&u[1])?, slot_of(&u[2])?)))
        .collect::<Option<Arc<[_]>>>()?;
    Some(Node::Island {
        mode: const_of(mode)? as u8,
        island: slot_of(island)?,
        reference: slot_of(reference)?,
        units,
    })
}

/// Argument values in call order; unused slots stay 0.
fn eval_args(a: &[Node], v: &[f64], memo: &mut IslandMemo) -> [f64; 3] {
    let mut xs = [0.0; 3];
    for (x, n) in xs.iter_mut().zip(a) {
        *x = n.eval_in(v, memo);
    }
    xs
}

fn island_sum(
    mode: u8,
    (g, r): (f64, f64),
    units: &Arc<[Unit]>,
    v: &[f64],
    memo: &mut IslandMemo,
) -> f64 {
    // modes 0 and 1 do not read the reference
    let key = (
        units.as_ptr() as usize,
        mode,
        g.to_bits(),
        if mode >= 2 { r.to_bits() } else { 0 },
    );
    *memo.0.entry(key).or_insert_with(|| {
        let mut sum = 0.0;
        for &(_, w, x) in units.iter().filter(|u| v[u.0] == g) {
            sum += match mode {
                0 => w,
                1 => v[x],
                _ => w * (v[x] - r),
            };
        }
        sum
    })
}

impl Node {
    pub fn eval(&self, v: &[f64]) -> f64 {
        self.eval_in(v, &mut IslandMemo::default())
    }

    /// Make equal unit lists of island sums one shared list, so `eval_in` can tell that two sums have the same members.
    pub fn share_islands(&mut self, pool: &mut Vec<Arc<[Unit]>>) {
        match self {
            Node::Num(_) | Node::Var(_) => {}
            Node::Neg(a) | Node::Not(a) => a.share_islands(pool),
            Node::Bin(_, l, r) => {
                l.share_islands(pool);
                r.share_islands(pool);
            }
            Node::Tern(c, x, y) => [c, x, y].into_iter().for_each(|n| n.share_islands(pool)),
            Node::Call(_, a) => a.iter_mut().for_each(|n| n.share_islands(pool)),
            Node::Island { units, .. } => match pool.iter().find(|p| ***p == **units) {
                Some(p) => *units = p.clone(),
                None => pool.push(units.clone()),
            },
        }
    }

    /// Like `eval`. `memo` holds the island sums of the current pass: use one `memo` for a pass in which every input of
    /// a sum is final before the sum is read (the dependency order of the model), and clear it between passes.
    pub fn eval_in(&self, v: &[f64], memo: &mut IslandMemo) -> f64 {
        match self {
            Node::Num(x) => *x,
            Node::Var(i) => v[*i],
            Node::Neg(a) => -a.eval_in(v, memo),
            Node::Not(a) => b(a.eval_in(v, memo) == 0.0),
            Node::Tern(c, x, y) => [y, x][(c.eval_in(v, memo) != 0.0) as usize].eval_in(v, memo),
            Node::Bin(op, l, r) => op(l.eval_in(v, memo), r.eval_in(v, memo)),
            Node::Call(f, a) => f(&eval_args(a, v, memo)),
            Node::Island {
                mode,
                island,
                reference,
                units,
            } => island_sum(*mode, (v[*island], v[*reference]), units, v, memo),
        }
    }

    /// Slots this expression reads.
    pub fn vars(&self, out: &mut Vec<usize>) {
        match self {
            Node::Num(_) => {}
            Node::Var(i) => out.push(*i),
            Node::Neg(a) | Node::Not(a) => a.vars(out),
            Node::Bin(_, l, r) => {
                l.vars(out);
                r.vars(out);
            }
            Node::Tern(c, x, y) => {
                c.vars(out);
                x.vars(out);
                y.vars(out);
            }
            Node::Call(_, a) => a.iter().for_each(|n| n.vars(out)),
            Node::Island {
                island,
                reference,
                units,
                ..
            } => {
                out.extend([*island, *reference]);
                out.extend(units.iter().flat_map(|u| [u.0, u.2]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(seed: f64, n: f64) -> f64 {
        gauss(seed, n)
    }

    #[test]
    fn a_deep_or_long_expression_is_an_error_and_not_a_crash() {
        let parse = |s: &str| compile(s, &HashMap::new()).map_err(|e| e.msg);
        let refused = |s: &str, why: &str| assert!(parse(s).unwrap_err().contains(why));
        let n = 100_000;
        refused(&("(".repeat(n) + "1" + &")".repeat(n)), "too many levels");
        refused(&("-".repeat(n) + "1"), "too many levels");
        refused(&("!".repeat(n) + "1"), "too many levels");
        refused(&("1?1:".repeat(n) + "1"), "too many levels");
        refused(&("2^".repeat(n) + "1"), "too many levels");
        refused(
            &("abs(".repeat(n) + "1" + &")".repeat(n)),
            "too many levels",
        );
        refused(&("1+".repeat(n) + "1"), "operators");
        // the largest that are taken fit in half of the 2 MB that a thread has
        fn value(s: &str) -> f64 {
            let s = s.to_string();
            let run = move || compile(&s, &HashMap::new()).unwrap().eval(&[]);
            let small = std::thread::Builder::new().stack_size(1 << 20);
            small.spawn(run).unwrap().join().unwrap()
        }
        let nested = |n: usize| "(".repeat(n) + "1" + &"+1)".repeat(n);
        assert_eq!(value(&nested(MAX_DEPTH / 2 - 2)), 511.0);
        refused(&nested(MAX_DEPTH / 2 - 1), "too many levels");
        assert_eq!(value(&("1+".repeat(MAX_OPS) + "1")), 2049.0);
        refused(&("1+".repeat(MAX_OPS + 1) + "1"), "operators");
        // `ternary` and `bin` for the whole, and one `bin` for each sign
        assert_eq!(value(&("-".repeat(MAX_DEPTH - 2) + "1")), 1.0);
        refused(&("-".repeat(MAX_DEPTH - 1) + "1"), "too many levels");
        // levels side by side do not add up
        assert_eq!(value(&(vec!["((1))"; 1000].join("+"))), 1000.0);
    }

    #[test]
    fn gauss_is_pure_and_floors() {
        let fwd: Vec<u64> = (0..50).map(|n| g(3.0, n as f64).to_bits()).collect();
        let rev: Vec<u64> = (0..50).rev().map(|n| g(3.0, n as f64).to_bits()).collect();
        assert!(fwd.iter().eq(rev.iter().rev()));
        assert_eq!(g(1.9, 2.7).to_bits(), g(1.0, 2.0).to_bits());
        assert_eq!(g(-0.5, -1.5).to_bits(), g(-1.0, -2.0).to_bits());
    }

    #[test]
    fn gauss_nan_and_huge_are_finite_in_range() {
        let xs = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300];
        for &a in &xs {
            for &b in &xs {
                assert!(g(a, b).abs() <= 6.0, "{a} {b}");
            }
        }
    }

    #[test]
    fn gauss_arity_error() {
        let e = compile("gauss(1)", &HashMap::new()).unwrap_err();
        assert!(e.to_string().contains("takes 2 argument"), "{e}");
        assert_eq!(
            compile("gauss(0, 4)", &HashMap::new()).unwrap().eval(&[]),
            g(0.0, 4.0)
        );
    }

    #[test]
    fn funcs_count_is_14() {
        assert_eq!(FUNCS.len(), 14);
    }

    // Pinned bits come from this independent Python reference (SplitMix64,
    // sum of 12 uniforms minus 6); regenerate with it if the constants change.
    // M=(1<<64)-1
    // def mix(z):
    //     z=((z^(z>>30))*0xBF58476D1CE4E5B9)&M
    //     z=((z^(z>>27))*0x94D049BB133111EB)&M
    //     return z^(z>>31)
    // def gauss(seed,n):
    //     s=mix(mix(seed&M)^(n&M)); t=0.0
    //     for _ in range(12):
    //         s=(s+0x9E3779B97F4A7C15)&M
    //         t+=(mix(s)>>11)*2.0**-53
    //     return t-6.0
    // import struct
    // for s,n in [(0,i) for i in range(8)]+[(1,i) for i in range(8)]+[(12345,99)]:
    //     print(s,n,"0x%016x"%struct.unpack('<Q',struct.pack('<d',gauss(s,n)))[0])
    #[test]
    fn gauss_pinned_bits() {
        // from an independent Python reference (arbitrary-precision integers masked to 64 bits)
        let s0 = [
            0x3fa7ca0f5cf02580u64,
            0x3fc9949914a2c680,
            0x3fe5ee25b59b4440,
            0x3fffcd415c0d47c0,
            0xc00072b9b5ce3a3d,
            0x4009ce75fb2ba624,
            0x3ffbd08525141270,
            0x3fe498ce3a416bd8,
        ];
        let s1 = [
            0xbffd4845ebf47e58u64,
            0xbfe15b1883463868,
            0xbfae93757b90e200,
            0xbfeb40d628251a88,
            0x3ff7119b7d609ce0,
            0xbfe4211bb816cc20,
            0xbfe2217791fdd870,
            0xbfd2f0491d69add0,
        ];
        for n in 0..8 {
            assert_eq!(g(0.0, n as f64).to_bits(), s0[n]);
            assert_eq!(g(1.0, n as f64).to_bits(), s1[n]);
        }
        assert_eq!(g(12345.0, 99.0).to_bits(), 0xbfb8af06b4f08fc0);
    }

    #[test]
    fn gauss_statistics_seed0() {
        let n = 200_000usize;
        let z: Vec<f64> = (0..n).map(|i| g(0.0, i as f64)).collect();
        let w: Vec<f64> = (0..n).map(|i| g(1.0, i as f64)).collect();
        let nf = n as f64;
        let mean = z.iter().sum::<f64>() / nf;
        let m = |k: i32| z.iter().map(|x| (x - mean).powi(k)).sum::<f64>() / nf;
        let var = m(2);
        let skew = m(3) / var.powf(1.5);
        let kurt = m(4) / (var * var) - 3.0;
        let frac = |k: f64| z.iter().filter(|x| x.abs() <= k).count() as f64 / nf;
        let lag1 = z.windows(2).map(|p| p[0] * p[1]).sum::<f64>() / (nf - 1.0) / var;
        let cross = z.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>() / nf;
        eprintln!("mean {mean} var {var} skew {skew} kurt {kurt} f1 {} f2 {} f3 {} lag1 {lag1} cross {cross}", frac(1.0), frac(2.0), frac(3.0));
        assert!(mean.abs() <= 0.01, "mean {mean}");
        assert!((0.985..=1.015).contains(&var), "var {var}");
        assert!(skew.abs() <= 0.02, "skew {skew}");
        assert!((-0.14..=-0.06).contains(&kurt), "kurt {kurt}");
        for (k, p) in [(1.0, 0.6827), (2.0, 0.9545), (3.0, 0.9973)] {
            assert!((frac(k) - p).abs() <= 0.005, "{k} sigma {}", frac(k));
        }
        assert!(lag1.abs() < 0.01, "lag1 {lag1}");
        assert!(cross.abs() < 0.01, "cross {cross}");
        assert!(z.iter().all(|x| x.abs() <= 6.0));
    }

    thread_local! {
        static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn counted(a: &[f64; 3]) -> f64 {
        CALLS.set(CALLS.get() + 1);
        a[0] + a[1] * 10.0
    }

    #[test]
    fn cached_runs_the_tree_only_when_a_read_slot_changes() {
        CALLS.set(0);
        let node = Node::Call(counted, vec![Node::Var(0), Node::Var(2), Node::Var(0)]);
        let (mut c, mut memo) = (Cached::new(node), IslandMemo::default());
        let mut v = [1.0, 7.0, 2.0];
        assert_eq!(c.eval_in(&v, &mut memo), 21.0);
        assert_eq!((c.eval_in(&v, &mut memo), CALLS.get()), (21.0, 1));
        v[1] = 8.0; // slot 1 is not read
        assert_eq!((c.eval_in(&v, &mut memo), CALLS.get()), (21.0, 1));
        v[2] = 3.0;
        assert_eq!((c.eval_in(&v, &mut memo), CALLS.get()), (31.0, 2));
        v[0] = 0.0;
        v[2] = 0.0;
        assert_eq!(c.eval_in(&v, &mut memo), 0.0);
        v[0] = -0.0; // -0.0 has other bits than 0.0: it counts as a change
        assert_eq!((c.eval_in(&v, &mut memo), CALLS.get()), (0.0, 4));
        v[0] = f64::NAN; // a NaN that stays the same NaN is not a change
        c.eval_in(&v, &mut memo);
        let n = CALLS.get();
        assert!(c.eval_in(&v, &mut memo).is_nan() && CALLS.get() == n);
    }

    #[test]
    fn cached_never_skips_an_expression_that_reads_many_slots() {
        let v = [1.0; 9];
        for (k, calls) in [(MAX_WATCHED, 1), (MAX_WATCHED + 1, 2)] {
            let sum = (0..k).fold(Node::Num(0.0), |a, i| {
                Node::Bin(|x, y| x + y, Box::new(a), Box::new(Node::Var(i)))
            });
            let probe = Node::Call(counted, vec![sum, Node::Num(0.0)]);
            let (mut c, mut memo) = (Cached::new(probe), IslandMemo::default());
            CALLS.set(0);
            c.eval_in(&v, &mut memo);
            c.eval_in(&v, &mut memo);
            assert_eq!(CALLS.get(), calls, "{k} slots");
        }
    }

    fn ev(src: &str) -> f64 {
        let syms: HashMap<String, usize> = [
            ("a".to_string(), 0),
            ("bus-3.voltage".to_string(), 1),
            ("x.y".to_string(), 2),
        ]
        .into();
        compile(src, &syms).unwrap().eval(&[3.0, 0.95, 4.0])
    }

    #[test]
    fn island_sum_adds_the_members_of_the_island_in_order() {
        let syms: HashMap<String, usize> = ["g", "e1", "e2", "e3", "v1", "v2", "v3", "r"]
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), i))
            .collect();
        let v = [2.0, 2.0, 0.0, 2.0, 10.0, 20.0, 30.0, 4.0];
        let sum = |mode: u8| {
            let src = format!("{ISLAND_SUM}({mode}, g, r, e1, 1.5, v1, e2, 7, v2, e3, -0.5, v3)");
            compile(&src, &syms).unwrap().eval(&v)
        };
        assert_eq!(sum(0), 1.5 - 0.5);
        assert_eq!(sum(1), 10.0 + 30.0);
        assert_eq!(sum(2), 1.5 * (10.0 - 4.0) + -0.5 * (30.0 - 4.0));
        let n = compile(
            &format!("{ISLAND_SUM}(0, g, r, e1, 1, v1, e3, 1, v3)"),
            &syms,
        )
        .unwrap();
        let mut slots = vec![];
        n.vars(&mut slots);
        slots.sort();
        assert_eq!(slots, [0, 1, 3, 4, 6, 7]);
        for bad in [
            "(0, g, r, e1, 1)",
            "(0, g, r, 1, 1, v1)",
            "(0, g, r, e1, g, v1)",
            "(0, g, r, e1, 1, 2)",
        ] {
            assert!(
                compile(&format!("{ISLAND_SUM}{bad}"), &syms).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn island_sums_of_equal_unit_lists_share_one_memo_entry() {
        let syms: HashMap<String, usize> = ["g", "e1", "e2", "v1", "v2", "r", "h"]
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_string(), i))
            .collect();
        let sum = |mode: u8, g: &str, r: &str| {
            let src = format!("{ISLAND_SUM}({mode}, {g}, {r}, e1, 2, v1, e2, 3, v2)");
            compile(&src, &syms).unwrap()
        };
        let mut nodes = [
            sum(1, "g", "r"),
            sum(1, "h", "r"),
            sum(2, "g", "r"),
            sum(2, "g", "h"),
        ];
        let mut pool = vec![];
        nodes.iter_mut().for_each(|n| n.share_islands(&mut pool));
        assert_eq!(pool.len(), 1);
        let v = [1.0, 1.0, 5.0, 10.0, 20.0, 4.0, 5.0];
        let mut memo = IslandMemo::default();
        let got: Vec<f64> = nodes.iter().map(|n| n.eval_in(&v, &mut memo)).collect();
        assert_eq!(got, [10.0, 20.0, 12.0, 10.0]);
        assert_eq!(memo.0.len(), 4); // mode 1 ignores the reference: g and h differ, so no two share
        let mut memo = IslandMemo::default();
        let again = [sum(1, "g", "r"), sum(1, "g", "h")];
        let mut again = again;
        again.iter_mut().for_each(|n| n.share_islands(&mut pool));
        again.iter().for_each(|n| {
            n.eval_in(&v, &mut memo);
        });
        assert_eq!(memo.0.len(), 1);
        memo.clear();
        assert!(memo.0.is_empty());
    }

    #[test]
    fn precedence_and_ops() {
        assert_eq!(ev("1 + 2 * 3"), 7.0);
        assert_eq!(ev("(1 + 2) * 3"), 9.0);
        assert_eq!(ev("2 ^ 3 ^ 2"), 512.0);
        assert_eq!(ev("-2 ^ 2"), -4.0);
        assert_eq!(ev("10 % 4 - 1"), 1.0);
        assert_eq!(ev("1 < 2 && 2 <= 2 || 0"), 1.0);
        assert_eq!(ev("!0 + !5"), 1.0);
        assert_eq!(ev("a != 3"), 0.0);
        assert_eq!(ev("1e-3 * 1000"), 1.0);
    }

    #[test]
    fn ternary_if_and_funcs() {
        assert_eq!(ev("a > 2 ? 10 : 20"), 10.0);
        assert_eq!(ev("a > 5 ? 10 : a > 2 ? 20 : 30"), 20.0);
        assert_eq!(ev("if(a == 3, 1, 2)"), 1.0);
        assert_eq!(ev("max(a, 7) + min(1, 2) + abs(-1)"), 9.0);
        assert_eq!(
            ev("clamp(a, 0, 2) + sqrt(16) + sign(-9) + step(0) + floor(1.9) + pow(2, 3)"),
            2.0 + 4.0 - 1.0 + 1.0 + 1.0 + 8.0
        );
        assert!((ev("ln(exp(2))") - 2.0).abs() < 1e-12);
    }

    #[test]
    fn backquoted_tags() {
        assert_eq!(ev("`bus-3`.voltage > 0.9"), 1.0);
        assert_eq!(ev("`bus-3.voltage` * 2"), 1.9);
        assert_eq!(ev("x.y"), 4.0);
    }

    #[test]
    fn errors_carry_position() {
        let syms: HashMap<String, usize> = HashMap::new();
        let e = compile("1 + nope", &syms).unwrap_err();
        assert_eq!(e.pos, 4);
        assert!(e.msg.contains("`nope`"));
        assert!(compile("1 +", &syms).is_err());
        assert!(compile("(1", &syms).is_err());
        assert!(compile("min(1)", &syms)
            .unwrap_err()
            .msg
            .contains("2 argument"));
        assert!(compile("1 $ 2", &syms).unwrap_err().msg.contains('$'));
        assert!(compile("1 2", &syms).is_err());
    }

    #[test]
    fn syntax_errors_name_the_problem() {
        let syms: HashMap<String, usize> = HashMap::new();
        let msg = |s: &str| compile(s, &syms).unwrap_err().msg;
        assert!(msg("if(1,2)").contains("if() takes 3"));
        assert!(msg("frob(1)").contains("unknown function `frob`"));
        assert!(msg("`abc").contains("unterminated back-quote"));
        assert!(msg("1.2.3").contains("bad number `1.2.3`"));
        assert!(msg("min(1 2)").contains("expected `,`"));
        assert!(msg("2e").contains("unexpected trailing input")); // `e` without digits is not an exponent
        assert!(msg("").contains("expected a value"));
    }

    #[test]
    fn number_forms_and_edge_functions() {
        assert_eq!(ev("2.5e+1"), 25.0);
        assert_eq!(ev("2E2 + .5"), 200.5);
        assert_eq!(ev("5e-1"), 0.5);
        assert_eq!(
            ev("sign(0) + sign(3) * 10 + step(-1) + abs(-2) + exp(0)"),
            13.0
        );
        assert_eq!(ev("0 ? 1 : 2"), 2.0);
        assert_eq!(ev("if(0, 1, 2)"), 2.0);
        assert_eq!(ev("7 / 2 - 7 % 4 + 2 ^ 0.5 * 0"), 0.5);
        assert_eq!(ev("1 == 1 && 1 != 2 && 2 >= 2 && 3 > 2 && 1 < 2"), 1.0);
        assert_eq!(ev("0 || 0"), 0.0);
        assert_eq!(ev("clamp(-5, 0, 2) + clamp(9, 0, 2)"), 2.0);
        assert_eq!(ev("min(4, 2) + pow(2, 2) + floor(-0.5)"), 5.0);
        assert_eq!(ev("sin(0) + cos(0) * 2"), 2.0);
        assert!(
            (ev("sin(1)") - 1f64.sin()).abs() < 1e-15 && (ev("cos(1)") - 1f64.cos()).abs() < 1e-15
        );
    }

    #[test]
    fn vars_lists_every_slot_read() {
        let syms: HashMap<String, usize> = [("a".to_string(), 0), ("b".to_string(), 1)].into();
        let n = compile("a + max(b, 1) > 0 ? !a : -b", &syms).unwrap();
        let mut out = vec![];
        n.vars(&mut out);
        out.sort();
        assert_eq!(out, vec![0, 0, 1, 1]);
    }
}
