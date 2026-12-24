//! The field devices of a diagram: which tags each RTU serves and which RTUs each FEP polls. Studio writes their
//! `config.xml` from this (`src/studio/devices.rs`); the model itself ignores it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Rtu,
    Fep,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub name: String,
    pub kind: DeviceKind,
    /// What the device serves: `dnp3` or `modbus`. A string, so that another one is refused with a message and the
    /// diagram still opens.
    pub protocol: String,
    /// Where its server listens, `tcp://ip:port`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    /// DNP3 outstation link address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<u16>,
    /// The address a FEP uses to reach this RTU.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// RTU: the provider's request port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// RTU: the provider's publish endpoint, as it was given to `--publish`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<String>,
    /// FEP: the RTUs it polls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polls: Vec<String>,
    /// RTU: its tags. FEP: filled from the polled RTUs, to keep its point numbers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<DevicePoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevicePoint {
    pub tag: String,
    /// The Modbus register address or DNP3 index, unique in the device. Given when the point is first stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u16>,
    /// The range a Modbus analog register is scaled over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl DevicePoint {
    /// `tag` with no number or range of its own.
    pub fn of(tag: &str) -> DevicePoint {
        DevicePoint {
            tag: tag.into(),
            at: None,
            min: None,
            max: None,
        }
    }
}

fn point<'a>(points: &'a [DevicePoint], tag: &str) -> Option<&'a DevicePoint> {
    points.iter().find(|p| p.tag == tag)
}

/// `new` with every point numbered: a point keeps the number `old` had for it, a new one takes the next free number of
/// its device, and a FEP's points are those of the RTUs it polls.
pub fn number(mut new: Vec<Device>, old: &[Device]) -> Vec<Device> {
    new.iter_mut().for_each(|d| keep(d, old));
    let polled: Vec<Vec<DevicePoint>> = new.iter().map(|d| gathered(d, &new)).collect();
    for (d, points) in new.iter_mut().zip(polled) {
        if d.kind == DeviceKind::Fep {
            d.points = points;
        }
        assign(&mut d.points);
    }
    new
}

/// The numbers `old` had, for the points that come without one. A FEP sent without points keeps all of them.
fn keep(d: &mut Device, old: &[Device]) {
    let Some(was) = old.iter().find(|o| o.name == d.name) else {
        return;
    };
    if d.kind == DeviceKind::Fep && d.points.is_empty() {
        d.points = was.points.clone();
    }
    for p in d.points.iter_mut().filter(|p| p.at.is_none()) {
        p.at = point(&was.points, &p.tag).and_then(|w| w.at);
    }
}

/// The points of the RTUs `fep` polls, in poll order, each with the number the FEP already has for it.
fn gathered(fep: &Device, all: &[Device]) -> Vec<DevicePoint> {
    let mut seen = BTreeSet::new();
    (fep.polls.iter())
        .filter_map(|r| {
            all.iter()
                .find(|d| d.name == *r && d.kind == DeviceKind::Rtu)
        })
        .flat_map(|r| &r.points)
        .filter(|p| seen.insert(p.tag.as_str()))
        .map(|p| {
            point(&fep.points, &p.tag)
                .cloned()
                .unwrap_or_else(|| DevicePoint::of(&p.tag))
        })
        .collect()
}

fn assign(points: &mut [DevicePoint]) {
    let mut next = (points.iter().filter_map(|p| p.at))
        .max()
        .map_or(0, |m| m.saturating_add(1));
    for p in points.iter_mut().filter(|p| p.at.is_none()) {
        p.at = Some(next);
        next = next.saturating_add(1);
    }
}

/// What can be said about `devices` without the model. An error names the device.
pub fn check(devices: &[Device]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    for d in devices {
        if !name_ok(&d.name) {
            return Err(format!(
                "device name `{}` is not letters, digits, `_` or `-`",
                d.name
            ));
        }
        // each is a file name, and some filesystems take `r` and `R` as one
        if !names.insert(d.name.to_ascii_lowercase()) {
            return Err(format!("two devices are named `{}`", d.name));
        }
        one(d, devices).map_err(|e| format!("device `{}`: {e}", d.name))?;
    }
    Ok(())
}

