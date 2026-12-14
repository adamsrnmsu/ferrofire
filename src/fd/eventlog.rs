//! Per-protocol event log (SPEC 3.5): CSV lines `seq,YYYY-Mon-DD-HH:MM:SS,level,module,event,message`, written to a file
//! relative to the cwd and truncated at start. Messages come from the network, so control characters never reach the file.

use crate::hint::lock;
use std::fmt::{Display, Write as _};
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Lines are queued under a short lock and written by a thread of its own, so no request runtime worker ever waits in write(2).
pub struct EventLog {
    module: String,
    enabled: bool,
    shared: Arc<Shared>,
    writer: Option<std::thread::JoinHandle<()>>,
}

struct Shared {
    pending: Mutex<Pending>,
    sink: Mutex<Box<dyn Write + Send>>,
    ready: Condvar,
    /// Writer wake-ups, for the test that an idle log never wakes it.
    #[cfg(test)]
    laps: std::sync::atomic::AtomicU64,
}

#[derive(Default)]
struct Pending {
    seq: u64,
    lines: Vec<u8>,
    closed: bool,
    /// The stamp for unix second `sec`, so `localtime_r` runs once a second and not once a line.
    sec: i64,
    at: String,
}

/// Queued bytes past which a request writes the batch itself, so a stalled sink slows requests and does not grow memory without limit.
const MAX_QUEUED: usize = 4 << 20;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `YYYY-Mon-DD-HH:MM:SS` for unix seconds already shifted to local time (days-from-civil, inverted).
pub fn stamp(local_secs: i64) -> String {
    let (days, rem) = (local_secs.div_euclid(86400), local_secs.rem_euclid(86400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year}-{}-{day:02}-{:02}:{:02}:{:02}",
        MONTHS[(month - 1) as usize],
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl EventLog {
    /// Open (truncate) `path`, or `<module>.log` when the config gave none. A file that cannot be opened logs nowhere.
    pub fn open(path: Option<&str>, module: &str) -> EventLog {
        let default = format!("{module}.log");
        let path = path.filter(|p| !p.is_empty()).unwrap_or(&default);
        let sink = match std::fs::File::create(path) {
            Ok(f) => Box::new(f) as Box<dyn Write + Send>,
            Err(e) => {
                tracing::warn!("{module}: cannot open event log {path}: {e}");
                let mut log = EventLog::to(module, Box::new(std::io::sink()));
                log.enabled = false; // nowhere to write: `log` skips the stamp and the formatting
                return log;
            }
        };
        EventLog::to(module, sink)
    }

    /// `log`, and the same line as a tracing warning under the module's name: what an operator should see in either place.
    pub fn say(&self, level: &str, event: &str, msg: &str) {
        self.log(level, event, msg);
        tracing::warn!("{}: {event}: {msg}", self.module);
    }

    pub fn to(module: &str, sink: Box<dyn Write + Send>) -> EventLog {
        let shared = Arc::new(Shared {
            pending: Mutex::default(),
            sink: Mutex::new(sink),
            ready: Condvar::new(),
            #[cfg(test)]
            laps: Default::default(),
        });
        let sh = shared.clone();
        let writer = std::thread::spawn(move || loop {
            {
                // park while the queue is empty: an idle log never wakes this thread
                let p = lock(&sh.pending);
                let p = sh
                    .ready
                    .wait_while(p, |p| p.lines.is_empty() && !p.closed)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                #[cfg(test)]
                sh.laps.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                // the first line woke us: let a batch build for 20 ms, as before, unless the log closes
                let _ = sh
                    .ready
                    .wait_timeout_while(p, std::time::Duration::from_millis(20), |p| !p.closed)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            sh.flush();
            if lock(&sh.pending).closed {
                sh.flush(); // a line logged between the flush and the check
                return;
            }
        });
        EventLog {
            module: module.into(),
            enabled: true,
            shared,
            writer: Some(writer),
        }
    }

    /// Write the queued lines now. The writer thread does it within 20 ms of the first queued line; a caller that must see the lines at once (a test) calls this.
    pub fn flush(&self) {
        self.shared.flush();
    }

    /// `event` and `message` are only formatted when the log has somewhere to write; pass `format_args!`, not `format!`.
    pub fn log(&self, level: &str, event: impl Display, message: impl Display) {
        if !self.enabled {
            return;
        }
        let now = now_secs();
        let mut p = lock(&self.shared.pending);
        if p.at.is_empty() || p.sec != now {
            (p.sec, p.at) = (now, stamp(now + crate::sys::utc_offset(now)));
        }
        let first = p.lines.is_empty();
        let (seq, at) = (p.seq, std::mem::take(&mut p.at));
        let _ = write!(
            Clean(&mut p.lines),
            "{seq},{at},{level},{},{event},{message}",
            self.module
        );
        p.lines.push(b'\n');
        p.at = at;
        p.seq += 1;
        let full = p.lines.len() > MAX_QUEUED;
        drop(p);
        if first {
            self.shared.ready.notify_one(); // the parked writer; later lines join its batch
        }
        if full {
            self.shared.flush();
        }
    }
}

impl Shared {
    fn flush(&self) {
        let mut w = lock(&self.sink);
        let batch = std::mem::take(&mut lock(&self.pending).lines);
        if !batch.is_empty() {
            let _ = w.write_all(&batch).and_then(|()| w.flush());
        }
    }
}

/// Writes text into the line buffer with every control character turned into `?`.
struct Clean<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for Clean<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let mut b = [0u8; 4];
        for c in s.chars() {
            let c = if c.is_control() { '?' } else { c };
            self.0.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        }
        Ok(())
    }
}

impl Drop for EventLog {
    fn drop(&mut self) {
        lock(&self.shared.pending).closed = true;
        self.shared.ready.notify_one();
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
    }
}

/// C's `%g` with six significant digits, which is what `std::ostream << float` prints.
pub fn fmt_g(x: f64) -> String {
    if !x.is_finite() {
        return if x.is_nan() {
            "nan".into()
        } else if x > 0.0 {
            "inf".into()
        } else {
            "-inf".into()
        };
    }
    let sci = format!("{x:.5e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if (-4..6).contains(&exp) {
        trim(&format!("{x:.*}", (5 - exp).max(0) as usize))
    } else {
        format!(
            "{}e{}{:02}",
            trim(mant),
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn fmt_g_prints_like_a_c_stream() {
        for (x, want) in [
            (1.5, "1.5"),
            (55.5, "55.5"),
            (0.0, "0"),
            (-2.5, "-2.5"),
            (100000.0, "100000"),
            (999999.0, "999999"),
            (1e6, "1e+06"),
            (1234567.0, "1.23457e+06"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1e-10, "1e-10"),
            (1e100, "1e+100"),
            (123456.0, "123456"),
            (0.1f32 as f64, "0.1"),
            (std::f32::consts::PI as f64, "3.14159"),
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "nan"),
            (3.0, "3"),
            (100.0, "100"),
        ] {
            assert_eq!(fmt_g(x), want, "{x}");
        }
    }

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            lock(&self.0).extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn stamp_formats_boltzmann_dates() {
        assert_eq!(stamp(0), "1970-Jan-01-00:00:00");
        assert_eq!(stamp(1_762_611_725), "2025-Nov-08-14:22:05");
        assert_eq!(stamp(951_782_400 + 86_399), "2000-Feb-29-23:59:59"); // leap day
        assert_eq!(stamp(1_709_251_200), "2024-Mar-01-00:00:00");
        assert_eq!(stamp(-1), "1969-Dec-31-23:59:59");
    }

    #[test]
    fn lines_are_numbered_csv_with_clean_fields() {
        let buf = Buf::default();
        let log = EventLog::to("modbus-server", Box::new(buf.clone()));
        log.log("info", "read coils", "addr 0, qty 2");
        log.log("error", "bad\nevent", "a,b\0c");
        log.flush();
        let text = String::from_utf8(lock(&buf.0).clone()).unwrap();
        let lines: Vec<Vec<&str>> = text.lines().map(|l| l.split(',').collect()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0][0], "0");
        assert_eq!(lines[0][1].len(), 20);
        assert_eq!(
            &lines[0][2..],
            ["info", "modbus-server", "read coils", "addr 0", " qty 2"]
        );
        assert_eq!(lines[1][0], "1");
        assert_eq!(
            &lines[1][2..],
            ["error", "modbus-server", "bad?event", "a", "b?c"]
        );
    }

    #[test]
    fn threads_lose_no_line_and_keep_numbers_in_order() {
        let buf = Buf::default();
        let log = Arc::new(EventLog::to("m", Box::new(buf.clone())));
        let hs: Vec<_> = (0..8)
            .map(|_| {
                let l = log.clone();
                std::thread::spawn(move || (0..500).for_each(|i| l.log("info", "e", i)))
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        log.flush();
        let text = String::from_utf8(lock(&buf.0).clone()).unwrap();
        let seqs: Vec<u64> = text
            .lines()
            .map(|l| l.split(',').next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(seqs, (0..4000).collect::<Vec<_>>());
    }

    /// A sink whose first write waits for a signal, to hold the drainer inside `write(2)`.
    struct Gate(
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
        Buf,
    );
    impl Write for Gate {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1.send(()).unwrap();
            self.0.recv().unwrap();
            self.2.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_request_does_not_wait_for_the_write() {
        let (go, wait) = std::sync::mpsc::channel();
        let (entered, in_write) = std::sync::mpsc::channel();
        let buf = Buf::default();
        let log = EventLog::to("m", Box::new(Gate(wait, entered, buf.clone())));
        log.log("info", "first", "");
        in_write.recv().unwrap(); // the writer thread sits in write(2)
        log.log("info", "second", ""); // must return at once, not wait for it
        assert!(lock(&buf.0).is_empty(), "nothing is written yet");
        go.send(()).unwrap();
        in_write.recv().unwrap(); // the writer takes the second line as the next batch
        go.send(()).unwrap();
        drop(log);
        let text = String::from_utf8(lock(&buf.0).clone()).unwrap();
        let events: Vec<&str> = text.lines().map(|l| l.split(',').nth(4).unwrap()).collect();
        assert_eq!(events, ["first", "second"]);
    }

    #[test]
    fn an_idle_writer_sleeps_until_the_first_line() {
        let buf = Buf::default();
        let log = EventLog::to("m", Box::new(buf.clone()));
        std::thread::sleep(std::time::Duration::from_millis(300)); // a 20 ms poll would lap about 15 times
        let laps = |l: &EventLog| l.shared.laps.load(std::sync::atomic::Ordering::Relaxed);
        assert!(laps(&log) <= 1, "idle writer woke {} times", laps(&log));
        log.log("info", "e", "");
        let t = std::time::Instant::now();
        while lock(&buf.0).is_empty() {
            assert!(t.elapsed().as_secs() < 5, "first line never written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let t = std::time::Instant::now();
        drop(log); // the parked writer must wake on close
        assert!(t.elapsed().as_secs() < 5, "close did not end the writer");
    }

    #[test]
    fn dropping_an_idle_log_ends_the_writer() {
        let t = std::time::Instant::now();
        drop(EventLog::to("m", Box::new(std::io::sink())));
        assert!(t.elapsed().as_secs() < 5);
    }

    #[test]
    fn dropping_the_log_writes_every_queued_line() {
        let buf = Buf::default();
        let log = EventLog::to("m", Box::new(buf.clone()));
        (0..100).for_each(|i| log.log("info", "e", i));
        drop(log); // well inside the writer's 20 ms period
        assert_eq!(
            String::from_utf8(lock(&buf.0).clone())
                .unwrap()
                .lines()
                .count(),
            100
        );
    }

    /// A sink that takes a while for every write, like a disk that stalls.
    struct Slow(Buf);
    impl Write for Slow {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            std::thread::sleep(std::time::Duration::from_millis(100));
            self.0.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_stalled_sink_cannot_grow_the_queue_without_limit() {
        let buf = Buf::default();
        let log = EventLog::to("m", Box::new(Slow(buf.clone())));
        let line = "x".repeat(1000);
        (0..MAX_QUEUED / 500).for_each(|_| log.log("info", "e", &line));
        let queued = lock(&log.shared.pending).lines.len();
        assert!(queued <= MAX_QUEUED + 2000, "{queued} bytes queued");
        drop(log);
        let n = lock(&buf.0).iter().filter(|&&b| b == b'\n').count();
        assert_eq!(n, MAX_QUEUED / 500, "no line lost");
    }

    #[test]
    fn the_cached_stamp_follows_the_clock() {
        let buf = Buf::default();
        let log = EventLog::to("m", Box::new(buf.clone()));
        log.log("info", "a", "");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        log.log("info", "b", "");
        log.flush();
        let text = String::from_utf8(lock(&buf.0).clone()).unwrap();
        let at: Vec<&str> = text.lines().map(|l| l.split(',').nth(1).unwrap()).collect();
        assert_ne!(at[0], at[1], "{text}");
    }

    struct Boom;
    impl Display for Boom {
        fn fmt(&self, _: &mut std::fmt::Formatter) -> std::fmt::Result {
            panic!("formatted while disabled")
        }
    }

    #[test]
    fn a_disabled_log_formats_nothing() {
        let off = EventLog::open(Some("/nonexistent-dir/x.log"), "m");
        off.log("info", Boom, Boom);
    }

    #[test]
    fn open_truncates_and_defaults_the_name() {
        let dir = std::env::temp_dir().join(format!("fd-evlog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.log");
        std::fs::write(&p, "old\n").unwrap();
        let log = EventLog::open(Some(p.to_str().unwrap()), "m");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "");
        log.log("info", "e", "m");
        drop(log);
        assert!(std::fs::read_to_string(&p).unwrap().starts_with("0,"));
        let off = EventLog::open(Some("/nonexistent-dir/x.log"), "m");
        off.log("info", "e", "dropped");
        assert!(!off.enabled);
        assert!(EventLog::to("m", Box::new(std::io::sink())).enabled);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
