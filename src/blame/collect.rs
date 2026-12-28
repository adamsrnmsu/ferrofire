//! `ferrofire blame collect`: the write log of a recorded run, from the ledgers (`LOG=`) of the field devices. It never asks a
//! provider. What it cannot know: a write that another client sent to the provider directly, a write that left the ledger, and
//! whether the provider applied a write that it acked. `blame` refuses the log when such a write mattered.

use super::{rtu, Trace, SLACK};
use crate::fd::config::Aliases;
use crate::fd::ledger::{LOCAL, RING};
use crate::hint::show;
use crate::probe::ask;
use crate::pull::update_msg;
use crate::transport::{requester, Requester};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

/// How long a control port may take to answer, in ms.
const TIMEOUT_MS: i32 = 2000;

#[derive(clap::Args)]
pub struct CollectArgs {
    /// Control port of a field device (`field-device --control`), repeatable
    #[arg(long = "fd", required = true, value_name = "ENDPOINT")]
    fds: Vec<String>,
    /// config.xml of a device, repeatable: it turns the tags of the device into provider tags. Matched to the device by its `<name>`
    #[arg(long = "map", value_name = "CONFIG.XML")]
    maps: Vec<String>,
    /// `probe record` CSV of the run: the writes are placed on its time axis
    #[arg(long, value_name = "RUN.CSV")]
    trace: String,
}

/// A row of `LOG=`.
#[derive(Deserialize)]
struct Row {
    seq: u64,
    t_ms: u64,
    by: String,
    via: String,
    tag: String,
    value: Json,
    state: String,
    reason: String,
    /// How many commands a run of repeats stands for.
    count: Option<u64>,
}

/// The part of `STATUS` that is used here.
#[derive(Deserialize)]
struct Status {
    name: String,
    uptime_ms: u64,
    config_sha256: Option<String>,
}

/// A write that the provider took, by its provider tag. `at` is in seconds since the recording began: by the clock of the device,
/// and after `place` on the axis of the recording.
struct Sent<'a> {
    at: f64,
    tag: &'a str,
    row: &'a Row,
}

/// A line of the write log, and its time.
type Line = (f64, Json);

pub fn run(a: &CollectArgs) -> Result<(), String> {
    let trace = Trace::read(&a.trace)?;
    let maps = (a.maps.iter().map(|f| rtu(f))).collect::<Result<Vec<_>, _>>()?;
    let mut lines: Vec<Line> = vec![];
    for ep in &a.fds {
        let mut req = requester(ep, TIMEOUT_MS)?;
        let now = crate::clock::now().as_secs_f64();
        let (more, notes) =
            device(&mut *req, &maps, &trace, now).map_err(|e| format!("{ep}: {e}"))?;
        lines.extend(more);
        notes.iter().for_each(|n| eprintln!("{n}"));
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines.iter().for_each(|l| println!("{}", l.1));
    eprintln!("A write that came to the provider another way is not in this log. ferrofire blame refuses the log when such a write mattered.");
    Ok(())
}

/// The JSON that a control port answers to `line`.
fn json_of<T: DeserializeOwned>(req: &mut dyn Requester, line: &str) -> Result<T, String> {
    let text = update_msg(&ask(req, line.as_bytes())?)
        .map_err(|e| format!("not the control port of a field device: {}", show(&e)))?;
    serde_json::from_str(&text).map_err(|e| format!("bad {line} reply: {}", show(&e.to_string())))
}

/// The writes of one device at unix time `now`, and what to tell the user about them.
fn device(
    req: &mut dyn Requester,
    maps: &[Aliases],
    trace: &Trace,
    now: f64,
) -> Result<(Vec<Line>, Vec<String>), String> {
    let status: Status = json_of(req, "STATUS")?;
    let rows: Vec<Row> = json_of(req, "LOG=0")?;
    let map = map_of(&status.name, maps)?;
    let name = &show(&status.name); // the device chooses it, and it goes to the terminal
    let mut notes = doubts(&status, &rows, map, trace, now);

    // with no start time in the recording, any origin will do: the matches with the recording give the offset
    let first = rows.first().map_or(0.0, |r| r.t_ms as f64 / 1e3);
    let (mut sent, mut left) = taken(&rows, map, trace.start.unwrap_or(first));
    let offset = offset(&sent, trace);
    if offset.is_none() && trace.start.is_none() && !sent.is_empty() {
        return Err(format!(
            "{name}: the recording has no start time (record it again with this version) and shows none of the writes, so they have no place in it"
        ));
    }
    let shift = offset.map_or(0.0, |o| o.0);
    sent.iter_mut().for_each(|s| s.at = place(s, shift, trace));
    let why: Vec<_> = (sent.iter()).map(|s| left_out(s, &sent, trace)).collect();
    (why.iter().flatten()).for_each(|w| *left.entry(w).or_default() += 1);
    let lines: Vec<Line> = (sent.iter().zip(&why))
        .filter(|(_, why)| why.is_none())
        .map(|(s, _)| line(s, &status.name))
        .collect();
    notes.insert(0, summary(name, lines.len(), &left, offset));
    Ok((lines, notes))
}

/// Why `s`, one of the writes `sent`, is no part of the recorded run. The cycle number says when the provider started. A write from
/// before that went to an earlier provider, and a device sends a value only once. But a device also keeps a write while no
/// provider answers: when the recording opens with the value of the last write before it, this provider has that write.
fn left_out(s: &Sent, sent: &[Sent], trace: &Trace) -> Option<&'static str> {
    let ((cycle, _), (_, end)) = trace.ends();
    if s.at > end {
        return Some("after the recording");
    }
    let opens = trace.tags.get(s.tag).and_then(|c| c.first());
    let last = (sent.iter().rev()).find(|o| o.tag == s.tag && o.at <= 0.0);
    let kept = last.is_some_and(|l| l.row.seq == s.row.seq)
        && opens.is_some_and(|o| is(o.1, &s.row.value));
    let earlier = s.at < -(cycle as f64 * trace.period());
    (earlier && !kept).then_some("from before the provider of the recording started")
}

