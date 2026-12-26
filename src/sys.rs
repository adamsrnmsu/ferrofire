//! The only unsafe outside `simulink::ipc`: small safe wrappers over the libc calls the CLI needs (signals,
//! kill, fork/dup2, setsockopt, getuid). Every other module is `#![forbid]`-style `deny(unsafe_code)`.
#![allow(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

use std::os::fd::AsRawFd;

/// Route SIGINT and SIGTERM to `handler`. Invariant: `handler` is async-signal-safe (only stores an atomic).
pub fn on_stop_signals(handler: extern "C" fn(libc::c_int)) {
    // SAFETY: signal(2) with a valid extern "C" fn pointer; no memory is touched.
    unsafe {
        libc::signal(libc::SIGINT, handler as *const () as usize);
        libc::signal(libc::SIGTERM, handler as *const () as usize);
    }
}

/// kill(2); true when it succeeded (pid exists / signal delivered).
pub fn kill(pid: i32, sig: i32) -> bool {
    // SAFETY: plain syscall on integers.
    unsafe { libc::kill(pid, sig) == 0 }
}

/// `_exit(2)`: end the process now, without running atexit handlers or destructors (some of which can block).
pub fn exit_now(code: i32) -> ! {
    // SAFETY: _exit takes an integer and never returns.
    unsafe { libc::_exit(code) }
}

pub fn getuid() -> u32 {
    // SAFETY: getuid cannot fail and takes no pointers.
    unsafe { libc::getuid() }
}

/// access(2) with `W_OK`: whether this process may create and rename files in `dir`.
pub fn writable(dir: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|c| {
        // SAFETY: `c` is a NUL-terminated path that lives for the call.
        unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
    })
}

/// Classic double fork: returns in the grandchild only (parents `exit(0)`, not `_exit`, so coverage flushes).
/// Invariant: call before any threads exist, since fork copies only the calling thread.
pub fn double_fork_detach() {
    // SAFETY: fork/setsid/chdir/umask take no pointers beyond a static C string.
    unsafe {
        if libc::fork() > 0 {
            std::process::exit(0);
        }
        libc::setsid();
        if libc::fork() > 0 {
            std::process::exit(0);
        }
        libc::chdir(c"/".as_ptr());
        libc::umask(0);
    }
}

/// dup2(from, to): make `to` refer to `from`'s file.
pub fn dup2(from: &impl AsRawFd, to: i32) {
    // SAFETY: both descriptors are plain ints; `from` is open for the duration of the borrow.
    unsafe {
        libc::dup2(from.as_raw_fd(), to);
    }
}

/// IP_MULTICAST_IF: send multicast datagrams out of the interface that owns `a`.
pub fn set_multicast_if(s: &std::net::UdpSocket, a: std::net::Ipv4Addr) -> Result<(), String> {
    let ia = libc::in_addr {
        s_addr: u32::from(a).to_be(),
    };
    // SAFETY: `ia` outlives the call and the length passed is exactly its size; the fd is live (borrowed).
    let rc = unsafe {
        libc::setsockopt(
            s.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_MULTICAST_IF,
            &ia as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::in_addr>() as u32,
        )
    };
    match rc {
        0 => Ok(()),
        _ => Err(format!(
            "IP_MULTICAST_IF {a}: {}",
            std::io::Error::last_os_error()
        )),
    }
}

/// SO_SNDBUFFORCE: set the send buffer without the net.core.wmem_max limit. Linux only, and only with CAP_NET_ADMIN.
#[cfg(target_os = "linux")]
pub fn force_send_buffer(s: &std::net::UdpSocket, bytes: usize) -> std::io::Result<()> {
    let n = libc::c_int::try_from(bytes).unwrap_or(libc::c_int::MAX);
    // SAFETY: `n` outlives the call and the length passed is exactly its size; the fd is live (borrowed).
    let rc = unsafe {
        libc::setsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_SNDBUFFORCE,
            &n as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as u32,
        )
    };
    match rc {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// No other system has it.
#[cfg(not(target_os = "linux"))]
pub fn force_send_buffer(_: &std::net::UdpSocket, _: usize) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// The first address in `ifs` (interface flags, IPv4 address) of an interface that is up and not loopback.
pub fn pick_up_ipv4(
    ifs: impl IntoIterator<Item = (u32, std::net::Ipv4Addr)>,
) -> Option<std::net::Ipv4Addr> {
    let (up, lo) = (libc::IFF_UP as u32, libc::IFF_LOOPBACK as u32);
    ifs.into_iter()
        .find(|(f, _)| f & up != 0 && f & lo == 0)
        .map(|(_, a)| a)
}

/// What libzmq's udp_engine binds a `*` interface to: the first non-loopback IPv4 address that is up.
pub fn first_up_ipv4() -> Option<std::net::Ipv4Addr> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `head` with a list we only read until freeifaddrs; every pointer is checked for null
    // and an AF_INET entry's ifa_addr points at a sockaddr_in.
    unsafe {
        if libc::getifaddrs(&mut head) != 0 {
            return None;
        }
        let mut v = Vec::new();
        let mut p = head;
        while let Some(i) = p.as_ref() {
            if let Some(a) = i
                .ifa_addr
                .as_ref()
                .filter(|a| a.sa_family as i32 == libc::AF_INET)
            {
                let sin = &*(a as *const libc::sockaddr as *const libc::sockaddr_in);
                v.push((
                    i.ifa_flags,
                    std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)),
                ));
            }
            p = i.ifa_next;
        }
        libc::freeifaddrs(head);
        pick_up_ipv4(v)
    }
}