/// A device name is also a file name.
fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn one(d: &Device, all: &[Device]) -> Result<(), String> {
    if !["dnp3", "modbus"].contains(&d.protocol.as_str()) {
        return Err(format!(
            "protocol `{}` is not supported; use dnp3 or modbus",
            d.protocol
        ));
    }
    endpoints(d)?;
    polls(d, all)?;
    points(&d.points)
}

fn endpoints(d: &Device) -> Result<(), String> {
    if let Some(e) = &d.listen {
        if !matches!(
            crate::fd::net::parse(e),
            Ok(crate::fd::net::Endpoint::Tcp(_))
        ) {
            return Err(format!("listen `{e}` is not tcp://ip:port"));
        }
    }
    provider("server", &d.server, "tcp://")?;
    provider("publish", &d.publish, "udp://")?;
    host(&d.host)
}

/// A provider endpoint of an RTU: a host name is as good as an address.
fn provider(key: &str, value: &Option<String>, scheme: &str) -> Result<(), String> {
    let port = |e: &str| (e.rsplit_once(':')).is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    match value {
        Some(e) if !(e.starts_with(scheme) && port(e)) => {
            Err(format!("{key} `{e}` is not {scheme}address:port"))
        }
        _ => Ok(()),
    }
}

fn host(host: &Option<String>) -> Result<(), String> {
    let plain = |h: &str| {
        !h.is_empty()
            && h.chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
    };
    match host {
        Some(h) if !plain(h) => Err(format!("host `{h}` is not an IPv4 address or a host name")),
        _ => Ok(()),
    }
}

fn polls(d: &Device, all: &[Device]) -> Result<(), String> {
    if d.kind == DeviceKind::Rtu && !d.polls.is_empty() {
        return Err("only a FEP polls".into());
    }
    let mut seen = BTreeSet::new();
    for r in &d.polls {
        if !all
            .iter()
            .any(|x| x.name == *r && x.kind == DeviceKind::Rtu)
        {
            return Err(format!("polls `{r}`, which is not an RTU"));
        }
        if !seen.insert(r) {
            return Err(format!("polls `{r}` twice"));
        }
    }
    Ok(())
}

