//! `ferrofire watch`: run whatever executable sits at `--firmware` as `field-device --file <config>`, and restart it
//! when the firmware or the config changes (same hash on two consecutive polls). A crashed child restarts with backoff.
//! No allow-list: any executable is run. ponytail: plain polling, no inotify; add it if sub-poll latency matters.
use crate::sys;
use clap::Args;
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Args)]
pub struct Cli {
    /// Firmware executable to supervise (copied to <run-dir>/active before each start)
    #[arg(long, value_name = "PATH")]
    firmware: PathBuf,
    /// Field-device config passed to the firmware as `field-device --file <PATH>`
    #[arg(long, value_name = "PATH")]
    file: PathBuf,
    /// Poll interval for change detection, milliseconds
    #[arg(long, default_value_t = 500)]
    poll_ms: u64,
    /// Directory for the private copy of the firmware
    #[arg(long, default_value = "/run/ferrofire")]
    run_dir: PathBuf,
}

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn on_stop(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

/// firmware, config, ladder file (`None` when the config names none or any of them is unreadable).
type Hashes = (Option<String>, Option<String>, Option<String>);

/// The SHA-256 of `b` as lowercase hex.
pub(crate) fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha256(p: &Path) -> Option<String> {
    fs::read(p).ok().map(|b| hex(&b))
}

/// The config's `<ladder><file>`, a relative one resolved against the config's directory (as `fd::load` does).
fn ladder_path(cfg: &Path) -> Option<PathBuf> {
    let file = crate::fd::config::ladder_file(&fs::read_to_string(cfg).ok()?)?;
    Some(cfg.parent().unwrap_or(Path::new(".")).join(file))
}

/// Which of the three differs, firmware first.
fn reason(a: &Hashes, b: &Hashes) -> &'static str {
    if a.0 != b.0 {
        "firmware"
    } else if a.1 != b.1 {
        "config"
    } else {
        "ladder"
    }
}

fn status_text(s: ExitStatus) -> String {
    s.code().map_or_else(
        || format!("signal {}", s.signal().unwrap_or(0)),
        |c| c.to_string(),
    )
}

/// SIGTERM the firmware's process group, up to 5 s grace for the leader, then SIGKILL whatever is left of the
/// group. The group, not the pid: a firmware script without `exec` leaves the device as a grandchild holding its ports.
fn stop_child(c: &mut Child) {
    let group = -(c.id() as i32);
    sys::kill(group, libc::SIGTERM);
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && matches!(c.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(20));
    }
    sys::kill(group, libc::SIGKILL);
    let _ = c.wait();
}

/// Copy the firmware to `active` and run it. The bytes are read once and must hash to `want` (what passed the
/// stability check); otherwise the file is mid-push, nothing runs and `Ok(None)` is returned.
fn start(cli: &Cli, want: &str) -> Result<Option<Child>, String> {
    let bytes =
        fs::read(&cli.firmware).map_err(|e| format!("read {}: {e}", cli.firmware.display()))?;
    let got = hex(&bytes);
    if got != want {
        return Ok(None);
    }
    let active = cli.run_dir.join("active");
    let tmp = cli.run_dir.join("active.tmp");
    fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &active).map_err(|e| e.to_string())?;
    eprintln!("watch: firmware sha256={got}");
    Command::new(&active)
        .args(["field-device", "--file"])
        .arg(&cli.file)
        .current_dir(&cli.run_dir) // the device writes event logs to relative paths; the device root is read-only
        .process_group(0) // its own group, so stop_child reaches the whole firmware
        .spawn()
        .map(Some)
        .map_err(|e| e.to_string())
}

struct Watch {
    cli: Cli,
    child: Option<Child>,
    applied: Option<Hashes>, // what the current/last start used
    pending: Option<Hashes>, // seen once, not yet stable
    backoff: u64,
    retry_at: Instant,
}

impl Watch {
    fn fail(&mut self) {
        self.retry_at = Instant::now() + Duration::from_secs(self.backoff);
        self.backoff = (self.backoff * 2).min(30);
    }

