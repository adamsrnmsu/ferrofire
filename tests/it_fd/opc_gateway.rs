//! The self-test scenarios of the Python gateway (`_self_test`, `_self_test_dnp3`) against `ferrofire opc` (docs/opc-gateway-spec.md
//! section 11): the gateway is the translated field device, the RTUs are our own Modbus server and DNP3 outstation in the same
//! process, the client is async-opcua. A tap between gateway and RTU shows the bytes on the wire.

use crate::common;

use common::clients::*;
use common::modbus::{frame, good};
use common::opcua::{bye, connect, read, until_shows, write};
use ferrofire::fd::proto::dnp3::link::{self, Parse};
use ferrofire::model::Value::Analog;
use ferrofire::opc::{config::Config, translate::translate};
use opcua::types::{DataValue, StatusCode, VariableId, Variant};
use std::time::Duration;

const S: fn(u64) -> Duration = Duration::from_secs;

/// The gateway for the JSON `cfg`: translated and run as `ferrofire opc` runs it.
fn gateway(cfg: &str) -> Device {
    let (xml, warnings) = translate(&Config::parse(cfg).unwrap());
    assert!(
        warnings.iter().all(|w| w.contains("rounded up")),
        "{warnings:?}"
    );
    device(&xml)
}

fn close_tol(v: &DataValue, want: f64, tol: f64) -> bool {
    matches!(v.value, Some(Variant::Double(d)) if (d - want).abs() < tol) && v.status().is_good()
}

/// Modbus: a raw count over [0, 1000] steps by 1000/65535, so 0.1 is the Python tolerance.
fn close(v: &DataValue, want: f64) -> bool {
    close_tol(v, want, 0.1)
}

/// The status node of an RTU (z9mh.17): `want` (1 ok, 0 lost) with status Good, so that a client that ignores status codes sees it.
fn comms(v: &DataValue, want: f64) -> bool {
    close_tol(v, want, 0.0001)
}

// ------------------------------------------------------------------ Modbus

/// The fake RTU: input registers 30000 to 30006, holding register 40000 (the gate command), over 0..1000.
fn modbus_rtu(port: u16) -> Device {
    let regs: String = (0..7)
        .map(|i| format!("<internal-tag><name>ir{i}</name><value>0</value></internal-tag>"))
        .collect();
    let map: String = (0..7)
        .map(|i| format!("<input-register><address>{}</address><max-value>1000</max-value><min-value>0</min-value><tag>ir{i}</tag></input-register>", 30000 + i))
        .collect();
    device(&format!(
        r#"<SCEPTRE><field-device><name>rtu-t</name><cycle-time>20</cycle-time>
<tags>{regs}<internal-tag><name>hr0</name><value>0</value></internal-tag></tags>
<comms><modbus-server><endpoint>tcp://127.0.0.1:{port}</endpoint><event-logging>/dev/null</event-logging>{map}
 <holding-register><address>40000</address><max-value>1000</max-value><min-value>0</min-value><tag>hr0</tag></holding-register>
</modbus-server></comms></field-device></SCEPTRE>"#
    ))
}

/// The gateway over the RTU at `rtu`, reading input registers `reads` (point i is `p<i>`); `p2` also writes holding register 40000.
fn modbus_gateway(host: &str, rtu: u16, opc: u16, reads: &[u16]) -> Device {
    let points: Vec<String> = reads
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let w = if i == 2 { r#"{"type": "holding-register", "address": 40000}"# } else { "null" };
            format!(r#"{{"node": "rtu-t.p{i}", "read": {{"type": "input-register", "address": {a}}}, "write": {w}}}"#)
        })
        .collect();
    gateway(&format!(
        r#"{{"opc_endpoint": "opc.tcp://127.0.0.1:{opc}", "poll_interval": 0.1, "scale": [0, 1000],
 "rtus": [{{"name": "rtu-t", "host": "{host}", "port": {rtu}, "unit": 1, "points": [{}]}}]}}"#,
        points.join(",")
    ))
}

/// A register of the RTU's server as the raw count: FC3 (holding) or FC4 (input).
async fn register(port: u16, fc: u8, addr: u16) -> u16 {
    let [hi, lo] = addr.to_be_bytes();
    let r = common::modbus::ask(port, &frame(1, 0, 6, &[fc, hi, lo, 0, 1])).await;
    u16::from_be_bytes([r[9], r[10]])
}

