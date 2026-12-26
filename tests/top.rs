//! `ferrofire top --once` against the real binary: a local `ferrofire run` over its control socket, the datagram
//! stream, and a replayed `probe record` CSV.

use crate::common::group;
use crate::common::ports;
use ports::free_port;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
const MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models/waterway.yaml");

struct Run {
    child: Child,
    server: String,
    dir: std::path::PathBuf,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn(tag: &str, publish: &str) -> Run {
    let server = format!("tcp://127.0.0.1:{}", free_port());
    let dir = std::env::temp_dir().join(format!("ff-top-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let child = Command::new(BIN)
        .args([
            "run",
            MODEL,
            "--server",
            &server,
            "--publish",
            publish,
            "--rate",
            "0.05",
        ])
        .env("FERROFIRE_RUN_DIR", &dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let r = Run { child, server, dir };
    for _ in 0..100 {
        if std::fs::read_dir(&r.dir).is_ok_and(|mut d| {
            d.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "sock")))
        }) {
            return r;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("no control socket appeared in {:?}", r.dir);
}

fn top(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg("top")
        .args(args)
        .env("FERROFIRE_RUN_DIR", dir)
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn a_running_process_streams_its_tags_over_the_control_socket() {
    let r = spawn("local", "udp://*;127.0.0.1:45998");
    let text = stdout(&top(&r.dir, &["--once"]));
    let line = text
        .lines()
        .find(|l| l.starts_with("lowerwater.height="))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(line.ends_with("s ok"), "{line}");
    assert!(
        text.lines().count() > 5,
        "every published tag is in the table: {text}"
    );
    let json = stdout(&top(
        &r.dir,
        &["--once", "--json", "--filter", "lowerwater.*"],
    ));
    assert!(
        json.lines()
            .all(|l| l.starts_with("{\"tag\":\"lowerwater.")),
        "{json}"
    );
    assert!(json.contains("\"stale\":false"), "{json}");
    let none = top(&r.dir, &["--once", "--pid", "1"]);
    assert!(
        !none.status.success()
            && String::from_utf8_lossy(&none.stderr).contains("no running ferrofire process")
    );
}

#[test]
fn a_datagram_stream_fills_the_table_from_any_host() {
    let listen = format!("udp://{}:{}", group("239.0.0.8"), free_port());
    let r = spawn("stream", &listen);
    let out = top(
        &r.dir,
        &[
            "--stream",
            &listen,
            "--server",
            &r.server,
            "--tags",
            "lowerwater.height",
            "--once",
            "--json",
        ],
    );
    let text = stdout(&out);
    assert!(
        text.starts_with("{\"tag\":\"lowerwater.height\",\"value\":"),
        "{text}"
    );
    assert_eq!(text.lines().count(), 1, "only the tag asked for");
}

/// ww-xzh: a stopped provider cannot confirm `--tags`; a silent stream has no values to show as STALE, so the answer is a
/// dead-source error within a few seconds (it was 10 QUERY tries x 2 s = 20 s of nothing).
#[test]
fn a_silent_stream_with_a_stopped_provider_fails_fast() {
    let listen = format!("udp://{}:{}", group("239.0.0.8"), free_port());
    let r = spawn("silent", &listen);
    // ferrofire-tzjd: kill() returns before the target has stopped (under load its threads ran on and answered the QUERY), so
    // wait for the stop to be reported; this also fails for a child that already exited.
    let (pid, mut status) = (r.child.id() as i32, 0);
    unsafe {
        assert_eq!(libc::kill(pid, libc::SIGSTOP), 0);
        assert_eq!(libc::waitpid(pid, &mut status, libc::WUNTRACED), pid);
    }
    assert!(libc::WIFSTOPPED(status), "provider exited: {status}");
    let t = std::time::Instant::now();
    let out = top(
        &r.dir,
        &[
            "--stream",
            &listen,
            "--server",
            &r.server,
            "--tags",
            "lowerwater.height",
            "--once",
        ],
    );
    unsafe { libc::kill(r.child.id() as i32, libc::SIGCONT) };
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unreachable"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
}

#[test]
fn a_recorded_csv_replays_to_its_last_state() {
    let f = std::env::temp_dir().join(format!("ff-top-replay-{}.csv", std::process::id()));
    std::fs::write(
        &f,
        "cycle,t,a,a_stale,b,b_stale\n1,0.000,1,0,5,0\n2,5.000,2,0,5,1\n",
    )
    .unwrap();
    let path = f.to_str().unwrap();
    let text = stdout(&top(
        std::path::Path::new("/nonexistent"),
        &["--replay", path, "--once"],
    ));
    assert_eq!(text, "a=2 age=0.0s ok\nb=5 age=5.0s STALE\n");
    let bad = top(
        std::path::Path::new("/nonexistent"),
        &["--replay", "/no/such.csv", "--once"],
    );
    assert!(String::from_utf8_lossy(&bad.stderr).contains("/no/such.csv"));
}

#[test]
fn bad_option_combinations_are_refused() {
    let d = std::path::Path::new("/nonexistent");
    for args in [
        &["--json"][..],
        &["--stream", "udp://239.0.0.1:1", "--pid", "3"],
        &["--speed", "0", "--once"],
    ] {
        assert!(!top(d, args).status.success(), "{args:?}");
    }
}

/// The real screen on a pseudo-terminal: it draws the replayed tags, and `q` ends it cleanly.
#[test]
fn the_screen_draws_on_a_terminal_and_q_quits() {
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    let (mut master, slave) = unsafe {
        let (mut m, mut s) = (0, 0);
        // raw `*mut`: macOS declares openpty's termios and winsize as *mut, Linux as *const (a *mut coerces to both).
        let mut size = libc::winsize {
            ws_row: 24,
            ws_col: 80,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        assert_eq!(
            libc::openpty(
                &mut m,
                &mut s,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut size
            ),
            0
        );
        (std::fs::File::from_raw_fd(m), OwnedFd::from_raw_fd(s))
    };
    // The screen sends only the cells that change. When "finished]" replaces the file name in the header, a letter that
    // both have in the same column is not sent, so this short relative name must share none (macOS: "/var/folders/...").
    // The row at 0.5 s makes the header change after the first draw, every time.
    let (dir, f) = (
        std::env::temp_dir(),
        format!("top-pty-{}.csv", std::process::id()),
    );
    std::fs::write(
        dir.join(&f),
        "cycle,t,pty.tag,pty.tag_stale\n1,0.500,42,0\n",
    )
    .unwrap();
    let io = |fd: &OwnedFd| Stdio::from(fd.try_clone().unwrap());
    let mut child = Command::new(BIN)
        .current_dir(dir)
        .args(["top", "--replay", &f])
        .stdin(io(&slave))
        .stdout(io(&slave))
        .stderr(io(&slave))
        .spawn()
        .unwrap();
    drop(slave);
    let (mut seen, mut buf) = (String::new(), [0u8; 4096]);
    let end = Instant::now() + Duration::from_secs(20);
    // The screen redraws all the time, and a full terminal blocks its writes: keep reading until it exits, with one time limit.
    let (mut quit, mut exited) = (false, false);
    while !exited && Instant::now() < end {
        let mut p = libc::pollfd {
            fd: std::os::fd::AsRawFd::as_raw_fd(&master),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut p, 1, 50) } == 1 {
            // an error here is the closed terminal (EIO on Linux)
            let n = master.read(&mut buf).unwrap_or(0);
            seen += &String::from_utf8_lossy(&buf[..n]);
        }
        if !quit && seen.contains("finished]") {
            master.write_all(b"q").unwrap();
            quit = true;
        }
        exited = child.try_wait().unwrap().is_some();
    }
    // no effect on a screen that has exited
    let _ = child.kill();
    let status = child.wait().unwrap();
    assert!(
        quit && seen.contains("pty.tag") && seen.contains("42") && seen.contains("[replay"),
        "{seen}"
    );
    assert!(status.success(), "q did not end the screen: {status}");
}
