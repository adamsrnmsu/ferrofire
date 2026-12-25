//! Hardware points: one point format shared by the field device's Modbus client (32-bit float points, docs/hil.md) and, later,
//! the model's hardware devices (`device`: one I/O thread per device). A point is some registers (or one bit) of a device, read as a number; `decode` and `encode`
//! turn the raw 16-bit words of one point into that number and back.

pub mod device;
pub use device::{probe, Device, Reading};

/// The four Modbus tables, by what reads them (the read function is `table as u8 + 1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Table {
    Coil,
    Discrete,
    Holding,
    Input,
}

/// How a point's words are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ty {
    Bit,
    U16,
    I16,
    U32,
    I32,
    F32,
}

impl Ty {
    /// How many 16-bit registers one value takes.
    pub fn words(self) -> usize {
        match self {
            Ty::U32 | Ty::I32 | Ty::F32 => 2,
            _ => 1,
        }
    }
}

/// Which word of a 32-bit value comes first. `Big` is the high word first, which is LabJack's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WordOrder {
    Big,
    Little,
}

/// From the model's side: `In` is device to model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    In,
    Out,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub name: String,
    pub table: Table,
    pub address: u16,
    pub ty: Ty,
    pub order: WordOrder,
    pub dir: Dir,
    pub initial: f64,
    pub safe: f64,
    /// An output is held to `(min, max)`, in the point's own units, before it is written. `None`: no clamp.
    pub limit: Option<(f64, f64)>,
}

/// One channel of a SEL AMS: 1 to 12, and the raw counts per unit of the model value.
#[derive(Clone, Debug, PartialEq)]
pub struct AmsChannel {
    pub ch: u8,
    pub scale: f64,
}

/// What makes a device a SEL AMS on a serial port: each channel is three `Out` points, magnitude (held to its limit), angle
/// and frequency, in the order of `channels`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ams {
    pub baud: u32,
    pub channels: Vec<AmsChannel>,
}

/// A hardware device of a model (`hardware:`): one Modbus TCP endpoint (or, with `ams`, a serial port) and the points the
/// model exchanges with it.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceSpec {
    pub name: String,
    /// `host:port`, with or without a `tcp://` in front; the serial port's path with `ams`.
    pub endpoint: String,
    pub unit_id: u8,
    /// How often the I/O thread polls the `In` points.
    pub period_ms: u64,
    /// How long a connect or a request may take before the device counts as down.
    pub timeout_ms: u64,
    /// Rewrite every output at least every 250 ms, so the device's own watchdog sees a live writer.
    pub watchdog: bool,
    /// At a stop with the connection lost, connect once (within `timeout_ms`) to write the safe values. `false`: skip them.
    pub reconnect_on_stop: bool,
    pub points: Vec<Point>,
    /// `Some`: a SEL AMS, not Modbus.
    pub ams: Option<Ams>,
}

/// The two words of a 32-bit value in wire order (`order` is its own inverse).
fn ordered(p: &Point, w: [u16; 2]) -> [u16; 2] {
    match p.order {
        WordOrder::Big => w,
        WordOrder::Little => [w[1], w[0]],
    }
}

/// The value of point `p` in `regs`, its words as read. NaN when `regs` is too short.
pub fn decode(p: &Point, regs: &[u16]) -> f64 {
    let raw = match regs.get(..p.ty.words()) {
        Some(&[a]) => u32::from(a),
        Some(&[a, b]) => {
            let [hi, lo] = ordered(p, [a, b]);
            u32::from(hi) << 16 | u32::from(lo)
        }
        _ => return f64::NAN,
    };
    match p.ty {
        Ty::Bit => f64::from(u8::from(raw != 0)),
        Ty::U16 | Ty::U32 => f64::from(raw),
        Ty::I16 => f64::from(raw as u16 as i16),
        Ty::I32 => f64::from(raw as i32),
        Ty::F32 => f64::from(f32::from_bits(raw)),
    }
}

