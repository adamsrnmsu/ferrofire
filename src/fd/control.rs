//! The control port (`field-device --control`): the stock command interface (`QUERY`, `READ`, `WRITE`) over every tag of the device,
//! plus verbs of our own (spec 9.1). `STATUS`, `POINTS` and `LOG=<seq>` read the device; `REOPEN=<name>;<key>=<value>...` moves a named
//! Modbus client connection (only with `<control reopen="true"/>`); `REWIND=<plant time>` puts the device back to an earlier moment
//! (only with `<control rewind="true"/>`); `BY=<name>;` in front of a command labels who sent it. A write goes into the store's queue like any protocol write and gets a ledger entry (`via: tui`). Off by default, and
//! it has no authentication: `BY=` is a label only.

use super::cmdif::{self, Points};
use super::ledger::Entry;
use super::store::{Changes, Store, WriteError};
use crate::model::Value;
use serde_json::{json, Value as Json};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

/// Where a bare `--control` binds.
pub const DEFAULT: &str = "tcp://127.0.0.1:1340";

/// The label of a write that came with no `BY=`.
const NOBODY: &str = "control";

/// The longest request line the port reads, and the longest `BY=` label. The port has no authentication, so a peer
/// must not grow the ledger (256 entries, each with its `by`) or the replies without bound.
const MAX_LINE: usize = 1024;
const MAX_BY: usize = 32;
/// The settings `REOPEN=` may change, each named as its config element.
const REOPEN_KEYS: [&str; 5] = ["endpoint", "baud", "parity", "stop-bits", "framing"];

/// `by` as a label: letters, digits and `._-`, at most `MAX_BY` of them.
pub(crate) fn label(by: &str) -> String {
    (by.chars())
        .filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c))
        .take(MAX_BY)
        .collect()
}

/// `key<text>;` at the front of `line`: the text and what follows.
fn prefix<'a>(line: &'a str, key: &str) -> Option<(&'a str, &'a str)> {
    line.strip_prefix(key)?.split_once(';')
}

/// `BY=<name>;` and `VIA=<client>;` in front of a command, each at most once and in either order: the label of the write, the
/// client (`tui`, or `control` for any other text and for none), and the command.
fn labels(line: &str) -> (String, &'static str, &str) {
    let (mut by, mut via, mut rest) = (None, None, line);
    for _ in 0..2 {
        match (prefix(rest, "BY="), prefix(rest, "VIA=")) {
            (Some((v, r)), _) if by.is_none() => (by, rest) = (Some(v), r),
            (_, Some((v, r))) if via.is_none() => (via, rest) = (Some(v), r),
            _ => break,
        }
    }
    let via = if via == Some("tui") { "tui" } else { NOBODY };
    (label(by.unwrap_or(NOBODY)), via, rest)
}

/// The connection name and the settings of `<name>;<key>=<value>;...`, the keys from `REOPEN_KEYS`, each at most once.
fn reopen_args(rest: &str) -> Result<(&str, Changes), String> {
    let mut parts = rest.split(';');
    let name = parts.next().unwrap_or("");
    let mut changes = Changes::new();
    for part in parts {
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        if !REOPEN_KEYS.contains(&key) || changes.iter().any(|(k, _)| k == key) {
            return Err(format!(
                "REOPEN takes {}, each once, not `{}`",
                REOPEN_KEYS.join(", "),
                crate::hint::show(key)
            ));
        }
        changes.push((key.into(), value.into()));
    }
    Ok((name, changes))
}

/// Every tag of the device as stock's command interface sees it, writes labelled `by`.
struct StorePoints<'a> {
    store: &'a Store,
    by: &'a str,
    via: &'static str,
}

