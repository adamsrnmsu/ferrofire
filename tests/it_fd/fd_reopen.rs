//! `REOPEN=` on the control port (ferrofire-qb2.4): a Modbus client on a serial line that nobody answers is moved to the pty
//! with the server on it, over the control port.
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

async fn says(port: u16, cmd: &str, want: &str) {
    let got = shown(&command(port, cmd).await);
    assert!(got.starts_with(want), "{cmd}: {got}");
}

#[tokio::test(flavor = "multi_thread")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
)]
async fn reopen_moves_a_named_client_connection_to_another_serial_port() {
    let ((server_end, client_end), (dead_end, _nobody)) = (wire(), wire());
    let _server = modules(
        &SERVER
            .replace("tcp://127.0.0.1:5502", &server_end)
            .replace("rtu-1-modbus-server.log", "/dev/null")
            .replace(
                "</endpoint>",
                "</endpoint><unit-id>1</unit-id><framing>rtu</framing>",
            ),
    );
    let (cmdif, control) = (free_port(), free_port());
    let xml = CLIENT
        .replace("tcp://127.0.0.1:5502", &dead_end)
        .replace(
            "<unit-id>1</unit-id>",
            "<name>plc</name><unit-id>1</unit-id>",
        )
        .replace("tcp://127.0.0.1:1330", &format!("tcp://127.0.0.1:{cmdif}"))
        .replace(
            "</field-device>",
            "<control reopen=\"true\"/></field-device>",
        );
    assert!(xml.contains("<name>plc</name>") && xml.contains("reopen"));
    let mut cfg = ferrofire::fd::config::Config::parse(
        &xml,
        ferrofire::fd::proto::REGISTRY,
        &Default::default(),
    )
    .expect("config");
    cfg.control = Some(format!("tcp://127.0.0.1:{control}"));
    let (store, stop) = (
        cfg.store.clone(),
        tokio_util::sync::CancellationToken::new(),
    );
    let s2 = stop.clone();
    let thread = std::thread::spawn(move || ferrofire::fd::run(cfg, s2, false).unwrap());
    let _client = Device::of(store, stop, thread);

    says(cmdif, "READ=load-power", "ERR=").await;
    // the client registers its connections when its task starts
    for _ in 0..100 {
        if shown(&command(control, "REOPEN=plc;framing=ascii").await).contains("is not mbap or rtu")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // refused by the config's parser, and by the path rule: the connection is left as it was
    says(control, "REOPEN=plc;baud=0", "ERR=endpoint").await;
    says(
        control,
        "REOPEN=plc;framing=rtu;endpoint=tcp://127.0.0.1:1",
        "ERR=endpoint",
    )
    .await;
    says(
        control,
        "REOPEN=plc;endpoint=/etc/passwd",
        "ERR=endpoint `/etc/passwd`: REOPEN takes",
    )
    .await;
    says(cmdif, "READ=load-power", "ERR=").await;
    let good =
        format!("REOPEN=plc;endpoint={client_end};baud=19200;parity=none;stop-bits=1;framing=rtu");
    says(control, &good, "ACK=Reopened plc: connected").await;
    says(cmdif, "READ=load-power", "ACK=load-power:-1000.000000").await;
    // the port is closed before it is dialled again (it opens exclusively)
    says(control, "REOPEN=plc", "ACK=Reopened plc: connected").await;
    says(cmdif, "READ=load-power", "ACK=load-power:-1000.000000").await;
    says(
        control,
        "REOPEN=plc;endpoint=/dev/ttyNOPE",
        "ACK=Reopened plc: not connected",
    )
    .await;
    says(cmdif, "READ=load-power", "ERR=").await;
}
