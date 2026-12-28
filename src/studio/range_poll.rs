//! Poll one protocol endpoint of a field device as a real master and read its static points. Reads only: DNP3 asks for
//! class 0 with the analogs as floats (never an event class: a confirmed event is gone for every other master), IEC 104 sends STARTDT and a general
//! interrogation, BACnet sends `ReadProperty` of present-value. No command, no time write, no unsolicited enable.

use crate::fd::proto::modbus::device::DEFAULT_RANGE;
use crate::model::Kind;
use roxmltree::Node;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// One point of a `<comms>` server: the table it is in and its address there.
pub type Addr = (Kind, bool, u16);

/// What a master read, by point.
pub type Got = BTreeMap<Addr, f64>;

/// Why a master did not get a point, where it knows more than that the device did not send it.
pub type Why = BTreeMap<Addr, String>;

/// A `<...-server>` element of a `config.xml`.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    /// The element name, such as `dnp3-server`.
    pub element: String,
    /// The DNP3 link address of the outstation (0 for the others).
    pub link: u16,
    /// The TCP or UDP port of its endpoint; `None` for a serial line.
    pub port: Option<u16>,
    /// Each point and the device tag it serves.
    pub points: Vec<(Addr, String)>,
    /// `(min, max)` of each register (Modbus only).
    pub ranges: BTreeMap<Addr, (f64, f64)>,
}

const KINDS: [(&str, Kind, bool); 4] = [
    ("binary-input", Kind::Binary, false),
    ("binary-output", Kind::Binary, true),
    ("analog-input", Kind::Analog, false),
    ("analog-output", Kind::Analog, true),
];
/// The same four on a `modbus-server`.
const TABLES: [(&str, Kind, bool); 4] = [
    ("discrete-input", Kind::Binary, false),
    ("coil", Kind::Binary, true),
    ("input-register", Kind::Analog, false),
    ("holding-register", Kind::Analog, true),
];
pub const MODBUS: &str = "modbus-server";

fn number<T: std::str::FromStr>(n: Node, key: &str) -> Option<T> {
    let c = n.children().find(|c| c.has_tag_name(key))?;
    c.text()?.trim().parse().ok()
}

fn addr(n: Node) -> Option<Addr> {
    let mut all = KINDS.iter().chain(&TABLES);
    let (_, kind, output) = all.find(|k| n.has_tag_name(k.0))?;
    Some((*kind, *output, number(n, "address")?))
}

fn point(n: Node) -> Option<(Addr, String)> {
    let tag = n.children().find(|c| c.has_tag_name("tag"))?.text()?.trim();
    Some((addr(n)?, tag.to_string()))
}

/// The address and the range of a register. A range of no width has no values.
fn range(n: Node) -> Option<(Addr, (f64, f64))> {
    let limits = number(n, "min-value").zip(number(n, "max-value"));
    let (min, max) = limits.unwrap_or((DEFAULT_RANGE.min, DEFAULT_RANGE.max));
    let at = addr(n).filter(|a| a.0 == Kind::Analog)?;
    (min != max).then_some((at, (min, max)))
}

/// The server elements of a `<comms>` element. A point with no tag or no 16-bit address is left out.
pub fn servers(comms: Node) -> Vec<Server> {
    (comms.children())
        .filter(|e| e.tag_name().name().ends_with("-server"))
        .map(|e| Server {
            element: e.tag_name().name().to_string(),
            link: number(e, "address").unwrap_or(0),
            port: (e.children().find(|c| c.has_tag_name("endpoint")))
                .and_then(|c| c.text()?.trim().rsplit_once(':')?.1.parse().ok()),
            points: e.children().filter_map(point).collect(),
            ranges: match e.has_tag_name(MODBUS) {
                true => e.children().filter_map(range).collect(),
                false => BTreeMap::new(),
            },
        })
        .collect()
}