impl Points for StorePoints<'_> {
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.store.snapshot().into_iter().map(|(t, _)| t).collect();
        names.sort();
        names
    }

    fn has(&self, tag: &str) -> bool {
        self.store.get(tag).is_some()
    }

    async fn read(&self, tag: &str) -> Result<Value, String> {
        self.store.get(tag).ok_or_else(|| "no such tag".into())
    }

    async fn write(&self, tag: &str, v: Value) -> Result<(), String> {
        self.store
            .write_via(tag, v, self.by, self.via)
            .map_err(|e| match e {
                WriteError::UnknownTag => "no such tag".into(),
                WriteError::WrongKind => {
                    let kind = self
                        .store
                        .kind(tag)
                        .map(|k| format!("{k:?}").to_lowercase());
                    format!("the tag is {}", kind.unwrap_or_default())
                }
            })
    }
}

fn entry(e: &Entry) -> Json {
    let value = match e.value {
        Value::Binary(b) => json!(b),
        Value::Analog(x) => json!(x), // NaN and infinity become null
    };
    let mut row = json!({
        "seq": e.seq, "t_ms": e.t_ms, "by": e.by, "via": e.via, "tag": e.tag,
        "value": value, "state": e.state, "reason": e.reason,
    });
    if let Some(r) = e.repeat {
        row["first"] = json!(r.first);
        row["count"] = json!(r.count);
    }
    row
}

fn ack(body: Json) -> Vec<u8> {
    crate::bennu::with_nul(format!("ACK={body}"))
}

/// The reply to a verb that changes the device itself, with one log line for every use, refused ones too.
fn logged(line: &str, by: &str, done: Result<String, String>) -> Vec<u8> {
    // the whole request (`show` would cut a long path), one line
    let said = line.replace(char::is_control, "?");
    let (Ok(how) | Err(how)) = &done;
    tracing::warn!("control: {said} by {by}: {how}");
    crate::bennu::with_nul(match done {
        Ok(how) => format!("ACK={how}"),
        Err(why) => format!("ERR={why}"),
    })
}

/// What the device says about itself.
pub struct Device {
    pub name: String,
    pub store: Store,
    pub started: Instant,
    /// `<control reopen="true"/>`: whether `REOPEN=` is taken.
    pub reopen: bool,
    /// Of the config file the device loaded; `STATUS` tells it as `config_sha256`.
    pub config_sha256: Option<String>,
}

impl Device {
    /// The whole reply to one request line (NUL included).
    pub async fn reply(&self, line: &str) -> Vec<u8> {
        if line.len() > MAX_LINE {
            return crate::bennu::with_nul(format!("ERR=a request is at most {MAX_LINE} bytes"));
        }
        let (by, via, line) = labels(line);
        let by = by.as_str();
        match line.split_once('=').unwrap_or((line, "")) {
            ("REOPEN", rest) => logged(line, by, self.reopen(rest).await),
            ("REWIND", rest) => logged(line, by, self.rewind(rest).await),
            ("STATUS", _) => ack(self.status()),
            ("POINTS", _) => ack(self.store.points().into_iter().collect()),
            ("LOG", seq) => self.log(seq),
            _ => {
                cmdif::reply(
                    line,
                    &StorePoints {
                        store: &self.store,
                        by,
                        via,
                    },
                )
                .await
            }
        }
    }

    fn log(&self, seq: &str) -> Vec<u8> {
        match seq.parse() {
            Ok(seq) => ack(self.store.log_since(seq).iter().map(entry).collect()),
            Err(_) => {
                crate::bennu::with_nul(format!("ERR=LOG needs a sequence number, not '{seq}'"))
            }
        }
    }

    /// `REWIND=<plant time>`: the plant time of the moment the device is at now.
    async fn rewind(&self, rest: &str) -> Result<String, String> {
        let shown = crate::hint::show(rest);
        let to = rest.parse().ok().filter(|t: &f64| t.is_finite());
        let to =
            to.ok_or_else(|| format!("REWIND needs a plant time in seconds, not `{shown}`"))?;
        let landed = self.store.ask_rewind(to)?.await;
        let at = landed.map_err(|_| "the device stopped, or a newer REWIND came")??;
        Ok(format!("{at:.3}"))
    }

