//! The MMS accept loop survives `accept()` failing (out of descriptors, as bennu #81 for DNP3). This test lowers the descriptor
//! limit, so it lives alone in its own test binary (the limit is process-wide).
#![cfg(feature = "proto-iec61850")]

mod common;
use common::fds::{connect, exhaust, set_limit};
use common::ports::free_port;

use ferrofire::fd::proto::iec61850::Server;
use ferrofire::fd::proto::Module;
use iec61850_rs::client::Client;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: accept with no descriptor left closes the pending connection"
)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_listener_survives_running_out_of_descriptors() {
    let port = free_port();
    let log = std::env::temp_dir()
        .join(format!("iec61850-accept-{port}.log"))
        .display()
        .to_string();
    let xml = format!(
        r#"<SCEPTRE><field-device><name>t</name><tags><external-tag><name>bi</name><io>I0</io><type>binary</type></external-tag></tags>
<comms><iec61850-server><endpoint>tcp://127.0.0.1:{port}</endpoint><event-logging>{log}</event-logging>
<binary-input><tag>bi</tag></binary-input></iec61850-server></comms>
<input><endpoint>udp://239.0.0.1:40000</endpoint><binary><id>I0</id><name>p</name></binary></input></field-device></SCEPTRE>"#
    );
    let (srv, store) = common::load_as::<Server>(&xml, "iec61850-server");
    let stop = CancellationToken::new();
    let server = tokio::spawn(srv.run(store, stop.clone()));
    tokio::time::sleep(Duration::from_millis(300)).await;

    let (sock, hoard) = exhaust();
    let s = connect(sock, port);
    // accept() fails at 0, 100, 300, 700 and 1500 ms: the next try is at 2500 ms
    tokio::time::sleep(Duration::from_millis(1800)).await;
    drop(hoard);
    drop(s);
    set_limit(4096);
    let freed = Instant::now();

    let dir = tokio::task::spawn_blocking(move || {
        let mut c = Client::connect(&format!("127.0.0.1:{port}")).unwrap();
        c.server_directory().unwrap()
    })
    .await
    .unwrap();
    let waited = freed.elapsed();
    assert!(
        waited > Duration::from_millis(300),
        "the pause grew: {waited:?}"
    );
    assert_eq!(
        dir,
        ["simpleIOGenericIO"],
        "the server answered once descriptors came back"
    );
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("accept failed"),
        "the failure was logged: {text}"
    );
    assert_eq!(
        text.matches("accept failed").count(),
        1,
        "once per outage: {text}"
    );

    // stop ends the server in the middle of a pause, with no descriptor free
    let (sock, hoard) = exhaust();
    let _waiting = connect(sock, port);
    tokio::time::sleep(Duration::from_millis(1800)).await;
    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_millis(300), server).await;
    drop(hoard);
    set_limit(4096);
    ended.expect("stop did not wait out the pause").unwrap();
}
