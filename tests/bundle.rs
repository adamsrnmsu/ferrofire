//! `ferrofire bundle`: round trip, a bundled provider that serves its model, subcommands still win, wrong architecture and
//! a tampered payload refused.
use ferrofire::bundle::{embedded, write, Arch};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_ferrofire");

fn host() -> Arch {
    if cfg!(target_arch = "x86_64") {
        Arch::X86_64
    } else {
        Arch::Aarch64
    }
}

fn other() -> Arch {
    if host() == Arch::X86_64 {
        Arch::Aarch64
    } else {
        Arch::X86_64
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ff-bundle-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Run `f` (an exec of a file this test just wrote), retrying while it fails with ETXTBSY. Another test thread forking
/// at that instant gives its child a copy of our write fd until the child's own exec closes it, so the kernel briefly
/// sees the file open for writing; the window is microseconds, so a short retry is the standard fix.
fn exec<T>(mut f: impl FnMut() -> std::io::Result<T>) -> T {
    for _ in 0..200 {
        match f() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(Duration::from_millis(5))
            }
            r => return r.unwrap(),
        }
    }
    f().unwrap()
}

fn model(f: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/models")
        .join(f)
}

fn bundle(name: &str, m: &Path) -> PathBuf {
    let out = tmp(name).join("provider");
    write(Path::new(BIN), m, host(), &out).unwrap();
    out
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_round_trip() {
    let out = bundle("round", &model("ieee9.yaml"));
    let b = embedded(&out).unwrap().unwrap();
    assert_eq!(b.files.len(), 1);
    assert_eq!(b.files[0].0, "ieee9.yaml");
    assert_eq!(b.files[0].1, std::fs::read(model("ieee9.yaml")).unwrap());
    assert_eq!(b.id.len(), 16);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert!(embedded(Path::new(BIN)).unwrap().is_none());
    // a bundled base is stripped, not nested
    let again = tmp("round").join("again");
    write(&out, &model("waterway.yaml"), host(), &again).unwrap();
    let b = embedded(&again).unwrap().unwrap();
    assert_eq!(b.files[0].0, "waterway.yaml");
    assert_eq!(
        std::fs::metadata(&again).unwrap().len() - std::fs::metadata(BIN).unwrap().len(),
        std::fs::metadata(model("waterway.yaml")).unwrap().len() + 4 + 13 + 8 + 48
    );
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn case_files_travel_with_the_model() {
    let d = tmp("case");
    let m = "version: 1\ndt: 0.1\npower:\n  case: net/c.m\n  tags: pypower\n";
    std::fs::create_dir_all(d.join("net")).unwrap();
    std::fs::write(d.join("v1.yaml"), m.replace("c.m", "c.py")).unwrap();
    let case9 = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/golden/case9.py");
    std::fs::write(d.join("net/c.py"), std::fs::read(&case9).unwrap()).unwrap();
    // the case file travels with the model, by relative path, and extracts beside it
    let ok = d.join("ok");
    write(Path::new(BIN), &d.join("v1.yaml"), host(), &ok).unwrap();
    let b = embedded(&ok).unwrap().unwrap();
    assert_eq!(b.files.len(), 2);
    assert_eq!(
        b.files[1],
        ("net/c.py".to_string(), std::fs::read(&case9).unwrap())
    );
    let model = b.extract().unwrap();
    assert_eq!(
        std::fs::read(&model).unwrap(),
        std::fs::read(d.join("v1.yaml")).unwrap()
    );
    assert_eq!(
        std::fs::read(model.parent().unwrap().join("net/c.py")).unwrap(),
        std::fs::read(&case9).unwrap()
    );
    b.extract().unwrap(); // a second start leaves identical files alone
    std::fs::write(d.join("v1.yaml"), m).unwrap();
    // the case file is missing: refused, nothing written
    let out = d.join("out");
    assert!(write(Path::new(BIN), &d.join("v1.yaml"), host(), &out)
        .unwrap_err()
        .contains("c.m"));
    assert!(!out.exists());
    // a case that escapes the directory is refused
    std::fs::write(d.join("up.yaml"), m.replace("net/c.m", "../c.m")).unwrap();
    assert!(write(Path::new(BIN), &d.join("up.yaml"), host(), &out).is_err());
}

/// A header-only ELF with `e_machine` set: enough for `write` to pick the base's architecture.
#[test]
fn elf_machine_maps_to_arch() {
    let d = tmp("elf");
    let elf = |m: u16| {
        let mut b = vec![0x7F, b'E', b'L', b'F', 2, 1];
        b.resize(18, 0);
        b.extend(m.to_le_bytes());
        b
    };
    for (m, ok, bad) in [
        (0x3E, Arch::X86_64, Arch::Aarch64),
        (0xB7, Arch::Aarch64, Arch::X86_64),
    ] {
        let base = d.join(format!("base{m}"));
        std::fs::write(&base, elf(m)).unwrap();
        write(&base, &model("ieee9.yaml"), ok, &d.join("o")).unwrap();
        let e = write(&base, &model("ieee9.yaml"), bad, &d.join("o2")).unwrap_err();
        assert!(
            e.contains(&format!("is {ok}")) && e.contains(&format!("target is {bad}")),
            "{e}"
        );
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn req(ep: &str, m: &str) -> Option<String> {
    let s = zmq::Context::new().socket(zmq::REQ).unwrap();
    s.set_rcvtimeo(500).unwrap();
    s.set_sndtimeo(500).unwrap(); // a REQ with no peer blocks in send
    s.set_linger(0).unwrap();
    s.connect(ep).unwrap();
    s.send(m, 0).ok()?;
    let r = s.recv_bytes(0).ok()?;
    Some(
        String::from_utf8_lossy(&r)
            .trim_end_matches('\0')
            .to_string(),
    )
}

fn stop(mut c: Child) {
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
    c.wait().unwrap();
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundled_provider_serves_model() {
    let exe = bundle("serve", &model("ieee9.yaml"));
    let server = format!("tcp://127.0.0.1:{}", free_port());
    let mut child = exec(|| {
        Command::new(&exe)
            .args(["--server", &server, "--publish", "udp://*;127.0.0.1:45998"])
            .args(["--rate", "0.05"])
            .stdout(Stdio::piped())
            .spawn()
    });
    // The provider prints its "Info: ferrofire run" line once the REP socket is up. Wait for that line, not a fixed poll budget:
    // the instrumented (make crap) build is slow to start on a shared runner. A provider that dies first closes stdout at once.
    let (tx, rx) = std::sync::mpsc::channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(l);
        }
    });
    let mut said = vec![];
    while let Ok(l) = rx.recv_timeout(Duration::from_secs(120)) {
        let up = l.contains("ferrofire run");
        said.push(l);
        if up {
            break;
        }
    }
    let mut hz = None;
    for _ in 0..50 {
        if let Some(r) =
            req(&server, "READ=freq.hz").and_then(|r| r.strip_prefix("ACK=").map(String::from))
        {
            hz = r.parse::<f64>().ok();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    stop(child);
    assert!(
        (hz.unwrap_or_else(|| panic!("freq.hz answered; the provider said {said:?}")) - 60.0).abs()
            < 1e-6,
        "{hz:?}"
    );
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn subcommand_wins() {
    let exe = bundle("sub", &model("ieee9.yaml"));
    let o = exec(|| {
        Command::new(&exe)
            .args([
                "check",
                model("waterway.yaml").to_str().unwrap(),
                "--steps",
                "1",
            ])
            .output()
    });
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success() && out.contains("lowerwater.height="),
        "{out}"
    );
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn version_flag_is_the_clis() {
    let exe = bundle("ver", &model("ieee9.yaml"));
    let o = exec(|| Command::new(&exe).arg("--version").output());
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("ferrofire"));
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn wrong_arch_refused() {
    let out = tmp("arch").join("p");
    let e = write(Path::new(BIN), &model("ieee9.yaml"), other(), &out).unwrap_err();
    assert!(
        e.contains(&host().to_string()) && e.contains(&other().to_string()),
        "{e}"
    );
    assert!(!out.exists());
    // the CLI says the same and exits non-zero
    let o = Command::new(BIN)
        .args([
            "bundle",
            model("ieee9.yaml").to_str().unwrap(),
            "--target",
            &other().to_string(),
        ])
        .args(["-o", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("target is"));
    // not an ELF at all
    let junk = tmp("arch").join("junk");
    std::fs::write(&junk, b"#!/bin/sh\n").unwrap();
    assert!(write(&junk, &model("ieee9.yaml"), host(), &out)
        .unwrap_err()
        .contains("ELF"));
}

#[test]
fn bad_model_is_not_bundled() {
    let d = tmp("bad");
    std::fs::write(
        d.join("m.yaml"),
        "version: 2\ndt: 0.1\nblocks: [{id: a, type: nope}]\n",
    )
    .unwrap();
    let out = d.join("out");
    assert!(write(Path::new(BIN), &d.join("m.yaml"), host(), &out).is_err());
    assert!(!out.exists());
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn tampered_bundle_refuses_to_start() {
    let exe = bundle("tamper", &model("ieee9.yaml"));
    let good = std::fs::read(&exe).unwrap();
    let at = good.len() - 48 - 10; // inside the payload
    let mut bad = good.clone();
    bad[at] ^= 1;
    let p = exe.with_file_name("bad");
    std::fs::write(&p, &bad).unwrap();
    std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let e = embedded(&p).unwrap_err();
    assert!(e.contains("checksum"), "{e}");
    for args in [vec![], vec!["--rate", "0.1"], vec!["check", "x"]] {
        let o = exec(|| Command::new(&p).args(&args).output());
        assert!(!o.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("checksum"));
    }
    // a lying length is an error too
    let mut bad = good;
    let n = bad.len();
    bad[n - 48..n - 40].copy_from_slice(&u64::MAX.to_le_bytes());
    std::fs::write(&p, &bad).unwrap();
    assert!(embedded(&p).unwrap_err().contains("payload bytes"));
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_carries_bench_and_warns_on_another_host() {
    let d = tmp("bench");
    let mut r = ferrofire::bench::Report {
        model: "ieee9".into(),
        host: ferrofire::bench::Host {
            arch: "elsewhere-arch".into(),
            cpu: "elsewhere".into(),
            cores: 7,
        },
        dt: 100.0,
        load_ms: 1.0,
        pass: true,
        classes: vec![],
        lag_ms: 0.0,
        refused_writes: vec![],
        max_iterations: None,
        controls: false,
    };
    let rp = d.join("report.json");
    std::fs::write(&rp, serde_json::to_vec(&r).unwrap()).unwrap();
    let out = d.join("provider");
    ferrofire::bundle::write_with(
        Path::new(BIN),
        &model("ieee9.yaml"),
        host(),
        &out,
        Some(&rp),
    )
    .unwrap();
    let b = embedded(&out).unwrap().unwrap();
    assert_eq!(b.bench(), Some(r.clone()));
    assert!(embedded(&bundle("nobench", &model("ieee9.yaml")))
        .unwrap()
        .unwrap()
        .bench()
        .is_none());

    let serve = |exe: &Path| {
        let server = format!("tcp://127.0.0.1:{}", free_port());
        let mut c = Command::new(exe)
            .args(["--server", &server, "--publish", "udp://*;127.0.0.1:45998"])
            .args(["--rate", "0.05"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut up = false;
        for _ in 0..50 {
            if req(&server, "READ=freq.hz").is_some() {
                up = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM) };
        let mut s = String::new();
        c.stdout.take().unwrap().read_to_string(&mut s).unwrap();
        c.wait().unwrap();
        (up, s)
    };
    let (up, text) = serve(&out);
    assert!(up, "still serves: {text}");
    assert!(
        text.contains(
            "Warn: bench result is from elsewhere (7 cores, elsewhere-arch); this host is "
        ),
        "{text}"
    );
    assert!(text.contains("; run ferrofire bench here"), "{text}");
    // a result from this very host is not warned about
    r.host = ferrofire::bench::host();
    std::fs::write(&rp, serde_json::to_vec(&r).unwrap()).unwrap();
    let same = d.join("same");
    ferrofire::bundle::write_with(
        Path::new(BIN),
        &model("ieee9.yaml"),
        host(),
        &same,
        Some(&rp),
    )
    .unwrap();
    let (up, text) = serve(&same);
    assert!(up && !text.contains("bench result"), "{text}");
    // a report that is not a report is refused at bundle time
    std::fs::write(&rp, b"{}").unwrap();
    let e = ferrofire::bundle::write_with(
        Path::new(BIN),
        &model("ieee9.yaml"),
        host(),
        &d.join("x"),
        Some(&rp),
    )
    .unwrap_err();
    assert!(e.contains("report.json"), "{e}");
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_carries_the_feeder() {
    let d = tmp("feeder");
    let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/feeder/ieee13.feeder.json");
    std::fs::create_dir_all(d.join("net")).unwrap();
    std::fs::copy(&fx, d.join("net/f.feeder.json")).unwrap();
    std::fs::write(
        d.join("m.yaml"),
        "version: 1\ndt: 0.05\npower:\n  feeder: net/f.feeder.json\n",
    )
    .unwrap();
    let out = d.join("out");
    write(Path::new(BIN), &d.join("m.yaml"), host(), &out).unwrap();
    let b = embedded(&out).unwrap().unwrap();
    let names: Vec<_> = b.files.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, ["m.yaml", "net/f.feeder.json"]);
    assert_eq!(b.files[1].1, std::fs::read(&fx).unwrap());
    // the bundle's model runs from its own directory, with the original gone
    std::fs::remove_dir_all(d.join("net")).unwrap();
    let at = b.extract().unwrap();
    let yaml = std::fs::read_to_string(&at).unwrap();
    let mut m = ferrofire::model::Model::load_in(&yaml, at.parent()).unwrap();
    m.step(0.05);
    assert!(m.tags().any(|(t, _)| t == "bus_634.voltage_mag_p1"));
    // a missing feeder file is refused, nothing written
    std::fs::write(
        d.join("bad.yaml"),
        "version: 1\ndt: 0.05\npower:\n  feeder: gone.json\n",
    )
    .unwrap();
    let e = write(Path::new(BIN), &d.join("bad.yaml"), host(), &d.join("o2")).unwrap_err();
    assert!(e.contains("gone.json"), "{e}");
    assert!(!d.join("o2").exists());
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn bundle_carries_a_diagrams_feeder_file() {
    let d = tmp("feeder-diagram");
    let fx = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/feeder/ieee13.feeder.json");
    std::fs::create_dir_all(d.join("net")).unwrap();
    std::fs::copy(&fx, d.join("net/f.feeder.json")).unwrap();
    // a disabled feeder block's file is neither needed nor carried
    let yaml = "version: 2\ndt: 0.05\nblocks:\n  - {id: f, type: feeder, params: {file: net/f.feeder.json}}\n  \
                - {id: g, type: feeder, params: {file: gone.json}, disabled: true}\n";
    std::fs::write(d.join("m.yaml"), yaml).unwrap();
    let out = d.join("out");
    write(Path::new(BIN), &d.join("m.yaml"), host(), &out).unwrap();
    let b = embedded(&out).unwrap().unwrap();
    let names: Vec<_> = b.files.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, ["m.yaml", "net/f.feeder.json"]);
    std::fs::remove_dir_all(d.join("net")).unwrap();
    let at = b.extract().unwrap();
    let text = std::fs::read_to_string(&at).unwrap();
    let mut m = ferrofire::model::Model::load_in(&text, at.parent()).unwrap();
    m.step(0.05);
    assert!(m.tags().any(|(t, _)| t == "bus_634.voltage_mag_p1"));
}

#[cfg_attr(
    target_os = "macos",
    ignore = "macOS: a bundle needs a Linux (ELF) base"
)]
#[test]
fn ibr_plant_bundles() {
    let out = bundle("ibr", &model("ibr-plant.yaml"));
    let b = embedded(&out).unwrap().unwrap();
    assert_eq!(b.files[0].0, "ibr-plant.yaml");
    assert_eq!(
        b.files[0].1,
        std::fs::read(model("ibr-plant.yaml")).unwrap()
    );
}
