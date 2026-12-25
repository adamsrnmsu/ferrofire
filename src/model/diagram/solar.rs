//! The `sun` block: sun position and plane-of-array irradiance, closed form, no state. NOAA "General Solar Position
//! Calculations" (gml.noaa.gov/grad/solcalc/solareqns.PDF) for declination, equation of time and hour angle; the
//! incidence angle of Duffie and Beckman; the clear-sky beam of pveducation.org (Air Mass); the isotropic sky and
//! ground of pvlib.

use super::{freq, ibr, num, Block, Doc, Drivers};
use std::f64::consts::PI;

/// The literal params and their ranges, both ends included.
const RANGES: [(&str, f64, f64); 7] = [
    ("lat", -90.0, 90.0),
    ("lon", -180.0, 180.0),
    ("day", 1.0, 366.0),
    ("utc_offset", -14.0, 14.0),
    ("tilt", 0.0, 180.0),
    ("azimuth", 0.0, 360.0),
    ("albedo", 0.0, 1.0),
];

pub(super) fn check(b: &Block) -> Result<(), String> {
    for (p, lo, hi) in RANGES {
        if num(b, p).is_some_and(|v| !(lo..=hi).contains(&v)) {
            return Err(format!(
                "block {}: param `{p}` must be from {lo} to {hi}",
                b.id
            ));
        }
    }
    ibr::must(b, "day", |v| v.fract() == 0.0, "must be a whole number")
}

/// `(cos_zenith, cos_aoi)` as expressions in the hour `h`.
fn position(b: &Block, h: &str) -> (String, String) {
    let v = |k: &str, default: f64| num(b, k).unwrap_or(default);
    let day = v("day", 1.0);
    let g = format!(
        "((({:?}) + (({h}) - 12) / 24) * {:?})",
        day - 1.0,
        2.0 * PI / 365.0
    );
    let eqtime = format!(
        "(229.18 * (0.000075 + 0.001868 * cos({g}) - 0.032077 * sin({g}) - 0.014615 * cos(2 * {g}) - 0.040849 * sin(2 * {g})))"
    );
    let decl = format!(
        "(0.006918 - 0.399912 * cos({g}) + 0.070257 * sin({g}) - 0.006758 * cos(2 * {g}) + 0.000907 * sin(2 * {g}) - 0.002697 * cos(3 * {g}) + 0.00148 * sin(3 * {g}))"
    );
    // true solar time in minutes, then the hour angle in radians
    let w = format!(
        "(((({h}) * 60 + {eqtime} + ({:?})) / 4 - 180) * {:?})",
        4.0 * v("lon", 0.0) - 60.0 * v("utc_offset", 0.0),
        PI / 180.0
    );
    let (slat, clat) = v("lat", 0.0).to_radians().sin_cos();
    let (sb, cb) = v("tilt", 0.0).to_radians().sin_cos();
    // the surface azimuth from south, west positive
    let (ss, cs) = (v("azimuth", 180.0) - 180.0).to_radians().sin_cos();
    let (sd, cd, cw) = (
        format!("sin({decl})"),
        format!("cos({decl})"),
        format!("cos({w})"),
    );
    let cos_zenith = format!("(({slat:?}) * {sd} + ({clat:?}) * {cd} * {cw})");
    let cos_aoi = format!(
        "(({:?}) * {sd} + ({:?}) * {cd} * {cw} + ({:?}) * {cd} * sin({w}))",
        slat * cb - clat * sb * cs,
        clat * cb + slat * sb * cs,
        sb * ss
    );
    (cos_zenith, cos_aoi)
}

/// An unwired `dni` is clear sky, `1353 * 0.7^(AM^0.678)` with `AM = 1 / cos_zenith`; an unwired `dhi` is a tenth of
/// the `dni` used. A negative wired value reads 0. At night (`cos_zenith <= 0`) `g` is 0.
pub(super) fn lower(b: &Block, drv: &Drivers, doc: &mut Doc) {
    let h = ibr::input(b, drv, "hour").expect("hour is wired");
    let (cz, ci) = (format!("{}.cos_zenith", b.id), format!("{}.cos_aoi", b.id));
    let (dni, dhi) = (format!("{}.dni", b.id), format!("{}.dhi", b.id));
    let (cos_zenith, cos_aoi) = position(b, &h);
    freq::out(doc, b, "cos_zenith", cos_zenith);
    freq::out(doc, b, "cos_aoi", cos_aoi);
    let wired = |p| ibr::input(b, drv, p).map(|x| format!("max({x}, 0)"));
    // the floor on cos_zenith keeps the air mass finite; at the floor and below, the power underflows to 0
    let clear = || format!("(1353 * pow(0.7, pow(1 / max({cz}, 0.000001), 0.678)))");
    freq::out(doc, b, "dni", wired("dni").unwrap_or_else(clear));
    let diffuse = wired("dhi").unwrap_or_else(|| format!("(0.1 * {dni})"));
    freq::out(doc, b, "dhi", diffuse);
    let cb = num(b, "tilt").unwrap_or(0.0).to_radians().cos();
    let ground = num(b, "albedo").unwrap_or(0.25) * (1.0 - cb) / 2.0;
    let g = format!(
        "({cz} > 0 ? {dni} * max({ci}, 0) + {dhi} * ({:?}) + ({dni} * {cz} + {dhi}) * ({ground:?}) : 0)",
        (1.0 + cb) / 2.0
    );
    freq::out(doc, b, "g", g);
}
