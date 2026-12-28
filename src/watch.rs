//! `ferrofire watch`: run whatever executable sits at `--firmware` as `field-device --file <config>`, and restart it
//! when the firmware or the config changes (same hash on two consecutive polls). A crashed child restarts with backoff.
//! No allow-list: any executable is run. ponytail: plain polling, no inotify; add it if sub-poll latency matters.
//! With `--power` the device also needs electricity: a tag of the provider's stream says whether its bus is alive.
use crate::bennu::{group_for, parse_udp};
use crate::datagram::Receiver;
use crate::probe::{self, Cond};
use crate::sys;
use crate::transport::DEFAULT_PUBLISH;
use clap::Args;
use sha2::{Digest, Sha256};
use std::fs;
use std::net::UdpSocket;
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
    /// The device has power while this holds on the provider's stream, for example 'bus-3.voltage >= 0.9'
    #[arg(long, value_name = "TAG OP NUMBER", value_parser = Cond::parse)]
    power: Option<Cond>,
    /// Seconds the device runs on without power before it is stopped
    #[arg(long, value_name = "SECONDS", default_value = "0", value_parser = seconds, requires = "power")]
    battery: Duration,
    /// Publish endpoint that carries the --power tag
    #[arg(long, value_name = "ENDPOINT", default_value = DEFAULT_PUBLISH, value_parser = endpoint, requires = "power")]
    listen: String,
}

fn seconds(s: &str) -> Result<Duration, String> {
    let bad = || format!("`{s}`: expected seconds, 0 or more");
    Duration::try_from_secs_f64(s.parse().map_err(|_| bad())?).map_err(|_| bad())
}