impl Server {
    /// The point at `at` as the config names it, such as `holding-register 40000`.
    pub fn name(&self, at: Addr) -> String {
        let names = match self.element == MODBUS {
            true => TABLES,
            false => KINDS,
        };
        let found = names.iter().find(|k| (k.1, k.2) == (at.0, at.1));
        format!("{} {}", found.map_or("point", |k| k.0), at.2)
    }
}

/// Wait for one reply this long, and for a whole poll that long.
const WAIT: Duration = Duration::from_secs(1);
const DEADLINE: Duration = Duration::from_secs(5);
pub const CLOSED: &str = "the device closed the connection: it may have room for one master only";

/// The text of a socket error; a read that timed out says so (Linux calls it `Resource temporarily unavailable`).
fn io(e: std::io::Error) -> String {
    use std::io::ErrorKind::{TimedOut, WouldBlock};
    match e.kind() {
        WouldBlock | TimedOut => "timed out".into(),
        _ => e.to_string(),
    }
}

/// A TCP connection of one poll: every read waits at most `WAIT`, and none after `DEADLINE`.
#[cfg(any(feature = "proto-dnp3", feature = "proto-iec104"))]
struct Tcp {
    s: std::net::TcpStream,
    end: Instant,
}

#[cfg(any(feature = "proto-dnp3", feature = "proto-iec104"))]
impl Tcp {
    fn open(at: SocketAddr) -> Result<Tcp, String> {
        let s = std::net::TcpStream::connect_timeout(&at, WAIT).map_err(io)?;
        super::range_live::close_with_reset(&s);
        // a reset drops what is not sent yet: do not let the last S-frame wait
        s.set_nodelay(true).map_err(io)?;
        s.set_read_timeout(Some(WAIT)).map_err(io)?;
        s.set_write_timeout(Some(WAIT)).map_err(io)?;
        Ok(Tcp {
            s,
            end: Instant::now() + DEADLINE,
        })
    }

    fn send(&mut self, b: &[u8]) -> Result<(), String> {
        std::io::Write::write_all(&mut self.s, b).map_err(io)
    }

    fn recv<'a>(&mut self, buf: &'a mut [u8]) -> Result<&'a [u8], String> {
        if Instant::now() >= self.end {
            return Err("timed out".into());
        }
        match std::io::Read::read(&mut self.s, buf) {
            Ok(0) => Err(CLOSED.into()),
            Ok(n) => Ok(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => Err(CLOSED.into()),
            Err(e) => Err(io(e)),
        }
    }
}

/// One master session with an outstation.
#[cfg(feature = "proto-dnp3")]
struct Dnp3 {
    tcp: Tcp,
    remote: u16,
    /// The transport sequence of what Studio sends, and the application sequence it waits for.
    tseq: u8,
    seq: u8,
    asm: crate::fd::proto::dnp3::transport::Reassembler,
    got: Got,
}

// ponytail: the usual master address; a config key when an outstation insists on another
#[cfg(feature = "proto-dnp3")]
const LOCAL: u16 = 1;

#[cfg(feature = "proto-dnp3")]
impl Dnp3 {
    fn send(&mut self, fragment: &[u8]) -> Result<(), String> {
        use crate::fd::proto::dnp3::{link, master, transport};
        for s in transport::segment(fragment, &mut self.tseq) {
            let frame = link::encode(master::MASTER_DATA, self.remote, LOCAL, &s);
            self.tcp.send(&frame)?;
        }
        Ok(())
    }

    /// A reset of the link states (0) and confirmed user data (3) want a link ACK, or the outstation gives up.
    fn link_ack(&mut self, func: u8) -> Result<(), String> {
        use crate::fd::proto::dnp3::link;
        if !matches!(func, 0 | 3) {
            return Ok(());
        }
        self.tcp
            .send(&link::encode(link::DIR, self.remote, LOCAL, &[]))
    }