    /// Hash the firmware, config and ladder file; true when a new set has been stable for two polls (the old child is stopped).
    /// A new ladder file alone is not one of those: the running child reloads it.
    fn changed(&mut self) -> bool {
        let now: Hashes = (
            sha256(&self.cli.firmware),
            sha256(&self.cli.file),
            ladder_path(&self.cli.file).and_then(|p| sha256(&p)),
        );
        if self.applied.as_ref() == Some(&now) {
            self.pending = None;
            return false;
        }
        if self.pending.as_ref() != Some(&now) {
            self.pending = Some(now);
            return false;
        }
        if let Some(a) = &self.applied {
            let why = reason(a, &now);
            if why == "ladder" && self.reload() {
                self.applied = self.pending.take();
                return false;
            }
            eprintln!("watch: restart: {why} changed");
        }
        self.applied = self.pending.take();
        self.backoff = 1;
        self.stop();
        true
    }

    /// Ask a running device to load the ladder file again (SIGUSR1; it logs whether it took the program). False when
    /// no device runs. A firmware with no handler dies of the signal and is started again, as a restart would.
    fn reload(&mut self) -> bool {
        let Some(c) = self.child.as_mut() else {
            return false;
        };
        if !matches!(c.try_wait(), Ok(None)) {
            return false;
        }
        eprintln!("watch: reload: ladder changed");
        sys::kill(c.id() as i32, libc::SIGUSR1);
        true
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            stop_child(&mut c);
        }
    }

    fn reap(&mut self) {
        let Some(Ok(Some(s))) = self.child.as_mut().map(Child::try_wait) else {
            return;
        };
        eprintln!("watch: exited status={}", status_text(s));
        // the leader is gone: anything it left behind in its group would hold the device's ports
        if let Some(c) = self.child.take() {
            sys::kill(-(c.id() as i32), libc::SIGKILL);
        }
        self.fail();
    }

    fn launch(&mut self) {
        let hash = self.applied.as_ref().and_then(|a| a.0.clone());
        let r = hash
            .ok_or_else(|| "firmware unreadable".to_string())
            .and_then(|h| start(&self.cli, &h));
        match r {
            Ok(Some(c)) => {
                eprintln!("watch: started pid={}", c.id());
                self.child = Some(c);
            }
            // firmware changed under us: the next tick sees the new hash, so retry at once
            Ok(None) => self.retry_at = Instant::now(),
            Err(e) => {
                eprintln!("watch: start failed: {e}");
                self.fail();
            }
        }
    }

    fn tick(&mut self) {
        let go = self.changed();
        self.reap();
        if self.child.is_none()
            && (go || (self.applied.is_some() && Instant::now() >= self.retry_at))
        {
            self.launch();
        }
    }
}

