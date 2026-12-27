//! Endpoints shared by every protocol module (`<endpoint>`): `tcp://ip:port`, `udp://ip:port` (DNP3 only), or a bare path for a
//! serial device.
//! No wildcard is assumed, as stock: the address in the config is the address bound.

use super::eventlog::EventLog;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_util::sync::CancellationToken;

#[derive(Debug, PartialEq, Eq)]
pub enum Endpoint {
    Tcp(SocketAddr),
    Udp(SocketAddr),
    Serial(String),
}

pub fn parse(ep: &str) -> Result<Endpoint, String> {
    match ep.split_once("://") {
        Some(("tcp", addr)) => addr.parse().map(Endpoint::Tcp).map_err(|_| {
            format!(
                "endpoint `{}`: expected tcp://ip:port",
                crate::hint::show(ep)
            )
        }),
        Some(("udp", addr)) => addr.parse().map(Endpoint::Udp).map_err(|_| {
            format!(
                "endpoint `{}`: expected udp://ip:port",
                crate::hint::show(ep)
            )
        }),
        Some((scheme, _)) => Err(format!(
            "endpoint `{}`: unsupported scheme `{}`",
            crate::hint::show(ep),
            crate::hint::show(scheme)
        )),
        None if ep.is_empty() => Err("endpoint is empty".into()),
        None => Ok(Endpoint::Serial(ep.into())),
    }
}

pub(crate) fn tcp(ep: &str) -> Result<SocketAddr, String> {
    match parse(ep)? {
        Endpoint::Tcp(a) => Ok(a),
        Endpoint::Serial(p) => Err(format!(
            "serial endpoint {p}: this server takes tcp:// only"
        )),
        Endpoint::Udp(a) => Err(format!("udp://{a}: this server takes tcp:// only")),
    }
}

/// Bind a server endpoint. A failure is the caller's to log: the rest of the device keeps running.
pub async fn listen(ep: &str) -> Result<TcpListener, String> {
    let addr = tcp(ep)?;
    TcpListener::bind(addr)
        .await
        .map_err(|e| format!("bind {addr}: {e}"))
}

/// A bound server endpoint: a TCP listener, a UDP socket, or the path of a serial port, which `serial_loop` opens.
pub enum Bound {
    Tcp(TcpListener),
    Udp(UdpSocket),
    #[cfg(feature = "proto-serial")]
    Serial(String),
}

/// Bind a server endpoint that may be a serial device path (`<modbus-server>`, `<dnp3-server>`). A failure is the caller's to log.
pub async fn bind(ep: &str) -> Result<Bound, String> {
    match parse(ep)? {
        Endpoint::Tcp(_) => listen(ep).await.map(Bound::Tcp),
        Endpoint::Udp(a) => UdpSocket::bind(a)
            .await
            .map(Bound::Udp)
            .map_err(|e| format!("bind udp://{a}: {e}")),
        #[cfg(feature = "proto-serial")]
        Endpoint::Serial(p) => Ok(Bound::Serial(p)),
        #[cfg(not(feature = "proto-serial"))]
        Endpoint::Serial(p) => Err(format!("serial endpoint {p}: built without proto-serial")),
    }
}

/// Serve a serial port until `stop`. The port is one connection that never ends on its own: when `serve` returns (a read error,
/// such as EIO after a pty's other side closed, or a protocol close), the port is opened again after the accept pause. A failed
/// open, the first one included (the device may appear after ferrofire starts), goes to `report` once per run of failures and is
/// retried.
#[cfg(feature = "proto-serial")]
pub async fn serial_loop<F: std::future::Future<Output = ()>>(
    path: &str,
    cfg: &Serial,
    stop: &CancellationToken,
    mut serve: impl FnMut(Conn) -> F,
    report: impl Fn(&str),
) {
    const FIRST: Duration = Duration::from_millis(100);
    let mut failing: Option<Duration> = None;
    loop {
        match open_serial(path, cfg) {
            Ok(p) => {
                failing = None;
                tokio::select! { _ = stop.cancelled() => return, _ = serve(Conn::Serial(p)) => {} }
            }
            Err(e) => {
                if failing.is_none() {
                    report(&e);
                }
                failing = Some(failing.map_or(FIRST, backoff));
            }
        }
        let pause = failing.unwrap_or(FIRST);
        tokio::select! { _ = stop.cancelled() => return, _ = tokio::time::sleep(pause) => {} }
    }
}