/// The rows that the provider took, timed from unix time `start`, and how many were left out for what reason.
fn taken<'a>(
    rows: &'a [Row],
    map: Option<&'a Aliases>,
    start: f64,
) -> (Vec<Sent<'a>>, BTreeMap<&'static str, usize>) {
    let (mut sent, mut left) = (vec![], BTreeMap::new());
    for row in rows {
        let at = row.t_ms as f64 / 1e3 - start;
        match provider_tag(row, map) {
            Ok(tag) => sent.push(Sent { at, tag, row }),
            Err(why) => *left.entry(why).or_default() += 1,
        }
    }
    (sent, left)
}

fn line(s: &Sent, rtu: &str) -> Line {
    let r = s.row;
    let j =
        json!({"t": s.at, "tag": s.tag, "value": r.value, "by": r.by, "via": r.via, "rtu": rtu});
    (s.at, j)
}

/// The map of the device called `name`; `None` when no map was given at all.
fn map_of<'a>(name: &str, maps: &'a [Aliases]) -> Result<Option<&'a Aliases>, String> {
    match maps.iter().find(|m| m.name == name) {
        None if !maps.is_empty() => Err(format!("no --map is the config.xml of `{}`", show(name))),
        found => Ok(found),
    }
}

/// The provider tag a row wrote, or why the row is no write that the provider took.
fn provider_tag<'a>(row: &'a Row, map: Option<&'a Aliases>) -> Result<&'a str, &'static str> {
    match (row.state.as_str(), row.reason.as_str()) {
        ("acked", LOCAL) => Err("stayed in the device"),
        ("acked", _) => match map {
            None => Ok(&row.tag),
            Some(m) => (m.points.get(&row.tag).map(String::as_str)).ok_or("not a provider tag"),
        },
        ("rejected", _) => Err("refused, or replaced by a newer write"),
        _ => Err("no answer from the provider yet"),
    }
}

/// What makes the log of a device less than sure.
fn doubts(s: &Status, rows: &[Row], map: Option<&Aliases>, trace: &Trace, now: f64) -> Vec<String> {
    let name = show(&s.name);
    let mut out = vec![];
    match map {
        None => out.push(format!(
            "WARN {name}: no --map, so its tag names are taken as provider tags, and nothing says whether it has logic"
        )),
        Some(m) if s.config_sha256.as_ref().is_some_and(|sha| *sha != m.sha256) => out.push(format!(
            "WARN {name}: the --map file is not the config.xml that the device loaded"
        )),
        _ => {}
    }
    // every write has a number, and a run of repeats counts its own: a number that no row accounts for is a lost row
    let kept: u64 = rows.iter().map(|r| r.count.unwrap_or(1)).sum();
    let lost = rows.last().map_or(0, |r| r.seq).saturating_sub(kept);
    if lost > 0 {
        out.push(format!(
            "WARN {name}: {lost} writes are no longer in its log (it keeps the last {RING}) and are missing here"
        ));
    }
    let up = now - s.uptime_ms as f64 / 1e3;
    if trace.start.is_some_and(|t| up > t) {
        out.push(format!(
            "WARN {name}: it started after the recording began (by the clock of this machine), and its earlier writes are lost"
        ));
    }
    out
}