pub fn main(cli: Cli) -> i32 {
    if let Err(e) = fs::create_dir_all(&cli.run_dir) {
        eprintln!("watch: cannot create {}: {e}", cli.run_dir.display());
        return 1;
    }
    sys::on_stop_signals(on_stop);
    let poll = Duration::from_millis(cli.poll_ms);
    let mut w = Watch {
        cli,
        child: None,
        applied: None,
        pending: None,
        backoff: 1,
        retry_at: Instant::now(),
    };
    while !STOP.load(Ordering::SeqCst) {
        w.tick();
        std::thread::sleep(poll);
    }
    w.stop();
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(a: &str, b: &str, c: Option<&str>) -> Hashes {
        (Some(a.into()), Some(b.into()), c.map(Into::into))
    }

    fn setup(tag: &str, cfg: &str) -> (PathBuf, Watch) {
        let d = std::env::temp_dir().join(format!("ff-watch-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("fw"), "fw").unwrap();
        fs::write(d.join("config.xml"), cfg).unwrap();
        let w = Watch {
            cli: Cli {
                firmware: d.join("fw"),
                file: d.join("config.xml"),
                poll_ms: 1,
                run_dir: d.join("run"),
            },
            child: None,
            applied: None,
            pending: None,
            backoff: 1,
            retry_at: Instant::now(),
        };
        (d, w)
    }

    const WITH: &str =
        "<SCEPTRE><field-device><name>d</name><ladder><file>p.json</file></ladder></field-device></SCEPTRE>";

    #[test]
    fn ladder_change_restarts_after_two_stable_polls() {
        let (d, mut w) = setup("chg", WITH);
        fs::write(d.join("p.json"), "one").unwrap();
        assert!(!w.changed() && w.changed()); // first start
        assert!(!w.changed());
        fs::write(d.join("p.json"), "two").unwrap();
        assert!(!w.changed(), "seen once is not stable");
        assert!(w.changed(), "stable on the second poll");
        assert!(!w.changed());
    }

    #[test]
    fn ladder_change_signals_a_running_device_and_config_change_stops_it() {
        let (d, mut w) = setup("usr1", WITH);
        fs::write(d.join("p.json"), "one").unwrap();
        w.changed();
        assert!(w.changed());
        let device = || Command::new("sleep").arg("30").process_group(0).spawn();
        w.child = Some(device().unwrap());
        fs::write(d.join("p.json"), "two").unwrap();
        assert!(!w.changed() && !w.changed(), "no restart");
        assert!(!w.changed(), "asked once, no loop");
        let got = w.child.as_mut().unwrap().wait().unwrap();
        assert_eq!(got.signal(), Some(libc::SIGUSR1));
        // that child is gone: the next ladder change starts a device
        fs::write(d.join("p.json"), "three").unwrap();
        assert!(!w.changed() && w.changed());
        assert!(w.child.is_none());
        w.child = Some(device().unwrap());
        fs::write(d.join("p.json"), "four").unwrap();
        fs::write(d.join("config.xml"), format!("{WITH} ")).unwrap();
        assert!(!w.changed() && w.changed(), "config and ladder: restart");
        assert!(w.child.is_none());
    }

    #[test]
    fn ladder_file_missing_hashes_as_absent() {
        let (d, mut w) = setup("gone", WITH);
        fs::write(d.join("p.json"), "one").unwrap();
        w.changed();
        assert!(w.changed());
        assert!(w.applied.as_ref().unwrap().2.is_some());
        fs::remove_file(d.join("p.json")).unwrap();
        assert!(!w.changed() && w.changed());
        assert_eq!(w.applied.as_ref().unwrap().2, None);
    }

    #[test]
    fn config_without_ladder_hashes_as_before() {
        let (d, mut w) = setup("none", "<SCEPTRE><field-device/></SCEPTRE>");
        fs::write(d.join("p.json"), "ignored").unwrap();
        w.changed();
        assert!(w.changed());
        assert_eq!(w.applied.as_ref().unwrap().2, None);
        fs::write(d.join("p.json"), "still ignored").unwrap();
        assert!(!w.changed() && !w.changed());
        assert_eq!(ladder_path(&d.join("missing.xml")), None);
        assert_eq!(ladder_path(&d.join("config.xml")), None);
    }

    #[test]
    fn ladder_path_is_relative_to_the_config_dir() {
        let (d, _w) = setup("path", WITH);
        assert_eq!(ladder_path(&d.join("config.xml")), Some(d.join("p.json")));
    }

    #[test]
    fn restart_reason_names_ladder() {
        let base = h("f", "c", Some("l"));
        assert_eq!(reason(&base, &h("F", "c", Some("l"))), "firmware");
        assert_eq!(reason(&base, &h("f", "C", Some("l"))), "config");
        assert_eq!(reason(&base, &h("f", "c", Some("L"))), "ladder");
        assert_eq!(reason(&base, &h("f", "c", None)), "ladder");
    }

    #[test]
    fn failed_start_backs_off_and_retries() {
        let (d, mut w) = setup("fail", WITH);
        fs::write(d.join("p.json"), "one").unwrap();
        fs::create_dir_all(d.join("run")).unwrap();
        fs::write(d.join("fw"), "#!/bin/sh\nexit 1\n").unwrap(); // a device that cannot load its ladder
        w.tick();
        w.tick(); // stable: launch
        assert!(w.child.is_some());
        let t = Instant::now() + Duration::from_secs(5);
        while w.child.is_some() && Instant::now() < t {
            std::thread::sleep(Duration::from_millis(10));
            w.tick();
        }
        assert!(w.child.is_none(), "exit reaped");
        assert_eq!(w.backoff, 2, "back-off doubled");
        assert!(w.retry_at > Instant::now(), "next start waits");
    }
}