    /// The response a link frame completes, when it is user data from the outstation to Studio.
    fn response(
        &mut self,
        f: &crate::fd::proto::dnp3::link::Frame,
    ) -> Result<Option<crate::fd::proto::dnp3::master::Response>, String> {
        use crate::fd::proto::dnp3::{link, master};
        let ours = f.ctrl & link::DIR == 0 && f.dst == LOCAL && f.src == self.remote;
        if !(ours && f.primary()) {
            return Ok(None);
        }
        self.link_ack(f.func())?;
        if !matches!(f.func(), 3 | 4) {
            return Ok(None);
        }
        let Ok(Some(fragment)) = self.asm.push(&f.user) else {
            return Ok(None);
        };
        let r = master::decode(&fragment).map_err(|e| format!("bad response: {e:?}"))?;
        Ok(Some(r))
    }

    /// Take one link frame; true when the whole answer is in.
    fn feed(&mut self, f: &crate::fd::proto::dnp3::link::Frame) -> Result<bool, String> {
        use crate::fd::proto::dnp3::master;
        let Some(r) = self.response(f)? else {
            return Ok(false);
        };
        // an unsolicited response is left unconfirmed, so the outstation keeps its events for its own master
        if r.unsol || r.seq != self.seq {
            return Ok(false);
        }
        self.got.extend(r.seen.iter().map(seen));
        // the confirm of a static fragment asks for the next one; there are no events in it to lose
        if !r.fin {
            self.send(&master::confirm(r.seq, false))?;
            self.seq = (self.seq + 1) & 0x0F;
        }
        Ok(r.fin)
    }
}

/// A class 0 read of the outstation with link address `remote`.
#[cfg(feature = "proto-dnp3")]
pub fn dnp3(at: SocketAddr, remote: u16) -> Result<Got, String> {
    use crate::fd::proto::dnp3::{app, master, transport};
    let mut d = Dnp3 {
        tcp: Tcp::open(at)?,
        remote,
        tseq: 0,
        seq: 0,
        asm: transport::Reassembler::new(app::MAX_APDU),
        got: Got::new(),
    };
    let mut objects = master::class_read(&[0]);
    // analogs as float32 (g30v5, g40v3): a device whose default is an integer would serve -3 for -3.25
    objects.extend([30, 5, 0x06, 40, 3, 0x06]);
    d.send(&app::request(0, app::func::READ, &objects))?;
    let (mut buf, mut chunk) = (vec![], [0u8; 4096]);
    loop {
        buf.extend_from_slice(d.tcp.recv(&mut chunk)?);
        while let Some(f) = frame(&mut buf)? {
            if d.feed(&f)? {
                return Ok(d.got);
            }
        }
    }
}

/// The next whole link frame of `buf`, taken out of it.
#[cfg(feature = "proto-dnp3")]
fn frame(buf: &mut Vec<u8>) -> Result<Option<crate::fd::proto::dnp3::link::Frame>, String> {
    use crate::fd::proto::dnp3::link::{parse, Parse};
    match parse(buf) {
        Parse::Frame(f, used) => {
            buf.drain(..used);
            Ok(Some(f))
        }
        Parse::Need(_) => Ok(None),
        Parse::Bad(why) => Err(format!("bad frame: {why}")),
    }
}

#[cfg(feature = "proto-dnp3")]
fn seen(s: &crate::fd::proto::dnp3::master::Seen) -> (Addr, f64) {
    use crate::fd::proto::dnp3::master::Seen;
    match *s {
        Seen::Binary(i, on) => ((Kind::Binary, false, i), f64::from(u8::from(on))),
        Seen::Analog(i, x) => ((Kind::Analog, false, i), x),
        Seen::BinaryOutput(i, on) => ((Kind::Binary, true, i), f64::from(u8::from(on))),
        Seen::AnalogOutput(i, x) => ((Kind::Analog, true, i), x),
    }
}

