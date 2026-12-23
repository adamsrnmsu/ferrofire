//! Run a test out of file descriptors, so that a listener cannot accept.

use socket2::{Domain, Socket, Type};

pub fn set_limit(n: u64) {
    let lim = libc::rlimit {
        rlim_cur: n,
        rlim_max: n.max(4096),
    };
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) }, 0);
}

/// A client socket, made while there are descriptors, and then every other descriptor taken: the listener cannot accept.
pub fn exhaust() -> (Socket, Vec<std::fs::File>) {
    let open = std::fs::read_dir("/proc/self/fd").unwrap().count() as u64;
    let sock = Socket::new(Domain::IPV4, Type::STREAM, None).unwrap();
    set_limit(open + 6);
    let hoard = std::iter::from_fn(|| std::fs::File::open("/dev/null").ok()).collect();
    (sock, hoard)
}

/// The kernel completes this connection; nobody has accepted it yet.
pub fn connect(sock: Socket, port: u16) -> std::net::TcpStream {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    sock.connect(&addr.into()).unwrap();
    sock.into()
}