fn summary(
    name: &str,
    used: usize,
    left: &BTreeMap<&str, usize>,
    offset: Option<(f64, usize)>,
) -> String {
    let left: Vec<String> = left.iter().map(|(why, n)| format!("{n} {why}")).collect();
    let left = match left.is_empty() {
        true => String::new(),
        false => format!(", left out: {}", left.join("; ")),
    };
    let clock = match offset {
        Some((o, n)) => format!(
            "Clock offset {o:+.2} s, from {n} writes that show in the recording (it includes the time a write waits in the device)"
        ),
        None => "Clock offset not known, taken as 0: none of its writes shows in the recording".into(),
    };
    format!("{name}: {used} writes{left}. {clock}")
}

/// The number a JSON value is on the wire.
fn number(v: &Json) -> Option<f64> {
    v.as_bool().map(|b| f64::from(u8::from(b))).or(v.as_f64())
}

/// A recorded value is the one that was written (a device sends 6 decimals).
fn is(recorded: f64, written: &Json) -> bool {
    number(written).is_some_and(|w| (recorded - w).abs() <= 1e-6)
}

/// The rows where the recording first shows the value of `s`: the changes of its tag to that value.
fn shows<'a>(s: &Sent, trace: &'a Trace) -> impl Iterator<Item = (u64, f64)> + 'a {
    let want = s.row.value.clone();
    let column = trace.tags.get(s.tag).map_or(&[][..], Vec::as_slice);
    (column.windows(2))
        .filter(move |w| w[0].1 != w[1].1 && is(w[1].1, &want))
        .map(|w| trace.rows[w[1].0])
}

/// What to add to the clock of the device to be on the time axis of the recording, and how many writes say so: the offset that
/// puts the most writes near a change in the recording to their value, the smallest one of equals.
// ponytail: tries every write against every change, fine for a ledger of 256 rows; cap the candidates if a tag toggles for hours
fn offset(sent: &[Sent], trace: &Trace) -> Option<(f64, usize)> {
    let gaps: Vec<Vec<f64>> = (sent.iter())
        .map(|s| shows(s, trace).map(|(_, t)| t - s.at).collect())
        .collect();
    let near = |o: f64| -> Vec<f64> {
        let close = |g: &Vec<f64>| nearest(g.iter().copied(), o, |g| *g);
        gaps.iter().filter_map(close).collect()
    };
    let count = |o: &f64| near(*o).len();
    let best = (gaps.iter().flatten().copied())
        .max_by(|a, b| (count(a).cmp(&count(b))).then(b.abs().total_cmp(&a.abs())))?;
    let mut agree = near(best);
    agree.sort_by(f64::total_cmp);
    Some((agree[agree.len() / 2], agree.len()))
}

/// The item whose `key` is nearest to `to`, when it is no more than `SLACK` away.
fn nearest<T>(items: impl Iterator<Item = T>, to: f64, key: impl Fn(&T) -> f64) -> Option<T> {
    let far = |x: &T| (key(x) - to).abs();
    items
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .filter(|x| far(x) <= SLACK)
}