/// STARTDT and one station interrogation.
#[cfg(feature = "proto-iec104")]
pub fn iec104(at: SocketAddr) -> Result<Got, String> {
    use crate::fd::proto::client::Mode;
    use crate::fd::proto::iec104::apci::{Link, Params, Role};
    use crate::fd::proto::iec104::client::{route, Conn, Master};
    let conn = Conn {
        endpoint: String::new(),
        points: vec![],
        fep: None,
    };
    let mut link = Link::new(Params::STANDARD, Role::Client);
    let mut acts = link.start(Instant::now());
    for gi in Master::new(&conn, Mode::Bennu, false).on_start() {
        acts.extend(link.send(gi.encode(), Instant::now()).into_iter().flatten());
    }
    let mut tcp = Tcp::open(at)?;
    tcp.send(&route(acts, |_| {})?)?;
    let got = interrogated(&mut tcp, &mut link)?;
    // acknowledge what came before the close, as a master does
    tcp.send(&link.confirm().unwrap_or_default())?;
    Ok(got)
}

/// `(refused, COT)` when `a` ends the interrogation.
#[cfg(feature = "proto-iec104")]
fn last(a: &crate::fd::proto::iec104::asdu::Asdu) -> Option<(bool, u8)> {
    use crate::fd::proto::iec104::asdu::ACT_TERM;
    let ends = a.head.type_id == 100 && (a.head.cot == ACT_TERM || a.head.negative);
    ends.then_some((a.head.negative, a.head.cot))
}

/// Read until the interrogation ends (ACT_TERM) or is refused.
#[cfg(feature = "proto-iec104")]
fn interrogated(
    tcp: &mut Tcp,
    link: &mut crate::fd::proto::iec104::apci::Link,
) -> Result<Got, String> {
    use crate::fd::proto::iec104::client::route;
    let (mut chunk, mut got, mut end) = ([0u8; 4096], Got::new(), None);
    while end.is_none() {
        let acts = link.on_bytes(tcp.recv(&mut chunk)?, Instant::now());
        let out = route(acts, |a| {
            got.extend(a.items.iter().flat_map(item));
            end = end.or(last(a));
        })?;
        tcp.send(&out)?;
    }
    match end {
        Some((true, cot)) => Err(format!("the device refused the interrogation (COT {cot})")),
        _ => Ok(got),
    }
}

/// A point of an interrogation answer. IEC 104 does not say input or output, so it counts for both.
#[cfg(feature = "proto-iec104")]
fn item(i: &crate::fd::proto::iec104::asdu::Item) -> Vec<(Addr, f64)> {
    use crate::fd::proto::iec104::asdu::Item;
    let (kind, ioa, v) = match *i {
        Item::Float { ioa, v, .. } => (Kind::Analog, ioa, f64::from(v)),
        Item::Single { ioa, on, .. } => (Kind::Binary, ioa, f64::from(u8::from(on))),
        // 1 is off and 2 is on; 0 and 3 say neither
        Item::Double {
            ioa,
            dp: dp @ 1..=2,
            ..
        }
        | Item::DoubleTime {
            ioa,
            dp: dp @ 1..=2,
            ..
        } => (Kind::Binary, ioa, f64::from(dp - 1)),
        _ => return vec![],
    };
    let Ok(ioa) = u16::try_from(ioa) else {
        return vec![];
    };
    vec![((kind, false, ioa), v), ((kind, true, ioa), v)]
}

/// A BACnet/IP `ReadProperty` request for present-value (ASHRAE 135: BVLC, NPDU, confirmed service 12).
pub fn bacnet_request(invoke: u8, (kind, output, instance): Addr) -> [u8; 17] {
    // object types: analog input 0, analog output 1, binary input 3, binary output 4
    let object: u32 = match (kind, output) {
        (Kind::Analog, false) => 0,
        (Kind::Analog, true) => 1,
        (Kind::Binary, false) => 3,
        (Kind::Binary, true) => 4,
    };
    let [a, b, c, d] = (object << 22 | u32::from(instance)).to_be_bytes();
    [
        0x81, 0x0A, 0, 17, 0x01, 0x04, 0x00, 0x05, invoke, 0x0C, 0x0C, a, b, c, d, 0x19, 0x55,
    ]
}

