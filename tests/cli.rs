//! The `ferrofire` binary as an operator runs it: `run` (REP + UDP RADIO until SIGTERM) and `check` (offline trace).

#[path = "common/clients.rs"]
mod clients;
#[path = "common/opcua.rs"]
mod opcua_client;
#[path = "common/ports.rs"]
mod ports;
use clients::free_port;
use ferrofire::bennu::{group_for, unframe};
use std::io::Read;
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");
const MODEL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models/waterway.yaml");

fn ff(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}
fn req(ep: &str, m: &str) -> String {
    let s = zmq::Context::new().socket(zmq::REQ).unwrap();
    s.set_rcvtimeo(5000).unwrap();
    s.connect(ep).unwrap();
    s.send(m, 0).unwrap();
    text(&s.recv_bytes(0).unwrap())
        .trim_end_matches('\0')
        .into()
}
fn terminate(mut c: Child) -> (bool, String) {
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    let status = c.wait().unwrap();
    let mut out = String::new();
    c.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    (status.success(), out)
}

/// `run --stamp-writes` (ww-1df.23.3): one `Applied:` line per accepted write with the wall clock (unix ns) after the
/// engine applied the batch and after the step that re-solved it; without the flag, no such line.
fn stamped_run(flag: &[&str]) -> String {
    let server = format!("tcp://127.0.0.1:{}", free_port());
    let child = Command::new(BIN)
        .args([
            "run",
            MODEL,
            "--server",
            &server,
            "--publish",
            "udp://*;127.0.0.1:45999",
        ])
        .args(["--rate", "0.05"])
        .args(flag)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    assert_eq!(
        req(&server, "WRITE=lowervalve.open:1,uppergate.open:true"),
        "ACK="
    );
    for _ in 0..50 {
        if req(&server, "READ=lowervalve.open") == "ACK=1" {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    terminate(child).1
}

#[test]
fn stamp_writes_logs_when_each_write_was_applied_and_solved() {
    let out = stamped_run(&["--stamp-writes"]);
    let lines: Vec<Vec<u64>> = out
        .lines()
        .filter(|l| l.starts_with("Applied: "))
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            assert_eq!(f[1].split('=').next(), Some("t_apply_ns"), "{l}");
            assert_eq!(f[2].split('=').next(), Some("t_solved_ns"), "{l}");
            assert_eq!(
                &f[3..],
                [
                    if l.contains("lowervalve") {
                        "tag=lowervalve.open"
                    } else {
                        "tag=uppergate.open"
                    },
                    if l.contains("lowervalve") {
                        "val=1"
                    } else {
                        "val=true"
                    }
                ],
                "{l}"
            );
            f[1..3]
                .iter()
                .map(|x| x.split('=').nth(1).unwrap().parse().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(lines.len(), 2, "{out}");
    for l in &lines {
        assert!(l[0] > 1_700_000_000_000_000_000 && l[1] >= l[0], "{l:?}");
    }
    assert_eq!(lines[0][0], lines[1][0], "one batch, one tick, one stamp");
}

#[test]
fn without_stamp_writes_nothing_is_logged_per_write() {
    assert!(!stamped_run(&[]).contains("Applied:"));
}

#[test]
fn run_serves_requests_publishes_and_stops_on_sigterm() {
    let rx = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    rx.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let publish = format!("udp://*;127.0.0.1:{}", rx.local_addr().unwrap().port());
    let server = format!("tcp://127.0.0.1:{}", free_port());
    let child = Command::new(BIN)
        .args(["run", MODEL, "--server", &server, "--publish", &publish])
        .args(["--rate", "0.05"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();

    assert_eq!(req(&server, "QUERY=").matches(',').count(), 19); // 15 model tags + 4 health tags
    assert_eq!(req(&server, "WRITE=lowervalve.open:1"), "ACK=");
    let mut buf = [0u8; 2000];
    let n = rx.recv(&mut buf).unwrap();
    let (group, body) = unframe(&buf[..n]).unwrap();
    assert_eq!(group, group_for(&publish));
    assert!(text(body).starts_with("lowerwater.height:"));
    let mut open = String::new();
    for _ in 0..50 {
        open = req(&server, "READ=lowervalve.open");
        if open == "ACK=1" {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(open, "ACK=1");
    assert!(req(&server, "WRITE=nope:1").starts_with("ERR="));

    let (ok, out) = terminate(child);
    assert!(ok);
    assert!(out.contains("Info: ferrofire run:") && out.contains("Info: stopped"));
}

#[test]
fn run_rejects_bad_invocations_with_usage() {
    for (args, want) in [
        (vec!["run"], "no model given"),
        (vec!["run", "/nonexistent.yaml"], "/nonexistent.yaml"),
        (
            vec!["run", MODEL, "--rate", "0"],
            "publish rate must be > 0",
        ),
        (
            vec!["run", MODEL, "--publish", "tcp://x:1"],
            "must be udp://",
        ),
    ] {
        let o = ff(&args);
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        let e = text(&o.stderr);
        assert!(
            e.contains(want) && e.contains("usage: ferrofire run"),
            "{args:?}: {e}"
        );
    }
}

#[test]
fn run_syntax_errors_are_clap_errors_with_exit_2() {
    for (args, want) in [
        (vec!["run", MODEL, "--rate", "x"], "--rate"),
        (vec!["run", MODEL, "--bogus"], "--bogus"),
        (vec!["run", MODEL, "--server"], "--server"),
    ] {
        let o = ff(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        let e = text(&o.stderr);
        assert!(e.contains(want) && e.contains("--help"), "{args:?}: {e}");
    }
}

#[test]
fn check_prints_the_trace_and_applies_timed_writes() {
    let o = ff(&[
        "check",
        MODEL,
        "--steps",
        "20",
        "--write",
        "lowervalve.open=true@0",
    ]);
    assert!(o.status.success());
    let out = text(&o.stdout);
    assert!(out.starts_with("t=1.000\n"), "{out}");
    assert!(out.contains("lowervalve.open=1.000000") && out.contains("lock.height="));
    // a write at t beyond the run never applies; an unknown tag is reported on stderr
    let o = ff(&[
        "check",
        MODEL,
        "--steps",
        "2",
        "--write",
        "lowervalve.open=1@99",
        "--write",
        "zz=1",
    ]);
    assert!(text(&o.stdout).contains("lowervalve.open=0.000000"));
    assert!(text(&o.stderr).contains("write to unknown/readonly tag zz ignored"));
}

#[test]
fn check_rejects_bad_invocations() {
    for args in [
        vec!["check"],
        vec!["check", MODEL, "--steps", "x"],
        vec!["check", MODEL, "--write", "lock.height"],
        vec!["check", MODEL, "--write", "a=b"],
        vec!["check", MODEL, "--write", "a=1@x"],
        vec!["check", MODEL, "--bogus"],
        vec!["nonsense"],
    ] {
        let o = ff(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert!(text(&o.stderr).contains("--help"));
    }
    for dt in ["0", "-1", "NaN"] {
        let o = ff(&["check", MODEL, &format!("--dt={dt}")]);
        assert_eq!(o.status.code(), Some(1), "--dt {dt}");
        assert!(text(&o.stderr).contains("--dt must be > 0"), "{dt}");
    }
    let o = ff(&["check", "/nonexistent.yaml"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("/nonexistent.yaml"));
    let bad = std::env::temp_dir().join(format!("ff-bad-{}.yaml", std::process::id()));
    std::fs::write(&bad, "version: 3\ndt: 0.1\n").unwrap();
    let o = ff(&["check", bad.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("unsupported version"));
}

#[test]
fn the_install_name_selects_the_simulink_solver() {
    let dir = std::env::temp_dir().join(format!("ff-name-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("simulinksolver");
    let _ = std::fs::remove_file(&bin);
    std::os::unix::fs::symlink(BIN, &bin).unwrap();
    let o = Command::new(&bin).arg("--help").output().unwrap();
    assert!(text(&o.stdout).starts_with("simulinksolver [-tf inf"));
}

#[test]
fn a_write_due_exactly_at_the_tolerance_applies_once_in_the_first_step() {
    // the epsilon is 1e-9 s: a write stamped @0.000000001 is due at t = 0, and is not re-applied afterwards
    let o = ff(&[
        "check",
        MODEL,
        "--steps",
        "1",
        "--write",
        "lowervalve.open=1@0.000000001",
    ]);
    assert!(
        text(&o.stdout).contains("lowervalve.open=1.000000"),
        "{}",
        text(&o.stdout)
    );
    let o = ff(&[
        "check",
        MODEL,
        "--steps",
        "3",
        "--write",
        "zz=1@0.000000001",
    ]);
    assert_eq!(text(&o.stderr).matches("tag zz ignored").count(), 1);
}

/// Datagram body of the next packet on `rx` as `tag:value` strings, trailer included.
fn next_pairs(rx: &std::net::UdpSocket) -> Vec<String> {
    let mut buf = [0u8; 2000];
    let n = rx.recv(&mut buf).unwrap();
    let body = unframe(&buf[..n]).unwrap().1;
    text(&body[..body.len() - 1])
        .split(',')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

#[test]
fn run_publishes_per_rtu_slices_to_their_own_endpoints_with_a_counter_each() {
    let rx = |_| {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s
    };
    let (a, b) = (rx(0), rx(1));
    let ep =
        |s: &std::net::UdpSocket| format!("udp://127.0.0.1:{}", s.local_addr().unwrap().port());
    let xml = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/conformance/rtu-1.xml");
    let child = Command::new(BIN)
        .args([
            "run",
            MODEL,
            "--server",
            &format!("tcp://127.0.0.1:{}", free_port()),
        ])
        .args([
            "--publish-tags",
            &format!("{}=lock.height,lowervalve.open", ep(&a)),
        ])
        .args(["--publish-tags", &format!("{}=@{xml}", ep(&b))])
        .args(["--rate", "0.05"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let tag = |p: &str| p.split(':').next().unwrap().to_string();
    let (a1, a2, b1) = (next_pairs(&a), next_pairs(&a), next_pairs(&b));
    assert_eq!(
        a1.iter().map(|p| tag(p)).collect::<Vec<_>>(),
        [
            "lock.height",
            "lowervalve.open",
            "_ff.seq",
            "_ff.cyc",
            "_ff.t"
        ]
    );
    assert_eq!(
        b1.iter().map(|p| tag(p)).collect::<Vec<_>>(),
        [
            "lock.height",
            "lowergate.open",
            "_ff.seq",
            "_ff.cyc",
            "_ff.t"
        ]
    ); // overlaps a on lock.height
    let seq = |v: &[String]| {
        v[2].strip_prefix("_ff.seq:")
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    assert_eq!(seq(&a2), seq(&a1) + 1); // one datagram per cycle here: per-endpoint counter
    assert!(terminate(child).0);
    // an unknown tag in a slice stops startup
    let o = ff(&["run", MODEL, "--publish-tags", "udp://127.0.0.1:41990=nope"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("unknown tags: nope"));
}

/// `--full-rate` (or the model's `publish_full_rate`): the all-tags group gets about a tenth of the tags per cycle and
/// all of them within the full period; a slice still carries its tag every cycle.
fn run_spreads_the_full_set_with(model_extra: &str, flags: &[&str]) {
    let dir =
        std::env::temp_dir().join(format!("ff-fullset-{}-{}", std::process::id(), flags.len()));
    std::fs::create_dir_all(&dir).unwrap();
    let outs: String = (0..100)
        .map(|i| format!("  fsc.o{i}: {{type: analog, expr: \"{i}\"}}\n"))
        .collect();
    let yaml = dir.join("m.yaml");
    std::fs::write(
        &yaml,
        format!("version: 1\ndt: 0.05\n{model_extra}outputs:\n{outs}"),
    )
    .unwrap();
    // The spread counts publishes, not seconds, so only the first datagram waits on the clock: the process must start and load the
    // model first, which a loaded host (containers compiling) stretched past 5 s. A passing read returns at once.
    let rx = || {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        s
    };
    let (all, slice) = (rx(), rx());
    let ep =
        |s: &std::net::UdpSocket| format!("udp://127.0.0.1:{}", s.local_addr().unwrap().port());
    let child = Command::new(BIN)
        .args(["run", yaml.to_str().unwrap()])
        .args(["--server", &format!("tcp://127.0.0.1:{}", free_port())])
        .args(["--publish", &ep(&all)])
        .args(["--publish-tags", &format!("{}=fsc.o0", ep(&slice))])
        .args(["--rate", "0.05"])
        .args(flags)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let real = |v: Vec<String>| -> Vec<String> {
        v.into_iter()
            .filter(|p| !p.starts_with("_ff."))
            .map(|p| p.split(':').next().unwrap().to_string())
            .collect()
    };
    let mut seen = std::collections::HashSet::new();
    let mut cycles = 0;
    while !(0..100).all(|i| seen.contains(&format!("fsc.o{i}"))) && cycles < 30 {
        let tags = real(next_pairs(&all));
        assert!(
            (8..=14).contains(&tags.len()),
            "about 10 tags a cycle: {tags:?}"
        );
        seen.extend(tags);
        cycles += 1;
    }
    for i in 0..5 {
        assert_eq!(real(next_pairs(&slice)), ["fsc.o0"], "slice cycle {i}");
    }
    let (ok, out) = terminate(child);
    assert!(ok);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        (0..100).all(|i| seen.contains(&format!("fsc.o{i}"))),
        "{} of 100",
        seen.len()
    );
    assert!(
        cycles <= 11,
        "every tag within one full period: {cycles} cycles"
    );
    assert!(out.contains("full set every 0.5s"), "{out}");
}

#[test]
fn run_spreads_the_full_set() {
    run_spreads_the_full_set_with("", &["--full-rate", "0.5"]);
    // the model's key does the same; the flag, when given, wins over it
    run_spreads_the_full_set_with("publish_full_rate: 0.5\n", &[]);
    run_spreads_the_full_set_with("publish_full_rate: 9\n", &["--full-rate", "0.5"]);
}

#[test]
fn run_refuses_a_full_rate_shorter_than_the_publish_period() {
    let o = ff(&["run", MODEL, "--rate", "0.1", "--full-rate", "0.05"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        text(&o.stderr).contains("publish_full_rate 0.05 is shorter than the publish period 0.1")
    );
    let o = ff(&["run", MODEL, "--full-rate", "0"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(text(&o.stderr).contains("publish_full_rate must be greater than 0"));
}

#[test]
fn every_subcommand_has_help_and_typos_get_a_suggestion() {
    for sub in ["run", "pull-bridge", "pypower", "check", "scpi", "opc"] {
        let o = ff(&[sub, "--help"]);
        assert!(o.status.success(), "{sub}");
        assert!(
            text(&o.stdout).contains(&format!("Usage: ferrofire {sub}")),
            "{sub}"
        );
    }
    let o = ff(&["--help"]);
    assert!(text(&o.stdout).contains("completions"));
    let o = ff(&["pul-bridge"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o.stderr).contains("pull-bridge"));
    let o = ff(&["run", MODEL, "--sever", "x"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o.stderr).contains("--server"));
}

#[test]
fn completions_are_printed_for_each_shell() {
    for shell in ["bash", "zsh", "fish"] {
        let o = ff(&["completions", shell]);
        assert!(o.status.success(), "{shell}");
        let out = text(&o.stdout);
        assert!(
            out.contains("pull-bridge") && out.contains("completions"),
            "{shell}"
        );
    }
    assert_eq!(ff(&["completions", "nosh"]).status.code(), Some(2));
}

/// A chain of `n` buses as an inline v1 model.
fn chain_yaml(n: usize) -> String {
    let buses: Vec<String> = (1..=n)
        .map(|i| match i {
            1 => "{id: 1, type: slack}".to_string(),
            _ => format!("{{id: {i}, type: pq, pd: 0.01}}"),
        })
        .collect();
    let branches: Vec<String> = (1..n)
        .map(|i| format!("{{from: {i}, to: {}, r: 0.001, x: 0.002}}", i + 1))
        .collect();
    format!(
        "version: 1\ndt: 0.1\npower:\n  inline:\n    buses: [{}]\n    branches: [{}]\n    gens: [{{bus: 1, qmax: 500, qmin: -500, pmax: 500}}]\n",
        buses.join(", "),
        branches.join(", ")
    )
}

#[test]
fn check_warns_on_tag_count() {
    let d = std::env::temp_dir().join(format!("ff-tagwarn-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let big = d.join("big.yaml");
    std::fs::write(&big, chain_yaml(1500)).unwrap();
    let o = ff(&["check", big.to_str().unwrap(), "--steps", "0"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let err = text(&o.stderr);
    let line = err.lines().find(|l| l.starts_with("Warn: ")).expect(&err);
    let n: usize = line
        .strip_prefix("Warn: ")
        .and_then(|l| l.split(" published tags").next())
        .and_then(|n| n.parse().ok())
        .expect(line);
    assert!(n > 10_000, "{line}");
    assert_eq!(
        text(&o.stdout)
            .lines()
            .filter(|l| l.contains('=') && !l.starts_with("t="))
            .count(),
        n
    );
    assert!(
        line.contains("MB/s of datagram text at dt 0.1") && line.contains("about "),
        "{line}"
    );
    // ieee9 is far below the limit: no warning
    let o = ff(&[
        "check",
        &format!("{}/data/models/ieee9.yaml", env!("CARGO_MANIFEST_DIR")),
        "--steps",
        "0",
    ]);
    assert!(!text(&o.stderr).contains("Warn:"), "{}", text(&o.stderr));
}

#[test]
fn check_predicts_the_worst_tick() {
    let d = std::env::temp_dir().join(format!("ff-cli-predict-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let fx = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/feeder/ieee123.feeder.json"
    );
    let m = d.join("m.yaml");
    std::fs::write(&m, format!("version: 1\ndt: 10\npower:\n  feeder: {fx}\n")).unwrap();
    let m = m.to_str().unwrap();
    let o = ff(&["check", m, "--steps", "1"]);
    let err = text(&o.stderr);
    assert!(o.status.success(), "{err}");
    let line = err
        .lines()
        .find(|l| l.starts_with("Info: predicted worst tick "))
        .unwrap();
    let (x, rest) = line["Info: predicted worst tick ".len()..]
        .split_once(" ms (")
        .unwrap();
    let x: f64 = x.parse().unwrap();
    assert!(x > 0.0 && x < 2500.0, "{line}"); // a 10 s tick: far below a quarter of it, loaded or not
    let (p, rest) = rest.split_once("% of dt ").unwrap();
    assert!(p.parse::<f64>().unwrap() < 100.0 && rest == "10)", "{line}");
    assert!(!err.contains("Warn: predicted"), "{err}");
    // a dt of 0.1 ms cannot hold it
    let o = ff(&["check", m, "--steps", "1", "--dt", "0.0001"]);
    let err = text(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(err.contains("Info: predicted worst tick "), "{err}");
    let warn = err
        .lines()
        .find(|l| l.starts_with("Warn: predicted worst tick "))
        .unwrap();
    assert!(
        warn.contains(" ms is above 25% of dt 0.0001; run ferrofire bench"),
        "{warn}"
    );
    // the prediction times its own copy: `--steps 0` still prints t=0 (it used to print t=20)
    let o = ff(&["check", m, "--steps", "0"]);
    assert!(
        text(&o.stdout).starts_with("t=0.000\n"),
        "{}",
        text(&o.stdout)
    );
    // a balanced model prints no prediction
    let o = ff(&["check", MODEL, "--steps", "1"]);
    assert!(!text(&o.stderr).contains("predicted"));
}

#[test]
fn ibr_plant_checks_offline() {
    let m = concat!(env!("CARGO_MANIFEST_DIR"), "/data/models/ibr-plant.yaml");
    let o = ff(&["check", m, "--steps", "50", "--write", "bess.cmd=2@0"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    for want in ["pv_inv.p=5.0", "wind_inv.p=3.0", "bess_inv.p=2.0"] {
        assert!(out.contains(want), "{want} missing: {out}");
    }
    let soc: f64 = out
        .lines()
        .find_map(|l| l.strip_prefix("bess.soc="))
        .and_then(|v| v.trim().parse().ok())
        .expect("bess.soc line");
    assert!(soc > 0.49 && soc < 0.5, "soc {soc}");
}

/// The description column starts at the same offset on every line, long names included.
#[test]
fn template_list_columns_line_up() {
    let out = text(&ff(&["template", "list"]).stdout);
    let starts: Vec<_> = out
        .lines()
        .map(|l| {
            let w: Vec<_> = l.split_whitespace().collect();
            l.find(w[2]).unwrap()
        })
        .collect();
    assert!(starts.windows(2).all(|p| p[0] == p[1]), "{out}");
}

/// `template list` / `template new`: the starter templates from the command line.
#[test]
fn template_list_prints_every_template() {
    let o = ff(&["template", "list"]);
    assert!(o.status.success());
    let out = text(&o.stdout);
    for n in [
        "banshee-feeder1",
        "ieee123",
        "ieee13",
        "ieee14",
        "ieee8500",
        "ieee9",
        "waterway",
        "lock-and-dam",
        "pump-station",
    ] {
        assert!(
            out.lines().any(|l| l.split_whitespace().nth(1) == Some(n)),
            "{n}: {out}"
        );
    }
    assert!(out.lines().next().unwrap().starts_with("power "), "{out}");
    let j: serde_json::Value =
        serde_json::from_str(&text(&ff(&["template", "list", "--json"]).stdout)).unwrap();
    assert_eq!(j[0]["name"], "banshee-feeder1");
    assert_eq!(j[0]["category"], "power");
    assert_eq!(j[0]["files"][0]["as"], "{name}.yaml");
}

#[test]
fn template_new_writes_files_and_refuses_existing() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-template-new");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.to_str().unwrap();
    let o = ff(&["template", "new", "waterway", d]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert_eq!(text(&o.stdout).trim(), format!("wrote {d}/waterway.yaml"));
    let o = ff(&["template", "new", "waterway", d, "--as", "river"]);
    assert!(o.status.success());
    assert!(dir.join("river.yaml").exists());
    // the written file runs
    let o = ff(&[
        "check",
        dir.join("river.yaml").to_str().unwrap(),
        "--steps",
        "5",
    ]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let o = ff(&["template", "new", "waterway", d]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        text(&o.stderr)
            .trim()
            .ends_with("waterway.yaml already exists"),
        "{}",
        text(&o.stderr)
    );
    assert_eq!(text(&o.stderr).trim().lines().count(), 1);
}

#[test]
fn template_new_refuses_bad_name_and_bad_dir() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-template-bad");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.to_str().unwrap();
    let file = dir.join("plain_file");
    std::fs::write(&file, "x").unwrap();
    for args in [
        vec!["template", "new", "waterway", d, "--as", "../x"],
        vec!["template", "new", "waterway", d, "--as", "A b"],
        vec!["template", "new", "nope", d],
        vec![
            "template",
            "new",
            "waterway",
            dir.join("missing").to_str().unwrap(),
        ],
        vec!["template", "new", "waterway", file.to_str().unwrap()],
    ] {
        let o = ff(&args);
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        assert_eq!(
            text(&o.stderr).trim().lines().count(),
            1,
            "{args:?}: {}",
            text(&o.stderr)
        );
        assert!(o.stdout.is_empty(), "{args:?}");
    }
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "nothing written"
    );
}

/// `lesson check`: the shipped lessons pass; a lesson file with a wrong number fails, exits 1 and names the step.
#[test]
fn lesson_check_passes_for_shipped_lessons_and_fails_for_a_broken_one() {
    let o = ff(&["lesson", "check"]);
    assert!(o.status.success(), "{}{}", text(&o.stdout), text(&o.stderr));
    assert!(text(&o.stdout).contains("tank-to-quadruple"));
    let o = ff(&["lesson", "check", "tank-to-quadruple", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&text(&o.stdout)).unwrap();
    assert!(v[0]["steps"][0]["results"][0]["ok"].as_bool().unwrap());

    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-lesson-broken");
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data/lessons/tank-to-quadruple/lesson.yaml"
    ))
    .unwrap();
    // the closed-form level of step 1 is 10.09 cm; 11.5 is wrong
    let broken = src.replacen("value: 10.09", "value: 11.5", 1);
    assert_ne!(broken, src);
    let f = dir.join("lesson.yaml");
    std::fs::write(&f, broken).unwrap();
    let o = ff(&["lesson", "check", f.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o.stdout);
    assert!(out.contains("step 1") && out.contains("FAIL"), "{out}");
    let o = ff(&["lesson", "check", "no-such-lesson"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn check_write_takes_a_mode_name_for_a_mode_input() {
    let path = std::env::temp_dir().join(format!("ff-cli-modes-{}.yaml", std::process::id()));
    std::fs::write(&path, "version: 1\ndt: 0.1\ninputs:\n  f: {type: analog, min: 0, max: 2, modes: [ok, hi, lo]}\noutputs:\n  y: {type: analog, expr: 'f'}\n").unwrap();
    let p = path.to_str().unwrap();
    let o = ff(&["check", p, "--steps", "2", "--write", "f=lo@0"]);
    assert!(
        o.status.success() && text(&o.stdout).contains("y=2.000000"),
        "{}",
        text(&o.stderr)
    );
    let o = ff(&["check", p, "--steps", "2", "--write", "f=bogus"]);
    let e = text(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "{e}");
    assert!(e.contains("ok, hi, lo") && e.contains("--help"), "{e}");
    let _ = std::fs::remove_file(path);
}

const PUMP_STATION: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/opc/pump-station-modbus.json"
);

/// `json` in a gateway file of this test process.
fn opc_file(name: &str, json: &str) -> String {
    let p = std::env::temp_dir().join(format!("ff-opc-{name}-{}.json", std::process::id()));
    std::fs::write(&p, json).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn opc_check_prints_the_field_device_and_strict_makes_warnings_fatal() {
    let o = ff(&["opc", "--check", "--strict", "--config", PUMP_STATION]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let xml = text(&o.stdout);
    assert!(xml.starts_with("<SCEPTRE>"), "{xml}");
    assert!(xml.contains("<modbus-client>") && xml.contains("<opcua-server>"));

    let odd = opc_file(
        "odd",
        r#"{"color":"red","rtus":[{"name":"r","host":"127.0.0.1","points":[{"node":"a","read":{"type":"coil","address":1}}]}]}"#,
    );
    let o = ff(&["opc", "--check", "--config", &odd]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    assert!(text(&o.stderr).contains("Warn: ") && text(&o.stderr).contains("unknown key `color`"));
    let o = ff(&["opc", "--check", "--strict", "--config", &odd]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        text(&o.stderr).contains("1 warning(s), errors under --strict"),
        "{}",
        text(&o.stderr)
    );
    assert!(o.stdout.is_empty());

    // a listen host name that does not resolve fails the load and names the endpoint
    let named = opc_file(
        "named",
        r#"{"opc_endpoint":"opc.tcp://gateway.invalid:4840","rtus":[{"name":"r","host":"127.0.0.1","points":[{"node":"a","read":{"type":"coil","address":1}}]}]}"#,
    );
    for (args, want) in [
        (
            vec!["--config", named.as_str()],
            "opc_endpoint `opc.tcp://gateway.invalid:4840` has a host that does not resolve",
        ),
        (
            vec!["--config", "/nonexistent/opc.json"],
            "/nonexistent/opc.json: ",
        ),
        (vec![], "/etc/sceptre/opc_gateway.json: "),
    ] {
        let o = ff(&[&["opc", "--check"][..], &args].concat());
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        assert!(
            text(&o.stderr).contains(want),
            "{args:?}: {}",
            text(&o.stderr)
        );
    }
}

/// `ferrofire opc` end to end: a Modbus RTU (a field device in this process), the gateway binary polling it, an OPC UA client
/// reading and writing a node, and the control port's ledger showing the write.
#[tokio::test(flavor = "multi_thread")]
async fn opc_polls_an_rtu_serves_its_points_logs_writes_and_stops_on_sigterm() {
    use ferrofire::model::Value::Analog;
    use opcua::types::{StatusCode, Variant};
    let (rtu_port, opc, ctl) = (free_port(), free_port(), free_port());
    let rtu = clients::device(&format!(
        r#"<SCEPTRE><field-device><name>rtu</name><cycle-time>20</cycle-time>
<tags>
 <internal-tag><name>level</name><value>0</value></internal-tag>
 <internal-tag><name>setpoint</name><value>0</value></internal-tag>
</tags>
<comms><modbus-server><endpoint>tcp://127.0.0.1:{rtu_port}</endpoint><event-logging>/dev/null</event-logging>
 <input-register><address>30000</address><max-value>1000</max-value><min-value>0</min-value><tag>level</tag></input-register>
 <holding-register><address>40000</address><max-value>1000</max-value><min-value>0</min-value><tag>setpoint</tag></holding-register>
</modbus-server></comms></field-device></SCEPTRE>"#
    ));
    rtu.store.write("level", Analog(250.0)).unwrap();
    let cfg = opc_file(
        "e2e",
        &format!(
            r#"{{"opc_endpoint":"opc.tcp://127.0.0.1:{opc}","poll_interval":0.1,"rtus":[{{"name":"rtu","host":"127.0.0.1","port":{rtu_port},"points":[
{{"node":"level","read":{{"type":"input-register","address":30000}}}},
{{"node":"setpoint","read":{{"type":"holding-register","address":40000}},"write":{{"type":"holding-register","address":40000}}}}]}}]}}"#
        ),
    );
    let control = format!("tcp://127.0.0.1:{ctl}");
    let child = Command::new(BIN)
        .args(["opc", "--config", &cfg, "--control", &control])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (session, handle) = opcua_client::connect(opc).await;
    opcua_client::until_shows(&session, "level", |dv| {
        dv.status().is_good()
            && matches!(dv.value, Some(Variant::Double(x)) if (x - 250.0).abs() < 0.02)
    })
    .await;
    let wrote = opcua_client::write(&session, "setpoint", Variant::Double(500.0)).await;
    assert_eq!(wrote, StatusCode::Good);
    // 500 over [0, 1000] is 32767.5 counts: pre-rounding sends 32768 (500.0076), the fep client's truncation alone 32767 (499.992)
    clients::until("the RTU has register 32768", Duration::from_secs(3), || {
        rtu.store
            .get_f64("setpoint")
            .is_some_and(|x| (x - 32768.0 / 65.535).abs() < 1e-6)
    })
    .await;
    let reply = text(&clients::command(ctl, "LOG=0").await);
    println!("{reply}");
    let body = reply.strip_prefix("ACK=").unwrap().trim_end_matches('\0');
    let log: serde_json::Value = serde_json::from_str(body).unwrap();
    let e = &log[0];
    assert_eq!(
        (&e["by"], &e["via"], &e["tag"]),
        (
            &"ferrofire-test".into(),
            &"opcua".into(),
            &"setpoint".into()
        ),
        "{reply}"
    );
    opcua_client::bye(session, handle).await;
    let (ok, _) = terminate(child);
    assert!(ok, "a clean stop on SIGTERM");
}

/// `ferrofire opc ls|read|write` against an in-process `<opcua-server>` (`opcua_client::gateway`): the three subcommands, the
/// write in the store and its ledger, and the exit codes.
#[tokio::test(flavor = "multi_thread")]
async fn opc_client_lists_reads_and_writes_nodes() {
    use ferrofire::model::Value::{Analog, Binary};
    let port = free_port();
    let gw = opcua_client::gateway(port);
    let url = format!("opc.tcp://127.0.0.1:{port}/");
    gw.store.write("level", Analog(250.12345)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    let (session, handle) = opcua_client::connect(port).await; // the server is up
    opcua_client::until_shows(&session, "level", |dv| dv.status().is_good()).await;
    opcua_client::bye(session, handle).await;

    let ls = ff(&["opc", "ls", "--url", &url]);
    assert!(ls.status.success(), "{}", text(&ls.stderr));
    assert_eq!(
        text(&ls.stdout),
        "ns=2;s=level\t250.123\tGood\nns=2;s=pump\t0\tGood\nns=2;s=setpoint\t0\tGood\n"
    );

    // a bare name is ns=2;s=<name>; a full node id is the same node
    let read = ff(&["opc", "read", "-u", &url, "level", "ns=2;s=pump"]);
    assert_eq!(
        text(&read.stdout),
        "ns=2;s=level\t250.123\tGood\nns=2;s=pump\t0\tGood\n"
    );

    // a negative value parses, and is clamped to the range of the node (0 to 1000)
    let w = ff(&["opc", "write", "--url", &url, "setpoint", "-5"]);
    assert_eq!(
        (w.status.code(), text(&w.stdout)),
        (Some(0), "Good\n".into())
    );
    let w = ff(&["opc", "write", "--url", &url, "setpoint", "500"]);
    assert_eq!(w.status.code(), Some(0), "{}", text(&w.stderr));
    clients::until(
        "the write reaches the store",
        Duration::from_secs(3),
        || {
            gw.store
                .get_f64("setpoint/write")
                .is_some_and(|x| (x - 500.0).abs() < 0.02)
        },
    )
    .await;
    let log = gw.store.log_since(0);
    assert!(
        log.iter()
            .any(|e| e.by == "ferrofire-opc" && e.via == "opcua" && e.tag == "setpoint/write"),
        "{log:?}"
    );

    // a read-only node: refused, exit 1, the status on stdout
    let w = ff(&["opc", "write", "--url", &url, "level", "1"]);
    assert_eq!(
        (w.status.code(), text(&w.stdout)),
        (Some(1), "BadUserAccessDenied\n".into())
    );
    // a node that does not exist: the read shows a Bad status and exits 1
    let r = ff(&["opc", "read", "--url", &url, "nope"]);
    assert_eq!(r.status.code(), Some(1));
    assert!(
        text(&r.stdout).starts_with("ns=2;s=nope\t-\tBadNodeIdUnknown"),
        "{}",
        text(&r.stdout)
    );
    // not a node id
    let r = ff(&["opc", "read", "--url", &url, "ns=x;s=a"]);
    assert_eq!(r.status.code(), Some(1));
    assert!(
        text(&r.stderr).starts_with("ferrofire opc: ns=x;s=a: not a node id"),
        "{}",
        text(&r.stderr)
    );
}

/// `ferrofire top --opc URL --once` lists the nodes with their values; a bad url and a missing `--fd` or `--opc` fail with a text.
#[tokio::test(flavor = "multi_thread")]
async fn top_opc_once_lists_the_nodes() {
    use ferrofire::model::Value::{Analog, Binary};
    let port = free_port();
    let gw = opcua_client::gateway(port);
    let url = format!("opc.tcp://127.0.0.1:{port}/");
    gw.store.write("level", Analog(250.5)).unwrap();
    gw.store.write("up", Binary(true)).unwrap();
    let (session, handle) = opcua_client::connect(port).await;
    opcua_client::until_shows(&session, "level", |dv| dv.status().is_good()).await;
    opcua_client::bye(session, handle).await;
    let o = ff(&["top", "--opc", &url, "--once"]);
    assert!(o.status.success(), "{}", text(&o.stderr));
    let out = text(&o.stdout);
    assert!(out.contains("level=250.5 age="), "{out}");
    assert!(out.contains("setpoint=0 age="), "{out}");

    let o = ff(&["top", "--write", "--once"]);
    assert!(text(&o.stderr).contains("--write needs --fd or --opc"));
    let o = ff(&["top", "--opc", "opc.tcp://127.0.0.1:1/", "--fd", "x"]);
    assert_eq!(o.status.code(), Some(2));
}

/// The `--opc --write` channel: a request writes the node as a Double (it reaches the store), a read-only node is refused with
/// its status, and without `write` there is no channel.
#[tokio::test(flavor = "multi_thread")]
async fn top_opc_write_reaches_the_store_and_a_refusal_shows() {
    use ferrofire::top::Msg;
    let port = free_port();
    let gw = opcua_client::gateway(port);
    let url = format!("opc.tcp://127.0.0.1:{port}/");
    let (session, handle) = opcua_client::connect(port).await;
    opcua_client::bye(session, handle).await;
    let (tx, rx) = std::sync::mpsc::channel();
    let t0 = std::time::Instant::now();
    let w = tokio::task::spawn_blocking(move || {
        ferrofire::opc::top::start(&url, true, "me".into(), t0, tx)
    })
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert_eq!(w.by, "me");
    w.tx.send("VIA=tui;BY=me;WRITE=setpoint:500".into())
        .unwrap();
    w.tx.send("VIA=tui;BY=me;WRITE=level:1".into()).unwrap();
    let failed = tokio::task::spawn_blocking(move || loop {
        let m = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        if let Msg::WriteFailed(id, tag, why) = m {
            return (id, tag, why);
        }
    })
    .await
    .unwrap();
    assert_eq!(failed, (2, "level".into(), "BadUserAccessDenied".into()));
    clients::until(
        "the write reaches the store",
        Duration::from_secs(3),
        || {
            gw.store
                .get_f64("setpoint/write")
                .is_some_and(|x| (x - 500.0).abs() < 0.02)
        },
    )
    .await;
    assert!(gw
        .store
        .log_since(0)
        .iter()
        .any(|e| e.by == "ferrofire-top" && e.via == "opcua"));
}

/// No server on the url: the client says so and exits 1 at once (connection refused), not after a long wait.
#[test]
fn opc_client_with_no_server_fails_fast() {
    let url = format!("opc.tcp://127.0.0.1:{}/", free_port());
    let t = std::time::Instant::now();
    let o = ff(&["opc", "read", "--url", &url, "a"]);
    assert_eq!(o.status.code(), Some(1));
    let err = text(&o.stderr);
    assert!(err.starts_with(&format!("ferrofire opc: {url}: ")), "{err}");
    assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());
}

/// A server that cannot bind ends `ferrofire opc` with exit 1 (ferrofire-wj29), so that a supervisor restarts it.
#[test]
fn opc_exits_non_zero_when_the_server_cannot_bind() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let cfg = opc_file(
        "bind",
        &format!(
            r#"{{"opc_endpoint":"opc.tcp://127.0.0.1:{port}","rtus":[{{"name":"r","host":"127.0.0.1","port":1,"points":[{{"node":"a","read":{{"type":"coil","address":1}}}}]}}]}}"#
        ),
    );
    let o = ff(&["opc", "--config", &cfg]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("opcua-server"),
        "{}",
        text(&o.stderr)
    );
}

/// `check` on a fetch-mode template whose data is not fetched yet names the make command.
#[test]
fn check_on_a_template_with_missing_data_names_the_make_command() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-check-missing");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.to_str().unwrap();
    assert!(ff(&["template", "new", "ieee13", d]).status.success());
    let o = ff(&["check", dir.join("ieee13.yaml").to_str().unwrap()]);
    assert!(!o.status.success());
    let e = text(&o.stderr);
    assert!(e.contains("`make ieee13-export`"), "{e}");
}