/// Probe an idle client after 30 s, every 10 s: a peer that vanished without a FIN does not hold its descriptor for ever.
pub fn keepalive(stream: &TcpStream) {
    use socket2::{SockRef, TcpKeepalive};
    let ka = TcpKeepalive::new()
        .with_time(Duration::from_secs(30))
        .with_interval(Duration::from_secs(10));
    let _ = SockRef::from(stream).set_tcp_keepalive(&ka);
}

/// A reply that cannot be written within this long ends the connection.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Write `bytes`; `false` when the peer has not taken them within `WRITE_TIMEOUT` or the socket failed.
pub async fn write(s: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> bool {
    matches!(
        tokio::time::timeout(WRITE_TIMEOUT, s.write_all(bytes)).await,
        Ok(Ok(()))
    )
}

/// Pause after a failed `accept`: 100 ms, doubling to 1 s while it keeps failing.
fn backoff(pause: Duration) -> Duration {
    (pause * 2).min(Duration::from_secs(1))
}

/// Accept connections until `stop`, handing each to `on_conn`. A failed accept (out of descriptors or memory) is logged as
/// `<name> accept` once per run of failures, is waited out with a growing pause and retried: the listener is never given up on, so a
/// burst of connections that used every descriptor costs service only while it lasts (bennu #79 stopped accepting for good).
pub async fn accept_loop(
    listener: &TcpListener,
    stop: &CancellationToken,
    mut on_conn: impl FnMut(TcpStream),
    log: &EventLog,
    name: &str,
) {
    const FIRST: Duration = Duration::from_millis(100);
    let mut pause = None;
    loop {
        let accepted =
            tokio::select! { _ = stop.cancelled() => return, r = listener.accept() => r };
        match accepted {
            Ok((stream, _)) => {
                pause = None;
                on_conn(stream);
            }
            Err(e) => {
                if pause.is_none() {
                    log.log(
                        "error",
                        format_args!("{name} accept"),
                        format_args!("accept failed: {e}; retrying"),
                    );
                }
                let p = pause.map_or(FIRST, backoff);
                pause = Some(p);
                tokio::select! { _ = stop.cancelled() => return, _ = tokio::time::sleep(p) => {} }
            }
        }
    }
}

/// A client connection: a TCP socket, a UDP socket connected to its peer (a write is one datagram, a read one datagram, cut to
/// the buffer; a refused datagram fails the next write), or a serial port.
#[derive(Debug)]
pub enum Conn {
    Tcp(TcpStream),
    Udp(UdpSocket),
    #[cfg(feature = "proto-serial")]
    Serial(tokio_serial::SerialStream),
}

/// Forward to whichever stream `Conn` holds; a UDP socket has calls of its own.
macro_rules! each {
    ($c:expr, $s:ident => $e:expr, udp $u:pat => $on_udp:expr) => {
        match $c {
            Conn::Tcp($s) => $e,
            #[cfg(feature = "proto-serial")]
            Conn::Serial($s) => $e,
            Conn::Udp($u) => $on_udp,
        }
    };
}

impl Conn {
    /// Send small writes at once (TCP; a serial port and a UDP socket have no Nagle).
    pub fn nodelay(&self) {
        if let Conn::Tcp(t) = self {
            let _ = t.set_nodelay(true);
        }
    }

    /// TCP keepalive (see `keepalive`); a serial port has no peer to probe.
    pub fn keepalive(&self) {
        if let Conn::Tcp(t) = self {
            keepalive(t);
        }
    }

    /// Write what fits right now, without waiting.
    pub fn try_write(&mut self, buf: &[u8]) -> io::Result<usize> {
        each!(self, s => s.try_write(buf), udp u => u.try_send(buf))
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        each!(&mut *self, s => Pin::new(s).poll_read(cx, buf), udp u => u.poll_recv(cx, buf))
    }
}

impl AsyncWrite for Conn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        each!(&mut *self, s => Pin::new(s).poll_write(cx, buf), udp u => u.poll_send(cx, buf))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        each!(&mut *self, s => Pin::new(s).poll_flush(cx), udp _ => Poll::Ready(Ok(())))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        each!(&mut *self, s => Pin::new(s).poll_shutdown(cx), udp _ => Poll::Ready(Ok(())))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}

