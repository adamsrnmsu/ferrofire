//! `ferrofire top --opc URL`: the nodes of an OPC UA server (`ns=2`) as the rows of the top screen, as `--fd` does for a field
//! device. A source thread reads every node four times a second. With `--write`, the write prompt sends `WRITE=node:value`
//! lines that the thread writes as a `Double`. A node with a Bad status sends no value, so it ages and turns stale, and the
//! status shows once in the log pane.

use super::client;
use crate::top::{report, written_tag, Kind, Msg, EVERY};
use crate::tui::Writer;
use opcua::client::Session;
use opcua::types::{DataValue, NodeId, StatusCode, Variant};
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Instant;

/// The row name of a node: the string id for a gateway node (`ns=2;s=level` is `level`), else the node id.
pub(crate) fn name(id: &NodeId) -> String {
    let s = id.to_string();
    s.strip_prefix("ns=2;s=").unwrap_or(&s).to_string()
}

/// The node and number of a `...;WRITE=node:value` request.
fn parse_write(request: &str) -> Option<(String, f64)> {
    let (_, w) = request.split_once("WRITE=")?;
    let (node, v) = w.rsplit_once(':')?;
    Some((node.to_string(), v.parse().ok()?))
}

/// One poll's values as `Msg`s ending in a `Frame`. A Bad node is logged when its status changes and sends no value.
fn cycle(
    ids: &[NodeId],
    vals: &[DataValue],
    now: f64,
    seen: &mut BTreeMap<String, StatusCode>,
    tx: &Sender<Msg>,
) {
    for (id, dv) in ids.iter().zip(vals) {
        let (n, status) = (name(id), dv.status());
        let before = seen.insert(n.clone(), status);
        if before.is_none() {
            let _ = tx.send(Msg::Kind(n.clone(), Kind::Analog));
        }
        if before != Some(status) && !status.is_good() {
            let _ = tx.send(Msg::Log(format!("Warn: {n}: {status}")));
        }
        if let (true, Some(Variant::Double(value))) = (status.is_good(), &dv.value) {
            let _ = tx.send(Msg::Tag {
                name: n,
                value: *value,
                at: now,
            });
        }
    }
    let _ = tx.send(Msg::Frame);
}

/// One write: a refusal or a failure goes to the screen.
async fn send_write(session: &Session, id: u64, request: &str, tx: &Sender<Msg>) {
    let tag = written_tag(request);
    let done = match parse_write(request) {
        Some((node, v)) => match client::parse_node(&node) {
            Ok(n) => client::write(session, &n, v).await,
            Err(e) => Err(e),
        },
        None => Err(format!("bad write request: {request}")),
    };
    let why = match done {
        Ok(s) if s.is_good() => return,
        Ok(s) => s.to_string(),
        Err(e) => e,
    };
    let _ = tx.send(Msg::Log(format!("Warn: write failed: {why}")));
    let _ = tx.send(Msg::WriteFailed(id, tag, why));
}

async fn poll(
    session: &Session,
    ids: Vec<NodeId>,
    t0: Instant,
    tx: Sender<Msg>,
    writes: Option<Receiver<String>>,
) {
    let (mut seen, mut last, mut sent) = (BTreeMap::new(), String::new(), 0);
    loop {
        let now = t0.elapsed().as_secs_f64();
        let fail = match client::read(session, &ids).await {
            Ok(vals) => {
                cycle(&ids, &vals, now, &mut seen, &tx);
                None
            }
            Err(e) => Some(e),
        };
        report(fail, &mut last, &tx);
        while let Some(w) = &writes {
            match w.try_recv() {
                Ok(r) => {
                    sent += 1;
                    send_write(session, sent, &r, &tx).await;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        tokio::time::sleep(EVERY).await;
    }
}

/// Connect to `url`, list its nodes and poll them in a thread; with `write`, open the write channel.
pub fn start(
    url: &str,
    write: bool,
    by: String,
    t0: Instant,
    tx: Sender<Msg>,
) -> Result<Option<Writer>, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let (session, ids) = rt.block_on(async {
        let (session, handle) = client::connect(url, "ferrofire-top", client::WAIT).await?;
        match client::ls(&session).await {
            Ok(ids) => Ok((session, ids)),
            Err(e) => {
                client::bye(session, handle).await;
                Err(e)
            }
        }
    })?;
    let (w, rx) = match write {
        true => {
            let (w, rx) = std::sync::mpsc::channel();
            (Some(Writer { tx: w, by }), Some(rx))
        }
        false => (None, None),
    };
    std::thread::spawn(move || rt.block_on(poll(&session, ids, t0, tx, rx)));
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_gateway_node_shows_by_its_bare_name() {
        assert_eq!(name(&NodeId::new(2, "level")), "level");
        assert_eq!(name(&NodeId::new(2, 7u32)), "ns=2;i=7");
    }

    #[test]
    fn a_write_request_gives_node_and_number() {
        assert_eq!(
            parse_write("VIA=tui;BY=a;WRITE=ns=2;i=7:-1.5"),
            Some(("ns=2;i=7".into(), -1.5))
        );
        assert_eq!(parse_write("WRITE=x:y"), None);
        assert_eq!(parse_write("WRITE=x"), None);
        assert_eq!(parse_write("x:1"), None);
    }

    #[test]
    fn a_poll_sends_good_doubles_and_logs_a_bad_status_once() {
        let ids = [
            NodeId::new(2, "a"),
            NodeId::new(2, "b"),
            NodeId::new(2, "c"),
        ];
        let bad = DataValue {
            status: Some(StatusCode::BadWaitingForInitialData),
            ..Default::default()
        };
        let vals = [DataValue::new_now(1.5), bad, DataValue::new_now(true)];
        let (tx, rx) = channel();
        let mut seen = BTreeMap::new();
        cycle(&ids, &vals, 3.0, &mut seen, &tx);
        cycle(&ids, &vals, 4.0, &mut seen, &tx);
        let got: Vec<String> = rx
            .try_iter()
            .map(|m| match m {
                Msg::Kind(n, k) => format!("kind {n} {k:?}"),
                Msg::Tag { name, value, at } => format!("tag {name} {value} {at}"),
                Msg::Log(l) => l,
                Msg::Frame => "frame".into(),
                _ => "other".into(),
            })
            .collect();
        assert_eq!(
            got,
            [
                "kind a Analog",
                "tag a 1.5 3",
                "kind b Analog",
                "Warn: b: BadWaitingForInitialData",
                "kind c Analog",
                "frame",
                "tag a 1.5 4",
                "frame",
            ]
        );
    }
}
