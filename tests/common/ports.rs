//! A port for a test's server, shared by every test binary and the unit tests in src (ww-20t, ww-1mu, ferrofire-wacq).
#![allow(dead_code)]

/// A port nothing listens on, never one this process was given before, and never one the kernel hands out for `bind(":0")`: it
/// gives a port it has just been given back out again, and a test's port is not bound until its device starts, so two tests
/// running at once (or one with a held listener) could get the same one and talk to each other's servers. These count up from a
/// start that differs per test process, below the kernel's own range (32768 and up).
/// The look for a stranger's server is a connection, never a bind: a child another test starts at that moment holds a copy of
/// the bound socket until it execs, and the port is taken for that long (ferrofire-wacq).
/// Processes' ranges overlap (mutator runs one `cargo test` per core in one network namespace, ww-xkw: crossed servers, hangs),
/// so a port is also an flock on /tmp/ferrofire-test-ports/<port>, held until the process exits (the lock files themselves are never removed).
pub fn free_port() -> u16 {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let start = 12_000 + (std::process::id() % 18_000) as u16;
    loop {
        let port = start + NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if claim(port) && std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            return port;
        }
    }
}

/// Lock `port` for the life of this process; `false` when another live process holds it.
pub(super) fn claim(port: u16) -> bool {
    let dir = std::path::Path::new("/tmp/ferrofire-test-ports");
    std::fs::create_dir_all(dir).unwrap();
    let f = std::fs::File::create(dir.join(port.to_string())).unwrap();
    let held = f.try_lock().is_ok();
    if held {
        // dropping the file would release the lock: it lives as long as the process
        std::mem::forget(f);
    }
    held
}