/// The line settings of a serial endpoint: 8 data bits, and these. The default is stock's 9600 8N1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serial {
    pub baud: u32,
    pub parity: Parity,
    /// 1 or 2.
    pub stop_bits: u8,
}

impl Default for Serial {
    fn default() -> Serial {
        Serial {
            baud: 9600,
            parity: Parity::None,
            stop_bits: 1,
        }
    }
}

impl Serial {
    /// The Modbus RTU inter-frame gap: 3.5 characters of 1 start bit, 8 data bits, the parity bit if any and the stop bits; a
    /// fixed 1.75 ms above 19200 baud (Modbus over Serial Line 1.02, 2.5.1.1).
    pub fn gap(&self) -> Duration {
        let bits = 9 + u64::from(self.parity != Parity::None) + u64::from(self.stop_bits);
        match self.baud > 19200 {
            true => Duration::from_micros(1750),
            false => Duration::from_micros(3_500_000 * bits / u64::from(self.baud)),
        }
    }
}

/// Read one frame that ends in silence: bytes up to the first pause of `gap` after a byte (the RTU frame delimiter). An empty
/// frame is the end of the stream.
pub async fn read_silence<R: AsyncRead + Unpin>(r: &mut R, gap: Duration) -> io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let (mut frame, mut chunk) = (vec![], [0u8; 256]);
    loop {
        let n = match frame.is_empty() {
            true => r.read(&mut chunk).await?,
            false => match tokio::time::timeout(gap, r.read(&mut chunk)).await {
                Ok(n) => n?,
                Err(_) => return Ok(frame),
            },
        };
        if n == 0 {
            return Ok(frame);
        }
        frame.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(feature = "proto-serial")]
impl From<Parity> for tokio_serial::Parity {
    fn from(p: Parity) -> Self {
        match p {
            Parity::None => Self::None,
            Parity::Even => Self::Even,
            Parity::Odd => Self::Odd,
        }
    }
}

/// Open a serial device, 8 data bits, no flow control, raw. Stock Modbus never applies its stored 9600 8N1 and runs
/// the port at OS defaults (asio opens it raw); opendnp3 applies `SerialSettings` and its 500 ms `asyncOpenDelay` is never read.
#[cfg(feature = "proto-serial")]
pub fn open_serial(path: &str, cfg: &Serial) -> Result<tokio_serial::SerialStream, String> {
    use tokio_serial::SerialPortBuilderExt;
    let (baud, parity, stop) = serial_params(cfg);
    tokio_serial::new(path, baud)
        .parity(parity)
        .stop_bits(stop)
        .open_native_async()
        .map_err(|e| format!("open {path}: {e}"))
}

/// The baud rate, parity and stop bits `open_serial` applies.
#[cfg(feature = "proto-serial")]
fn serial_params(cfg: &Serial) -> (u32, tokio_serial::Parity, tokio_serial::StopBits) {
    let stop = match cfg.stop_bits {
        2 => tokio_serial::StopBits::Two,
        _ => tokio_serial::StopBits::One,
    };
    (cfg.baud, cfg.parity.into(), stop)
}

