//! bennu #81: an `accept()` that fails (out of descriptors) must not end the listener. This test lowers the descriptor limit,
//! so it lives alone in its own test binary (the limit is process-wide).

mod common;
use common::fds::{connect, exhaust, set_limit};
use common::ports::free_port;

use ferrofire::fd::proto::dnp3::link::{self, Parse};
use ferrofire::fd::proto::Module;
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
        .join(format!("dnp3-accept-{port}.log"))
        .display()
        .to_string();
    let xml = format!(
        r#"<SCEPTRE><field-device><name>t</name><tags><external-tag><name>bi</name><io>I0</io><type>binary</type></external-tag></tags>
<comms><dnp3-server><endpoint>tcp://127.0.0.1:{port}</endpoint><address>10</address><event-logging>{log}</event-logging>
<binary-input><address>0</address><tag>bi</tag></binary-input></dnp3-server></comms>
<input><endpoint>udp://239.0.0.1:40000</endpoint><binary><id>I0</id><name>p</name></binary></input></field-device></SCEPTRE>"#
    );
    let (out, store) = common::load(&xml);
    let stop = CancellationToken::new();
    let server = tokio::spawn(out.run(store, stop.clone()));
    tokio::time::sleep(Duration::from_millis(300)).await;

    let (sock, hoard) = exhaust();
    let mut s = connect(sock, port);
    // accept() fails at 0, 100, 300, 700 and 1500 ms: the next try is at 2500 ms
    tokio::time::sleep(Duration::from_millis(1800)).await;
    drop(hoard);
    set_limit(4096);
    let freed = Instant::now();

    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = link::encode(0xC4, 10, 1, &[0xC0, 0xC0, 1, 60, 1, 6]);
    std::io::Write::write_all(&mut s, &req).unwrap();
    let mut buf = [0u8; 512];
    let n = std::io::Read::read(&mut s, &mut buf).unwrap();
    let waited = freed.elapsed();
    assert!(
        waited > Duration::from_millis(300),
        "the pause grew: {waited:?}"
    );
    assert!(
        n > 0 && matches!(link::parse(&buf[..n]), Parse::Frame(..)),
        "the outstation answered once descriptors came back"
    );
    let text = std::fs::read_to_string(&log).unwrap();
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
