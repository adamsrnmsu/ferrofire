//! `<framing>`, `<baud>`, `<parity>` and `<stop-bits>` on a Modbus serial endpoint (ferrofire-qb2.1): our client and our server on
//! the two ends of a pty pair, in RTU and in MBAP, and the bytes on the line.
#![cfg(feature = "proto-serial")]

use crate::common;

use common::clients::*;
use std::time::Duration;

const SERVER: &str = include_str!("../../qa/conformance/stock/server-modbus.xml");
const CLIENT: &str = include_str!("../../qa/conformance/stock/client-modbus.xml");

/// Two pty slaves with their master sides joined: what one end writes the other reads.
fn wire() -> (String, String) {
    let pair = || tokio_serial::SerialStream::pair().expect("pty pair");
    let ((mut a, sa), (mut b, sb)) = (pair(), pair());
    let name =
        |s: &tokio_serial::SerialStream| tokio_serial::SerialPort::name(s).expect("pty name");
    let paths = (name(&sa), name(&sb));
    tokio::spawn(async move {
        let _keep = (sa, sb);
        let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
    });
    paths
}

fn server(path: &str, keys: &str) -> Modules {
    modules(
        &SERVER
            .replace(
                "<endpoint>tcp://127.0.0.1:5502</endpoint>",
                &format!("<endpoint>{path}</endpoint><unit-id>1</unit-id>{keys}"),
            )
            .replace("rtu-1-modbus-server.log", "/dev/null"),
    )
}

fn client(path: &str, cmdif: u16, keys: &str) -> Modules {
    modules(
        &CLIENT
            .replace("tcp://127.0.0.1:5502", path)
            .replace(
                "<unit-id>1</unit-id>",
                &format!("<unit-id>1</unit-id>{keys}"),
            )
            .replace("tcp://127.0.0.1:1330", &format!("tcp://127.0.0.1:{cmdif}")),
    )
}

async fn reads(cmdif: u16, cmd: &str, want: &str) {
    for _ in 0..100 {
        if shown(&command(cmdif, cmd).await) == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(shown(&command(cmdif, cmd).await), want, "{cmd}");
}

async fn talk(keys: &str) {
    let ((s, c), cmdif) = (wire(), free_port());
    let srv = server(&s, keys);
    let _client = client(&c, cmdif, keys);
    for (point, x) in [
        ("load-1_bus-1.mw", 250.5),
        ("generator-1_bus-1.active", 1.0),
        ("load-1_bus-1.active", 0.0),
        ("bus-1.gen_mw", 12.5),
    ] {
        assert!(srv.store.publish(point, x, 1), "{point}");
    }
    reads(cmdif, "READ=load-power", "ACK=load-power:-248.523697\\x00").await;
    reads(cmdif, "READ=gen-status", "ACK=gen-status:true\\x00").await;
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
#[tokio::test(flavor = "multi_thread")]
async fn rtu_client_and_server_talk_over_a_pty_pair() {
    talk("<framing>rtu</framing>").await;
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
#[tokio::test(flavor = "multi_thread")]
async fn rtu_with_other_line_settings_still_talks() {
    talk("<framing>rtu</framing><baud>19200</baud><parity>even</parity><stop-bits>2</stop-bits>")
        .await;
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
#[tokio::test(flavor = "multi_thread")]
async fn mbap_with_other_line_settings_still_talks() {
    talk("<baud>115200</baud><parity>odd</parity>").await;
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
#[tokio::test(flavor = "multi_thread")]
async fn the_rtu_client_sends_an_address_a_pdu_and_a_crc_and_no_mbap_header() {
    let (port, cmdif) = (free_port(), free_port());
    let _server = modules(
        &SERVER
            .replace("tcp://127.0.0.1:5502", &format!("tcp://127.0.0.1:{port}"))
            .replace("rtu-1-modbus-server.log", "/dev/null"),
    );
    listening(port, true).await;
    let t = tap(port).await;
    let _client = client(&pty_to(t.port), cmdif, "<framing>rtu</framing>");
    // our MBAP server closes on the RTU request (its bytes 2 to 3 are not a protocol id): the request is the point
    let _ = command(cmdif, "READ=load-power").await;
    until("the first request", Duration::from_secs(5), || {
        !t.sent().concat().is_empty()
    })
    .await;
    let sent = t.sent().concat();
    // unit 1, FC 4, address 0x7530, quantity 1, CRC low byte first
    assert_eq!(sent[..6], [1, 4, 0x75, 0x30, 0, 1]);
    assert_eq!(sent[6..8], [0x2B, 0xC9][..], "{sent:02x?}");
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
#[tokio::test(flavor = "multi_thread")]
async fn an_rtu_server_ignores_a_frame_with_a_bad_crc_and_a_frame_for_another_slave() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let ((s, c), _) = (wire(), 0);
    let _server = server(&s, "<framing>rtu</framing>");
    let mut line = tokio_serial::SerialStream::open(&tokio_serial::new(&c, 9600)).unwrap();
    let mut got = [0u8; 64];
    // good request (unit 1, FC 1, coil 0, quantity 1): answered
    line.write_all(&[1, 1, 0, 0, 0, 1, 0xFD, 0xCA])
        .await
        .unwrap();
    let n = tokio::time::timeout(Duration::from_secs(2), line.read(&mut got))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got[..2], [1, 1]);
    assert!(n >= 5, "{n}");
    // wrong CRC and wrong unit: silence
    for bad in [
        [1u8, 1, 0, 0, 0, 1, 0xFD, 0xCB],
        [2, 1, 0, 0, 0, 1, 0xFD, 0xF9],
        // broadcast (address 0) is never answered
        [0, 1, 0, 0, 0, 1, 0xFC, 0x1B],
    ] {
        line.write_all(&bad).await.unwrap();
        let r = tokio::time::timeout(Duration::from_millis(500), line.read(&mut got)).await;
        assert!(r.is_err(), "{bad:02x?} was answered");
    }
}
