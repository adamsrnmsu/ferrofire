//! Structured Text for the `plc` block: a subset of IEC 61131-3 ST as OpenPLC takes it (unverified), parsed with a
//! strict type check and lowered on the ladder solver (`Scan`), so both languages have one scan model.

use super::{place, var_ok, CounterKind, Operand, Place, Scan, Timer, TimerKind, Var, VarType};
use crate::model::diagram::is_id;
use crate::model::EdgeMem;
use std::collections::HashSet;

/// Bounds on untrusted text: they keep the recursion here and in `expr`, and the compiled size, safe.
const MAX_TEXT: usize = 64 * 1024;
const MAX_DEPTH: usize = 32;
/// Operands, and operators, of one expression; values of one `CASE` label list.
const MAX_TERMS: usize = 256;
/// Statements after `FOR` unrolls (see `Parser::list`).
const MAX_SIZE: usize = 1000;
/// Signals one compiled program may make. A statement can make over 700 of them (three per `/`), so `MAX_SIZE` alone
/// does not bound the load time, the memory or the step time.
const MAX_SIGNALS: usize = 10_000;

const RESERVED: [&str; 27] = [
    "program",
    "end_program",
    "var",
    "var_input",
    "var_output",
    "end_var",
    "at",
    "true",
    "false",
    "or",
    "xor",
    "and",
    "not",
    "mod",
    "if",
    "then",
    "elsif",
    "else",
    "end_if",
    "case",
    "of",
    "end_case",
    "for",
    "to",
    "by",
    "do",
    "end_for",
];
const UNSUPPORTED: [&str; 4] = ["while", "repeat", "exit", "return"];
const SYMBOLS: [&str; 20] = [
    ":=", "<=", ">=", "<>", "=>", "..", "+", "-", "*", "/", "=", "<", ">", "(", ")", ":", ";", ",",
    ".", "&",
];
/// Binary operators, loosest first.
const LEVELS: [&[&str]; 7] = [
    &["or"],
    &["xor"],
    &["and", "&"],
    &["=", "<>"],
    &["<", ">", "<=", ">="],
    &["+", "-"],
    &["*", "/", "mod"],
];

type R<T> = Result<T, String>;

fn by_name<T: Copy>(all: &[(&str, T)], name: &str) -> Option<T> {
    all.iter().find(|(n, _)| *n == name).map(|x| x.1)
}

/// The standard function blocks. The `Debug` name is the kind `Model::adopt` knows a member by.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fb {
    Ton,
    Tof,
    Tp,
    Ctu,
    Ctd,
    Rtrig,
    Ftrig,
    Sr,
    Rs,
}

impl Fb {
    fn of(name: &str) -> Option<Fb> {
        use Fb::*;
        by_name(
            &[
                ("ton", Ton),
                ("tof", Tof),
                ("tp", Tp),
                ("ctu", Ctu),
                ("ctd", Ctd),
                ("r_trig", Rtrig),
                ("f_trig", Ftrig),
                ("sr", Sr),
                ("rs", Rs),
            ],
            name,
        )
    }

    /// The input names; all are required but `r` of CTU and `ld` of CTD.
    fn inputs(self) -> &'static [&'static str] {
        match self {
            Fb::Ton | Fb::Tof | Fb::Tp => &["in", "pt"],
            Fb::Ctu => &["cu", "pv", "r"],
            Fb::Ctd => &["cd", "pv", "ld"],
            Fb::Rtrig | Fb::Ftrig => &["clk"],
            Fb::Sr => &["s1", "r"],
            Fb::Rs => &["s", "r1"],
        }
    }

    fn required(self) -> usize {
        match self {
            Fb::Rtrig | Fb::Ftrig => 1,
            _ => 2,
        }
    }

    fn outputs(self) -> &'static [(&'static str, VarType)] {
        match self {
            Fb::Ton | Fb::Tof | Fb::Tp => &[("Q", VarType::Bool), ("ET", VarType::Time)],
            Fb::Ctu | Fb::Ctd => &[("Q", VarType::Bool), ("CV", VarType::Int)],
            Fb::Rtrig | Fb::Ftrig => &[("Q", VarType::Bool)],
            Fb::Sr | Fb::Rs => &[("Q1", VarType::Bool)],
        }
    }

    /// The members held from scan to scan (those `Scan::timer` and `Scan::counter` use, for those).
    fn states(self) -> &'static [&'static str] {
        match self {
            Fb::Ton | Fb::Tof => &["acc", "q", "et"],
            Fb::Tp => &["acc", "q", "et", "in"],
            Fb::Ctu | Fb::Ctd => &["cv", "q", "in"],
            Fb::Rtrig | Fb::Ftrig => &["clk", "q"],
            Fb::Sr | Fb::Rs => &["q1"],
        }
    }
}

/// The IEC 61131-3 standard functions taken in expressions.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Func {
    Abs,
    Limit,
    Sel,
    Min,
    Max,
}

const FUNCTIONS: &str = "ABS, LIMIT, SEL, MIN, MAX";

impl Func {
    fn of(name: &str) -> Option<Func> {
        use Func::*;
        let all = [
            ("abs", Abs),
            ("limit", Limit),
            ("sel", Sel),
            ("min", Min),
            ("max", Max),
        ];
        by_name(&all, name)
    }

    /// The input names in order; `MIN` and `MAX` take `IN1`, `IN2` and more.
    fn names(self, n: usize) -> Vec<String> {
        let fixed: &[&str] = match self {
            Func::Abs => &["in"],
            Func::Limit => &["mn", "in", "mx"],
            Func::Sel => &["g", "in0", "in1"],
            Func::Min | Func::Max => return (1..=n).map(|k| format!("in{k}")).collect(),
        };
        fixed.iter().map(|x| x.to_string()).collect()
    }

    fn takes(self, n: usize) -> Result<(), &'static str> {
        let (ok, want) = match self {
            Func::Abs => (n == 1, "1 input"),
            Func::Limit | Func::Sel => (n == 3, "3 inputs"),
            Func::Min | Func::Max => (n >= 2, "2 or more inputs"),
        };
        ok.then_some(()).ok_or(want)
    }

    /// The result type once an input of type `b` joins inputs of type `a` (`b` itself for the first).
    fn join(self, a: VarType, b: VarType) -> Option<VarType> {
        let fits = match self {
            Func::Abs => numeric(b),
            Func::Sel => true,
            _ => b != VarType::Bool,
        };
        let joined = match () {
            _ if a == b => Some(a),
            _ if numeric(a) && numeric(b) => Some(VarType::Real),
            _ => None,
        };
        joined.filter(|_| fits)
    }
}

/// One argument of a function call: its name when the call gives it, its code, and where it starts.
struct Arg {
    name: Option<String>,
    code: Vec<Ins>,
    ty: VarType,
    at: usize,
}

// ---- lexer --------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// A word, lowercased: names and keywords ignore case.
    Name(String),
    Int(f64),
    Real(f64),
    Time(f64),
    Addr(String),
    Sym(&'static str),
    /// Text that is no token; the message is reported when the parser gets here.
    Bad(String),
    End,
}

/// Where the next token starts at or after `i`: past spaces, comments and pragmas. An unclosed one is an error there.
fn skip(src: &str, mut i: usize) -> Result<usize, (usize, String)> {
    loop {
        let rest = &src[i..];
        i += rest.len() - rest.trim_start().len();
        let rest = &src[i..];
        let close = match rest.as_bytes() {
            [b'(', b'*', ..] => "*)",
            [b'{', ..] => "}",
            [b'/', b'/', ..] => {
                i += rest.find('\n').unwrap_or(rest.len());
                continue;
            }
            _ => return Ok(i),
        };
        // each closer is as long as its opener, and `(*)` does not close itself
        let end = rest[close.len()..].find(close);
        i += 2 * close.len() + end.ok_or_else(|| (i, format!("`{close}` is missing")))?;
    }
}