/// The limit that `min` and `max` give: `None` when neither is set, a missing side is open. `Err` when `min` is above `max`.
pub fn limit_of(min: Option<f64>, max: Option<f64>) -> Result<Option<(f64, f64)>, String> {
    if min.is_none() && max.is_none() {
        return Ok(None);
    }
    let (lo, hi) = (
        min.unwrap_or(f64::NEG_INFINITY),
        max.unwrap_or(f64::INFINITY),
    );
    // NaN is refused too: it compares with nothing
    if lo.is_nan() || hi.is_nan() || lo > hi {
        return Err(format!("min {lo} is above max {hi}"));
    }
    Ok(Some((lo, hi)))
}

/// `x` held to the limit of point `p`. NaN and infinity pass through, so `encode` still refuses them.
pub fn limit(p: &Point, x: f64) -> f64 {
    match p.limit {
        Some((lo, hi)) if x.is_finite() => x.max(lo).min(hi),
        _ => x,
    }
}

/// The words that put `x` into point `p`, held to its limit first. `None` for NaN or infinity, and for a value the type cannot hold (an integer type
/// takes the nearest whole number; a float32 takes anything it can hold finite).
pub fn encode(p: &Point, x: f64) -> Option<Vec<u16>> {
    if !x.is_finite() {
        return None;
    }
    let x = limit(p, x);
    let whole = x.round();
    let split = |u: u32| ordered(p, [(u >> 16) as u16, u as u16]).to_vec();
    match p.ty {
        Ty::Bit => Some(vec![u16::from(x != 0.0)]),
        Ty::U16 => (0.0..=65535.0).contains(&whole).then(|| vec![whole as u16]),
        Ty::I16 => (-32768.0..=32767.0)
            .contains(&whole)
            .then(|| vec![whole as i16 as u16]),
        Ty::U32 => (0.0..=4294967295.0)
            .contains(&whole)
            .then(|| split(whole as u32)),
        Ty::I32 => (-2147483648.0..=2147483647.0)
            .contains(&whole)
            .then(|| split(whole as i32 as u32)),
        Ty::F32 => Some(x as f32)
            .filter(|f| f.is_finite())
            .map(|f| split(f.to_bits())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(ty: Ty, order: WordOrder) -> Point {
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

    #[test]
    fn a_limit_holds_an_output_in_range_and_lets_nan_through() {
        let mut p = pt(Ty::F32, WordOrder::Big);
        p.limit = Some((0.0, 5.0));
        let five = encode(&p, 5.0);
        assert_eq!(encode(&p, 7.0), five);
        assert_eq!(encode(&p, -1.0), encode(&p, 0.0));
        assert_eq!(encode(&p, 2.5), Some(vec![0x4020, 0]));
        assert_eq!(encode(&p, f64::NAN), None);
        assert_eq!(encode(&p, f64::INFINITY), None);
        assert_eq!(limit(&p, 9.0), 5.0);
        assert_eq!(limit(&p, -9.0), 0.0);
        assert!(limit(&p, f64::NAN).is_nan());
        assert_eq!(limit(&p, f64::INFINITY), f64::INFINITY);
        p.limit = Some((f64::NEG_INFINITY, 5.0));
        assert_eq!(limit(&p, -1e9), -1e9, "one side open");
        assert_eq!(limit(&p, 6.0), 5.0);
        p.limit = None;
        assert_eq!(limit(&p, 9.0), 9.0);
        assert_eq!(encode(&p, 7.0), Some(vec![0x40E0, 0]));
    }

    #[test]
    fn limit_of_min_and_max() {
        assert_eq!(limit_of(None, None), Ok(None));
        assert_eq!(limit_of(Some(0.0), Some(5.0)), Ok(Some((0.0, 5.0))));
        assert_eq!(limit_of(Some(2.0), Some(2.0)), Ok(Some((2.0, 2.0))));
        assert_eq!(limit_of(Some(1.0), None), Ok(Some((1.0, f64::INFINITY))));
        assert_eq!(
            limit_of(None, Some(1.0)),
            Ok(Some((f64::NEG_INFINITY, 1.0)))
        );
        assert!(limit_of(Some(5.0), Some(0.0)).is_err());
        assert!(limit_of(Some(f64::NAN), Some(0.0)).is_err());
        assert!(limit_of(None, Some(f64::NAN)).is_err());
    }

    #[test]
    fn f32_big_and_little_word_order() {
        let (big, little) = (pt(Ty::F32, WordOrder::Big), pt(Ty::F32, WordOrder::Little));
        assert_eq!(decode(&big, &[0x40A0, 0x0000]), 5.0);
        assert_eq!(decode(&little, &[0x0000, 0x40A0]), 5.0);
        assert_eq!(encode(&big, 5.0), Some(vec![0x40A0, 0]));
        assert_eq!(encode(&little, 5.0), Some(vec![0, 0x40A0]));
        for p in [&big, &little] {
            assert_eq!(decode(p, &encode(p, 3.3).unwrap()), f64::from(3.3f32));
            assert_eq!(encode(p, f64::NAN), None);
            assert_eq!(encode(p, f64::INFINITY), None);
            assert_eq!(encode(p, f64::NEG_INFINITY), None);
            assert_eq!(encode(p, 1e39), None, "past what a float32 holds");
            assert_eq!(encode(p, -1e39), None);
        }
        let int = |ty, order| pt(ty, order);
        let u = int(Ty::U16, WordOrder::Big);
        assert_eq!(encode(&u, 70000.0), None);
        assert_eq!(encode(&u, -1.0), None);
        assert_eq!(encode(&u, 65535.0), Some(vec![65535]));
        assert_eq!(encode(&u, 0.0), Some(vec![0]));
        assert_eq!(encode(&u, 2.4), Some(vec![2]), "the nearest whole number");
        assert_eq!(encode(&u, 2.6), Some(vec![3]));
        let i = int(Ty::I32, WordOrder::Big);
        assert_eq!(decode(&i, &encode(&i, -5.0).unwrap()), -5.0);
        assert_eq!(encode(&i, -5.0), Some(vec![0xFFFF, 0xFFFB]));
        assert_eq!(encode(&i, 2147483647.0), Some(vec![0x7FFF, 0xFFFF]));
        assert_eq!(encode(&i, 2147483648.0), None);
        assert_eq!(encode(&i, -2147483648.0), Some(vec![0x8000, 0]));
        assert_eq!(encode(&i, -2147483649.0), None);
        let u32l = int(Ty::U32, WordOrder::Little);
        assert_eq!(encode(&u32l, 4294967295.0), Some(vec![0xFFFF, 0xFFFF]));
        assert_eq!(encode(&u32l, 4294967296.0), None);
        assert_eq!(encode(&u32l, -1.0), None);
        assert_eq!(encode(&u32l, 65536.0), Some(vec![0, 1]));
        assert_eq!(decode(&u32l, &[0, 1]), 65536.0);
        let u32b = int(Ty::U32, WordOrder::Big);
        assert_eq!(decode(&u32b, &[1, 2]), 65538.0);
        let s = int(Ty::I16, WordOrder::Big);
        assert_eq!(encode(&s, -32768.0), Some(vec![0x8000]));
        assert_eq!(encode(&s, 32767.0), Some(vec![0x7FFF]));
        assert_eq!(encode(&s, 32768.0), None);
        assert_eq!(encode(&s, -32769.0), None);
        assert_eq!(decode(&s, &[0xFFFF]), -1.0);
        assert_eq!(decode(&u, &[0xFFFF]), 65535.0);
    }

    #[test]
    fn a_bit_is_zero_or_one_and_short_input_is_nan() {
        let b = pt(Ty::Bit, WordOrder::Big);
        assert_eq!(decode(&b, &[0]), 0.0);
        assert_eq!(decode(&b, &[7]), 1.0);
        assert_eq!(encode(&b, 0.0), Some(vec![0]));
        assert_eq!(encode(&b, -0.5), Some(vec![1]));
        assert_eq!(encode(&b, f64::NAN), None);
        for ty in [Ty::Bit, Ty::U16, Ty::I16, Ty::U32, Ty::I32, Ty::F32] {
            assert!(decode(&pt(ty, WordOrder::Big), &[]).is_nan(), "{ty:?}");
        }
        for ty in [Ty::U32, Ty::I32, Ty::F32] {
            assert!(decode(&pt(ty, WordOrder::Big), &[1]).is_nan(), "{ty:?}");
            assert_eq!(ty.words(), 2);
        }
        assert_eq!([Ty::Bit, Ty::U16, Ty::I16].map(Ty::words), [1, 1, 1]);
    }
}