    async fn reopen(&self, rest: &str) -> Result<String, String> {
        if !self.reopen {
            return Err(r#"REOPEN is off: the config needs <control reopen="true"/>"#.into());
        }
        let (name, changes) = reopen_args(rest)?;
        let found = self.store.reopeners(name);
        let shown = crate::hint::show(name);
        match found.as_slice() {
            [one] => Ok(match one(changes).await? {
                true => format!("Reopened {shown}: connected"),
                false => format!("Reopened {shown}: not connected"),
            }),
            [] => Err(format!("no Modbus client connection is named `{shown}`")),
            _ => Err(format!("more than one connection is named `{shown}`")),
        }
    }

    fn status(&self) -> Json {
        let h = self.store.health();
        let span = self.store.rewind_span();
        let waits = !self.store.with_plant();
        let span = span.map(|(from, to)| json!({"from": from, "to": to, "waits": waits}));
        json!({
            "name": self.name, "cycle": h.cycles, "provider_ok": h.provider_ok, "queued": h.queued,
            "tags": h.tags, "uptime_ms": self.started.elapsed().as_millis() as u64,
            "config_sha256": self.config_sha256, "rewind": span, "contacts": self.store.contacts(),
        })
    }
}

/// Serve the control port at `endpoint` until `stop`.
pub async fn serve(
    endpoint: String,
    name: String,
    store: Store,
    reopen: bool,
    config_sha256: Option<String>,
    stop: CancellationToken,
) {
    let dev = std::sync::Arc::new(Device {
        name,
        store,
        started: Instant::now(),
        reopen,
        config_sha256,
    });
    cmdif::serve_with(&endpoint, stop, move |line| {
        let dev = dev.clone();
        async move { dev.reply(&line).await }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fd::ledger::State;
    use crate::fd::store::Layout;
    use crate::model::Kind;

    fn device() -> Device {
        let store = Store::new(Layout {
            points: vec![
                ("p.a".into(), Kind::Analog, Some(0)),
                ("p.b".into(), Kind::Binary, Some(0)),
            ],
            external: vec![("ta".into(), "p.a".into()), ("tb".into(), "p.b".into())],
            internal: vec![],
        });
        Device {
            name: "rtu".into(),
            store,
            started: Instant::now(),
            reopen: false,
            config_sha256: None,
        }
    }

    async fn say(d: &Device, line: &str) -> String {
        String::from_utf8(d.reply(line).await).unwrap()
    }

    fn json_of(reply: &str) -> Json {
        serde_json::from_str(reply.strip_prefix("ACK=").unwrap().trim_end_matches('\0')).unwrap()
    }

    #[tokio::test]
    async fn store_points_write_queues_and_adds_ledger() {
        let d = device();
        assert_eq!(say(&d, "WRITE=ta:2.5").await, "ACK=Wrote tag ta -- 2.5\0");
        assert_eq!(d.store.queued("ta"), Some(Value::Analog(2.5)));
        let log = d.store.log_since(0);
        assert_eq!(
            (log.len(), log[0].via, log[0].by.as_str()),
            (1, "control", "control")
        );
        assert_eq!((log[0].tag.as_str(), log[0].state), ("ta", State::Queued));
    }

    #[tokio::test]
    async fn bad_tag_and_wrong_kind_give_err() {
        let d = device();
        assert_eq!(
            say(&d, "WRITE=zz:1").await,
            "ERR=Client does not have a mapping for tag 'zz'\0"
        );
        assert_eq!(
            say(&d, "WRITE=tb:2").await,
            "ERR=Failed writing tag 'tb': the tag is binary\0"
        );
        assert_eq!(
            say(&d, "WRITE=ta:true").await,
            "ERR=Failed writing tag 'ta': the tag is analog\0"
        );
        assert!(
            d.store.log_since(0).is_empty(),
            "a refused write leaves no entry"
        );
    }

    #[tokio::test]
    async fn status_and_log_verbs_parse() {
        let d = device();
        let s = json_of(&say(&d, "STATUS").await);
        assert_eq!(
            (
                s["name"].as_str(),
                s["cycle"].as_u64(),
                s["provider_ok"].as_bool()
            ),
            (Some("rtu"), Some(0), Some(false))
        );
        assert_eq!(
            (s["queued"].as_u64(), s["tags"].as_u64()),
            (Some(0), Some(2))
        );
        assert!(s["uptime_ms"].is_u64());
        assert_eq!(json_of(&say(&d, "STATUS=").await)["name"], "rtu");
        assert_eq!(s["contacts"], json!([]));
        d.store.met("modbus", "::ffff:10.0.0.9".parse().unwrap());
        let c = json_of(&say(&d, "STATUS").await)["contacts"][0].clone();
        assert_eq!(
            (&c["from"], &c["via"], &c["count"]),
            (&json!("10.0.0.9"), &json!("modbus"), &json!(1))
        );
        assert_eq!(c["first_ms"], c["t_ms"]);
        say(&d, "WRITE=ta:1").await;
        say(&d, "WRITE=tb:true").await;
        d.store.cycle_done(true);
        assert_eq!(json_of(&say(&d, "STATUS").await)["queued"], 2);
        let all = json_of(&say(&d, "LOG=0").await);
        assert_eq!(all.as_array().unwrap().len(), 2);
        assert_eq!(
            (
                all[0]["seq"].as_u64(),
                all[0]["tag"].as_str(),
                all[0]["value"].as_f64()
            ),
            (Some(1), Some("ta"), Some(1.0))
        );
        assert_eq!(
            (
                all[1]["value"].as_bool(),
                all[1]["state"].as_str(),
                all[1]["via"].as_str()
            ),
            (Some(true), Some("queued"), Some("control"))
        );
        assert!(all[0]["t_ms"].as_u64().unwrap() > 0 && all[0]["reason"] == "");
        let newer = json_of(&say(&d, "LOG=1").await);
        assert_eq!(
            (newer.as_array().unwrap().len(), newer[0]["seq"].as_u64()),
            (1, Some(2))
        );
        assert_eq!(json_of(&say(&d, "LOG=2").await), json!([]));
        assert_eq!(
            say(&d, "LOG=x").await,
            "ERR=LOG needs a sequence number, not 'x'\0"
        );
        assert_eq!(
            say(&d, "LOG").await,
            "ERR=LOG needs a sequence number, not ''\0"
        );
    }

    #[tokio::test]
    async fn rewind_is_off_by_default_and_answers_with_the_moment_it_landed_on() {
        use crate::fd::store::Memory;
        let d = device();
        let off = "ERR=REWIND is off: the config needs <control rewind=\"true\"/>\0";
        assert_eq!(say(&d, "REWIND=1").await, off);
        assert!(json_of(&say(&d, "STATUS").await)["rewind"].is_null());

        d.store.allow_rewind();
        let span = json_of(&say(&d, "STATUS").await)["rewind"].clone();
        assert_eq!(span, json!({"from": null, "to": null, "waits": false}));
        for bad in ["REWIND=", "REWIND=true", "REWIND=nan", "REWIND"] {
            let r = say(&d, bad).await;
            assert!(
                r.starts_with("ERR=REWIND needs a plant time in seconds"),
                "{r}"
            );
        }
        for t in [1.25, 2.5] {
            d.store.publish_all([("p.a", t)], 0, Some((t, 0)));
            d.store.keep_moment(|| Memory {
                timers: vec![],
                ladder: None,
            });
        }
        let span = json_of(&say(&d, "STATUS").await)["rewind"].clone();
        assert_eq!(span, json!({"from": 1.25, "to": 2.5, "waits": false}));
        let scan = |d: &Device| {
            let s = d.store.clone();
            tokio::task::spawn_blocking(move || {
                let t = Instant::now();
                while !s.rewind_asked() {
                    assert!(t.elapsed().as_secs() < 10, "nobody asked");
                    std::thread::yield_now();
                }
                s.go_back(|_| ());
            })
        };
        let t = scan(&d);
        assert_eq!(say(&d, "BY=ann;REWIND=1.25").await, "ACK=1.250\0");
        t.await.unwrap();
        assert_eq!(d.store.get_f64("ta"), Some(1.25));
        let waits = json_of(&say(&d, "STATUS").await)["rewind"]["waits"].clone();
        assert_eq!(waits, true, "for the plant to go back too");
        let t = scan(&d);
        assert!(say(&d, "REWIND=0.5").await.starts_with("ERR=no checkpoint"));
        t.await.unwrap();
        // a newer request takes the place of one the scan thread did not see yet
        let mut newer = std::pin::pin!(say(&d, "REWIND=0.5"));
        let old = tokio::select! {
            biased;
            old = say(&d, "REWIND=1.25") => old,
            _ = &mut newer => unreachable!(),
        };
        assert!(old.contains("a newer REWIND came"), "{old}");
    }

    #[tokio::test]
    async fn a_repeated_write_is_in_the_log_with_its_count() {
        let d = Device {
            store: Store::new(Layout {
                internal: vec![("n".into(), Value::Analog(0.0))],
                ..Layout::default()
            }),
            ..device()
        };
        for _ in 0..2 {
            say(&d, "WRITE=n:0").await;
        }
        let log = json_of(&say(&d, "LOG=0").await);
        assert_eq!(log.as_array().unwrap().len(), 1);
        assert_eq!((&log[0]["seq"], &log[0]["first"]), (&json!(2), &json!(1)));
        assert_eq!(log[0]["count"], 2);
        say(&d, "WRITE=n:1").await;
        let real = json_of(&say(&d, "LOG=2").await);
        assert!(real[0].get("count").is_none() && real[0].get("first").is_none());
    }

    #[tokio::test]
    async fn nan_value_is_null_in_the_log() {
        let d = device();
        say(&d, "WRITE=ta:nan").await;
        assert!(json_of(&say(&d, "LOG=0").await)[0]["value"].is_null());
    }

    #[tokio::test]
    async fn by_prefix_sets_the_label_and_default_is_control() {
        let d = device();
        say(&d, "BY=ann;WRITE=ta:1").await;
        say(&d, "WRITE=ta:2").await;
        say(&d, "BY=;WRITE=ta:3").await;
        say(&d, "BY=bob;READ=ta").await;
        let by: Vec<_> = d.store.log_since(0).into_iter().map(|e| e.by).collect();
        assert_eq!(by, ["ann", "control", ""]);
        assert!(say(&d, "BY=ann;STATUS").await.starts_with("ACK={"));
        assert_eq!(say(&d, "BY=ann;READ=ta").await, "ACK=ta:0.000000\0");
    }

    #[tokio::test]
    async fn a_peer_cannot_grow_the_ledger_with_long_lines_or_labels() {
        let d = device();
        let long = format!("WRITE=ta:{}", "1".repeat(MAX_LINE));
        assert!(say(&d, &long).await.starts_with("ERR=a request is at most"));
        say(&d, &format!("BY={};WRITE=ta:1", "x y<>".repeat(40))).await;
        say(&d, "BY=a.b_c-d;WRITE=ta:2").await;
        // a line of exactly MAX_LINE bytes is read
        let pad = "x".repeat(MAX_LINE - "READ=".len());
        assert!(!say(&d, &format!("READ={pad}")).await.contains("at most"));
        let by = d.store.log_since(0)[0].by.clone();
        assert_eq!(d.store.log_since(0)[1].by, "a.b_c-d");
        assert_eq!(by, "xy".repeat(40).chars().take(MAX_BY).collect::<String>());
    }

    #[tokio::test]
    async fn via_prefix_names_the_client_and_default_is_control() {
        let d = device();
        say(&d, "WRITE=ta:1").await;
        say(&d, "VIA=tui;WRITE=ta:2").await;
        say(&d, "BY=ann;VIA=tui;WRITE=ta:3").await;
        say(&d, "VIA=tui;BY=bob;WRITE=ta:4").await;
        say(&d, "VIA=modbus;WRITE=ta:5").await; // a label we do not know: a peer cannot pose as a protocol
        let got: Vec<_> = (d.store.log_since(0).into_iter())
            .map(|e| (e.by, e.via))
            .collect();
        let want = |b: &str, v| (b.to_string(), v);
        assert_eq!(
            got,
            [
                want("control", "control"),
                want("control", "tui"),
                want("ann", "tui"),
                want("bob", "tui"),
                want("control", "control"),
            ]
        );
        assert_eq!(say(&d, "VIA=tui;VIA=tui;WRITE=ta:6").await, UNKNOWN);
    }

    #[tokio::test]
    async fn unknown_verb_returns_stock_malformed() {
        let d = device();
        assert_eq!(say(&d, "NOPE").await, cmdif_malformed());
        assert_eq!(say(&d, "BY=ann").await, UNKNOWN, "no ; means no prefix");
        assert_eq!(
            say(&d, "status").await,
            cmdif_malformed(),
            "verbs are upper case"
        );
        assert_eq!(
            say(&d, "FOO=1").await,
            "ERR=Unknown command type (must be QUERY|READ|WRITE)\0"
        );
    }

    #[tokio::test]
    async fn reopen_is_off_by_default_and_takes_one_name_and_a_closed_list() {
        let mut d = device();
        let off = say(&d, "REOPEN=c;baud=1").await;
        assert!(off.starts_with("ERR=REOPEN is off"), "{off}");
        d.reopen = true;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let log = seen.clone();
        let fake: crate::fd::store::Reopen = std::sync::Arc::new(move |changes| {
            let log = log.clone();
            Box::pin(async move {
                log.lock().unwrap().push(changes);
                let n = log.lock().unwrap().len();
                match n {
                    3 => Err("no".into()),
                    n => Ok(n == 1),
                }
            })
        });
        d.store.add_reopen("c".into(), fake.clone());
        assert_eq!(
            say(&d, "BY=ann;REOPEN=c;baud=19200;endpoint=/dev/ttyS1").await,
            "ACK=Reopened c: connected\0"
        );
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            seen.lock().unwrap()[0],
            [pair("baud", "19200"), pair("endpoint", "/dev/ttyS1")]
        );
        assert_eq!(say(&d, "REOPEN=c").await, "ACK=Reopened c: not connected\0");
        assert_eq!(say(&d, "REOPEN=c").await, "ERR=no\0");
        for bad in ["REOPEN=c;unit-id=2", "REOPEN=c;baud=1;baud=2", "REOPEN=c;"] {
            let r = say(&d, bad).await;
            assert!(
                r.starts_with("ERR=REOPEN takes endpoint, baud"),
                "{bad}: {r}"
            );
        }
        assert_eq!(
            seen.lock().unwrap().len(),
            3,
            "a refused request calls nothing"
        );
        assert!(say(&d, "REOPEN=x")
            .await
            .starts_with("ERR=no Modbus client"));
        d.store.add_reopen("c".into(), fake);
        assert!(say(&d, "REOPEN=c").await.starts_with("ERR=more than one"));
    }

    #[test]
    fn a_reopen_is_logged_on_one_line_with_its_label() {
        let d = device();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let log = crate::fd::unread::tests::capture(|| {
            rt.block_on(say(&d, "BY=ann;REOPEN=c;endpoint=a\nb"));
        });
        let want = "control: REOPEN=c;endpoint=a?b by ann: REOPEN is off";
        assert!(log.contains(want), "{log}");
    }

    const UNKNOWN: &str = "ERR=Unknown command type (must be QUERY|READ|WRITE)\0";

    fn cmdif_malformed() -> String {
        "ERR=Malformed request (must be QUERY=|READ=tag|WRITE=tag:value)\0".into()
    }

    #[tokio::test]
    async fn plain_write_still_works() {
        let d = device();
        assert_eq!(say(&d, "QUERY=").await, "ACK=ta,tb,\0");
        assert_eq!(say(&d, "write=tb:true").await, "ACK=Wrote tag tb -- true\0");
        assert_eq!(
            say(&d, "READ=zz").await,
            "ERR=Client does not have a mapping for tag 'zz'\0"
        );
    }
}
