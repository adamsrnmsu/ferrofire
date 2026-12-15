//! `hw::decode` and `hw::encode` against an independent codec: tests/golden/gen_hw.py (python `struct`, no shared code)
//! writes the corpus, edge cases first (-0.0, subnormals, f32 max and its rounding boundary, ties, NaN, integer
//! halves and range ends). Floats are f64 bit patterns in hex.
use ferrofire::hw::{decode, encode, Dir, Point, Table, Ty, WordOrder};
use serde_json::Value;

fn point(c: &Value) -> Point {
    let ty = match c["ty"].as_str().unwrap() {
        "bit" => Ty::Bit,
        "u16" => Ty::U16,
        "i16" => Ty::I16,
        "u32" => Ty::U32,
        "i32" => Ty::I32,
        _ => Ty::F32,
    };
    let order = if c["order"] == "little" {
        WordOrder::Little
    } else {
        WordOrder::Big
    };
    Point {
        name: "p".into(),
        table: Table::Holding,
        address: 0,
        ty,
        order,
        dir: Dir::In,
        initial: 0.0,
        safe: 0.0,
        limit: None,
    }
}

fn f(h: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(h.as_str().unwrap(), 16).unwrap())
}

fn words(v: &Value) -> Vec<u16> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_u64().unwrap() as u16)
        .collect()
}

fn corpus() -> Value {
    serde_json::from_str(include_str!("golden/committed/hw_codec.json")).unwrap()
}

#[test]
fn decode_matches_the_independent_codec() {
    let c = corpus();
    let cases = c["decode"].as_array().unwrap();
    assert!(cases.len() > 150);
    for k in cases {
        let got = decode(&point(k), &words(&k["regs"]));
        if k["nan"] == true {
            assert!(got.is_nan(), "{k}");
        } else {
            assert_eq!(got.to_bits(), f(&k["value"]).to_bits(), "{k}");
        }
    }
}

#[test]
fn encode_matches_the_independent_codec() {
    let c = corpus();
    let cases = c["encode"].as_array().unwrap();
    assert!(cases.len() > 1500);
    for k in cases {
        let want = (!k["words"].is_null()).then(|| words(&k["words"]));
        assert_eq!(encode(&point(k), f(&k["x"])), want, "{k}");
    }
}