/// `host:port` of a `tcp://hostname:port` client endpoint (`None`: an IP, or another scheme, for `parse`). The name is resolved at
/// each connect, so one that resolves later still works, and a failure is a connect failure the caller retries.
fn tcp_name(ep: &str) -> Option<Result<&str, String>> {
    let hp = ep.strip_prefix("tcp://")?;
    if hp.parse::<SocketAddr>().is_ok() {
        return None;
    }
    let ok = hp
        .rsplit_once(':')
        .is_some_and(|(h, p)| !h.is_empty() && p.parse::<u16>().is_ok());
    Some(if ok {
        Ok(hp)
    } else {
        Err(format!(
            "endpoint `{}`: expected tcp://host:port",
            crate::hint::show(ep)
        ))
    })
}

/// What `REOPEN=` may move a client connection to: `tcp://host:port`, or a serial device under `/dev`. The config itself takes
/// any path, but this request comes from an unauthenticated port, so it must not open any file.
pub(crate) fn reopen_target(ep: &str) -> Result<(), String> {
    if ep.starts_with("tcp://") {
        return tcp_name(ep).map_or(Ok(()), |name| name.map(drop));
    }
    match serial_device(ep) {
        true => Ok(()),
        false => Err(format!(
            "endpoint `{}`: REOPEN takes tcp://host:port or a serial device under /dev (tty*, cu.*, pts/, serial/)",
            crate::hint::show(ep)
        )),
    }
}

/// A `/dev` name of a serial port, with no `.` or `..` in it, that is a character device if it exists now.
fn serial_device(path: &str) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let named = path.strip_prefix("/dev/").is_some_and(|rest| {
        rest.split('/').all(|part| !matches!(part, "" | "." | ".."))
            && ["tty", "cu.", "pts/", "serial/"]
                .iter()
                .any(|p| rest.starts_with(p))
    });
    named && std::fs::metadata(path).map_or(true, |m| m.file_type().is_char_device())
}

async fn connect_name(name: Result<&str, String>) -> Result<Conn, String> {
    let name = name?;
    TcpStream::connect(name)
        .await
        .map(Conn::Tcp)
        .map_err(|e| format!("connect {name}: {e}"))
}

/// Connect a client endpoint: `tcp://ip:port`, `udp://ip:port` (a socket on an ephemeral port, connected to the peer: it
/// succeeds whether or not anyone listens, and a refused datagram fails a later write), or a serial device path.
pub async fn connect(ep: &str) -> Result<Conn, String> {
    connect_with(ep, &Serial::default()).await
}