/// The value of the answer to request `invoke`; `None` when the datagram is not that answer.
/// ponytail: a plain NPDU only (no BBMD or router fields); a routed device reads as no answer.
pub fn bacnet_reply(invoke: u8, b: &[u8]) -> Option<Result<f64, String>> {
    let [0x81, 0x0A, _, _, 0x01, 0x00, apdu @ ..] = b else {
        return None;
    };
    match apdu {
        // complex ack: object identifier (5 bytes), property 85, then the value between the tags 3e and 3f
        [0x30, i, 0x0C, 0x0C, _, _, _, _, 0x19, 0x55, 0x3E, value @ .., 0x3F] if *i == invoke => {
            Some(bacnet_value(value).ok_or_else(|| "a value of a type Studio does not read".into()))
        }
        [0x50, i, 0x0C, 0x91, class, 0x91, code] if *i == invoke => {
            Some(Err(format!("error class {class}, code {code}")))
        }
        // reject and abort
        [0x60 | 0x70 | 0x71, i, why] if *i == invoke => Some(Err(format!("refused, reason {why}"))),
        _ => None,
    }
}

/// REAL, Double, Unsigned or Enumerated.
fn bacnet_value(v: &[u8]) -> Option<f64> {
    match v {
        [0x44, x @ ..] => Some(f64::from(f32::from_be_bytes(x.try_into().ok()?))),
        [0x55, 8, x @ ..] => Some(f64::from_be_bytes(x.try_into().ok()?)),
        [0x21 | 0x91, x] => Some(f64::from(*x)),
        _ => None,
    }
}

/// `ReadProperty` of each point in turn. A device that never answers ends the poll at the first point; a point it refuses
/// or skips, or one there was no time to ask, is left out with its reason.
pub fn bacnet(at: SocketAddr, points: &[(Addr, String)]) -> Result<(Got, Why), String> {
    let local = if at.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let s = std::net::UdpSocket::bind(local).map_err(io)?;
    s.connect(at).map_err(io)?;
    let (end, mut got, mut why) = (Instant::now() + DEADLINE, Got::new(), Why::new());
    let mut heard = false;
    for (n, (addr, _)) in points.iter().enumerate() {
        let value = if Instant::now() >= end {
            Err("not read: the poll ran out of time".into())
        } else {
            asked(&s, n as u8, *addr, &mut heard)?
        };
        match value {
            Ok(v) => _ = got.insert(*addr, v),
            Err(e) => _ = why.insert(*addr, e),
        }
    }
    Ok((got, why))
}

/// One point's value or why there is none. An error ends the poll: the device has not answered anything yet.
fn asked(
    s: &std::net::UdpSocket,
    invoke: u8,
    addr: Addr,
    heard: &mut bool,
) -> Result<Result<f64, String>, String> {
    match read_property(s, invoke, addr) {
        Ok(r) => {
            *heard = true;
            Ok(r)
        }
        Err(e) if !*heard => Err(e),
        Err(e) => Ok(Err(format!("no answer to this request: {e}"))),
    }
}

fn read_property(
    s: &std::net::UdpSocket,
    invoke: u8,
    addr: Addr,
) -> Result<Result<f64, String>, String> {
    s.send(&bacnet_request(invoke, addr)).map_err(io)?;
    answer(s, invoke)
}

/// The answer to `invoke`, waiting at most `WAIT`; other datagrams are passed over.
fn answer(s: &std::net::UdpSocket, invoke: u8) -> Result<Result<f64, String>, String> {
    let (end, mut buf) = (Instant::now() + WAIT, [0u8; 1500]);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("timed out".into());
        }
        s.set_read_timeout(Some(left)).map_err(io)?;
        let n = s.recv(&mut buf).map_err(io)?;
        if let Some(r) = bacnet_reply(invoke, &buf[..n]) {
            return Ok(r);
        }
    }
}
