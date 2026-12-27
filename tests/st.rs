//! Structured Text programs in the `plc` block (docs/ladder.md, "Structured Text").
use ferrofire::model::diagram::ladder::{solo_model, Program};
use ferrofire::model::diagram::{parse, to_yaml};
use ferrofire::model::{Model, Value};
use ferrofire::studio::workspace::{Op, Workspace};

/// Variables most tests share; the statements start on line 15.
const DECLS: &str = "VAR
  a AT %IX0.0 : BOOL;
  b AT %IX0.1 : BOOL;
  w AT %IW0 : INT;
  q AT %QX0.0 : BOOL;
  x : BOOL;
  n : INT;
  m : INT := 5;
  k : INT;
  r : REAL;
  d : TIME := T#3s;";

fn text(decls: &str, body: &str) -> String {
    format!("PROGRAM p\n{decls}\nEND_VAR\n{body}\nEND_PROGRAM\n")
}

/// `DECLS` plus `more` declarations, then `body`.
fn st(more: &str, body: &str) -> String {
    text(&format!("{DECLS}\n{more}"), body)
}

fn load(src: &str) -> Model {
    let p = Program::from_st(src.into());
    solo_model(&p, 0.01).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn err(src: &str) -> String {
    let p = Program::from_st(src.into());
    let refused = solo_model(&p, 0.01).err();
    refused.unwrap_or_else(|| panic!("should be refused: {src:.400}"))
}

fn step(model: &mut Model) {
    let dt = model.dt;
    model.step(dt);
}

fn set(model: &mut Model, tag: &str, v: bool) {
    assert!(model
        .apply_writes(&[(tag.into(), Value::Binary(v))])
        .is_empty());
}

/// The held value of the variable `name`.
fn var(model: &Model, name: &str) -> f64 {
    let s = format!("plc.v.{name}");
    model.peek(&s).unwrap_or_else(|| panic!("no {s}"))
}

/// The held member `name` (`t1.q`) of a function block.
fn member(model: &Model, name: &str) -> f64 {
    let s = format!("plc.t.{name}");
    model.peek(&s).unwrap_or_else(|| panic!("no {s}"))
}

/// The values of `names` after one scan of `body`.
fn scan(body: &str, names: &[&str]) -> Vec<f64> {
    let mut model = load(&st("", body));
    step(&mut model);
    names.iter().map(|n| var(&model, n)).collect()
}

const TANK: &str = "PROGRAM tank
VAR
  start AT %IX0.0 : BOOL;
  stop AT %IX0.1 : BOOL;
  high AT %IX0.2 : BOOL;
  motor AT %QX0.0 : BOOL;
  alarm AT %QX0.1 : BOOL;
  t1 : TON;
END_VAR
(* seal-in *)
motor := (start OR motor) AND NOT stop; // then the alarm
t1(IN := high, PT := T#3000ms);
alarm := t1.Q;
END_PROGRAM
";

#[test]
fn tank_start_stop_traces_like_the_ladder() {
    let yaml = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    let mut d = parse(&yaml).unwrap();
    d.programs
        .insert("start_stop".into(), Program::from_st(TANK.into()));
    let text = to_yaml(&d);
    assert_eq!(parse(&text).unwrap(), d, "multi-line st round trips");
    let mut ladder = Model::load(&yaml).unwrap();
    let mut other = Model::load(&text).unwrap();
    for k in 0..400 {
        for model in [&mut ladder, &mut other] {
            match k {
                5 => set(model, "start", true),
                6 => set(model, "start", false),
                300 => set(model, "stop", true),
                _ => {}
            }
            step(model);
        }
        for tag in ["motor", "alarm", "tank.level"] {
            assert_eq!(ladder.get(tag), other.get(tag), "{tag} step {k}");
        }
    }
    assert_eq!(other.get("alarm"), Some(Value::Binary(true)));
}

#[test]
fn ladder_programs_serialize_as_before() {
    let yaml = std::fs::read_to_string("data/models/tank-start-stop.yaml").unwrap();
    let out = to_yaml(&parse(&yaml).unwrap());
    assert!(!out.contains(" st:"), "{out}");
    let json =
        serde_json::to_string(&parse(&yaml).unwrap().programs["start_stop"].clone()).unwrap();
    assert!(json.starts_with(r#"{"vars":[{"name":"start""#) && !json.contains(r#""st":"#));
}

#[test]
fn program_data_takes_st_or_vars_and_rungs() {
    let read = |j: &str| serde_json::from_str::<Program>(j);
    let e = |j: &str| read(j).unwrap_err().to_string();
    assert!(e(r#"{"rungs":[]}"#).contains("missing field `vars`"));
    assert!(e(r#"{"vars":[]}"#).contains("missing field `rungs`"));
    assert!(e(r#"{"vars":null,"rungs":[]}"#).contains("list of variables"));
    assert!(e(r#"{"vars":[{"name":"a"}],"rungs":[]}"#).contains("variable 0:"));
    assert!(e(r#"{"st":"","rungs":[[{"coil":"q"}]]}"#).contains("takes no rungs"));
    // given `vars` are replaced by what the text declares
    let j =
        serde_json::json!({"st": st("", ""), "rungs": [], "vars": [{"name": "zz", "type": "INT"}]});
    let p: Program = serde_json::from_value(j).unwrap();
    assert_eq!(p.vars.len(), 10);
    assert_eq!(p, Program::from_st(st("", "")));
    // an error in the statements keeps the variables; one in the declarations does not
    assert_eq!(Program::from_st(st("", "x := 1 + ;")).vars.len(), 10);
    assert!(Program::from_st(st("  z : STRING;", "")).vars.is_empty());
}

#[test]
fn branches_and_loops() {
    let pick = |w: i32| {
        format!(
            "n := {w};
IF n > 10 THEN m := 1; k := 1; ELSIF n > 5 THEN m := 2; ELSE m := 3; END_IF;
CASE n OF
  0: r := 10;
  1, 5..7: r := 20; x := TRUE;
  -3: r := 30;
ELSE r := 40;
END_CASE;"
        )
    };
    for (w, want) in [
        (11, [1.0, 1.0, 40.0, 0.0]),
        (7, [2.0, 0.0, 20.0, 1.0]),
        (8, [2.0, 0.0, 40.0, 0.0]),
        (5, [3.0, 0.0, 20.0, 1.0]),
        (4, [3.0, 0.0, 40.0, 0.0]),
        (1, [3.0, 0.0, 20.0, 1.0]),
        (0, [3.0, 0.0, 10.0, 0.0]),
        (-3, [3.0, 0.0, 30.0, 0.0]),
    ] {
        assert_eq!(scan(&pick(w), &["m", "k", "r", "x"]), want, "{w}");
    }
    // a taken branch hides a later condition it has just made true
    let body = "IF n = 0 THEN n := 1; ELSIF n = 1 THEN n := 2; ELSE n := 3; END_IF;";
    assert_eq!(scan(body, &["n"]), [1.0]);
    // the first of two matching CASE branches wins
    let body = "CASE n OF 0: m := 1; 0: m := 2; END_CASE;";
    assert_eq!(scan(body, &["m"]), [1.0]);
    let body = "FOR k := 1 TO 4 DO n := n * 10 + k; END_FOR;
FOR m := 10 TO 1 BY -3 DO r := r + m; END_FOR;";
    assert_eq!(scan(body, &["n", "k", "r", "m"]), [1234.0, 5.0, 22.0, -2.0]);
    // no iteration, and the value past the end wraps
    let body = "FOR k := 5 TO 4 DO n := 1; END_FOR;
FOR m := 32766 TO 32767 DO END_FOR;";
    assert_eq!(scan(body, &["n", "k", "m"]), [0.0, 5.0, -32768.0]);
    // a loop inside a branch not taken writes nothing
    let body = "IF x THEN FOR k := 1 TO 3 DO n := n + 1; END_FOR; END_IF;";
    assert_eq!(scan(body, &["n", "k"]), [0.0, 0.0]);
}

#[test]
fn integer_arithmetic_and_divide_by_zero() {
    let names = ["n", "k"];
    assert_eq!(scan("n := 7 / 2 * 2; k := -7 / 2;", &names), [6.0, -3.0]);
    assert_eq!(
        scan("n := 32767 + 1; k := 200 * 200;", &names),
        [-32768.0, -25536.0]
    );
    assert_eq!(scan("r := 7 / 2; n := 7 MOD -2;", &["r", "n"]), [3.0, 1.0]);
    assert_eq!(scan("r := 7.0 / 2;", &["r"]), [3.5]);
    // `/` by zero holds the whole assignment; `MOD` by zero is 0 and does not
    assert_eq!(scan("m := 1 + 4 / n;", &["m"]), [5.0]);
    assert_eq!(scan("m := 1 / 1 + 4 / n + 1 / 1;", &["m"]), [5.0]);
    assert_eq!(scan("m := 1 + 4 MOD n;", &["m"]), [1.0]);
    // in a condition the quotient is just 0
    assert_eq!(scan("IF 4 / n = 0 THEN m := 9; END_IF;", &["m"]), [9.0]);
}

#[test]
fn standard_functions() {
    // an argument is a whole expression, from the lowest operator (OR) up
    assert_eq!(scan("m := SEL(FALSE OR TRUE, 1, 2);", &["m"]), [2.0]);
    let body =
        "n := ABS(-7); m := MIN(9, 4, 6); k := MAX(9, 4, 12, 6); r := ABS(-2.5) + min(1, 2);";
    assert_eq!(scan(body, &["n", "m", "k", "r"]), [7.0, 4.0, 12.0, 3.5]);
    let body = "n := LIMIT(0, -5, 10); m := Limit(0, 15, 10); k := LIMIT(0, 5, 10); r := LIMIT(0, 2.5, 10);";
    assert_eq!(scan(body, &["n", "m", "k", "r"]), [0.0, 10.0, 5.0, 2.5]);
    // MIN(MAX(IN, MN), MX): with MN above MX the result is MX
    let body = "n := LIMIT(10, 5, 0); m := LIMIT(10, 20, 0);";
    assert_eq!(scan(body, &["n", "m"]), [0.0, 0.0]);
    let body = "n := SEL(FALSE, 1, 2); m := SEL(TRUE, 1, 2); x := SEL(x, TRUE, FALSE); r := SEL(TRUE, 1.5, 2);";
    assert_eq!(scan(body, &["n", "m", "x", "r"]), [1.0, 2.0, 1.0, 2.0]);
    let body =
        "d := MIN(d, T#1s); x := MAX(d, T#2s) = T#2s; q := LIMIT(T#1s, d, T#2s) = SEL(q, d, T#0s);";
    assert_eq!(scan(body, &["d", "x", "q"]), [1000.0, 1.0, 1.0]);
    // INT stays INT, so `/` truncates; INT with REAL is REAL
    let body = "r := MAX(7, 1) / 2; k := MIN(7, 8) / 2;";
    assert_eq!(scan(body, &["r", "k"]), [3.0, 3.0]);
    assert_eq!(scan("r := MAX(7, 1.0) / 2;", &["r"]), [3.5]);
    // ABS(-32768) is 32768 until it is stored
    let body = "n := -32767 - 1; k := ABS(n); x := ABS(n) > 0; r := ABS(n);";
    assert_eq!(scan(body, &["k", "x", "r"]), [-32768.0, 1.0, 32768.0]);
}

#[test]
fn functions_take_named_inputs() {
    let body = "n := LIMIT(MX := 10, IN := 15, mn := 0); m := SEL(IN1 := 2, G := TRUE, IN0 := 1);
k := MAX(IN2 := 3, IN1 := 8); r := ABS(IN := -1.5);";
    assert_eq!(scan(body, &["n", "m", "k", "r"]), [10.0, 2.0, 8.0, 1.5]);
}

#[test]
fn a_variable_may_share_a_function_name() {
    let body = "abs := -3; n := ABS(abs) - abs; m := min.CV + MIN(sel, 2); sel := 1;";
    let mut model = load(&st("  abs, sel : INT; min : CTU;", body));
    step(&mut model);
    assert_eq!([var(&model, "n"), var(&model, "m")], [6.0, 0.0]);
    assert_eq!([var(&model, "abs"), var(&model, "sel")], [-3.0, 1.0]);
}

#[test]
fn a_divide_by_zero_or_nan_in_a_function_keeps_the_old_value() {
    for f in [
        "MIN(1, 4 / n)",
        "MAX(1, 4 / n)",
        "ABS(4 / n)",
        "LIMIT(0, 4 / n, 9)",
        "SEL(TRUE, 4 / n, 1)",
        "SEL(FALSE, 1, 4 / n)",
    ] {
        assert_eq!(scan(&format!("m := {f};"), &["m"]), [5.0], "{f}");
    }
    assert_eq!(scan("m := MIN(3, 4 MOD n);", &["m"]), [0.0]);
    let nan = "(1e308 * 10.0 - 1e308 * 10.0)";
    for f in [
        "MIN(1.0, NAN)",
        "MIN(NAN, 1.0)",
        "MAX(1.0, NAN, 2.0)",
        "MAX(NAN, 1.0)",
        "LIMIT(0.0, NAN, 9.0)",
        "LIMIT(NAN, 1.0, 9.0)",
        "ABS(NAN)",
    ] {
        let body = format!("r := 5.0; r := {};", f.replace("NAN", nan));
        assert_eq!(scan(&body, &["r"]), [5.0], "{f}");
    }
    // the rule is on the result: a bounded infinity is stored
    assert_eq!(scan("r := MIN(1e308 * 10.0, 2.0);", &["r"]), [2.0]);
}

#[test]
fn functions_count_toward_the_bounds() {
    let max = |n: usize| format!("n := MAX({});", vec!["1"; n].join(","));
    bound(&st("", &max(256)), &st("", &max(257)), "over 256 operands");
    let sum = |n: usize| format!("n := {};", vec!["ABS(1)"; n].join("+"));
    bound(&st("", &sum(128)), &st("", &sum(129)), "over 256 operators");
    let deep = |n: usize| format!("n := {}1{};", "ABS(".repeat(n), ")".repeat(n));
    bound(&st("", &deep(32)), &st("", &deep(33)), "nesting is over 32");
    let many = format!("FOR k := 1 TO 40 DO {} END_FOR;", max(200));
    let e = err(&st("", &many));
    assert!(e.contains("over 10000 signals"), "{e}");
}

#[test]
fn refusals_of_functions() {
    let at = |body: &str, column, message: &str| refused(body, 15, column, message);
    at("n := ABS();", 6, "`ABS` takes 1 input");
    at("n := ABS(1, 2);", 6, "`ABS` takes 1 input");
    at("n := MIN(1);", 6, "`MIN` takes 2 or more inputs");
    at("n := LIMIT(1, 2);", 6, "`LIMIT` takes 3 inputs");
    at("n := SEL(x, 1, 2, 3);", 6, "`SEL` takes 3 inputs");
    at("n := ABS(d);", 10, "`ABS` cannot take TIME");
    at("x := ABS(x);", 10, "`ABS` cannot take BOOL");
    at("x := MIN(x, x);", 10, "`MIN` cannot take BOOL");
    at("n := MAX(1, d);", 13, "`MAX` cannot take TIME after INT");
    at(
        "n := LIMIT(1, x, 2);",
        15,
        "`LIMIT` cannot take BOOL after INT",
    );
    at("n := SEL(1, 2, 3);", 10, "`SEL` takes BOOL as G");
    at("x := SEL(x, x, 3);", 16, "`SEL` cannot take INT after BOOL");
    at(
        "n := MIN(1.0, 2);",
        6,
        "cannot assign REAL to INT variable `n`",
    );
    let named = "`LIMIT` takes its inputs by position or all named: MN, IN, MX";
    at("n := LIMIT(0, IN := 1, 2);", 12, named);
    at("n := LIMIT(MN := 0, 1, MX := 2);", 21, named);
    at("n := LIMIT(MN := 0, IN := 1, IN := 2);", 30, named);
    at("n := LIMIT(MN := 0, IN := 1, G := 2);", 30, named);
    at("n := MIN(1, 2;", 14, "expected `)`");
    for (name, read) in [("t1", "t1.Q"), ("s", "s.Q1")] {
        let m = format!("`{name}`: a function block call is a statement; read `{read}`");
        at(&format!("x := {name}(IN := x);"), 6, &m);
    }
}

#[test]
fn an_int_only_overflow_keeps_the_old_value() {
    let product = vec!["32767"; 80].join(" * ");
    assert_eq!(scan(&format!("m := {product};"), &["m"]), [5.0]);
    assert_eq!(scan(&format!("x := {product} > 0;"), &["x"]), [1.0]);
}

#[test]
fn expressions_and_comparisons() {
    let body = "x := (a XOR TRUE) AND NOT b & TRUE; q := 1 <> 2 AND 2 >= 2.0 AND d = T#3000ms AND d < T#4s;
r := -(1.5 + 2) * 2; d := d + T#1s - T#500ms; d := 2 * d / 4;";
    assert_eq!(scan(body, &["x", "q", "r", "d"]), [1.0, 1.0, -7.0, 1750.0]);
}

#[test]
fn long_chains_and_nested_mod_load_and_give_the_value() {
    let chain = |n: usize| format!("n := 1000{};", " / 1".repeat(n - 1));
    assert_eq!(scan(&chain(256), &["n"]), [1000.0]);
    let real = format!("r := 1024.0 / 2 / 2{};", " / 1".repeat(200));
    assert_eq!(scan(&real, &["r"]), [256.0]);
    // 32 levels of parentheses: each inner MOD leaves 7
    let nested = (0..32).fold("7".to_string(), |e, _| format!("({e} MOD 100)"));
    assert_eq!(scan(&format!("n := {nested};"), &["n"]), [7.0]);
}

#[test]
fn each_function_block() {
    let body = "t1(IN := a, PT := T#20ms);
t2(IN := a, PT := d);
p1(IN := a, PT := T#10ms);
c1(CU := a, PV := 2, R := b);
c2(CD := a, PV := 1, LD := b);
up(CLK := a);
down(CLK := a);
s(S1 := a, R := b);
z(S := a, R1 := b);
x := t1.Q; n := c1.CV; d := t1.ET;";
    let more = "  t1 : TON; t2 : TOF; p1 : TP;
  c1 : CTU; c2 : CTD;
  up : R_TRIG; down : F_TRIG;
  s : SR; z : RS;";
    let mut model = load(&st(more, body));
    let names = [
        "t1.q", "t1.et", "t2.q", "p1.q", "c1.q", "c1.cv", "c2.q", "c2.cv", "up.q", "down.q",
        "s.q1", "z.q1",
    ];
    let expect = [
        // (a, b), then the members after the scan
        ((false, false), [0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0]),
        ((true, false), [0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 1, 1]),
        ((false, false), [0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 1, 1]),
        ((true, false), [0, 0, 1, 1, 1, 2, 1, 0, 1, 0, 1, 1]),
        ((true, false), [0, 10, 1, 0, 1, 2, 1, 0, 0, 0, 1, 1]),
        ((true, false), [1, 20, 1, 0, 1, 2, 1, 0, 0, 0, 1, 1]),
        ((true, true), [1, 20, 1, 0, 0, 0, 0, 1, 0, 0, 1, 0]),
        ((false, true), [0, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0]),
    ];
    for (i, ((a, b), want)) in expect.into_iter().enumerate() {
        set(&mut model, "a", a);
        set(&mut model, "b", b);
        step(&mut model);
        let got: Vec<i32> = names.iter().map(|n| member(&model, n) as i32).collect();
        assert_eq!(got, want, "scan {i}");
        // later statements read this scan's members
        assert_eq!(var(&model, "x"), f64::from(want[0]), "Q read, scan {i}");
        assert_eq!(var(&model, "d"), f64::from(want[1]), "ET read, scan {i}");
        assert_eq!(var(&model, "n"), f64::from(want[5]), "CV read, scan {i}");
    }
}

/// The timers of matiec (`lib/timer.txt`), written out by hand: they read a clock, so a gap between two calls counts.
#[derive(Default)]
struct Clocked {
    state: u8,
    prev: bool,
    start: i32,
    q: bool,
    et: i32,
}

impl Clocked {
    /// One call at the time `now` in ms. `on` is the level of `IN` the timer runs at: false for TOF.
    fn call(&mut self, kind: &str, input: bool, pt: i32, now: i32) {
        let on = input == (kind != "TOF");
        if self.state == 0 && self.prev != input && on {
            (self.state, self.start) = (1, now);
        } else if !on && kind != "TP" {
            (self.state, self.et) = (0, 0);
        } else if self.state == 1 {
            self.et = (now - self.start).min(pt);
            self.state += u8::from(self.et == pt);
        }
        self.q = match kind {
            "TON" => self.state == 2,
            "TOF" => input || self.state == 1,
            _ => self.state == 1,
        };
        if kind == "TP" && self.state == 2 && !input {
            (self.state, self.et) = (0, 0);
        }
        self.prev = input;
    }
}

/// Runs `body`, which calls `f`, on random inputs next to the clocked timer. `calls` gives the `IN` and
/// the PT in ms of each call one scan makes, in order, from `a`, `b` and `w` (0 to 2).
fn against_the_clock(body: &str, calls: impl Fn(bool, bool, i32) -> Vec<(bool, i32)>) {
    for kind in ["TON", "TOF", "TP"] {
        let mut model = load(&st(&format!("  f : {kind};"), &format!("{body} x := f.Q;")));
        let mut clock = Clocked::default();
        let (mut seed, mut a, mut b, mut w, mut late) = (1u32, false, false, 0, 0);
        for k in 0..5000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let r = seed >> 16;
            a ^= r % 7 == 0;
            b ^= (r >> 5) % 3 == 0;
            w = if (r >> 9) % 4 == 0 {
                (r >> 11) as i32 % 3
            } else {
                w
            };
            set(&mut model, "a", a);
            set(&mut model, "b", b);
            let bad = model.apply_writes(&[("w".into(), Value::Analog(w.into()))]);
            assert!(bad.is_empty());
            step(&mut model);
            let before = clock.q;
            for (input, pt) in calls(a, b, w) {
                clock.call(kind, input, pt, k * 10);
            }
            late += i32::from(before != clock.q);
            let q = f64::from(u8::from(clock.q));
            assert_eq!(member(&model, "f.q"), q, "{kind} Q, scan {k}: {body}");
            assert_eq!(var(&model, "x"), q, "{kind} Q read, scan {k}: {body}");
            // a pulse that ends with IN off shows PT for that one scan
            if kind != "TP" || clock.state != 0 {
                let et = member(&model, "f.et");
                assert!(
                    (et - f64::from(clock.et)).abs() < 1e-6,
                    "{kind} ET {et}, scan {k}: {body}"
                );
            }
        }
        assert!(late > 100, "{kind}: Q changed only {late} times: {body}");
    }
}

/// On the called scans the timer gives what the clock gives, and between them it holds.
#[test]
fn a_skipped_timer_holds_and_the_gap_counts() {
    let body = "IF b THEN f(IN := a, PT := T#70ms); END_IF;";
    against_the_clock(body, |a, b, _| if b { vec![(a, 70)] } else { vec![] });
}

#[test]
fn a_timer_called_in_several_places_counts_each_scan_once() {
    against_the_clock(
        "IF b THEN f(IN := a, PT := T#70ms); ELSE f(IN := a, PT := T#70ms); END_IF;",
        |a, _, _| vec![(a, 70)],
    );
    against_the_clock(
        "CASE w OF 1: f(IN := a, PT := T#70ms); 2: f(IN := a OR b, PT := T#70ms); END_CASE;",
        |a, b, w| [vec![], vec![(a, 70)], vec![(a || b, 70)]][w as usize].clone(),
    );
    // both calls may run in one scan, in order
    against_the_clock(
        "f(IN := a, PT := T#70ms); IF w = 2 THEN f(IN := a AND b, PT := T#70ms); END_IF;",
        |a, b, w| {
            if w == 2 {
                vec![(a, 70), (a && b, 70)]
            } else {
                vec![(a, 70)]
            }
        },
    );
    against_the_clock(
        "IF w > 0 THEN f(IN := a, PT := T#70ms); END_IF; IF w < 2 THEN f(IN := a, PT := T#70ms); END_IF;",
        |a, _, w| if w == 1 { vec![(a, 70), (a, 70)] } else { vec![(a, 70)] },
    );
}

#[test]
fn a_counter_takes_pv_from_an_int_variable() {
    let body = "IF a THEN m := 1; END_IF; c1(CU := b, PV := m); x := c1.Q;";
    let mut model = load(&st("  c1 : CTU;", body));
    for (a, b, want) in [
        (false, true, (1, 0)),
        (false, false, (1, 0)),
        (true, false, (1, 1)),
    ] {
        set(&mut model, "a", a);
        set(&mut model, "b", b);
        step(&mut model);
        let got = (member(&model, "c1.cv") as i32, var(&model, "x") as i32);
        assert_eq!(got, want, "a={a} b={b}");
    }
}

#[test]
fn counters_triggers_and_latches_called_in_several_places_go_on_from_the_last_call() {
    let body = "IF b THEN
c1(CU := a, PV := 9); c2(CD := a, PV := 5, LD := FALSE); up(CLK := a); down(CLK := a); s(S1 := a, R := FALSE); z(S := a, R1 := FALSE);
ELSE
c1(CU := NOT a, PV := 9); c2(CD := FALSE, PV := 5, LD := a); up(CLK := NOT a); down(CLK := NOT a); s(S1 := FALSE, R := a); z(S := FALSE, R1 := a);
END_IF;
IF w = 1 THEN c1(CU := FALSE, PV := 9); c1(CU := TRUE, PV := 9); END_IF;";
    let more = "  c1 : CTU; c2 : CTD; up : R_TRIG; down : F_TRIG; s : SR; z : RS;";
    let mut model = load(&st(more, body));
    let names = ["c1.cv", "c2.cv", "up.q", "down.q", "s.q1", "z.q1"];
    let expect = [
        // (a, b, w), then the members after the scan
        ((true, false, 0), [0, 5, 0, 0, 0, 0]),
        ((true, true, 0), [1, 4, 1, 0, 1, 1]),
        // the count input stays on from one branch to the other: no edge
        ((false, false, 0), [1, 4, 0, 0, 1, 1]),
        ((false, true, 0), [1, 4, 0, 1, 1, 1]),
        ((true, true, 0), [2, 3, 1, 0, 1, 1]),
        ((true, false, 0), [2, 5, 0, 1, 0, 0]),
        // three calls in one scan, two of them with an edge
        ((false, false, 1), [4, 5, 1, 0, 0, 0]),
    ];
    for (i, ((a, b, w), want)) in expect.into_iter().enumerate() {
        set(&mut model, "a", a);
        set(&mut model, "b", b);
        let bad = model.apply_writes(&[("w".into(), Value::Analog(f64::from(w)))]);
        assert!(bad.is_empty());
        step(&mut model);
        let got: Vec<i32> = names.iter().map(|n| member(&model, n) as i32).collect();
        assert_eq!(got, want, "scan {i}");
    }
}

/// A timer that is done stays done, and keeps its ET, when a later call gives a longer PT.
#[test]
fn a_timer_with_another_preset_in_each_branch_goes_as_the_clock() {
    against_the_clock(
        "IF b THEN f(IN := a, PT := T#30ms); ELSE f(IN := a, PT := T#80ms); END_IF;",
        |a, b, _| vec![(a, if b { 30 } else { 80 })],
    );
    against_the_clock(
        "CASE w OF 1: f(IN := a, PT := T#50ms); 2: f(IN := a, PT := T#20ms); f(IN := a, PT := T#90ms); END_CASE;",
        |a, _, w| [vec![], vec![(a, 50)], vec![(a, 20), (a, 90)]][w as usize].clone(),
    );
    against_the_clock("d := T#20ms * (w + 1); f(IN := a, PT := d);", |a, _, w| {
        vec![(a, 20 * (w + 1))]
    });
}

#[test]
fn a_timer_skipped_past_its_preset_is_done_at_the_next_call() {
    let body = "CASE w OF 1: t1(IN := TRUE, PT := T#50ms); END_CASE; x := t1.Q;";
    let mut model = load(&st("  t1 : TON;", body));
    let mut run = |w: f64, scans: usize| {
        let bad = model.apply_writes(&[("w".into(), Value::Analog(w))]);
        assert!(bad.is_empty());
        (0..scans).for_each(|_| step(&mut model));
        (member(&model, "t1.q"), member(&model, "t1.et"))
    };
    assert_eq!(run(1.0, 3), (0.0, 20.0));
    assert_eq!(run(0.0, 8), (0.0, 20.0));
    assert_eq!(run(1.0, 1), (1.0, 50.0));
}

#[test]
fn a_finished_off_delay_does_not_time_while_skipped() {
    let body = "d := T#10ms * w; IF b THEN f(IN := a, PT := d); END_IF;";
    let mut model = load(&st("  f : TOF;", body));
    let mut run = |a: bool, b: bool, w: f64, scans: usize| {
        set(&mut model, "a", a);
        set(&mut model, "b", b);
        let bad = model.apply_writes(&[("w".into(), Value::Analog(w))]);
        assert!(bad.is_empty());
        (0..scans).for_each(|_| step(&mut model));
        (member(&model, "f.q"), member(&model, "f.et"))
    };
    assert_eq!(run(true, true, 2.0, 1), (1.0, 0.0));
    assert_eq!(run(false, true, 2.0, 3), (0.0, 20.0));
    assert_eq!(run(false, false, 2.0, 5), (0.0, 20.0));
    // a longer PT does not show the skipped time
    assert_eq!(run(false, true, 9.0, 1), (0.0, 20.0));
}

#[test]
fn skipped_counters_triggers_and_latches_hold() {
    let body = "IF x THEN n := 1; ELSIF b THEN
c1(CU := a, PV := 9); c2(CD := a, PV := 5, LD := NOT a);
up(CLK := a); down(CLK := a); s(S1 := a, R := NOT a); z(S := a, R1 := NOT a);
END_IF;";
    let more = "  c1 : CTU; c2 : CTD; up : R_TRIG; down : F_TRIG; s : SR; z : RS;";
    let mut model = load(&st(more, body));
    let names = ["c1.cv", "c2.cv", "up.q", "down.q", "s.q1", "z.q1"];
    let expect = [
        // (a, b), then the members after the scan
        ((true, false), [0, 0, 0, 0, 0, 0]),
        ((false, true), [0, 5, 0, 0, 0, 0]),
        ((true, false), [0, 5, 0, 0, 0, 0]),
        // the edge came while the call was skipped: it counts against the last called scan
        ((true, true), [1, 4, 1, 0, 1, 1]),
        ((false, false), [1, 4, 1, 0, 1, 1]),
        // off and on again between two calls is not seen
        ((true, true), [1, 4, 0, 0, 1, 1]),
        ((false, true), [1, 5, 0, 1, 0, 0]),
        ((true, false), [1, 5, 0, 1, 0, 0]),
    ];
    for (i, ((a, b), want)) in expect.into_iter().enumerate() {
        set(&mut model, "a", a);
        set(&mut model, "b", b);
        step(&mut model);
        let got: Vec<i32> = names.iter().map(|n| member(&model, n) as i32).collect();
        assert_eq!(got, want, "scan {i}");
    }
}

#[test]
fn a_counter_above_the_limit_of_another_branch_keeps_its_count() {
    let body = "IF b THEN c(CU := a, PV := 2); ELSE c(CU := a, PV := 5); END_IF; x := c.Q;";
    let mut model = load(&st("  c : CTU;", body));
    let mut count = |b: bool, pulses: usize| {
        set(&mut model, "b", b);
        for _ in 0..pulses {
            for a in [true, false] {
                set(&mut model, "a", a);
                step(&mut model);
            }
        }
        (member(&model, "c.cv"), var(&model, "x"))
    };
    assert_eq!(count(false, 4), (4.0, 0.0));
    assert_eq!(count(true, 1), (4.0, 1.0));
    assert_eq!(count(false, 3), (5.0, 1.0));
}

#[test]
fn an_uncalled_instance_stays_at_rest() {
    let src = st(
        "  t1 : TON; c1 : CTD; s : SR;",
        "x := t1.Q OR c1.Q OR s.Q1; n := c1.CV + 1;",
    );
    let mut model = load(&src);
    step(&mut model);
    step(&mut model);
    assert_eq!((var(&model, "x"), var(&model, "n")), (0.0, 1.0));
    assert_eq!(member(&model, "t1.et"), 0.0);
    let yaml = format!(
        "version: 2\ndt: 0.1\nprograms:\n  main:\n    st: {}\nblocks:\n  - {{id: plc1, type: plc, params: {{program: main}}}}\n",
        serde_json::to_string(&text("VAR\n  t1 : TON;\n  s : SR;", "")).unwrap()
    );
    let live = ferrofire::model::diagram::ladder::live(&parse(&yaml).unwrap());
    let keys: Vec<&str> = live.iter().map(|k| k.0.as_str()).collect();
    assert_eq!(keys, ["plc1.t1.Q", "plc1.t1.ET", "plc1.s.Q1"]);
    let model = Model::load(&yaml).unwrap();
    for (_, sym) in live {
        assert!(model.peek(&sym).is_some(), "{sym}");
    }
}

/// A plc block `plc1` running `src`, `a` wired to an input tag, compiled for a run (with force tags).
fn run_of(src: &str) -> Model {
    let yaml = format!(
        "version: 2\ndt: 0.1\nprograms:\n  main:\n    st: {}\nblocks:\n  - {{id: u, type: input, params: {{tag: a, kind: binary, default: 0}}}}\n  - {{id: plc1, type: plc, params: {{program: main}}}}\nwires:\n  - {{from: u.out, to: plc1.a}}\n",
        serde_json::to_string(src).unwrap()
    );
    Model::load_for_run(&yaml, None).unwrap_or_else(|e| panic!("{e}\n{yaml}"))
}

fn peek(model: &Model, s: &str) -> f64 {
    model.peek(s).unwrap_or_else(|| panic!("no {s}"))
}

const A: &str = "VAR\n  a AT %IX0.0 : BOOL;\n  n : INT;\n  m : INT;";

#[test]
fn a_forced_variable_beats_the_program() {
    let mut model = run_of(&text(A, "n := n + 1; m := n;"));
    let force = [
        ("plc1.force.n".to_string(), Value::Binary(true)),
        ("plc1.forceval.n".to_string(), Value::Analog(40.0)),
    ];
    assert!(model.apply_writes(&force).is_empty());
    step(&mut model);
    step(&mut model);
    assert_eq!(
        (peek(&model, "plc1.v.n"), peek(&model, "plc1.v.m")),
        (40.0, 40.0)
    );
}

#[test]
fn online_edit_keeps_blocks_and_a_new_trigger_does_not_pulse() {
    let decls = format!("{A}\n  t1 : TON;\n  old : R_TRIG;\n  c : CTU;");
    let body = "t1(IN := a, PT := T#500ms); old(CLK := a); c(CU := old.Q, PV := 9);";
    let mut before = run_of(&text(&decls, body));
    set(&mut before, "a", true);
    for _ in 0..3 {
        step(&mut before);
    }
    assert_eq!(peek(&before, "plc1.t.t1.q"), 0.0);
    // a statement above the calls, a new R_TRIG whose CLK is already true and a new F_TRIG
    let decls = format!("{decls}\n  new : R_TRIG;\n  nf : F_TRIG;");
    let body = format!(
        "m := 1; {body} new(CLK := a); nf(CLK := NOT a); IF new.Q OR nf.Q THEN n := n + 1; END_IF;"
    );
    let mut after = run_of(&text(&decls, &body));
    after.adopt(&mut before).unwrap();
    // the timer had 3 scans: Q on the 6th true one (PT 500 ms, 100 ms scans)
    for k in 4..=6 {
        step(&mut after);
        let q = if k == 6 { 1.0 } else { 0.0 };
        assert_eq!(peek(&after, "plc1.t.t1.q"), q, "scan {k}");
    }
    step(&mut after);
    assert_eq!(peek(&after, "plc1.v.n"), 0.0, "a new trigger pulsed");
    assert_eq!(
        peek(&after, "plc1.t.c.cv"),
        1.0,
        "the old trigger pulsed again"
    );
}

/// A trigger with a call in each branch: `n` counts its pulses.
#[test]
fn online_edit_of_a_trigger_called_in_two_branches() {
    let decls = format!("{A}\n  x : BOOL;\n  t : R_TRIG;");
    let two =
        "IF x THEN t(CLK := NOT a); ELSE t(CLK := a); END_IF; IF t.Q THEN n := n + 1; END_IF;";
    let flipped =
        "IF NOT x THEN t(CLK := a); ELSE t(CLK := NOT a); END_IF; IF t.Q THEN n := n + 1; END_IF;";
    // a new trigger starts from the CLK of the branch that runs, first or last
    for body in [two, flipped] {
        let mut before = run_of(&text(&format!("{A}\n  x : BOOL;"), "m := 1;"));
        set(&mut before, "a", true);
        step(&mut before);
        let mut after = run_of(&text(&decls, body));
        after.adopt(&mut before).unwrap();
        step(&mut after);
        step(&mut after);
        assert_eq!(
            peek(&after, "plc1.v.n"),
            0.0,
            "a new trigger pulsed: {body}"
        );
    }
    // one that was there keeps the CLK of its last call
    for (a, body) in [(true, two), (false, two), (true, flipped), (false, flipped)] {
        let mut before = run_of(&text(&decls, two));
        set(&mut before, "a", a);
        step(&mut before);
        let mut after = run_of(&text(&decls, body));
        after.adopt(&mut before).unwrap();
        set(&mut after, "a", true);
        step(&mut after);
        assert_eq!(peek(&after, "plc1.v.n"), 1.0, "a = {a}: {body}");
    }
}

#[test]
fn literals_comments_and_signs() {
    let body = "(**)r := 2e3 + 1E+2 + 5e-1;{ p }n := -(0 - 3);(* c *)k := 4;";
    assert_eq!(scan(body, &["r", "n", "k"]), [2100.5, 3.0, 4.0]);
    let mut model = load(&text("VAR\n  k : INT := -3;\n  r : REAL := -1.5e1;", ""));
    step(&mut model);
    assert_eq!((var(&model, "k"), var(&model, "r")), (-3.0, -15.0));
    for (literal, message) in [
        ("1e", "`1e` is not a supported literal"),
        ("1e+", "`1e` is not a supported literal"),
    ] {
        refused(&format!("r := {literal};"), 15, 6, message);
    }
    refused("(*) r := 1;", 15, 1, "`*)` is missing");
}

#[test]
fn equality_takes_any_one_type_and_a_for_of_one_value_runs_once() {
    let body = "x := x = FALSE AND x <> TRUE AND d = d AND n <> 1.5;
FOR k := 3 TO 3 DO n := n + 1; END_FOR;
FOR k := 3 TO 3 BY -1 DO n := n + 10; END_FOR;
FOR k := 1 TO 0 BY 2 DO n := n + 100; END_FOR;
FOR k := 0 TO 1 BY -2 DO n := n + 100; END_FOR;";
    assert_eq!(scan(body, &["x", "n"]), [1.0, 11.0]);
}

#[test]
fn a_call_may_follow_blocks_and_else_counts_toward_the_size() {
    let body =
        "IF x THEN END_IF; CASE n OF 0: END_CASE; FOR k := 1 TO 1 DO END_FOR; up(CLK := TRUE);";
    load(&st("  up : R_TRIG;", body));
    // more blocks in a row than the nesting limit
    load(&st("", &"IF x THEN END_IF;".repeat(40)));
    let over = "the unrolled program is over 1000";
    let other = |n: usize| {
        st(
            "",
            &format!("IF x THEN ELSE {} END_IF;", "n := 1;".repeat(n)),
        )
    };
    bound(&other(999), &other(1000), over);
    let other = |n: usize| {
        let body = "n := 1;".repeat(n);
        st("", &format!("CASE n OF ELSE {body} END_CASE;"))
    };
    bound(&other(999), &other(1000), over);
}

/// The line, column and message of the error in `body` (line 15 of `st`).
fn refused(body: &str, line: u32, column: u32, message: &str) {
    let e = err(&st("  t1 : TON; c1 : CTU; s : SR;", body));
    let want = format!("plc.main: line {line}, column {column}: {message}");
    assert!(e.ends_with(&want), "{body}\n got: {e}\nwant: {want}");
}

#[test]
fn refusals_name_line_and_column() {
    let at = |body: &str, column, message: &str| refused(body, 15, column, message);
    at("WHILE x DO END_WHILE;", 1, "WHILE is not supported");
    at("REPEAT UNTIL x END_REPEAT;", 1, "REPEAT is not supported");
    at("EXIT;", 1, "EXIT is not supported");
    at("  RETURN;", 3, "RETURN is not supported");
    at("zz := 1;", 1, "`zz` is not a variable of this program");
    at("x := zz;", 6, "`zz` is not a variable of this program");
    at(
        "a := TRUE;",
        1,
        "`a` is an input (%I) and cannot be written",
    );
    at("t1 := TRUE;", 1, "`t1` is not a variable of this program");
    at(
        "t1.Q := TRUE;",
        3,
        "a function block member cannot be assigned",
    );
    at("n := 1.5;", 6, "cannot assign REAL to INT variable `n`");
    at("x := 1;", 6, "cannot assign INT to BOOL variable `x`");
    at("d := 5;", 6, "cannot assign INT to TIME variable `d`");
    at("x := x AND n;", 8, "`AND` cannot take BOOL and INT");
    at("n := n OR n;", 8, "`OR` cannot take INT and INT");
    at("r := r MOD 2;", 8, "`MOD` cannot take REAL and INT");
    at("d := d / d;", 8, "`/` cannot take TIME and TIME");
    at("d := 2 / d;", 8, "`/` cannot take INT and TIME");
    at("d := d + 1;", 8, "`+` cannot take TIME and INT");
    at("x := d < 1;", 8, "`<` cannot take TIME and INT");
    at("x := x < x;", 8, "`<` cannot take BOOL and BOOL");
    at("x := NOT n;", 6, "`NOT` cannot take INT");
    at("d := -d;", 6, "`-` cannot take TIME");
    let known = "ABS, LIMIT, SEL, MIN, MAX";
    at(
        "n := SQRT(n);",
        6,
        &format!("`sqrt`: this function is not supported ({known})"),
    );
    let statement = "is not a function block instance; a function goes inside an expression";
    at("foo(1);", 1, &format!("`foo` {statement} ({known})"));
    at("abs(n);", 1, &format!("`abs` {statement} ({known})"));
    at("x := t1;", 8, "expected `.`");
    at("x := t1.CV;", 9, "`t1` has no such output");
    at("x := (x;", 8, "expected `)`");
    at("x := ;", 6, "expected a value");
    at("d := d MOD d;", 8, "`MOD` cannot take TIME and TIME");
    at("x := x = n;", 8, "`=` cannot take BOOL and INT");
    at("x := d <> 1;", 8, "`<>` cannot take TIME and INT");
    refused("x := TRUE", 16, 1, "expected `;`");
}

#[test]
fn refusals_of_calls_cases_and_loops() {
    let at = |body: &str, column, message: &str| refused(body, 15, column, message);
    let inside = "call a function block outside FOR";
    at(
        "FOR n := 1 TO 2 DO s(S1 := x, R := x); END_FOR;",
        20,
        inside,
    );
    at(
        "FOR n := 1 TO 2 DO IF x THEN s(S1 := x, R := x); END_IF; END_FOR;",
        30,
        inside,
    );
    at("t1(IN := x);", 1, "`t1` needs `PT`");
    at("s(S1 := x);", 1, "`s` needs `R`");
    at(
        "t1(x, d);",
        4,
        "expected a named input of Ton, each once: IN, PT",
    );
    at(
        "t1(IN := x, IN := x);",
        13,
        "expected a named input of Ton, each once: IN, PT",
    );
    at("t1(IN := n, PT := d);", 10, "`IN` takes BOOL");
    at(
        "t1(IN := x, PT := 5);",
        19,
        "`PT` takes a T# literal or a TIME variable",
    );
    at(
        "t1(IN := x, PT := d + d);",
        19,
        "`PT` takes a T# literal or a TIME variable",
    );
    at(
        "t1(IN := x, PT := t1.ET);",
        19,
        "`PT` takes a T# literal or a TIME variable",
    );
    for bad in ["d", "r", "n + 1", "c1.CV"] {
        at(
            &format!("c1(CU := x, PV := {bad});"),
            19,
            "`PV` takes an integer literal in 0..32767 or an INT variable",
        );
    }
    at(
        "c1(CU := x, PV := 32768);",
        19,
        "`PV` takes an integer literal in 0..32767 or an INT variable",
    );
    at(
        "c1(CU := x, PV := -1);",
        19,
        "`PV` takes an integer literal in 0..32767 or an INT variable",
    );
    at("IF n THEN END_IF;", 4, "a condition must be BOOL");
    at("IF x END_IF;", 6, "expected `THEN`");
    at("CASE x OF END_CASE;", 6, "a CASE selector must be INT");
    at("CASE n OF x: END_CASE;", 11, "expected an integer");
    at(
        "FOR a := 1 TO 2 DO END_FOR;",
        5,
        "`a` is an input (%I) and cannot be written",
    );
    at(
        "FOR w := 1 TO 2 DO END_FOR;",
        5,
        "`w` is an input (%I) and cannot be written",
    );
    at(
        "FOR x := 1 TO 2 DO END_FOR;",
        5,
        "the FOR control variable must be an internal INT",
    );
    at(
        "FOR n := 1 TO 2 DO n := 1; END_FOR;",
        20,
        "`n` is a FOR control variable and cannot be written in its loop",
    );
    at(
        "FOR n := 1 TO 2 DO FOR n := 1 TO 2 DO END_FOR; END_FOR;",
        24,
        "`n` is a FOR control variable and cannot be written in its loop",
    );
    let range = "FOR takes integer literals in -32768..32767";
    at("FOR n := -32769 TO 2 DO END_FOR;", 10, range);
    at("FOR n := 1 TO 32768 DO END_FOR;", 15, range);
    at("FOR n := 1 TO 2 BY 40000 DO END_FOR;", 20, range);
    at("FOR n := 1 TO 2 BY 0 DO END_FOR;", 17, "BY cannot be 0");
    at("FOR n := 1 TO m DO END_FOR;", 15, "expected an integer");
}

#[test]
fn refusals_of_text_and_declarations() {
    let e = err(&st("  up : R_TRIG;", "up();"));
    assert!(e.ends_with("line 15, column 1: `up` needs `CLK`"), "{e}");
    let bad = |src: &str, want: &str| {
        let e = err(src);
        let want = format!("plc.main: {want}");
        assert!(e.ends_with(&want), "{src}\n got: {e}\nwant: {want}");
    };
    let decl = |d: &str, column: u32, message: &str| {
        bad(
            &text(&format!("VAR\n{d}"), ""),
            &format!("line 3, column {column}: {message}"),
        );
    };
    decl(
        "a : LREAL;",
        5,
        "type LREAL is not supported (BOOL, INT, REAL or TIME)",
    );
    decl(
        "a : STRING;",
        5,
        "type STRING is not supported: the simulation holds numbers only",
    );
    decl("a : BOOL; a : INT;", 11, "`a`: declared twice");
    decl("t : TON; t : INT;", 10, "`t`: declared twice");
    decl(
        "pw : BOOL;",
        1,
        "`pw`: `pw` is reserved for the live power keys",
    );
    decl("_a : BOOL;", 1, "`_a`: name must start with a letter");
    decl("if : BOOL;", 1, "`if` is a reserved word");
    decl("a, b AT %QX0.0 : BOOL;", 6, "an address takes one name");
    decl("a AT %QW0 : BOOL;", 1, "variable `a`: address `%QW0` does not fit type Bool (X is BOOL, W is INT, D is REAL or TIME)");
    decl(
        "t AT %QX0.0 : TON;",
        15,
        "a function block instance takes no address or initial value",
    );
    decl(
        "t : TON := 1;",
        5,
        "a function block instance takes no address or initial value",
    );
    decl("a : BOOL := 1.0;", 13, "cannot initialize BOOL with REAL");
    decl("a : INT := TRUE;", 12, "cannot initialize INT with BOOL");
    decl("a : TIME := 5;", 13, "cannot initialize TIME with INT");
    decl(
        "a : TIME := -T#1s;",
        13,
        "a TIME literal takes no minus sign",
    );
    decl("a : INT := 40000;", 1, "variable `a`: init 40000 is not a valid Int (BOOL 0 or 1, INT a whole number in -32768..32767, REAL and TIME finite)");
    bad(
        &text("VAR CONSTANT", ""),
        "line 2, column 5: CONSTANT is not supported",
    );
    bad(
        &text("VAR RETAIN", ""),
        "line 2, column 5: RETAIN is not supported",
    );
    bad(
        &text("VAR_IN_OUT", ""),
        "line 2, column 1: VAR_IN_OUT is not supported",
    );
    bad("VAR END_VAR", "line 1, column 1: expected `PROGRAM`");
    bad("PROGRAM p\n", "line 2, column 1: expected `END_PROGRAM`");
    bad(
        "PROGRAM p\nEND_PROGRAM\nPROGRAM q\nEND_PROGRAM\n",
        "line 3, column 1: expected the end of the text (one PROGRAM per text)",
    );
    // columns count characters
    bad(
        "PROGRAM p (* é *) ?\nEND_PROGRAM",
        "line 1, column 19: unexpected `?`",
    );
    bad("PROGRAM p (* open", "line 1, column 11: `*)` is missing");
    bad("PROGRAM p {open", "line 1, column 11: `}` is missing");
    let lit = |l: &str, message: &str| {
        bad(
            &st("", &format!("r := {l};")),
            &format!("line 15, column 6: {message}"),
        )
    };
    lit("16#FF", "`16#FF` is not a supported literal");
    lit("1_000", "`1_000` is not a supported literal");
    lit("1e999", "`1e999` is not a finite number");
    lit("T#1m", "a time literal is T#<n>ms or T#<n>s");
    lit("é", "unexpected `é`");
}

#[test]
fn comments_pragmas_case_and_configuration_are_taken() {
    let src = "{attr} PROGRAM Main // one\n(* two\n lines *) Var_Output Q at %QX0.0 : bool := true; END_VAR\n q := Q AND True;\nEND_PROGRAM\nCONFIGURATION c RESOURCE r ON PLC TASK t(INTERVAL := T#20ms, PRIORITY := 0); PROGRAM i WITH t : Main; END_RESOURCE END_CONFIGURATION\n";
    let mut model = load(src);
    step(&mut model);
    assert_eq!(model.get("q"), Some(Value::Binary(true)));
}

/// `ok` loads and `over` is refused with a message holding `why`.
fn bound(ok: &str, over: &str, why: &str) {
    load(ok);
    let e = err(over);
    assert!(e.contains(why), "{e}");
}

#[test]
fn each_bound_at_the_limit_and_one_over() {
    // text
    let sized = |n: usize| {
        let src = st("", "");
        format!("{src}{}", " ".repeat(n - src.len()))
    };
    bound(
        &sized(65536),
        &sized(65537),
        "line 1, column 1: the text is over 65536 bytes",
    );
    // nesting: parentheses, unary operators, statements
    let deep = "nesting is over 32 levels";
    let par = |n: usize| st("", &format!("n := {}1{};", "(".repeat(n), ")".repeat(n)));
    bound(&par(32), &par(33), deep);
    let not = |n: usize| st("", &format!("x := {}x;", "NOT ".repeat(n)));
    bound(&not(32), &not(33), deep);
    let ifs = |n: usize| {
        let body = format!("{}{}", "IF x THEN ".repeat(n), "END_IF;".repeat(n));
        st("", &body)
    };
    bound(&ifs(32), &ifs(33), deep);
    // operands and operators of one expression
    let chain = |n: usize| st("", &format!("n := 1{};", " + 1".repeat(n - 1)));
    bound(&chain(256), &chain(257), "over 256 operands");
    let mixed = |n: usize| {
        st(
            "",
            &format!("n := {}1{};", "- ".repeat(2), " + 1".repeat(n - 3)),
        )
    };
    bound(&mixed(257), &mixed(258), "over 256");
    // a label list
    let labels = |n: usize| {
        let list: Vec<String> = (0..n).map(|i| i.to_string()).collect();
        st("", &format!("CASE n OF {}: END_CASE;", list.join(",")))
    };
    let why = "a label list is over 256 values";
    bound(&labels(256), &labels(257), why);
    let ranged = labels(254).replace(": END", ", 1..2: END");
    bound(&ranged, &labels(255).replace(": END", ", 1..2: END"), why);
    // unrolled size
    let over = "the unrolled program is over 1000";
    let many = |n: usize| st("", &"n := 1;".repeat(n));
    bound(&many(1000), &many(1001), over);
    let empty = |to: usize| st("", &format!("FOR k := 1 TO {to} DO END_FOR;"));
    bound(&empty(999), &empty(1000), over);
    // 1 + 333 * (1 + 2) = 1000
    let filled = |extra: &str| {
        st(
            "",
            &format!("FOR k := 1 TO 333 DO ;n := 1; m := 1; END_FOR;{extra}"),
        )
    };
    bound(&filled(""), &filled("n := 1;"), over);
    // an IF counts its statements and each ELSIF; a CASE counts each branch
    let arms = |n: usize| {
        st(
            "",
            &format!("IF x THEN{} END_IF;", " ELSIF x THEN".repeat(n)),
        )
    };
    bound(&arms(999), &arms(1000), over);
    let cases = |n: usize| st("", &format!("CASE n OF{} END_CASE;", " 1:;".repeat(n)));
    bound(&cases(999), &cases(1000), over);
}

#[test]
fn huge_loops_and_chains_are_refused_fast() {
    let over = "the unrolled program is over 1000";
    let t = std::time::Instant::now();
    for body in [
        "FOR k := 0 TO 32767 DO END_FOR;",
        "FOR k := -32768 TO 32767 DO FOR m := -32768 TO 32767 DO END_FOR; END_FOR;",
        "FOR k := 0 TO 99 DO FOR m := 0 TO 99 DO END_FOR; END_FOR;",
    ] {
        assert!(err(&st("", body)).contains(over), "{body}");
    }
    let long = st("", &format!("n := 1{};", "+1".repeat(32_000)));
    assert!(long.len() > 60_000 && err(&long).contains("over 256 op"));
    let parens = st("", &format!("n := {};", "(".repeat(60_000)));
    assert!(err(&parens).contains("nesting is over 32"));
    assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
}

#[test]
fn a_program_that_makes_too_many_signals_is_refused() {
    let why = "the compiled program makes over 10000 signals";
    let turns = |n: usize, by: usize| {
        st(
            "",
            &format!("FOR k := 1 TO {n} DO n := 1{}; END_FOR;", " / 1".repeat(by)),
        )
    };
    load(&turns(40, 40));
    for src in [turns(499, 255), turns(40, 100)] {
        let e = err(&src);
        assert!(e.contains(why), "{e}");
    }
    // 454 turns make 9990 signals and each plain assignment 2 more
    let edge =
        |n: usize| turns(454, 6).replace("END_FOR;", &format!("END_FOR;{}", "n := 1;".repeat(n)));
    bound(&edge(5), &edge(6), why);
}

#[test]
fn set_program_refuses_invalid_st() {
    let dir = std::env::temp_dir().join(format!("ff-st-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let mut ws = Workspace::open(&dir).unwrap();
    ws.create("a", None).unwrap();
    let set = |src: String| Op::SetProgram {
        name: "main".into(),
        program: Program::from_st(src),
    };
    let e = ws
        .edit("a", None, &[set(st("", "x := 1;"))])
        .expect_err("refused");
    let e = e.to_string();
    let want = "main: line 15, column 6: cannot assign INT to BOOL variable `x`";
    assert!(e.contains(want), "{e}");
    assert!(ws.get("a").unwrap().0.programs.is_empty());
    // a whole diagram (PUT) is checked the same way
    let mut d = ws.get("a").unwrap().0.clone();
    d.programs
        .insert("main".into(), Program::from_st(st("", "x := 1;")));
    let e = ws.replace("a", None, d).expect_err("refused").to_string();
    assert!(e.contains(want), "{e}");
    assert!(ws.get("a").unwrap().0.programs.is_empty());
    // an uncalled instance is fine
    ws.edit("a", None, &[set(st("  t1 : TON;", "x := t1.Q;"))])
        .unwrap();
    assert_eq!(ws.get("a").unwrap().0.programs.len(), 1);
}