/// `connect`, a serial device opened with `cfg`.
pub async fn connect_with(
    ep: &str,
    #[cfg_attr(not(feature = "proto-serial"), allow(unused_variables))] cfg: &Serial,
) -> Result<Conn, String> {
    if let Some(name) = tcp_name(ep) {
        return connect_name(name).await;
    }
    match parse(ep)? {
        Endpoint::Tcp(addr) => TcpStream::connect(addr)
            .await
            .map(Conn::Tcp)
            .map_err(|e| format!("connect {addr}: {e}")),
        Endpoint::Udp(addr) => {
            let any: SocketAddr = if addr.is_ipv4() {
                (std::net::Ipv4Addr::UNSPECIFIED, 0).into()
            } else {
                (std::net::Ipv6Addr::UNSPECIFIED, 0).into()
            };
            let sock = UdpSocket::bind(any)
                .await
                .map_err(|e| format!("bind for udp://{addr}: {e}"))?;
            sock.connect(addr)
                .await
                .map(|()| Conn::Udp(sock))
                .map_err(|e| format!("connect udp://{addr}: {e}"))
        }
        #[cfg(feature = "proto-serial")]
        Endpoint::Serial(p) => open_serial(&p, cfg).map(Conn::Serial),
        #[cfg(not(feature = "proto-serial"))]
        Endpoint::Serial(p) => Err(format!("serial endpoint {p}: built without proto-serial")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopen_takes_tcp_and_serial_devices_and_no_other_path() {
        for ok in [
            "tcp://127.0.0.1:502",
            "tcp://rtu-1:502",
            "/dev/ttyUSB0",
            "/dev/cu.usbserial-1",
            "/dev/pts/999999",
            "/dev/serial/by-id/x",
        ] {
            assert_eq!(reopen_target(ok), Ok(()), "{ok}");
        }
        for bad in [
            "tcp://rtu-1",
            "udp://127.0.0.1:1",
            "/etc/passwd",
            "ttyS0",
            "dev/ttyS0",
            "/dev/mem",
            "/dev/null",
            "/dev/tty/../mem",
            "/dev/serial/./x",
            "/dev/serial//x",
            "/dev/serial/",
            "",
        ] {
            assert!(reopen_target(bad).is_err(), "{bad}");
        }
    }

    fn line(baud: u32, parity: Parity, stop_bits: u8) -> Serial {
        Serial {
            baud,
            parity,
            stop_bits,
        }
    }

    #[test]
    fn the_default_line_is_9600_8n1() {
        assert_eq!(Serial::default(), line(9600, Parity::None, 1));
    }

    #[test]
    fn the_rtu_gap_is_3_5_characters_up_to_19200_baud_and_1750_us_above() {
        let us = |s: Serial| s.gap().as_micros();
        // 10 bits a character at 8N1, 11 with a parity bit or two stop bits
        assert_eq!(us(line(9600, Parity::None, 1)), 3645);
        assert_eq!(us(line(9600, Parity::Even, 1)), 4010);
        assert_eq!(us(line(9600, Parity::None, 2)), 4010);
        assert_eq!(us(line(9600, Parity::Odd, 2)), 4375);
        assert_eq!(us(line(19200, Parity::None, 1)), 1822);
        assert_eq!(us(line(19201, Parity::None, 1)), 1750);
        assert_eq!(us(line(115200, Parity::Even, 2)), 1750);
    }

    #[tokio::test]
    async fn a_frame_ends_at_the_silence_and_not_at_the_end_of_a_read() {
        use tokio::io::AsyncWriteExt;
        let (mut a, mut b) = tokio::io::duplex(64);
        let gap = Duration::from_millis(100);
        let w = tokio::spawn(async move {
            a.write_all(b"ab").await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            a.write_all(b"cd").await.unwrap();
            tokio::time::sleep(Duration::from_millis(400)).await;
            a.write_all(b"ef").await.unwrap();
            tokio::time::sleep(Duration::from_millis(400)).await;
        });
        assert_eq!(read_silence(&mut b, gap).await.unwrap(), b"abcd");
        assert_eq!(read_silence(&mut b, gap).await.unwrap(), b"ef");
        w.await.unwrap();
        assert!(read_silence(&mut b, gap).await.unwrap().is_empty());
    }

    #[cfg(feature = "proto-serial")]
    #[test]
    fn parity_maps_to_the_same_word() {
        use tokio_serial::Parity as P;
        assert_eq!(P::from(Parity::None), P::None);
        assert_eq!(P::from(Parity::Even), P::Even);
        assert_eq!(P::from(Parity::Odd), P::Odd);
    }

    #[cfg(feature = "proto-serial")]
    #[test]
    fn open_serial_applies_the_baud_rate_parity_and_the_stop_bits() {
        use tokio_serial::{Parity as P, StopBits as S};
        assert_eq!(
            serial_params(&line(19200, Parity::Even, 2)),
            (19200, P::Even, S::Two)
        );
        assert_eq!(serial_params(&Serial::default()), (9600, P::None, S::One));
    }

    #[test]
    fn parse_endpoints() {
        assert_eq!(
            parse("tcp://10.0.0.5:502"),
            Ok(Endpoint::Tcp("10.0.0.5:502".parse().unwrap()))
        );
        assert_eq!(
            parse("/dev/ttyS0"),
            Ok(Endpoint::Serial("/dev/ttyS0".into()))
        );
        assert!(parse("tcp://host:502")
            .unwrap_err()
            .contains("expected tcp://ip:port"));
        assert_eq!(
            parse("udp://1.2.3.4:5"),
            Ok(Endpoint::Udp("1.2.3.4:5".parse().unwrap()))
        );
        assert!(parse("udp://host:5")
            .unwrap_err()
            .contains("expected udp://ip:port"));
        assert!(parse("sctp://1.2.3.4:5")
            .unwrap_err()
            .contains("unsupported scheme `sctp`"));
        assert_eq!(parse(""), Err("endpoint is empty".into()));
    }

    #[tokio::test]
    async fn a_tcp_hostname_is_resolved_at_connect() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let ep = format!("tcp://localhost:{port}");
        let (c, a) = tokio::join!(connect(&ep), async {
            tokio::time::timeout(Duration::from_secs(5), l.accept()).await
        });
        assert!(c.is_ok() && a.is_ok(), "{:?} {a:?}", c.err());
        // a name that does not resolve is a connect failure, not a config error
        let e = connect("tcp://no-such-host.invalid:502")
            .await
            .err()
            .unwrap();
        assert!(e.starts_with("connect no-such-host.invalid:502:"), "{e}");
        for bad in ["tcp://host", "tcp://host:x", "tcp://:502"] {
            let e = connect(bad).await.err().unwrap();
            assert!(e.contains("expected tcp://host:port"), "{bad}: {e}");
        }
    }

    #[cfg(feature = "proto-serial")]
    #[cfg_attr(
        target_os = "macos",
        ignore = "macOS: a pty refuses the serial speed ioctl (ENOTTY)"
    )]
    #[tokio::test]
    async fn a_serial_port_is_opened_again_after_its_session_ends() {
        let (_master, slave) = tokio_serial::SerialStream::pair().unwrap();
        let path = tokio_serial::SerialPort::name(&slave).unwrap();
        let Ok(Bound::Serial(p)) = bind(&path).await else {
            panic!("{path} should be a serial endpoint")
        };
        let (stop, n) = (CancellationToken::new(), std::cell::Cell::new(0));
        let session = |_c: Conn| {
            n.set(n.get() + 1);
            if n.get() == 3 {
                stop.cancel();
            }
            async {}
        };
        serial_loop(&p, &Serial::default(), &stop, session, |e| panic!("{e}")).await;
        assert_eq!(n.get(), 3);
        assert!(open_serial("/dev/no-such-tty", &Serial::default())
            .unwrap_err()
            .starts_with("open /dev/no-such-tty"));
    }

    /// Opens of a missing port at 0, 100, 300, 700 and 1500 ms, and again from 100 ms after a session ends.
    #[cfg(feature = "proto-serial")]
    #[tokio::test(start_paused = true)]
    async fn a_missing_serial_port_is_waited_for_and_each_run_of_failures_is_reported_once() {
        let (_master, slave) = tokio_serial::SerialStream::pair().unwrap();
        let pty = tokio_serial::SerialPort::name(&slave).unwrap();
        let link = std::env::temp_dir().join(format!("ff-net-late-{}", std::process::id()));
        let _ = std::fs::remove_file(&link);
        let (path, stop) = (link.to_str().unwrap(), CancellationToken::new());
        let (start, served) = (tokio::time::Instant::now(), std::cell::RefCell::new(vec![]));
        let reports = std::cell::Cell::new(0);
        let session = |_c: Conn| {
            std::fs::remove_file(&link).unwrap();
            served.borrow_mut().push(start.elapsed().as_millis());
            if served.borrow().len() == 2 {
                stop.cancel();
            }
            async {}
        };
        let report = |_: &str| reports.set(reports.get() + 1);
        let appear = async {
            for at in [750, 1750] {
                tokio::time::sleep_until(start + Duration::from_millis(at)).await;
                std::os::unix::fs::symlink(&pty, &link).unwrap();
            }
        };
        // baud 0 leaves the speed alone: macOS refuses to set one on a pty
        let cfg = line(0, Parity::None, 1);
        tokio::join!(serial_loop(path, &cfg, &stop, session, report), appear);
        assert_eq!((served.take(), reports.get()), (vec![1500, 1900], 2));
    }

    #[test]
    fn the_accept_pause_doubles_up_to_one_second() {
        let ms = |n| Duration::from_millis(n);
        assert_eq!(backoff(ms(100)), ms(200));
        assert_eq!(backoff(ms(400)), ms(800));
        assert_eq!(backoff(ms(800)), ms(1000));
        assert_eq!(backoff(ms(1000)), ms(1000));
    }

    #[tokio::test]
    async fn accept_loop_hands_over_connections_until_stopped() {
        let l = listen("tcp://127.0.0.1:0").await.unwrap();
        let ep = format!("tcp://{}", l.local_addr().unwrap());
        let stop = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let s2 = stop.clone();
        let task = tokio::spawn(async move {
            accept_loop(
                &l,
                &s2,
                |s| tx.send(s).unwrap(),
                &EventLog::to("test", Box::new(std::io::sink())),
                "test",
            )
            .await
        });
        let _c1 = connect(&ep).await.unwrap();
        let _c2 = connect(&ep).await.unwrap();
        assert!(rx.recv().await.is_some() && rx.recv().await.is_some());
        stop.cancel();
        task.await.unwrap();
    }

    #[tokio::test]
    async fn listen_and_connect_meet() {
        let l = listen("tcp://127.0.0.1:0").await.unwrap();
        let ep = format!("tcp://{}", l.local_addr().unwrap());
        let (a, b) = tokio::join!(l.accept(), connect(&ep));
        assert!(a.is_ok() && b.is_ok());
        assert!(listen("tcp://127.0.0.1:99999").await.is_err());
        assert!(connect("/dev/no-such-tty")
            .await
            .unwrap_err()
            .starts_with("open /dev/no-such-tty"));
        assert!(listen("/dev/ttyS0")
            .await
            .unwrap_err()
            .contains("tcp:// only"));
        assert!(listen("tcp://nope").await.is_err());
        assert!(listen("udp://127.0.0.1:0")
            .await
            .unwrap_err()
            .contains("tcp:// only"));
    }

    /// A UDP connection keeps datagram edges: one write is one datagram, one read one datagram. A datagram to a port where nothing
    /// listens comes back as ICMP port unreachable, which Linux reports on the next send (tokio does not wake a read for a socket
    /// error), so a client sees it as a failed write, a lost connection.
    #[tokio::test]
    async fn a_udp_connection_sends_and_reads_whole_datagrams() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Ok(Bound::Udp(server)) = bind("udp://127.0.0.1:0").await else {
            panic!("udp:// should bind a UDP socket")
        };
        let ep = format!("udp://{}", server.local_addr().unwrap());
        let mut c = connect(&ep).await.unwrap();
        c.write_all(b"one").await.unwrap();
        c.write_all(b"two").await.unwrap();
        let mut buf = [0u8; 16];
        let (n, from) = server.recv_from(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], b"one");
        server.send_to(b"reply", from).await.unwrap();
        assert_eq!(c.read(&mut buf).await.unwrap(), 5);
        assert_eq!(&buf[..5], b"reply");

        let port = server.local_addr().unwrap().port();
        drop(server);
        let mut gone = connect(&format!("udp://127.0.0.1:{port}")).await.unwrap();
        gone.write_all(b"anyone?").await.unwrap();
        let mut refused = None;
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if let Err(e) = gone.write_all(b"anyone?").await {
                refused = Some(e.kind());
                break;
            }
        }
        assert_eq!(refused, Some(io::ErrorKind::ConnectionRefused));
    }
}
