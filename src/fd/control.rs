//! The control port (`field-device --control`): the stock command interface (`QUERY`, `READ`, `WRITE`) over every tag of the device,
//! plus three verbs of our own (spec 9.1). `STATUS` and `LOG=<seq>` read the device; `BY=<name>;` in front of a command labels who
//! sent it. A write goes into the store's queue like any protocol write and gets a ledger entry (`via: tui`). Off by default, and
//! it has no authentication: `BY=` is a label only.

use super::cmdif::{self, Points};
use super::ledger::Entry;
use super::store::{Store, WriteError};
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
    json!({
        "seq": e.seq, "t_ms": e.t_ms, "by": e.by, "via": e.via, "tag": e.tag,
        "value": value, "state": e.state, "reason": e.reason,
    })
}

fn ack(body: Json) -> Vec<u8> {
    crate::bennu::with_nul(format!("ACK={body}"))
}

/// What the device says about itself.
pub struct Device {
    pub name: String,
    pub store: Store,
    pub started: Instant,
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
            ("STATUS", _) => ack(self.status()),
            ("LOG", seq) => match seq.parse::<u64>() {
                Ok(seq) => ack(Json::Array(
                    self.store.log_since(seq).iter().map(entry).collect(),
                )),
                Err(_) => {
                    crate::bennu::with_nul(format!("ERR=LOG needs a sequence number, not '{seq}'"))
                }
            },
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

    fn status(&self) -> Json {
        let h = self.store.health();
        json!({
            "name": self.name, "cycle": h.cycles, "provider_ok": h.provider_ok, "queued": h.queued,
            "tags": h.tags, "uptime_ms": self.started.elapsed().as_millis() as u64,
        })
    }
}

/// Serve the control port at `endpoint` until `stop`.
pub async fn serve(endpoint: String, name: String, store: Store, stop: CancellationToken) {
    let dev = std::sync::Arc::new(Device {
        name,
        store,
        started: Instant::now(),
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