/// `src` is an ST text: its first word after spaces, comments and pragmas is `PROGRAM`. `program:` is a YAML key.
/// So is a text with an unclosed `(*`, for the ST error to say so; an unclosed `{` is left to the JSON reader.
pub(super) fn is_program(src: &str) -> bool {
    let at = match skip(src, 0) {
        Ok(i) => i,
        Err((i, _)) => return src[i..].starts_with("(*"),
    };
    src[at..].split_at_checked(7).is_some_and(|(w, rest)| {
        w.eq_ignore_ascii_case("program")
            && rest.starts_with(char::is_whitespace)
            && !rest.trim_start().starts_with(':')
    })
}

/// The length of the run of bytes at the start of `s` that pass `keep`.
fn run_of(s: &str, keep: impl Fn(u8) -> bool) -> usize {
    s.bytes().position(|c| !keep(c)).unwrap_or(s.len())
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The digits of a number at the start of `s`, with any fraction, and their length.
fn digits(s: &str) -> usize {
    let n = run_of(s, |c| c.is_ascii_digit());
    let frac = s[n..]
        .strip_prefix('.')
        .map_or(0, |f| run_of(f, |c| c.is_ascii_digit()));
    n + if frac > 0 { frac + 1 } else { 0 }
}

/// The length of an exponent (`e-3`) at the start of `s`, 0 when there is none.
fn exponent(s: &str) -> usize {
    let Some(t) = s.strip_prefix(['e', 'E']) else {
        return 0;
    };
    let sign = usize::from(t.starts_with(['+', '-']));
    match run_of(&t[sign..], |c| c.is_ascii_digit()) {
        0 => 0,
        n => 1 + sign + n,
    }
}

fn number(s: &str) -> (Tok, usize) {
    let n = digits(s);
    let len = n + exponent(&s[n..]);
    let tail = run_of(&s[len..], |c| is_word(c) || c == b'#');
    let text = &s[..len + tail];
    let real = text.contains(['.', 'e', 'E']);
    let tok = match text.parse::<f64>() {
        Ok(x) if x.is_finite() && tail == 0 => match real {
            true => Tok::Real(x),
            false => Tok::Int(x),
        },
        Ok(_) if tail == 0 => Tok::Bad(format!("`{text}` is not a finite number")),
        _ => Tok::Bad(format!("`{text}` is not a supported literal")),
    };
    (tok, text.len())
}

/// `T#<n>ms` or `T#<n>s`; `at` is the length of the `T#` part of `s`.
fn time(s: &str, at: usize) -> (Tok, usize) {
    let n = digits(&s[at..]);
    let unit = run_of(&s[at + n..], is_word);
    let scale = match s[at + n..at + n + unit].to_ascii_lowercase().as_str() {
        "ms" => Some(1.0),
        "s" => Some(1000.0),
        _ => None,
    };
    let ms = scale.and_then(|k| Some(s[at..at + n].parse::<f64>().ok()? * k));
    let tok = match ms.filter(|x| x.is_finite()) {
        Some(x) => Tok::Time(x),
        None => Tok::Bad("a time literal is T#<n>ms or T#<n>s".into()),
    };
    (tok, at + n + unit)
}

fn word(s: &str) -> (Tok, usize) {
    let n = run_of(s, is_word);
    let name = s[..n].to_ascii_lowercase();
    match (name.as_str(), s.as_bytes().get(n)) {
        ("t" | "time", Some(b'#')) => time(s, n + 1),
        _ => (Tok::Name(name), n),
    }
}

/// The token at the start of `s` and its length.
fn token(s: &str) -> (Tok, usize) {
    let Some(c) = s.chars().next() else {
        return (Tok::End, s.len());
    };
    if c.is_ascii_digit() {
        number(s)
    } else if c.is_ascii_alphabetic() || c == '_' {
        word(s)
    } else if c == '%' {
        let n = 1 + run_of(&s[1..], |c| c.is_ascii_alphanumeric() || c == b'.');
        (Tok::Addr(s[..n].into()), n)
    } else {
        match SYMBOLS.iter().find(|x| s.starts_with(**x)) {
            Some(x) => (Tok::Sym(x), x.len()),
            None => (Tok::Bad(format!("unexpected `{c}`")), c.len_utf8()),
        }
    }
}

// ---- syntax tree --------------------------------------------------------------------------------------------------

/// One step of an expression in postfix order, so lowering needs no recursion.
#[derive(Debug, Clone, PartialEq)]
enum Ins {
    Lit(f64),
    /// A variable or `instance.member`, by the name `Scan::cur` knows it by.
    Read(String),
    Not,
    Neg,
    /// An operator of `expr`.
    Bin(&'static str),
    /// `/`; the flag truncates (both operands `INT`).
    Div(bool),
    Mod,
    /// A standard function of that many values, in its input order.
    Call(Func, usize),
}

#[derive(Debug)]
struct Expr {
    code: Vec<Ins>,
    ty: VarType,
}

#[derive(Debug)]
struct Call {
    inst: String,
    fb: Fb,
    args: Vec<(&'static str, Expr)>,
}

impl Call {
    fn arg(&self, name: &str) -> Option<&Expr> {
        self.args.iter().find(|a| a.0 == name).map(|a| &a.1)
    }
}

#[derive(Debug)]
enum Stmt {
    Assign(String, Expr),
    Call(Call),
    If(Vec<(Expr, Vec<Stmt>)>, Vec<Stmt>),
    Case(Expr, Vec<Arm>, Vec<Stmt>),
    For(For),
}

/// The value ranges of one `CASE` branch and its statements.
type Arm = (Vec<(f64, f64)>, Vec<Stmt>);

#[derive(Debug)]
struct For {
    var: String,
    from: i64,
    by: i64,
    trip: i64,
    body: Vec<Stmt>,
}

/// A checked program: its function block instances and its statements.
struct Unit {
    inst: Vec<(String, Fb)>,
    body: Vec<Stmt>,
}

// ---- types --------------------------------------------------------------------------------------------------------

fn name_of(t: VarType) -> &'static str {
    match t {
        VarType::Bool => "BOOL",
        VarType::Int => "INT",
        VarType::Real => "REAL",
        VarType::Time => "TIME",
    }
}

fn numeric(t: VarType) -> bool {
    matches!(t, VarType::Int | VarType::Real)
}

fn assignable(to: VarType, from: VarType) -> bool {
    to == from || (to == VarType::Real && from == VarType::Int)
}

/// The type of `a op b` for `+ - * / mod`.
fn arithmetic(op: &str, a: VarType, b: VarType) -> Option<VarType> {
    use VarType::{Int, Real, Time};
    match (a, b) {
        (Time, _) | (_, Time) => with_time(op, a, b).then_some(Time),
        (Int, Int) => Some(Int),
        _ => (op != "mod" && numeric(a) && numeric(b)).then_some(Real),
    }
}

/// Whether `a op b`, one of them a `TIME`, is a `TIME`.
fn with_time(op: &str, a: VarType, b: VarType) -> bool {
    match op {
        "+" | "-" => a == b,
        "*" => numeric(a) || numeric(b),
        "/" => numeric(b),
        _ => false,
    }
}

/// `OR`, `XOR` and `AND` take two `BOOL`; a `BOOL` is 0 or 1, so `!=` is `XOR`.
fn logic(op: &str, a: VarType, b: VarType) -> Option<(Ins, VarType)> {
    let symbol = match op {
        "or" => "||",
        "xor" => "!=",
        _ => "&&",
    };
    let bools = a == VarType::Bool && b == VarType::Bool;
    bools.then_some((Ins::Bin(symbol), VarType::Bool))
}

/// Numbers and `TIME` are ordered; any one type can be tested for equality.
fn comparison(op: &'static str, a: VarType, b: VarType) -> Option<(Ins, VarType)> {
    let (symbol, equality) = match op {
        "=" => ("==", true),
        "<>" => ("!=", true),
        _ => (op, false),
    };
    let ordered = (numeric(a) && numeric(b)) || (a == VarType::Time && b == VarType::Time);
    let ok = ordered || (equality && a == b);
    ok.then_some((Ins::Bin(symbol), VarType::Bool))
}

fn math(op: &'static str, a: VarType, b: VarType) -> Option<(Ins, VarType)> {
    let ty = arithmetic(op, a, b)?;
    let ins = match op {
        "/" => Ins::Div(a == VarType::Int && b == VarType::Int),
        "mod" => Ins::Mod,
        _ => Ins::Bin(op),
    };
    Some((ins, ty))
}

/// The step and result type of `a op b`; `None` when the types do not take the operator.
fn typed(op: &'static str, a: VarType, b: VarType) -> Option<(Ins, VarType)> {
    match op {
        "or" | "xor" | "and" | "&" => logic(op, a, b),
        "=" | "<>" | "<" | ">" | "<=" | ">=" => comparison(op, a, b),
        _ => math(op, a, b),
    }
}

/// The only step of an expression that is one literal or one read.
fn single(e: &Expr) -> Option<&Ins> {
    (e.code.len() == 1).then(|| &e.code[0])
}

/// A `T#` literal or a `TIME` variable (not `instance.ET`).
fn preset_time(e: &Expr) -> bool {
    let member = matches!(single(e), Some(Ins::Read(n)) if n.contains('.'));
    e.ty == VarType::Time && single(e).is_some() && !member
}

/// An integer literal in 0..32767.
fn preset_count(e: &Expr) -> bool {
    let whole = matches!(single(e), Some(Ins::Lit(x)) if (0.0..=32767.0).contains(x));
    e.ty == VarType::Int && whole
}

/// Where the first argument that does not name a new one of `names` starts.
fn misnamed(args: &[Arg], names: &[String]) -> Option<usize> {
    let mut seen = HashSet::new();
    let odd = args.iter().find(|a| {
        let known = a.name.as_ref().filter(|n| names.contains(n));
        !known.is_some_and(|n| seen.insert(n))
    });
    odd.map(|a| a.at)
}

// ---- parser -------------------------------------------------------------------------------------------------------

struct Parser<'a> {
    src: &'a str,
    tok: Tok,
    /// Where `tok` starts and ends.
    at: usize,
    end: usize,
    depth: usize,
    operands: usize,
    operators: usize,
    vars: Vec<Var>,
    inst: Vec<(String, Fb)>,
    taken: HashSet<String>,
    /// The control variables of the `FOR` loops around this point.
    loops: Vec<String>,
}

/// `line L, column C: m` for byte `at` of `src`.
fn located(src: &str, at: usize, m: impl std::fmt::Display) -> String {
    let before = &src[..at];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    format!("line {line}, column {col}: {m}")
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> R<Self> {
        if src.len() > MAX_TEXT {
            return Err(located(
                src,
                0,
                format!("the text is over {MAX_TEXT} bytes"),
            ));
        }
        let mut p = Parser {
            src,
            tok: Tok::End,
            at: 0,
            end: 0,
            depth: 0,
            operands: 0,
            operators: 0,
            vars: vec![],
            inst: vec![],
            taken: HashSet::new(),
            loops: vec![],
        };
        p.advance();
        Ok(p)
    }

    fn advance(&mut self) {
        match skip(self.src, self.end) {
            Ok(at) => {
                let (tok, len) = token(&self.src[at..]);
                (self.tok, self.at, self.end) = (tok, at, at + len);
            }
            Err((at, m)) => (self.tok, self.at, self.end) = (Tok::Bad(m), at, self.src.len()),
        }
    }

    fn err_at<T>(&self, at: usize, m: impl std::fmt::Display) -> R<T> {
        Err(located(self.src, at, m))
    }

    /// An error at the current token; text that is no token says so itself.
    fn err<T>(&self, m: impl std::fmt::Display) -> R<T> {
        match &self.tok {
            Tok::Bad(b) => self.err_at(self.at, b),
            _ => self.err_at(self.at, m),
        }
    }

    /// Whether the current token is the keyword or symbol `s`.
    fn is(&self, s: &str) -> bool {
        match &self.tok {
            Tok::Sym(x) => *x == s,
            Tok::Name(n) => n == s,
            _ => false,
        }
    }

    fn eat(&mut self, s: &str) -> bool {
        let found = self.is(s);
        if found {
            self.advance();
        }
        found
    }

    fn expect(&mut self, s: &str) -> R<()> {
        match self.eat(s) {
            true => Ok(()),
            false => self.err(format!("expected `{}`", s.to_uppercase())),
        }
    }

    fn name(&mut self) -> R<String> {
        let Tok::Name(n) = self.tok.clone() else {
            return self.err("expected a name");
        };
        if RESERVED.contains(&n.as_str()) {
            return self.err(format!("`{n}` is a reserved word"));
        }
        self.advance();
        Ok(n)
    }

    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        self.at_most(self.depth, MAX_DEPTH, "nesting is over", "levels")
    }

    fn at_most(&self, n: usize, max: usize, what: &str, unit: &str) -> R<()> {
        if n > max {
            return self.err(format!("{what} {max} {unit}"));
        }
        Ok(())
    }

    // ---- declarations ----

    /// `PROGRAM name` and the `VAR` blocks.
    fn header(&mut self) -> R<()> {
        self.expect("program")?;
        self.name()?;
        while ["var", "var_input", "var_output"]
            .iter()
            .any(|k| self.is(k))
        {
            self.advance();
            self.var_block()?;
        }
        match ["var_in_out", "var_global", "var_temp", "var_external"]
            .iter()
            .find(|k| self.is(k))
        {
            Some(k) => self.err(format!("{} is not supported", k.to_uppercase())),
            None => Ok(()),
        }
    }

    fn var_block(&mut self) -> R<()> {
        if let Some(k) = ["constant", "retain", "non_retain"]
            .iter()
            .find(|k| self.is(k))
        {
            return self.err(format!("{} is not supported", k.to_uppercase()));
        }
        while !self.eat("end_var") {
            self.declaration()?;
        }
        Ok(())
    }

    fn new_name(&mut self) -> R<(String, usize)> {
        let at = self.at;
        let n = self.name()?;
        let bad = match () {
            _ if !is_id(&n) => "name must start with a letter",
            _ if n == "pw" => "`pw` is reserved for the live power keys",
            _ if !self.taken.insert(n.clone()) => "declared twice",
            _ => return Ok((n, at)),
        };
        self.err_at(at, format!("`{n}`: {bad}"))
    }

    fn address(&mut self, names: usize) -> R<Option<String>> {
        if !self.is("at") {
            return Ok(None);
        }
        if names > 1 {
            return self.err("an address takes one name");
        }
        self.advance();
        let Tok::Addr(a) = self.tok.clone() else {
            return self.err("expected an address");
        };
        self.advance();
        Ok(Some(a))
    }

    /// `a, b : INT := 5;` or `t1 : TON;`.
    fn declaration(&mut self) -> R<()> {
        let mut names = vec![self.new_name()?];
        while self.eat(",") {
            names.push(self.new_name()?);
        }
        let address = self.address(names.len())?;
        self.expect(":")?;
        let Tok::Name(t) = self.tok.clone() else {
            return self.err("expected a type");
        };
        match Fb::of(&t) {
            Some(fb) => self.instances(fb, names, address.is_some())?,
            None => self.variables(&t, names, address)?,
        }
        self.expect(";")
    }

    /// The function block instances `names` of type `fb`, at its type.
    fn instances(&mut self, fb: Fb, names: Vec<(String, usize)>, addressed: bool) -> R<()> {
        let at = self.at;
        self.advance();
        if addressed || self.is(":=") {
            let m = "a function block instance takes no address or initial value";
            return self.err_at(at, m);
        }
        self.inst.extend(names.into_iter().map(|n| (n.0, fb)));
        Ok(())
    }

    /// The variables `names` of type `t`, with the address and initial value.
    fn variables(
        &mut self,
        t: &str,
        names: Vec<(String, usize)>,
        address: Option<String>,
    ) -> R<()> {
        let ty = VarType::try_from(t.to_uppercase()).or_else(|e| self.err(e))?;
        self.advance();
        let init = match self.eat(":=") {
            true => Some(self.init(ty)?),
            false => None,
        };
        for (name, at) in names {
            let v = Var {
                name,
                address: address.clone(),
                ty,
                init,
                desc: None,
            };
            var_ok(&v).or_else(|m| self.err_at(at, format!("variable `{}`: {m}", v.name)))?;
            self.vars.push(v);
        }
        Ok(())
    }

    /// The literal at the current token and its type.
    fn literal(&self) -> Option<(f64, VarType)> {
        match &self.tok {
            Tok::Int(x) => Some((*x, VarType::Int)),
            Tok::Real(x) => Some((*x, VarType::Real)),
            Tok::Time(x) => Some((*x, VarType::Time)),
            _ if self.is("true") => Some((1.0, VarType::Bool)),
            _ if self.is("false") => Some((0.0, VarType::Bool)),
            _ => None,
        }
    }

    /// The initial value of a variable of type `ty`; `var_ok` checks its range.
    fn init(&mut self, ty: VarType) -> R<f64> {
        let at = self.at;
        let neg = self.eat("-");
        let Some((x, from)) = self.literal() else {
            return self.err("expected a literal");
        };
        let fits = assignable(ty, from) || (ty == VarType::Bool && from == VarType::Int);
        let (of, to) = (name_of(from), name_of(ty));
        let bad = match () {
            _ if neg && !numeric(from) => format!("a {of} literal takes no minus sign"),
            _ if !fits => format!("cannot initialize {to} with {of}"),
            _ => {
                self.advance();
                return Ok(if neg { -x } else { x });
            }
        };
        self.err_at(at, bad)
    }

    // ---- statements ----

    /// Whether a statement list ends here: at a closing word, or at a `CASE` label.
    fn list_ends(&self) -> bool {
        let words = [
            "end_program",
            "end_if",
            "elsif",
            "else",
            "end_case",
            "end_for",
            "-",
        ];
        matches!(self.tok, Tok::End | Tok::Bad(_) | Tok::Int(_)) || words.iter().any(|w| self.is(w))
    }

    /// Statements and their unrolled size: each counts 1, an `ELSIF` and a `CASE` branch 1 more, and each `FOR`
    /// iteration 1 plus its body. Over `MAX_SIZE` is refused before anything unrolls.
    fn list(&mut self) -> R<(Vec<Stmt>, usize)> {
        let (mut out, mut size) = (vec![], 0);
        while !self.list_ends() {
            if self.eat(";") {
                continue;
            }
            let at = self.at;
            let (s, n) = self.statement()?;
            size += n;
            if size > MAX_SIZE {
                return self.err_at(at, format!("the unrolled program is over {MAX_SIZE}"));
            }
            out.push(s);
        }
        Ok((out, size))
    }

    fn statement(&mut self) -> R<(Stmt, usize)> {
        if let Some(w) = UNSUPPORTED.iter().find(|w| self.is(w)) {
            return self.err(format!("{} is not supported", w.to_uppercase()));
        }
        type Block<'a> = fn(&mut Parser<'a>) -> R<(Stmt, usize)>;
        let blocks: [(&str, Block<'a>); 3] = [
            ("if", Self::if_stmt),
            ("case", Self::case_stmt),
            ("for", Self::for_stmt),
        ];
        let Some((_, parse)) = blocks.into_iter().find(|b| self.is(b.0)) else {
            return Ok((self.simple()?, 1));
        };
        self.enter()?;
        self.advance();
        let out = parse(self)?;
        self.depth -= 1;
        self.expect(";")?;
        Ok(out)
    }

    /// An assignment or a function block call.
    fn simple(&mut self) -> R<Stmt> {
        let at = self.at;
        let name = self.name()?;
        if self.is("(") {
            return self.call(name, at).map(Stmt::Call);
        }
        if self.is(".") {
            return self.err("a function block member cannot be assigned");
        }
        let ty = self.writable(&name, at)?;
        self.expect(":=")?;
        let from = self.at;
        let e = self.expr()?;
        if !assignable(ty, e.ty) {
            let (e, ty) = (name_of(e.ty), name_of(ty));
            return self.err_at(from, format!("cannot assign {e} to {ty} variable `{name}`"));
        }
        self.expect(";")?;
        Ok(Stmt::Assign(name, e))
    }

    fn var(&self, name: &str) -> Option<&Var> {
        self.vars.iter().find(|v| v.name == name)
    }

    /// The type of `name`, a variable this point may write.
    fn writable(&self, name: &str, at: usize) -> R<VarType> {
        let Some(v) = self.var(name) else {
            return self.err_at(at, format!("`{name}` is not a variable of this program"));
        };
        let bad = match () {
            _ if v.address.as_deref().and_then(place) == Some(Place::In) => {
                "is an input (%I) and cannot be written"
            }
            _ if self.loops.iter().any(|l| l == name) => {
                "is a FOR control variable and cannot be written in its loop"
            }
            _ => return Ok(v.ty),
        };
        self.err_at(at, format!("`{name}` {bad}"))
    }

    fn instance(&self, name: &str) -> Option<Fb> {
        self.inst.iter().find(|i| i.0 == name).map(|i| i.1)
    }

    fn call(&mut self, inst: String, at: usize) -> R<Call> {
        let Some(fb) = self.instance(&inst) else {
            let m = "is not a function block instance; a function goes inside an expression";
            return self.err_at(at, format!("`{inst}` {m} ({FUNCTIONS})"));
        };
        if !self.loops.is_empty() {
            return self.err_at(at, "call a function block outside FOR");
        }
        let args = self.arguments(fb)?;
        let need = &fb.inputs()[..fb.required()];
        if let Some(n) = need.iter().find(|n| !args.iter().any(|a| a.0 == **n)) {
            return self.err_at(at, format!("`{inst}` needs `{}`", n.to_uppercase()));
        }
        self.expect(")")?;
        self.expect(";")?;
        Ok(Call { inst, fb, args })
    }

    /// `(IN := x, ...` up to the `)`.
    fn arguments(&mut self, fb: Fb) -> R<Vec<(&'static str, Expr)>> {
        self.expect("(")?;
        let mut args = vec![];
        while !self.is(")") {
            self.argument(fb, &mut args)?;
            if !self.eat(",") {
                break;
            }
        }
        Ok(args)
    }

    /// `IN := x`.
    fn argument(&mut self, fb: Fb, args: &mut Vec<(&'static str, Expr)>) -> R<()> {
        let param = fb.inputs().iter().find(|p| self.is(p));
        let Some(&param) = param.filter(|p| !args.iter().any(|a| a.0 == **p)) else {
            return self.err(format!(
                "expected a named input of {fb:?}, each once: {}",
                fb.inputs().join(", ").to_uppercase()
            ));
        };
        self.advance();
        self.expect(":=")?;
        let at = self.at;
        let e = self.expr()?;
        self.param_ok(param, &e, at)?;
        args.push((param, e));
        Ok(())
    }

    fn param_ok(&self, param: &str, e: &Expr, at: usize) -> R<()> {
        let (ok, want) = match param {
            "pt" => (preset_time(e), "a T# literal or a TIME variable"),
            "pv" => (preset_count(e), "an integer literal in 0..32767"),
            _ => (e.ty == VarType::Bool, "BOOL"),
        };
        match ok {
            true => Ok(()),
            false => self.err_at(at, format!("`{}` takes {want}", param.to_uppercase())),
        }
    }

    fn typed_expr(&mut self, want: VarType, what: &str) -> R<Expr> {
        let at = self.at;
        let e = self.expr()?;
        match e.ty == want {
            true => Ok(e),
            false => self.err_at(at, format!("{what} must be {}", name_of(want))),
        }
    }

    fn if_stmt(&mut self) -> R<(Stmt, usize)> {
        let (mut arms, mut size) = (vec![], 0);
        loop {
            let c = self.typed_expr(VarType::Bool, "a condition")?;
            self.expect("then")?;
            let (body, n) = self.list()?;
            size += n + 1;
            arms.push((c, body));
            if !self.eat("elsif") {
                break;
            }
        }
        let (other, n) = self.otherwise()?;
        self.expect("end_if")?;
        Ok((Stmt::If(arms, other), size + n))
    }

    /// The `ELSE` statements, if any.
    fn otherwise(&mut self) -> R<(Vec<Stmt>, usize)> {
        match self.eat("else") {
            true => self.list(),
            false => Ok((vec![], 0)),
        }
    }

    fn integer(&mut self) -> R<f64> {
        let neg = self.eat("-");
        let Tok::Int(x) = self.tok else {
            return self.err("expected an integer");
        };
        self.advance();
        Ok(if neg { -x } else { x })
    }

    /// `1, 5..9`.
    fn labels(&mut self) -> R<Vec<(f64, f64)>> {
        let (mut out, mut terms) = (vec![], 0);
        loop {
            let at = self.at;
            let a = self.integer()?;
            let range = self.eat("..");
            let b = if range { self.integer()? } else { a };
            terms += 1 + usize::from(range);
            if terms > MAX_TERMS {
                return self.err_at(at, format!("a label list is over {MAX_TERMS} values"));
            }
            out.push((a, b));
            if !self.eat(",") {
                return Ok(out);
            }
        }
    }

    fn case_stmt(&mut self) -> R<(Stmt, usize)> {
        let sel = self.typed_expr(VarType::Int, "a CASE selector")?;
        self.expect("of")?;
        let (arms, size) = self.arms()?;
        let (other, n) = self.otherwise()?;
        self.expect("end_case")?;
        Ok((Stmt::Case(sel, arms, other), 1 + size + n))
    }

    /// The labelled branches of a `CASE` and their size.
    fn arms(&mut self) -> R<(Vec<Arm>, usize)> {
        let (mut arms, mut size) = (vec![], 0);
        while !self.is("else") && !self.is("end_case") {
            let labels = self.labels()?;
            self.expect(":")?;
            let (body, n) = self.list()?;
            size += n + 1;
            arms.push((labels, body));
        }
        Ok((arms, size))
    }

    fn bound(&mut self) -> R<i64> {
        let at = self.at;
        let x = self.integer()?;
        match (-32768.0..=32767.0).contains(&x) {
            true => Ok(x as i64),
            false => self.err_at(at, "FOR takes integer literals in -32768..32767"),
        }
    }

    fn control(&mut self) -> R<String> {
        let at = self.at;
        let name = self.name()?;
        self.writable(&name, at)?;
        let internal = |v: &Var| {
            v.ty == VarType::Int && v.address.as_deref().and_then(place) != Some(Place::Out)
        };
        match self.var(&name).is_some_and(internal) {
            true => Ok(name),
            false => self.err_at(at, "the FOR control variable must be an internal INT"),
        }
    }

    /// `BY step`, 1 when it is left out.
    fn step_by(&mut self) -> R<i64> {
        let at = self.at;
        match if self.eat("by") { self.bound()? } else { 1 } {
            0 => self.err_at(at, "BY cannot be 0"),
            by => Ok(by),
        }
    }

    /// `FROM TO end BY step`: the start, the step and how many times the body runs.
    fn range(&mut self) -> R<(i64, i64, i64)> {
        self.expect(":=")?;
        let from = self.bound()?;
        self.expect("to")?;
        let to = self.bound()?;
        let by = self.step_by()?;
        let trip = match (to - from) * by < 0 {
            true => 0,
            false => (to - from) / by + 1,
        };
        Ok((from, by, trip))
    }

    fn for_stmt(&mut self) -> R<(Stmt, usize)> {
        let var = self.control()?;
        let (from, by, trip) = self.range()?;
        self.expect("do")?;
        self.loops.push(var.clone());
        let (body, n) = self.list()?;
        self.loops.pop();
        self.expect("end_for")?;
        let size = (trip as usize).saturating_mul(n + 1).saturating_add(1);
        let f = For {
            var,
            from,
            by,
            trip,
            body,
        };
        Ok((Stmt::For(f), size))
    }

    // ---- expressions ----

    fn expr(&mut self) -> R<Expr> {
        (self.operands, self.operators) = (0, 0);
        let mut code = vec![];
        let ty = self.binary(&mut code, 0)?;
        Ok(Expr { code, ty })
    }

    /// Counts one operator or function call of the expression.
    fn operator(&mut self) -> R<()> {
        self.operators += 1;
        let what = "an expression is over";
        self.at_most(self.operators, MAX_TERMS, what, "operators")
    }

    fn binary(&mut self, code: &mut Vec<Ins>, level: usize) -> R<VarType> {
        let Some(ops) = LEVELS.get(level) else {
            return self.unary(code);
        };
        let mut a = self.binary(code, level + 1)?;
        while let Some(&op) = ops.iter().find(|o| self.is(o)) {
            let at = self.at;
            self.operator()?;
            self.advance();
            let b = self.binary(code, level + 1)?;
            let Some((ins, ty)) = typed(op, a, b) else {
                let (op, a, b) = (op.to_uppercase(), name_of(a), name_of(b));
                return self.err_at(at, format!("`{op}` cannot take {a} and {b}"));
            };
            code.push(ins);
            a = ty;
        }
        Ok(a)
    }

    fn unary(&mut self, code: &mut Vec<Ins>) -> R<VarType> {
        let not = self.is("not");
        if !not && !self.is("-") {
            return self.primary(code);
        }
        let at = self.at;
        self.operator()?;
        self.enter()?;
        self.advance();
        let t = self.unary(code)?;
        self.depth -= 1;
        let (op, ins, ok) = match not {
            true => ("NOT", Ins::Not, t == VarType::Bool),
            false => ("-", Ins::Neg, numeric(t)),
        };
        if !ok {
            return self.err_at(at, format!("`{op}` cannot take {}", name_of(t)));
        }
        code.push(ins);
        Ok(t)
    }

    /// `( ... )`.
    fn group(&mut self, code: &mut Vec<Ins>) -> R<VarType> {
        self.enter()?;
        self.advance();
        let t = self.binary(code, 0)?;
        self.depth -= 1;
        self.expect(")")?;
        Ok(t)
    }

    fn primary(&mut self, code: &mut Vec<Ins>) -> R<VarType> {
        if self.is("(") {
            return self.group(code);
        }
        if matches!(self.tok, Tok::Name(_)) && self.followed_by("(") {
            return self.function(code);
        }
        self.operands += 1;
        if self.operands > MAX_TERMS {
            return self.err(format!("an expression is over {MAX_TERMS} operands"));
        }
        if let Some((x, ty)) = self.literal() {
            self.advance();
            code.push(Ins::Lit(x));
            return Ok(ty);
        }
        match self.tok {
            Tok::Name(_) => self.read(code),
            _ => self.err("expected a value"),
        }
    }

    /// Whether the text after the current token starts with `s`.
    fn followed_by(&self, s: &str) -> bool {
        skip(self.src, self.end).is_ok_and(|i| self.src[i..].starts_with(s))
    }

    /// `F(a, b)`. A variable may share the name of a function: only the `(` makes a call.
    fn function(&mut self, code: &mut Vec<Ins>) -> R<VarType> {
        let at = self.at;
        let name = self.name()?;
        let Some(f) = Func::of(&name) else {
            let m = self.no_function(&name);
            return self.err_at(at, format!("`{name}`: {m}"));
        };
        let name = name.to_uppercase();
        self.operator()?;
        self.enter()?;
        self.advance();
        let args = self.values()?;
        self.depth -= 1;
        self.expect(")")?;
        if let Err(want) = f.takes(args.len()) {
            return self.err_at(at, format!("`{name}` takes {want}"));
        }
        let args = self.ordered(f, &name, args)?;
        let ty = self.result(f, &name, &args)?;
        let n = args.len();
        code.extend(args.into_iter().flat_map(|a| a.code));
        code.push(Ins::Call(f, n));
        Ok(ty)
    }

    /// Why `name(` in an expression is not a call.
    fn no_function(&self, name: &str) -> String {
        let Some(fb) = self.instance(name) else {
            return format!("this function is not supported ({FUNCTIONS})");
        };
        let out = fb.outputs()[0].0;
        format!("a function block call is a statement; read `{name}.{out}`")
    }

    /// The arguments up to the `)`.
    fn values(&mut self) -> R<Vec<Arg>> {
        let mut args = vec![];
        while !self.is(")") {
            args.push(self.value()?);
            if !self.eat(",") {
                break;
            }
        }
        Ok(args)
    }

    /// `x` or `NAME := x`.
    fn value(&mut self) -> R<Arg> {
        let at = self.at;
        let name = match &self.tok {
            Tok::Name(n) if self.followed_by(":=") => Some(n.clone()),
            _ => None,
        };
        if name.is_some() {
            self.advance();
            self.advance();
        }
        let mut code = vec![];
        let ty = self.binary(&mut code, 0)?;
        Ok(Arg { name, code, ty, at })
    }

    /// The arguments in input order: all by position, or all named, each once.
    fn ordered(&self, f: Func, name: &str, mut args: Vec<Arg>) -> R<Vec<Arg>> {
        if args.iter().all(|a| a.name.is_none()) {
            return Ok(args);
        }
        let names = f.names(args.len());
        for (i, want) in names.iter().enumerate() {
            let is = |a: &Arg| a.name.as_deref() == Some(want);
            let Some(k) = args[i..].iter().position(is) else {
                let m = "takes its inputs by position or all named";
                let list = names.join(", ").to_uppercase();
                let at = misnamed(&args, &names).unwrap_or(self.at);
                return self.err_at(at, format!("`{name}` {m}: {list}"));
            };
            args.swap(i, i + k);
        }
        Ok(args)
    }

    /// The type of `f` over `args`.
    fn result(&self, f: Func, name: &str, args: &[Arg]) -> R<VarType> {
        let skip = usize::from(f == Func::Sel);
        if let Some(g) = args[..skip].iter().find(|a| a.ty != VarType::Bool) {
            return self.err_at(g.at, format!("`{name}` takes BOOL as G"));
        }
        let mut ty = args[skip].ty;
        for (i, a) in args.iter().enumerate().skip(skip) {
            let Some(joined) = f.join(ty, a.ty) else {
                let after = match i > skip {
                    true => format!(" after {}", name_of(ty)),
                    false => String::new(),
                };
                let got = name_of(a.ty);
                return self.err_at(a.at, format!("`{name}` cannot take {got}{after}"));
            };
            ty = joined;
        }
        Ok(ty)
    }

    /// A variable or `instance.member`.
    fn read(&mut self, code: &mut Vec<Ins>) -> R<VarType> {
        let at = self.at;
        let mut name = self.name()?;
        let ty = match (self.instance(&name), self.var(&name)) {
            (Some(fb), _) => {
                self.expect(".")?;
                let m = fb.outputs().iter().find(|m| self.is(&m.0.to_lowercase()));
                let Some(&(m, ty)) = m else {
                    return self.err(format!("`{name}` has no such output"));
                };
                self.advance();
                name = format!("{name}.{}", m.to_lowercase());
                ty
            }
            (None, Some(v)) => v.ty,
            (None, None) => {
                return self.err_at(at, format!("`{name}` is not a variable of this program"))
            }
        };
        code.push(Ins::Read(name));
        Ok(ty)
    }

    /// A `CONFIGURATION` after the program is skipped; nothing else may follow.
    fn configuration(&mut self) -> R<()> {
        if self.eat("configuration") {
            while self.tok != Tok::End && !self.is("end_configuration") {
                self.advance();
            }
            self.expect("end_configuration")?;
        }
        match self.tok {
            Tok::End => Ok(()),
            _ => self.err("expected the end of the text (one PROGRAM per text)"),
        }
    }
}

fn parse(src: &str) -> R<Unit> {
    let mut p = Parser::new(src)?;
    p.header()?;
    let (body, _) = p.list()?;
    p.expect("end_program")?;
    p.configuration()?;
    Ok(Unit { inst: p.inst, body })
}

/// The variables the `VAR` blocks declare; an error in the statements does not matter here.
pub(super) fn declared(src: &str) -> R<Vec<Var>> {
    let mut p = Parser::new(src)?;
    p.header()?;
    Ok(p.vars)
}

/// The syntax, type and bound errors of `src`, as `line L, column C: message`.
pub(super) fn check(src: &str) -> R<()> {
    parse(src).map(|_| ())
}

/// `instance` and each output name (`Q`, `ET`, `CV`, `Q1`) of every declared function block.
pub(super) fn members(src: &str) -> Vec<(String, &'static str)> {
    let inst = parse(src).map(|u| u.inst).unwrap_or_default();
    (inst.iter())
        .flat_map(|(i, fb)| fb.outputs().iter().map(move |m| (i.clone(), m.0)))
        .collect()
}

// ---- lowering -----------------------------------------------------------------------------------------------------

/// A new output holding `e`, so later text names it instead of copying `e`.
fn temp(s: &mut Scan, e: String) -> String {
    s.emit("st", e)
}

/// `a / b` or `a % b`, 0 when `b` is 0. Both operands and the result get symbols, so no operand text is copied.
/// Returns the result and the divisor.
fn divide(s: &mut Scan, a: String, op: &str, b: String) -> (String, String) {
    let (n, d) = (temp(s, a), temp(s, b));
    let q = temp(s, format!("({d} != 0 ? {n} {op} {d} : 0)"));
    (q, d)
}

/// The expression text of `e` now; the divisor of every `/` goes into `zero`.
fn value(s: &mut Scan, e: &Expr, zero: &mut Vec<String>) -> String {
    let mut stack: Vec<String> = vec![];
    for ins in &e.code {
        let v = match ins {
            Ins::Lit(x) => format!("({x:?})"),
            Ins::Read(n) => s.cur[n].clone(),
            Ins::Call(f, n) => {
                let args = stack.split_off(stack.len() - n);
                apply(s, *f, args)
            }
            Ins::Not | Ins::Neg => {
                let a = stack.pop().unwrap_or_default();
                match ins {
                    Ins::Not => format!("({a} == 0)"),
                    _ => format!("(-{a})"),
                }
            }
            _ => {
                let b = stack.pop().unwrap_or_default();
                let a = stack.pop().unwrap_or_default();
                binary(s, ins, (a, b), zero)
            }
        };
        stack.push(v);
    }
    stack.pop().unwrap_or_default()
}

/// `a` if it beats `b` under `op` (`<` or `>`), else `b`; NaN when either is NaN, so the assignment holds (`f64::min`
/// would drop it). Both get symbols, so no operand text is copied.
fn pick(s: &mut Scan, op: &str, a: String, b: String) -> String {
    let (a, b) = (temp(s, a), temp(s, b));
    format!("({a} {op} {b} ? {a} : ({b} {op}= {a} ? {b} : {a} + {b}))")
}

/// The expression text of the function `f` over `args`.
fn apply(s: &mut Scan, f: Func, args: Vec<String>) -> String {
    let mut args = args.into_iter();
    let mut next = || args.next().unwrap_or_default();
    match f {
        Func::Abs => format!("abs({})", next()),
        Func::Sel => {
            let (g, in0, in1) = (next(), next(), next());
            format!("({g} != 0 ? {in1} : {in0})")
        }
        Func::Limit => {
            // MIN(MAX(IN, MN), MX), so MX wins when MN is above it
            let (mn, x, mx) = (next(), next(), next());
            let low = pick(s, ">", x, mn);
            pick(s, "<", low, mx)
        }
        Func::Min => args.reduce(|a, b| pick(s, "<", a, b)).unwrap_or_default(),
        Func::Max => args.reduce(|a, b| pick(s, ">", a, b)).unwrap_or_default(),
    }
}

fn binary(s: &mut Scan, ins: &Ins, (a, b): (String, String), zero: &mut Vec<String>) -> String {
    match ins {
        Ins::Div(int) => {
            let (q, d) = divide(s, a, "/", b);
            zero.push(d);
            match int {
                true => format!("(sign({q}) * floor(abs({q})))"),
                false => q,
            }
        }
        Ins::Mod => divide(s, a, "%", b).0,
        Ins::Bin(op) => format!("({a} {op} {b})"),
        Ins::Lit(_) | Ins::Read(_) | Ins::Not | Ins::Neg | Ins::Call(..) => {
            unreachable!("binary: {ins:?}")
        }
    }
}

fn symbol(s: &mut Scan, e: &Expr) -> String {
    let v = value(s, e, &mut vec![]);
    temp(s, v)
}

fn statements(s: &mut Scan, list: &[Stmt], p: &str) -> R<()> {
    for x in list {
        statement(s, x, p)?;
        if s.writes > MAX_SIGNALS {
            return Err(format!(
                "the compiled program makes over {MAX_SIGNALS} signals"
            ));
        }
    }
    Ok(())
}

/// One statement while the guard `p` is true.
fn statement(s: &mut Scan, x: &Stmt, p: &str) -> R<()> {
    match x {
        Stmt::Assign(to, e) => assign(s, to, e, p),
        Stmt::Call(c) => {
            guarded(s, c, p);
            Ok(())
        }
        Stmt::If(arms, other) => branches(s, arms, other, p),
        Stmt::Case(sel, arms, other) => case(s, sel, arms, other, p),
        Stmt::For(f) => unroll(s, f, p),
    }
}

fn assign(s: &mut Scan, to: &str, e: &Expr, p: &str) -> R<()> {
    let mut zero = vec![];
    let v = value(s, e, &mut zero);
    let guard: Vec<String> = zero.iter().map(|d| format!("{d} != 0")).collect();
    let guard = (!guard.is_empty()).then(|| guard.join(" && "));
    s.assign(to, p, guard, |_| Ok(v)).map(|_| ())
}

fn branches(s: &mut Scan, arms: &[(Expr, Vec<Stmt>)], other: &[Stmt], p: &str) -> R<()> {
    // whether no branch has been taken so far
    let mut none = p.to_string();
    for (c, body) in arms {
        let c = symbol(s, c);
        let take = temp(s, format!("({none} && {c} != 0)"));
        statements(s, body, &take)?;
        none = temp(s, format!("({none} && {c} == 0)"));
    }
    statements(s, other, &none)
}

fn case(s: &mut Scan, sel: &Expr, arms: &[Arm], other: &[Stmt], p: &str) -> R<()> {
    let sel = symbol(s, sel);
    let mut none = p.to_string();
    for (labels, body) in arms {
        let test = |&(a, b): &(f64, f64)| match a == b {
            true => format!("{sel} == ({a:?})"),
            false => format!("({sel} >= ({a:?}) && {sel} <= ({b:?}))"),
        };
        let any: Vec<String> = labels.iter().map(test).collect();
        let take = temp(s, format!("({none} && ({}))", any.join(" || ")));
        statements(s, body, &take)?;
        none = temp(s, format!("({none} && {take} == 0)"));
    }
    statements(s, other, &none)
}

fn unroll(s: &mut Scan, f: &For, p: &str) -> R<()> {
    for k in 0..=f.trip {
        let i = format!("({:?})", (f.from + k * f.by) as f64);
        s.assign(&f.var, p, None, |_| Ok(i))?;
        if k < f.trip {
            statements(s, &f.body, p)?;
        }
    }
    Ok(())
}

/// The value of the `BOOL` input `name` as a symbol; `0` when it is not given.
fn input(s: &mut Scan, c: &Call, name: &str) -> String {
    c.arg(name).map_or("0".into(), |e| symbol(s, e))
}

/// The `T#` or integer literal, or the variable, that `param_ok` let through.
fn operand(c: &Call, name: &str) -> Operand {
    match c.arg(name).map(|e| &e.code[0]) {
        Some(Ins::Read(n)) => Operand::Var(n.clone()),
        Some(Ins::Lit(x)) => Operand::Num(*x),
        _ => unreachable!("operand {name}: checked"),
    }
}

/// One function block call while the guard `p` is true; on a scan that skips it every member holds.
fn guarded(s: &mut Scan, c: &Call, p: &str) {
    let old: Vec<(String, String)> = (c.fb.states().iter())
        .map(|k| format!("{}.{k}", c.inst))
        .map(|key| (key.clone(), s.cur[&key].clone()))
        .collect();
    call(s, c, p);
    if p == "1" {
        return;
    }
    for (key, held) in old {
        let e = format!("({p} ? {} : {held})", s.cur[&key]);
        let sym = s.emit(&key, e);
        s.cur.insert(key, sym);
    }
}

/// The time of a running timer goes on once per scan, before the statements and however many calls the scan makes, so
/// the gap between two calls counts. matiec does the same: its timers read a clock.
fn tick(s: &mut Scan, inst: &str, fb: Fb) {
    let (acc, q) = (format!("{inst}.acc"), format!("{inst}.q"));
    let running = match fb {
        Fb::Ton => format!("{} > 0", s.cur[&acc]),
        Fb::Tof => format!("{} > 0 && {} != 0", s.cur[&acc], s.cur[&q]),
        Fb::Tp => format!("{} != 0", s.cur[&q]),
        _ => return,
    };
    let sym = s.emit(&acc, format!("{} + ({running})", s.cur[&acc]));
    s.cur.insert(acc, sym);
}

/// One function block call, solved on every scan. `p` is its guard.
fn call(s: &mut Scan, c: &Call, p: &str) {
    match c.fb {
        Fb::Ton => timer(s, c, TimerKind::Ton),
        Fb::Tof => timer(s, c, TimerKind::Tof),
        Fb::Tp => timer(s, c, TimerKind::Tp),
        Fb::Ctu => counter(s, c, CounterKind::Ctu, ("cu", "r")),
        Fb::Ctd => counter(s, c, CounterKind::Ctd, ("cd", "ld")),
        Fb::Rtrig | Fb::Ftrig => trigger(s, c, p),
        Fb::Sr | Fb::Rs => bistable(s, c),
    }
}

/// A timer that is done stays done and keeps its ET until IN changes, also when this call gives another PT, as in matiec.
fn timer(s: &mut Scan, c: &Call, kind: TimerKind) {
    let t = Timer {
        timer: kind,
        instance: c.inst.clone(),
        preset_ms: operand(c, "pt"),
    };
    let power = input(s, c, "in");
    let (q, et) = (format!("{}.q", c.inst), format!("{}.et", c.inst));
    let (was, held) = (s.cur[&q].clone(), s.cur[&et].clone());
    let done = match kind {
        TimerKind::Ton => format!("({power} != 0 && {was} != 0)"),
        TimerKind::Tof => format!("({power} == 0 && {was} == 0)"),
        TimerKind::Tp => {
            let last = &s.cur[&format!("{}.in", c.inst)];
            format!("({power} != 0 && {was} == 0 && {last} != 0)")
        }
    };
    let done = temp(s, done);
    s.timer(&t, &power);
    if kind == TimerKind::Ton {
        let on = s.emit(&q, format!("({done} != 0 || {} != 0)", s.cur[&q]));
        s.cur.insert(q, on);
    }
    let kept = s.emit(&et, format!("({done} != 0 ? {held} : {})", s.cur[&et]));
    s.cur.insert(et, kept);
}

fn counter(s: &mut Scan, c: &Call, kind: CounterKind, (count, reset): (&str, &str)) {
    let Operand::Num(pv) = operand(c, "pv") else {
        unreachable!("PV: checked");
    };
    let (power, flag) = (input(s, c, count), input(s, c, reset));
    s.count(kind, &c.inst, pv, flag, &power);
}

/// R_TRIG and F_TRIG compare CLK with its value at the previous scan (0 at start), as ladder `P` and `N` contacts do.
/// The `EdgeMem`, one per instance, lets an online edit start a new instance from the CLK of its last call, so it does not
/// pulse.
fn trigger(s: &mut Scan, c: &Call, p: &str) {
    let i = &c.inst;
    let clk = input(s, c, "clk");
    let held = s.cur[&format!("{i}.clk")].clone();
    let key = format!("{}.st.{:?}.{i}", s.id, c.fb);
    match s.doc.edges.iter().position(|e| e.key == key) {
        Some(at) => {
            let e = format!("({p} ? {clk} : {})", s.doc.edges[at].var);
            s.doc.edges[at].var = temp(s, e);
        }
        None => s.doc.edges.push(EdgeMem {
            held: held.clone(),
            var: clk.clone(),
            key,
        }),
    }
    let fired = match c.fb {
        Fb::Rtrig => format!("({clk} != 0 && {held} == 0)"),
        _ => format!("({clk} == 0 && {held} != 0)"),
    };
    let q = temp(s, fired);
    s.cur.insert(format!("{i}.clk"), clk);
    s.cur.insert(format!("{i}.q"), q);
}

/// SR is set dominant, RS reset dominant.
fn bistable(s: &mut Scan, c: &Call) {
    let key = format!("{}.q1", c.inst);
    let held = s.cur[&key].clone();
    let q = match c.fb {
        Fb::Sr => {
            let (set, reset) = (input(s, c, "s1"), input(s, c, "r"));
            format!("({set} != 0 || ({reset} == 0 && {held} != 0))")
        }
        _ => {
            let (set, reset) = (input(s, c, "s"), input(s, c, "r1"));
            format!("({reset} == 0 && ({set} != 0 || {held} != 0))")
        }
    };
    let q = temp(s, q);
    s.cur.insert(key, q);
}

/// One scan of the program `src` on `s`; every declared instance exists, called or not.
pub(super) fn lower(s: &mut Scan, src: &str, at: &str) -> R<()> {
    let unit = parse(src).map_err(|e| format!("{at}: {e}"))?;
    for (i, fb) in &unit.inst {
        s.register(i, fb.states(), &format!("{fb:?}"));
        tick(s, i, *fb);
    }
    statements(s, &unit.body, "1")
}

#[cfg(test)]
mod tests {
    use crate::model::diagram::{lower as lower_diagram, parse};
    use crate::model::Src;

    /// The length of all expression text that `n := <e>;` lowers to.
    fn lowered(e: &str) -> usize {
        let src = format!("PROGRAM p VAR n : INT; END_VAR n := {e}; END_PROGRAM");
        let yaml = format!(
            "version: 2\ndt: 0.1\nprograms:\n  p:\n    st: '{src}'\nblocks:\n  - {{id: c, type: plc, params: {{program: p}}}}\n"
        );
        let doc = lower_diagram(&parse(&yaml).unwrap(), false).unwrap();
        (doc.outputs.0.iter())
            .map(|o| match &o.1.expr {
                Some(Src::S(e)) => e.len(),
                _ => 0,
            })
            .sum()
    }

    #[test]
    fn divide_and_mod_copy_no_operand() {
        let chain = |ops: usize| lowered(&format!("n{}", " / n".repeat(ops)));
        let nested =
            |deep: usize| lowered(&(0..deep).fold("n".to_string(), |e, _| format!("({e} MOD n)")));
        // twice the operators is at most a bit over twice the text (symbol numbers get longer)
        assert!(chain(128) > 64 * 40 && chain(128) < 3 * chain(64));
        assert!(nested(32) < 3 * nested(16));
    }

    #[test]
    fn nested_functions_copy_no_argument() {
        for f in [
            "MAX(@, n)",
            "MIN(n, @)",
            "LIMIT(@, @, n)",
            "ABS(@)",
            "SEL(TRUE, n, @)",
        ] {
            // `@` is the call one level down, filled in once per level
            let inner = f.matches('@').count();
            let nested = |deep: usize| {
                let e = (0..deep).fold("n".to_string(), |e, _| {
                    f.replacen('@', &e, 1).replace('@', "n")
                });
                lowered(&e)
            };
            assert!(inner > 0 && nested(32) < 3 * nested(16), "{f}");
        }
        let chain = |n: usize| lowered(&format!("MAX(n{})", ", n".repeat(n)));
        assert!(chain(200) < 3 * chain(100));
    }
}