/// Wait up to `d` for `s` to accept a send (poll POLLOUT); false on timeout or error. A signal does not end the wait.
pub fn wait_writable(s: &std::net::UdpSocket, d: std::time::Duration) -> bool {
    wait_for(s, libc::POLLOUT, d)
}

/// Poll `s` for `event` up to `d`, again for the time left after a signal (poll gives EINTR, `SA_RESTART` or not).
fn wait_for(s: &impl AsRawFd, event: libc::c_short, d: std::time::Duration) -> bool {
    let end = std::time::Instant::now() + d;
    let mut p = libc::pollfd {
        fd: s.as_raw_fd(),
        events: event,
        revents: 0,
    };
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        let ms = left.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        // SAFETY: one live pollfd and nfds = 1.
        let n = unsafe { libc::poll(&mut p, 1, ms) };
        // with no time left poll does not block, so signals without end cannot hold the loop
        if n >= 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return n == 1 && p.revents & event != 0;
        }
    }
}

/// Seconds east of UTC the local clock is at `unix`.
pub fn utc_offset(unix: i64) -> i64 {
    let t = unix as libc::time_t;
    // SAFETY: localtime_r writes only into the zeroed struct we pass, from a valid time_t.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm.tm_gmtoff
    }
}

/// recv(2) with MSG_DONTWAIT: the next queued datagram, or `WouldBlock` when none is waiting (whatever the socket's own blocking mode).
pub fn recv_nowait(s: &std::net::UdpSocket, buf: &mut [u8]) -> std::io::Result<usize> {
    // SAFETY: the pointer and length are those of a live, writable slice; recv writes at most `len` bytes.
    let n = unsafe {
        libc::recv(
            s.as_raw_fd(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::MSG_DONTWAIT,
        )
    };
    usize::try_from(n).map_err(|_| std::io::Error::last_os_error())
}

/// One `read` that a signal does not end. On Linux a socket with a read timeout gives `Interrupted` on any signal, `SA_RESTART` or
/// not (a child that ends sends one), and only `read_exact`, `read_line` and their kin retry it themselves. Each retry starts the
/// socket timeout again, so none starts after `within` (the socket's timeout): signals without end cannot hold the caller.
pub fn read_retry(
    r: &mut impl std::io::Read,
    buf: &mut [u8],
    within: std::time::Duration,
) -> std::io::Result<usize> {
    let end = std::time::Instant::now() + within;
    loop {
        match r.read(buf) {
            Err(e)
                if e.kind() == std::io::ErrorKind::Interrupted
                    && std::time::Instant::now() < end => {}
            done => return done,
        }
    }
}

/// Test aid: run `f` on its own thread, signal that thread every 10 ms for 200 ms, call `then`, give what `f` returned.
#[cfg(test)]
pub(crate) fn under_signals<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(),
) -> T {
    extern "C" fn ignore(_: libc::c_int) {}
    // SAFETY: the handler does nothing; SA_RESTART as tokio's SIGCHLD handler has it.
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = ignore as *const () as usize;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigaction(libc::SIGUSR1, &sa, std::ptr::null_mut());
    }
    let t = std::thread::spawn(f);
    let id = std::os::unix::thread::JoinHandleExt::as_pthread_t(&t);
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        // SAFETY: `t` is not joined yet, so `id` still names it.
        unsafe { libc::pthread_kill(id, libc::SIGUSR1) };
    }
    then();
    t.join().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_cut_short_by_a_signal_still_gets_the_answer() {
        use std::io::Write as _;
        let (mut here, mut there) = std::os::unix::net::UnixStream::pair().unwrap();
        here.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let got = under_signals(
            move || {
                let mut b = [0u8; 8];
                read_retry(&mut here, &mut b, std::time::Duration::from_secs(5))
                    .map(|n| b[..n].to_vec())
            },
            || there.write_all(b"ok").unwrap(),
        );
        assert_eq!(got.unwrap(), b"ok");
    }

    #[test]
    fn a_wait_cut_short_by_a_signal_goes_on_until_the_socket_is_ready() {
        use std::io::Write as _;
        let (here, mut there) = std::os::unix::net::UnixStream::pair().unwrap();
        let got = under_signals(
            move || wait_for(&here, libc::POLLIN, std::time::Duration::from_secs(5)),
            || there.write_all(b"ok").unwrap(),
        );
        assert!(got, "a signal ended the wait");
    }

    #[test]
    fn signals_without_end_do_not_hold_a_wait_past_its_time() {
        let (here, _there) = std::os::unix::net::UnixStream::pair().unwrap();
        let t = std::time::Instant::now();
        let wait = std::time::Duration::from_millis(100);
        let got = under_signals(
            move || (wait_for(&here, libc::POLLIN, wait), t.elapsed()),
            || {},
        );
        assert!(!got.0);
        assert!(got.1 >= wait && got.1 < wait * 5, "{:?}", got.1);
    }

    #[test]
    fn an_idle_udp_socket_is_writable_at_once() {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        assert!(wait_writable(&s, std::time::Duration::ZERO));
    }

    // Linux only: elsewhere SA_RESTART restarts the read and no `Interrupted` reaches the caller.
    #[cfg(target_os = "linux")]
    #[test]
    fn signals_without_end_do_not_hold_a_read_past_its_time() {
        let (mut here, _there) = std::os::unix::net::UnixStream::pair().unwrap();
        let wait = std::time::Duration::from_millis(100);
        here.set_read_timeout(Some(wait)).unwrap();
        let got = under_signals(move || read_retry(&mut here, &mut [0u8; 8], wait), || {});
        assert_eq!(got.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
    }
}