fn endpoint(s: &str) -> Result<String, String> {
    parse_udp(s).map(|_| s.into())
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

/// A stream with nothing to say for this long is silent.
const SILENT: Duration = Duration::from_secs(5);

/// The supply of the device: on until a value of the tag says otherwise, then on battery, then empty.
struct Power {
    cond: Cond,
    battery: Duration,
    listen: String,
    /// `Err` until the endpoint opens: at boot the network can come up after the watcher.
    sock: Result<UdpSocket, String>,
    rx: Receiver,
    /// A value of the tag has arrived.
    seen: bool,
    /// The last datagram, or the start.
    heard: Instant,
    warned: bool,
    /// Since when the condition fails.
    out: Option<Instant>,
    empty: bool,
}

impl Power {
    fn new(cli: &Cli) -> Option<Power> {
        let cond = cli.power.clone()?;
        Some(Power {
            rx: Receiver::new(&group_for(&cli.listen), [cond.tag.as_str()]),
            cond,
            battery: cli.battery,
            listen: cli.listen.clone(),
            sock: Err("not open yet".into()),
            seen: false,
            heard: Instant::now(),
            warned: false,
            out: None,
            empty: false,
        })
    }

    /// The sleep between two polls, spent on the stream.
    fn wait(&mut self, poll: Duration) {
        let end = Instant::now() + poll;
        let left = || end.saturating_duration_since(Instant::now());
        if self.sock.is_err() {
            self.sock = probe::listen(&self.listen);
        }
        let mut buf = [0; 65536];
        loop {
            match self.recv(&mut buf, left()) {
                Ok(n) => self.feed(&buf[..n], Instant::now()),
                Err(_) => std::thread::sleep(left()), // the poll is over, or no socket: do not spin
            }
            if left().is_zero() || STOP.load(Ordering::SeqCst) {
                return;
            }
        }
    }

    fn recv(&self, buf: &mut [u8], left: Duration) -> std::io::Result<usize> {
        let s = self
            .sock
            .as_ref()
            .map_err(|e| std::io::Error::other(e.clone()))?;
        s.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        s.recv(buf)
    }

    /// Once the tag was seen, any datagram of the stream is a sign of life: a provider can send a tag less often than others.
    fn feed(&mut self, d: &[u8], now: Instant) {
        let Ok(points) = self.rx.accept_ids(d) else {
            return;
        };
        if let Some(&(_, v)) = points.last() {
            self.seen = true;
            self.value(v, now);
        }
        if self.seen {
            self.heard = now;
            self.warned = false;
        }
    }

    fn value(&mut self, v: f64, now: Instant) {
        match (self.cond.holds(v), self.out) {
            (false, None) => {
                self.out = Some(now);
                // still empty: power was back for less than a poll, too short to start the device
                if !self.empty {
                    let (tag, s) = (&self.cond.tag, self.battery.as_secs_f64());
                    eprintln!("watch: power lost ({tag}={v}): on battery {s} s");
                }
            }
            (true, Some(_)) => {
                self.out = None;
                if !self.empty {
                    eprintln!("watch: power back before the battery was empty");
                }
            }
            _ => {}
        }
    }

    /// May the device run? A silent stream changes nothing: the battery only runs empty on word that the bus is still dead.
    fn alive(&mut self, now: Instant) -> bool {
        let silent = now.saturating_duration_since(self.heard) > SILENT;
        if silent && !self.warned {
            self.warned = true;
            let (tag, listen) = (&self.cond.tag, &self.listen);
            let why = self.sock.as_ref().err();
            let why = why.map_or(String::new(), |e| format!(" ({e})"));
            eprintln!("watch: no value of {tag} on {listen}{why}: the power state stays as it is");
        }
        self.empty = self.out.is_some_and(|t| {
            self.empty || (!silent && now.saturating_duration_since(t) >= self.battery)
        });
        !self.empty
    }
}

struct Watch {
    cli: Cli,
    power: Option<Power>, // None without --power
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

    /// Stop the device when its battery is empty; when power is back, forget the back-off. True while the device may run.
    fn powered(&mut self) -> bool {
        let Some(p) = &mut self.power else {
            return true;
        };
        let was = !p.empty;
        let on = p.alive(Instant::now());
        if was && !on {
            self.stop();
            eprintln!("watch: stopped: no power");
        }
        if on && !was {
            eprintln!("watch: power back: starting");
            self.backoff = 1;
            self.retry_at = Instant::now();
        }
        on
    }

    fn tick(&mut self) {
        let on = self.powered();
        let go = self.changed();
        self.reap();
        if !on {
            if go {
                eprintln!("watch: no power: the start waits for it");
            }
            return;
        }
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
        power: Power::new(&cli),
        cli,
        child: None,
        applied: None,
        pending: None,
        backoff: 1,
        retry_at: Instant::now(),
    };
    while !STOP.load(Ordering::SeqCst) {
        w.tick();
        match &mut w.power {
            Some(p) => p.wait(poll),
            None => std::thread::sleep(poll),
        }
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
                power: None,
                battery: Duration::ZERO,
                listen: DEFAULT_PUBLISH.into(),
            },
            power: None,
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

    const BUS: &str = "udp://127.0.0.1:1";

    fn power(tag: &str, battery: u64) -> (Power, Instant) {
        let (_, mut w) = setup(tag, WITH);
        w.cli.power = Some(Cond::parse("bus-3.voltage >= 0.9").unwrap());
        w.cli.battery = Duration::from_secs(battery);
        w.cli.listen = BUS.into();
        let p = Power::new(&w.cli).unwrap();
        let t = p.heard;
        (p, t)
    }

    fn says(p: &mut Power, msg: &str, at: Instant) {
        p.feed(&crate::bennu::frame(&group_for(BUS), msg.as_bytes()), at);
    }

    #[test]
    fn a_battery_carries_a_dip_and_is_full_again_after_it() {
        let (mut p, t0) = power("dip", 60);
        let at = |s| t0 + Duration::from_secs(s);
        assert!(p.alive(at(0)), "on until the stream says otherwise");
        for s in 1..=50 {
            says(&mut p, "bus-3.voltage:0.2,", at(s));
            assert!(p.alive(at(s)));
        }
        says(&mut p, "bus-3.voltage:0.9,", at(51));
        for s in 52..=111 {
            says(&mut p, "bus-3.voltage:0.2,", at(s));
            assert!(p.alive(at(s)), "a full battery again, {s}");
        }
        says(&mut p, "bus-3.voltage:0.2,", at(112));
        assert!(!p.alive(at(112)), "60 s after the second dip began");
        says(&mut p, "bus-3.voltage:1,", at(113));
        says(&mut p, "bus-3.voltage:0.2,", at(113));
        assert!(!p.alive(at(113)), "back for less than a poll");
        says(&mut p, "bus-3.voltage:1,", at(114));
        assert!(p.alive(at(114)));
    }

    #[test]
    fn a_silent_stream_changes_no_power_state() {
        let (mut p, t0) = power("silent", 10);
        let at = |s| t0 + Duration::from_secs(s);
        assert!(p.alive(at(5)) && !p.warned);
        says(&mut p, "other:1,", at(5));
        assert!(p.alive(at(6)) && p.warned, "a stream without the tag");
        says(&mut p, "bus-3.voltage:0.2,", at(7));
        assert!(!p.warned);
        assert!(p.alive(at(1000)) && p.warned, "on battery: no stop");
        says(&mut p, "other:1,", at(1001));
        assert!(!p.alive(at(1001)), "the stream is back, the tag still low");
        assert!(!p.alive(at(5000)), "stopped: no start");
        says(&mut p, "bus-3.voltage:1,", at(5001));
        assert!(p.alive(at(5001)) && p.alive(at(9000)));
    }

    #[test]
    fn battery_seconds_are_a_number_from_zero() {
        assert_eq!(seconds("1.5"), Ok(Duration::from_millis(1500)));
        assert_eq!(seconds("0"), Ok(Duration::ZERO));
        for bad in ["-1", "nan", "inf", "1e30", "x", ""] {
            assert!(
                seconds(bad).unwrap_err().contains("expected seconds"),
                "{bad}"
            );
        }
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
        // not after an outage: the device starts when power is back
        let (mut p, t) = power("fail-power", 0);
        says(&mut p, "bus-3.voltage:0,", t);
        w.power = Some(p);
        w.tick();
        assert!(w.child.is_none());
        says(w.power.as_mut().unwrap(), "bus-3.voltage:1,", t);
        w.tick();
        assert!(w.child.is_some());
    }
}