/// The FC4 requests that the gateway has sent through the tap, as (address, quantity).
fn reads(t: &Tap) -> Vec<(u16, u16)> {
    t.sent()
        .iter()
        .filter(|f| f[7] == 4)
        .map(|f| {
            (
                u16::from_be_bytes([f[8], f[9]]),
                u16::from_be_bytes([f[10], f[11]]),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn modbus_read_write_no_echo_outage_and_recovery() {
    let (rtu_port, opc) = (free_port(), free_port());
    let mut rtu = modbus_rtu(rtu_port);
    listening(rtu_port, true).await;
    let tap = tap(rtu_port).await;
    rtu.store.write("ir0", Analog(250.0)).unwrap();
    rtu.store.write("ir1", Analog(500.0)).unwrap();
    let _gw = modbus_gateway("127.0.0.1", tap.port, opc, &[30000, 30001, 30002]);
    let (session, handle) = connect(opc).await;

    // namespace index 2
    let ns = read(&session, VariableId::Server_NamespaceArray.into()).await;
    let Some(Variant::Array(a)) = ns.value else {
        panic!("{ns:?}")
    };
    assert_eq!(a.values[2], Variant::from("urn:waterway:opc"));

    // read-through: 250 and 500 over [0, 1000]
    until_shows(&session, "rtu-t.p0", |v| close(v, 250.0)).await;
    until_shows(&session, "rtu-t.p1", |v| close(v, 500.0)).await;
    until_shows(&session, "rtu-t.status", |v| comms(v, 1.0)).await;
    assert_eq!(
        write(&session, "rtu-t.status", Variant::Double(0.0)).await,
        StatusCode::BadUserAccessDenied,
        "the status node is read only"
    );

    // write-through: 1000.0 gives register 65535
    assert_eq!(
        write(&session, "rtu-t.p2", Variant::Double(1000.0)).await,
        StatusCode::Good
    );
    until("write-through", S(2), || {
        rtu.store.get_f64("hr0").is_some_and(|x| x == 1000.0)
    })
    .await;
    assert_eq!(register(rtu_port, 3, 40000).await, 65535);

    // no echo: a register that a test wrote stays, over polls that ran after the write
    let raw = frame(1, 0, 6, &[6, 0x9c, 0x40, 0, 123]);
    assert_eq!(
        common::modbus::ask(rtu_port, &raw).await,
        good(1, &[6, 0x9c, 0x40, 0, 123])
    );
    let polls = reads(&tap).len();
    until("three more polls", S(2), || reads(&tap).len() >= polls + 3).await;
    assert_eq!(
        register(rtu_port, 3, 40000).await,
        123,
        "a poll echoed into the holding register"
    );

    // outage gives Bad: the RTU goes away
    rtu.stop();
    listening(rtu_port, false).await;
    until_shows(&session, "rtu-t.p0", |v| {
        v.status() == StatusCode::BadCommunicationError
    })
    .await;
    until_shows(&session, "rtu-t.status", |v| comms(v, 0.0)).await;

    // recovery gives Good: it comes back (new registers, so the node must show the new value)
    let rtu = modbus_rtu(rtu_port);
    listening(rtu_port, true).await;
    rtu.store.write("ir0", Analog(750.0)).unwrap();
    until_shows(&session, "rtu-t.p0", |v| close(v, 750.0)).await;
    until_shows(&session, "rtu-t.p1", |v| close(v, 0.0)).await;
    until_shows(&session, "rtu-t.status", |v| comms(v, 1.0)).await;
    bye(session, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn modbus_contiguous_registers_are_one_read_and_a_gap_is_another() {
    let (rtu_port, opc) = (free_port(), free_port());
    let rtu = modbus_rtu(rtu_port);
    listening(rtu_port, true).await;
    let tap = tap(rtu_port).await;
    rtu.store.write("ir5", Analog(500.0)).unwrap();
    let _gw = modbus_gateway(
        "127.0.0.1",
        tap.port,
        opc,
        &[30000, 30001, 30002, 30005, 30006],
    );
    let (session, handle) = connect(opc).await;
    until_shows(&session, "rtu-t.p3", |v| close(v, 500.0)).await;
    let want = [(30000, 3), (30005, 2)];
    until("a whole poll", S(2), || reads(&tap).len() >= 4).await;
    let got = reads(&tap);
    assert_eq!(got[..2], want, "{got:?}");
    assert!(got.iter().all(|r| want.contains(r)), "{got:?}");
    bye(session, handle).await;
}

/// ferrofire-17e8: an RTU `host` that is a name, not an IP, is resolved at connect.
#[tokio::test(flavor = "multi_thread")]
async fn an_rtu_host_may_be_a_hostname() {
    let (rtu_port, opc) = (free_port(), free_port());
    let rtu = modbus_rtu(rtu_port);
    listening(rtu_port, true).await;
    rtu.store.write("ir0", Analog(250.0)).unwrap();
    let _gw = modbus_gateway("localhost", rtu_port, opc, &[30000]);
    let (session, handle) = connect(opc).await;
    until_shows(&session, "rtu-t.p0", |v| close(v, 250.0)).await;
    bye(session, handle).await;
}

/// z9mh.17: an RTU that never answered shows 0 on its status node, with status Good, while its point nodes wait for data.
#[tokio::test(flavor = "multi_thread")]
async fn the_status_node_is_0_before_the_first_answer() {
    let (rtu_port, opc) = (free_port(), free_port());
    let _gw = modbus_gateway("127.0.0.1", rtu_port, opc, &[30000]);
    let (session, handle) = connect(opc).await;
    until_shows(&session, "rtu-t.p0", |v| {
        v.status() == StatusCode::BadWaitingForInitialData
    })
    .await;
    until_shows(&session, "rtu-t.status", |v| comms(v, 0.0)).await;
    bye(session, handle).await;
}

// -------------------------------------------------------------------- DNP3

/// The fake outstation (address 10): analog inputs 0 to 2, analog output 3.
fn dnp3_rtu(port: u16) -> Device {
    device(&format!(
        r#"<SCEPTRE><field-device><name>rtu-d</name><cycle-time>20</cycle-time>
<tags>
 <internal-tag><name>ai0</name><value>0</value></internal-tag>
 <internal-tag><name>ai1</name><value>0</value></internal-tag>
 <internal-tag><name>ai2</name><value>0</value></internal-tag>
 <internal-tag><name>ao3</name><value>0</value></internal-tag>
</tags>
<comms><dnp3-server><endpoint>tcp://127.0.0.1:{port}</endpoint><address>10</address><event-logging>/dev/null</event-logging>
 <analog-input><address>0</address><tag>ai0</tag></analog-input>
 <analog-input><address>1</address><tag>ai1</tag></analog-input>
 <analog-input><address>2</address><tag>ai2</tag></analog-input>
 <analog-output><address>3</address><tag>ao3</tag></analog-output>
</dnp3-server></comms></field-device></SCEPTRE>"#
    ))
}

/// The application fragments (without the transport byte) that the gateway sent through the tap.
fn fragments(t: &Tap) -> Vec<Vec<u8>> {
    let mut buf = t.sent().concat();
    let mut out = vec![];
    while let Parse::Frame(f, used) = link::parse(&buf) {
        out.push(f.user[1..].to_vec());
        buf.drain(..used);
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn dnp3_unscaled_values_and_the_g41v3_command() {
    let (rtu_port, opc) = (free_port(), free_port());
    let rtu = dnp3_rtu(rtu_port);
    listening(rtu_port, true).await;
    let tap = tap(rtu_port).await;
    for (t, v) in [("ai0", 250.0), ("ai1", 500.0)] {
        rtu.store.write(t, Analog(v)).unwrap();
    }
    let p = |i: u8, read: u8, w: &str| {
        format!(
            r#"{{"node": "rtu-d.p{i}", "read": {{"type": "analog-input", "address": {read}}}, "write": {w}}}"#
        )
    };
    let _gw = gateway(&format!(
        r#"{{"opc_endpoint": "opc.tcp://127.0.0.1:{opc}", "poll_interval": 1, "rtus": [{{"name": "rtu-d", "host": "127.0.0.1",
 "protocol": "dnp3", "port": {}, "master": 1, "outstation": 10, "points": [{}, {}, {}]}}]}}"#,
        tap.port,
        p(0, 0, "null"),
        p(1, 1, "null"),
        p(2, 2, r#"{"type": "analog-output", "address": 3}"#),
    ));
    let (session, handle) = connect(opc).await;
    // engineering units pass through unscaled
    until_shows(&session, "rtu-d.p0", |v| close_tol(v, 250.0, 0.01)).await;
    until_shows(&session, "rtu-d.p1", |v| close_tol(v, 500.0, 0.01)).await;
    until_shows(&session, "rtu-d.status", |v| comms(v, 1.0)).await;

    // g41v3 direct operate: count 1, index 3, f32 LE, control status 0. Qualifier 0x28 (2-byte count and index) is the stock
    // form that master.rs sends; the Python block is the narrower 1-byte form.
    assert_eq!(
        write(&session, "rtu-d.p2", Variant::Double(1.0)).await,
        StatusCode::Good
    );
    let object = [0x29, 0x03, 0x28, 1, 0, 3, 0, 0, 0, 0x80, 0x3f, 0];
    let operates = || {
        fragments(&tap)
            .iter()
            .filter(|f| f[1] == 5 && f[2..] == object)
            .count()
    };
    until("the command on the wire", S(5), || operates() == 1).await;
    until("the RTU applied it", S(5), || {
        rtu.store.get_f64("ao3") == Some(1.0)
    })
    .await;
    // no echo: the RTU's gate changes behind the gateway's back, and polls that ran after it do not write it back
    rtu.store.write("ai2", Analog(7.0)).unwrap();
    rtu.store.write("ao3", Analog(9.0)).unwrap();
    until_shows(&session, "rtu-d.p2", |v| close_tol(v, 7.0, 0.01)).await;
    let count = |fc: u8| fragments(&tap).iter().filter(|f| f[1] == fc).count();
    let polls = count(1);
    until("two more polls", S(5), || count(1) >= polls + 2).await;
    assert_eq!(rtu.store.get_f64("ao3"), Some(9.0), "a poll echoed");
    assert_eq!(count(5), 1, "a second command went out");

    // outage gives Bad
    let mut rtu = rtu;
    rtu.stop();
    until_shows(&session, "rtu-d.p1", |v| {
        v.status() == StatusCode::BadCommunicationError
    })
    .await;
    until_shows(&session, "rtu-d.status", |v| comms(v, 0.0)).await;
    bye(session, handle).await;
}