fn points(points: &[DevicePoint]) -> Result<(), String> {
    let (mut tags, mut numbers) = (BTreeSet::new(), BTreeSet::new());
    for p in points {
        if !tags.insert(&p.tag) {
            return Err(format!("tag `{}` is listed twice", p.tag));
        }
        if let Some(at) = p.at {
            if !numbers.insert(at) {
                return Err(format!("tag `{}`: point number {at} is used twice", p.tag));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, kind: DeviceKind, tags: &[&str]) -> Device {
        Device {
            name: name.into(),
            kind,
            protocol: "modbus".into(),
            listen: None,
            address: None,
            host: None,
            server: None,
            publish: None,
            polls: vec![],
            points: tags.iter().map(|t| DevicePoint::of(t)).collect(),
        }
    }

    fn fep(name: &str, polls: &[&str]) -> Device {
        Device {
            polls: polls.iter().map(|s| s.to_string()).collect(),
            ..dev(name, DeviceKind::Fep, &[])
        }
    }

    fn numbers(d: &Device) -> Vec<(&str, u16)> {
        d.points.iter().map(|p| (&*p.tag, p.at.unwrap())).collect()
    }

    #[test]
    fn a_number_is_kept_when_tags_are_added_or_removed_before_it() {
        let rtu = |tags: &[&str]| dev("r", DeviceKind::Rtu, tags);
        let first = number(vec![rtu(&["a", "b", "c"])], &[]);
        assert_eq!(numbers(&first[0]), [("a", 0), ("b", 1), ("c", 2)]);
        // sent again without numbers, `a` gone and `d` first
        let next = number(vec![rtu(&["d", "b", "c"])], &first);
        assert_eq!(numbers(&next[0]), [("d", 3), ("b", 1), ("c", 2)]);
        // an RTU sent without points has none left (only a FEP's are filled back)
        assert!(number(vec![rtu(&[])], &next)[0].points.is_empty());
        // a number that came with the point wins, and the next one is after the highest
        let mut own = rtu(&["b", "e"]);
        own.points[0].at = Some(9);
        assert_eq!(numbers(&number(vec![own], &next)[0]), [("b", 9), ("e", 10)]);
    }

    #[test]
    fn a_fep_has_the_points_of_its_rtus_and_keeps_their_numbers() {
        let a = dev("a", DeviceKind::Rtu, &["x"]);
        let b = dev("b", DeviceKind::Rtu, &["y", "x"]);
        let first = number(vec![fep("f", &["a", "b"]), a, b], &[]);
        assert_eq!(numbers(&first[0]), [("x", 0), ("y", 1)]);
        let mut next = first.clone();
        next[0].points.clear();
        next[1].points.push(DevicePoint::of("z"));
        let next = number(next, &first);
        assert_eq!(numbers(&next[0]), [("x", 0), ("z", 2), ("y", 1)]);
        // a device that is not an RTU gives a FEP nothing
        let other = number(vec![fep("f", &["g"]), fep("g", &[])], &next);
        assert!(other[0].points.is_empty());
    }

    #[test]
    fn the_last_number_is_not_wrapped_to_zero() {
        let mut d = dev("r", DeviceKind::Rtu, &["a", "b", "c"]);
        d.points[0].at = Some(u16::MAX);
        let d = number(vec![d], &[]);
        assert_eq!(numbers(&d[0])[1..], [("b", u16::MAX), ("c", u16::MAX)]);
        assert!(check(&d).unwrap_err().contains("is used twice"));
    }

    fn refused(change: impl Fn(&mut Device)) -> String {
        let mut d = dev("r", DeviceKind::Rtu, &["a", "b"]);
        change(&mut d);
        check(&[d]).unwrap_err()
    }

    #[test]
    fn a_bad_device_is_named() {
        assert_eq!(check(&[dev("r_1-A", DeviceKind::Rtu, &["a"])]), Ok(()));
        for bad in ["", "../x", "a.b", &"a".repeat(65)] {
            assert!(refused(|d| d.name = bad.into()).starts_with("device name"));
        }
        assert_eq!(check(&[dev(&"a".repeat(64), DeviceKind::Rtu, &[])]), Ok(()));
        let twice = [fep("r", &[]), fep("r", &[])];
        assert_eq!(check(&twice).unwrap_err(), "two devices are named `r`");
        let cased = [fep("r", &[]), fep("R", &[])];
        assert_eq!(check(&cased).unwrap_err(), "two devices are named `R`");
        assert_eq!(
            refused(|d| d.protocol = "iec104".into()),
            "device `r`: protocol `iec104` is not supported; use dnp3 or modbus"
        );
        assert!(refused(|d| d.listen = Some("udp://1.2.3.4:5".into())).contains("listen"));
        assert!(refused(|d| d.listen = Some("tcp://host:5".into())).contains("listen"));
        assert!(refused(|d| d.server = Some("udp://h:5".into())).contains("server"));
        assert!(refused(|d| d.server = Some("tcp://h".into())).contains("server"));
        assert!(refused(|d| d.publish = Some("tcp://h:5".into())).contains("publish"));
        assert!(refused(|d| d.host = Some("a b".into())).contains("host"));
        assert!(refused(|d| d.host = Some(String::new())).contains("host"));
        assert!(refused(|d| d.points[1].tag = "a".into()).contains("`a` is listed twice"));
        assert!(refused(|d| d.points.iter_mut().for_each(|p| p.at = Some(4))).contains("number 4"));
        assert!(refused(|d| d.polls = vec!["r".into()]).contains("only a FEP polls"));
        let mut ok = dev("r", DeviceKind::Rtu, &[]);
        ok.listen = Some("tcp://127.0.0.1:502".into());
        ok.server = Some("tcp://provider:5555".into());
        ok.publish = Some("udp://*;239.0.0.1:40000".into());
        ok.host = Some("rtu-1.lab_a".into());
        assert_eq!(check(&[ok.clone(), fep("f", &["r"])]), Ok(()));
        assert!(check(&[ok.clone(), fep("f", &["r", "r"])])
            .unwrap_err()
            .contains("polls `r` twice"));
        assert!(check(&[fep("f", &["g"]), fep("g", &[])])
            .unwrap_err()
            .contains("polls `g`, which is not an RTU"));
    }
}