/// The time of a write on the axis of the recording. When the recording shows the write, that is half a cycle before the row that
/// first shows it: the provider took it between that row and the one before. Else it is the time of the device, shifted.
fn place(s: &Sent, shift: f64, trace: &Trace) -> f64 {
    let at = s.at + shift;
    match nearest(shows(s, trace), at, |c| c.1) {
        Some((cycle, _)) => ((cycle - trace.rows[0].0) as f64 - 0.5) * trace.period(),
        None => at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers `STATUS`, then `LOG=0`.
    struct Device(Vec<String>);
    impl Requester for Device {
        fn call(&mut self, _: &[u8]) -> Result<Vec<u8>, String> {
            Ok(format!("ACK={}\0", self.0.remove(0)).into_bytes())
        }
    }

    /// Unix time of the start of the recording. The device's clock is 100 s ahead.
    const T0: f64 = 1_800_000_000.0;

    /// `rows` are `(seq, seconds since T0 on the clock of the device, tag, value, state, reason)`.
    fn answers(up: u64, rows: &[(u64, f64, &str, Json, &str, &str)]) -> Device {
        let row = |r: &(u64, f64, &str, Json, &str, &str)| {
            json!({"seq": r.0, "t_ms": ((T0 + r.1) * 1e3) as u64, "by": "eve", "via": "tui", "tag": r.2, "value": r.3,
                   "state": r.4, "reason": r.5})
        };
        let rows: Vec<Json> = rows.iter().map(row).collect();
        let status =
            json!({"name": "rtu", "uptime_ms": up * 1000, "config_sha256": "abc", "cycle": 1});
        Device(vec![status.to_string(), Json::from(rows).to_string()])
    }

    /// 60 s, one row a second from cycle 7. The valve closes in the row of second 10, the pump stops in the row of second 30.
    fn trace(start: &str) -> Trace {
        let mut csv = format!(
            "cycle,t,v,v_stale,p,p_stale{}\n",
            ["", ",_ff.start,_ff.start_stale"][start.len().min(1)]
        );
        for s in 0..=60 {
            let (v, p) = (u8::from(s < 10), u8::from(s < 30));
            csv += &format!("{},{s},{v},0,{p},0{start}\n", s + 7);
        }
        Trace::parse(&csv).unwrap()
    }

    fn map(name: &str) -> Aliases {
        let points = [("valve", "v"), ("pump", "p"), ("sp", "s")];
        Aliases {
            name: name.into(),
            points: points.map(|(a, b)| (a.to_string(), b.to_string())).into(),
            outputs: vec![],
            cycle_ms: 1000,
            logic: false,
            inputs: vec![],
            comms: vec![],
            sha256: "abc".into(),
        }
    }

    fn times(lines: &[Line]) -> Vec<(f64, String)> {
        lines
            .iter()
            .map(|l| ((l.0 * 1e3).round() / 1e3, l.1["tag"].to_string()))
            .collect()
    }

    #[test]
    fn the_recording_says_how_far_off_the_clock_of_the_device_is() {
        let rows = [
            (1, 109.3, "valve", json!(0.0), "acked", ""),
            (2, 112.0, "sp", json!(9.0), "acked", ""),
            (3, 113.0, "note", json!(1.0), "acked", LOCAL),
            (4, 114.0, "valve", json!(1.0), "rejected", "no"),
            (5, 129.4, "pump", json!(false), "acked", ""),
            (6, 190.0, "valve", json!(1.0), "acked", ""),
            (7, 191.0, "valve", json!(1.0), "no_reply", ""),
        ];
        // with no start time in the recording, the writes land in the same places
        for (start, offset) in [
            (format!(",{T0},0"), "offset -99.30"),
            (String::new(), "offset +10.00"),
        ] {
            let mut dev = answers(500, &rows);
            let maps = [map("x"), map("rtu")];
            let (lines, notes) = device(&mut dev, &maps, &trace(&start), T0 + 200.0).unwrap();
            // a write that shows is half a cycle before the row that shows it, one that does not is moved by the offset
            let want = [(9.5, "\"v\""), (12.7, "\"s\""), (29.5, "\"p\"")];
            assert_eq!(times(&lines), want.map(|(t, tag)| (t, tag.to_string())));
            assert_eq!(lines[2].1["value"], json!(false));
            assert_eq!(lines[0].1["by"], json!("eve"));
            assert_eq!(notes.len(), 1, "{notes:?}");
            for part in [
                "rtu: 3 writes",
                "1 after the recording",
                "1 stayed in the device",
                "1 refused",
                "1 no answer",
                "from 2 writes",
                offset,
            ] {
                assert!(notes[0].contains(part), "{part}: {}", notes[0]);
            }
        }
    }

    #[test]
    fn a_write_that_an_earlier_provider_took_is_left_out() {
        // the provider began 7 s before the recording, which opens with the valve and the pump at 1
        let rows = [
            (1, -20.0, "pump", json!(false), "acked", ""),
            (2, -19.0, "valve", json!(1.0), "acked", ""),
            (3, -18.0, "valve", json!(0.0), "acked", ""),
            (4, -17.0, "sp", json!(3.0), "acked", ""),
            // the device kept these while no provider ran, and the new one took them: the recording opens with their values
            (5, -9.0, "valve", json!(1.0), "acked", ""),
            (6, -8.0, "pump", json!(true), "acked", ""),
            (7, -5.0, "sp", json!(4.0), "acked", ""),
            (8, 9.4, "valve", json!(0.0), "acked", ""),
        ];
        let start = format!(",{T0},0");
        let maps = [map("rtu")];
        let of = |rows| device(&mut answers(500, rows), &maps, &trace(&start), T0 + 60.0).unwrap();
        let (lines, notes) = of(&rows);
        let want = [
            (-8.4, "\"v\""),
            (-7.4, "\"p\""),
            (-4.4, "\"s\""),
            (9.5, "\"v\""),
        ];
        assert_eq!(times(&lines), want.map(|(t, tag)| (t, tag.to_string())));
        let why = "left out: 4 from before the provider of the recording started";
        assert!(
            notes[0].contains("rtu: 4 writes") && notes[0].contains(why),
            "{notes:?}"
        );
        // a write from after the start says what the recording opens with, so an older one of the same value does not
        let (lines, _) = of(&[
            (1, -9.0, "valve", json!(1.0), "acked", ""),
            (2, -5.0, "valve", json!(1.0), "acked", ""),
        ]);
        assert_eq!(times(&lines), [(-5.0, "\"v\"".to_string())]);
    }

    #[test]
    fn what_the_ledger_cannot_say_is_a_warning() {
        let rows = [(300, 5.0, "s", json!(9.0), "acked", "")];
        let start = format!(",{T0},0");
        // up for 50 s at second 60: it started 10 s into the recording
        let (lines, notes) =
            device(&mut answers(50, &rows), &[], &trace(&start), T0 + 60.0).unwrap();
        assert_eq!(times(&lines), [(5.0, "\"s\"".to_string())]);
        let all = notes.join("\n");
        for part in [
            "299 writes are no longer",
            "it started after the recording began",
            "no --map",
            "taken as 0",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
        let mut other = map("rtu");
        other.sha256 = "def".into();
        let (_, notes) =
            device(&mut answers(61, &[]), &[other], &trace(&start), T0 + 60.0).unwrap();
        assert!(
            notes.len() == 2 && notes[1].contains("not the config.xml that the device loaded"),
            "{notes:?}"
        );
    }

    #[test]
    fn the_name_of_a_device_cannot_draw_on_the_terminal() {
        let dirty = "rtu\x1b[2K\nWARN x";
        let dev = |rows: Json| {
            let status = json!({"name": dirty, "uptime_ms": 1000, "config_sha256": "abc"});
            Device(vec![status.to_string(), rows.to_string()])
        };
        let row = json!([{"seq": 9, "t_ms": T0 as u64 * 1000 + 5000, "by": "e", "via": "tui", "tag": "valve", "value": 9.0,
            "state": "acked", "reason": ""}]);
        let start = format!(",{T0},0");
        for maps in [vec![], vec![map(dirty)]] {
            let (lines, notes) =
                device(&mut dev(row.clone()), &maps, &trace(&start), T0 + 60.0).unwrap();
            assert_eq!(lines[0].1["rtu"], json!(dirty), "JSON has its own escapes");
            assert!(notes.len() > 2 - maps.len(), "{notes:?}");
            for n in notes {
                assert!(n.contains("rtu?[2K?WARN x: "), "{n}");
                assert!(!n.contains(char::is_control), "{n:?}");
            }
        }
        let e = device(&mut dev(json!([])), &[map("x")], &trace(&start), T0).unwrap_err();
        assert!(!e.contains(char::is_control), "{e:?}");
        let e = device(&mut dev(row), &[], &trace(""), T0).unwrap_err();
        assert!(!e.contains(char::is_control), "{e:?}");
        struct Junk;
        impl Requester for Junk {
            fn call(&mut self, _: &[u8]) -> Result<Vec<u8>, String> {
                Ok(b"ERR=\x1b[2K\0".to_vec())
            }
        }
        let e = device(&mut Junk, &[], &trace(""), T0).unwrap_err();
        assert!(!e.contains(char::is_control), "{e:?}");
    }

    #[test]
    fn a_device_that_cannot_be_placed_is_an_error() {
        let rows = [(1, 5.0, "s", json!(9.0), "acked", "")];
        let of = |maps: &[Aliases]| {
            device(&mut answers(50, &rows), maps, &trace(""), T0 + 60.0).unwrap_err()
        };
        assert!(of(&[map("x")]).contains("no --map is the config.xml of `rtu`"));
        assert!(of(&[]).contains("has no start time"));
        let e = device(&mut Device(vec!["pump:1,".into()]), &[], &trace(""), T0).unwrap_err();
        assert!(e.contains("bad STATUS reply"), "{e}");
    }
}
