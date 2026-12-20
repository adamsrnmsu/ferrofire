//! Modbus/TCP server (SPEC 4.1, `<modbus-server>`): hand-rolled MBAP, our own implementation of the stock bennu behaviour,
//! differential-tested against it (`qa/conformance/modbus/`). `codec` frames, `device` is the I/O-free state machine (tables, scaling,
//! one connection's buffer); this file is the config and the sockets around them.

pub mod client;
pub mod codec;
pub mod device;

use super::super::config::{bounded, number, require, text, ConfigError, Opts, Tags};
use super::super::eventlog::EventLog;
use super::super::net;
use super::super::store::Store;
use super::Module;
use crate::model::Kind;
use codec::Framing;
use device::{Close, Conn, Device, Range, Reg, DEFAULT_RANGE};
use roxmltree::Node;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

/// A reply that cannot be written within this long ends the connection.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// The ferrofire-only line keys of a `<modbus-server>` or `<modbus-connection>`: `<baud>`, `<parity>`, `<stop-bits>` (a serial
/// endpoint) and `<framing>`. The default is stock's: 9600 8N1, MBAP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub serial: net::Serial,
    pub framing: Framing,
}

impl Line {
    /// The keys of `n`, whose endpoint is `ep`; a bad value is an error naming the endpoint.
    pub fn parse(n: Node, ep: &str) -> Result<Line, ConfigError> {
        let line = Line::keys(n)
            .map_err(|e| ConfigError(format!("endpoint `{}`: {}", crate::hint::show(ep), e.0)))?;
        match (line.framing, net::parse(ep)) {
            (Framing::Rtu, Ok(net::Endpoint::Serial(_))) | (Framing::Mbap, _) => Ok(line),
            _ => Err(ConfigError(format!(
                "endpoint `{}`: <framing> rtu needs a serial endpoint",
                crate::hint::show(ep)
            ))),
        }
    }

    /// The `<unit-id>` of an RTU endpoint, which must be a slave address (1 to 247: address 0 is broadcast, which no slave
    /// answers). `None` for MBAP, where the caller reads `<unit-id>` as before.
    pub fn rtu_unit(self, n: Node, ep: &str) -> Result<Option<u8>, ConfigError> {
        if self.framing == Framing::Mbap {
            return Ok(None);
        }
        match number::<u8>(n, "unit-id")? {
            Some(u @ 1..=247) => Ok(Some(u)),
            _ => Err(ConfigError(format!(
                "endpoint `{}`: <framing> rtu needs a <unit-id> from 1 to 247",
                crate::hint::show(ep)
            ))),
        }
    }

    fn keys(n: Node) -> Result<Line, ConfigError> {
        use net::Parity::{Even, None as No, Odd};
        Ok(Line {
            serial: net::Serial {
                baud: bounded(n, "baud", 9600, 1..=4_000_000)?,
                parity: pick(n, "parity", &[("none", No), ("even", Even), ("odd", Odd)])?,
                stop_bits: pick(n, "stop-bits", &[("1", 1), ("2", 2)])?,
            },
            framing: pick(
                n,
                "framing",
                &[("mbap", Framing::Mbap), ("rtu", Framing::Rtu)],
            )?,
        })
    }
}

/// The value of child `key` of `n` from `names` (the first, when `key` is absent); anything else names the choices.
fn pick<T: Copy>(n: Node, key: &str, names: &[(&str, T)]) -> Result<T, ConfigError> {
    let Some(v) = text(n, key) else {
        return Ok(names[0].1);
    };
    match names.iter().find(|(name, _)| *name == v) {
        Some((_, t)) => Ok(*t),
        None => Err(ConfigError(format!(
            "<{key}> `{}` is not {}",
            crate::hint::show(&v),
            names
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>()
                .join(" or ")
        ))),
    }
}

/// `<unit-id>` of a server, read (and checked for being a byte) only when `read`.
fn unit_id(node: Node, read: bool) -> Result<Option<u8>, ConfigError> {
    match read {
        true => number::<u8>(node, "unit-id"),
        false => Ok(None),
    }
}

/// The `<unit-id>` of a server: the slave address on RTU, else read only under `--strict`.
fn server_unit(n: Node, ep: &str, line: Line, strict: bool) -> Result<Option<u8>, ConfigError> {
    match line.rtu_unit(n, ep)? {
        Some(u) => Ok(Some(u)),
        None => unit_id(n, strict),
    }
}

pub struct Server {
    endpoint: String,
    line: Line,
    log: Arc<EventLog>,
    dev: Device,
}

/// `<max-value>` and `<min-value>` count only together (SPEC 4.1): one alone leaves the stock default.
pub(super) fn range(n: Node) -> Result<Range, ConfigError> {
    Ok(
        match (
            number::<f64>(n, "max-value")?,
            number::<f64>(n, "min-value")?,
        ) {
            (Some(max), Some(min)) => Range { min, max },
            _ => DEFAULT_RANGE,
        },
    )
}

/// The `<name>` children of a server whose tag exists with the right kind, as `(address, tag, range)`. A later element at the same
/// address replaces an earlier one.
fn table(
    node: Node,
    name: &str,
    kind: Kind,
    tags: &Tags,
    opts: &Opts,
) -> Result<BTreeMap<u16, Reg>, ConfigError> {
    let mut out = BTreeMap::new();
    for n in node.children().filter(|c| c.has_tag_name(name)) {
        let addr = number::<u16>(n, "address")?
            .ok_or_else(|| ConfigError(format!("<{name}> has no <address>")))?;
        let tag = require(n, "tag")?;
        if tags.mapped(&tag, kind, opts)? {
            out.insert(
                addr,
                Reg {
                    tag,
                    range: range(n)?,
                },
            );
        }
    }
    Ok(out)
}

fn names(t: BTreeMap<u16, Reg>) -> BTreeMap<u16, String> {
    t.into_iter().map(|(a, r)| (a, r.tag)).collect()
}

impl Server {
    /// The tables of this server, as every connection shares them.
    pub fn device(&self) -> Device {
        self.dev.clone()
    }
}

impl Module for Server {
    fn parse(node: Node, tags: &mut Tags, opts: &Opts) -> Result<Self, ConfigError> {
        let endpoint = require(node, "endpoint")?;
        let line = Line::parse(node, &endpoint)?;
        let log = Arc::new(EventLog::open(
            text(node, "event-logging").as_deref(),
            "modbus-server",
        ));
        let dev = Device {
            coils: names(table(node, "coil", Kind::Binary, tags, opts)?),
            discretes: names(table(node, "discrete-input", Kind::Binary, tags, opts)?),
            holding: table(node, "holding-register", Kind::Analog, tags, opts)?,
            input: table(node, "input-register", Kind::Analog, tags, opts)?,
            strict: opts.strict,
            // stock ignores `<unit-id>` on a server, so it is read (and checked for being a byte) only under `--strict`; the slave
            // address of RTU is the unit id, always required
            unit: server_unit(node, &endpoint, line, opts.strict)?,
            wrap: opts.compat_wrap,
        };
        Ok(Server {
            endpoint,
            line,
            log,
            dev,
        })
    }

    async fn run(self, store: Store, stop: CancellationToken) {
        let bound = match net::bind(&self.endpoint, &self.line.serial).await {
            Ok(b) => b,
            Err(e) => {
                self.log.log(
                    "error",
                    "modbus TCP server init",
                    format!("failed to start the server: {e}"),
                );
                tracing::error!("modbus-server: {e}");
                return;
            }
        };
        let (dev, log, line) = (Arc::new(self.dev), self.log, self.line);
        let listener = match bound {
            net::Bound::Tcp(l) => l,
            net::Bound::Udp(_) => {
                log.log(
                    "error",
                    "modbus TCP server init",
                    "failed to start the server: udp:// is DNP3 only",
                );
                return tracing::error!("modbus-server: udp:// is DNP3 only");
            }
            #[cfg(feature = "proto-serial")]
            net::Bound::Serial(path, port) => {
                let session = |c| {
                    serve(
                        c,
                        line,
                        dev.clone(),
                        store.clone(),
                        log.clone(),
                        stop.clone(),
                    )
                };
                let report = |e: &str| log.log("error", "modbus serial", format!("{e}; retrying"));
                return net::serial_loop(&path, &line.serial, port, &stop, session, report).await;
            }
        };
        let on_conn = |stream: TcpStream| {
            tokio::spawn(serve(
                net::Conn::Tcp(stream),
                line,
                dev.clone(),
                store.clone(),
                log.clone(),
                stop.clone(),
            ));
        };
        let report = |e: &std::io::Error| {
            log.log(
                "error",
                "modbus accept",
                format!("accept failed: {e}; retrying"),
            )
        };
        net::accept_loop(&listener, &stop, on_conn, report).await;
    }
}

/// Serve one client until it goes, misbehaves or the device stops. The socket closes when this returns.
async fn serve(
    mut stream: net::Conn,
    line: Line,
    dev: Arc<Device>,
    store: Store,
    log: Arc<EventLog>,
    stop: CancellationToken,
) {
    stream.keepalive();
    let mut conn = Conn::new();
    let mut buf = [0u8; 512];
    let gap = line.serial.gap();
    // ponytail: the RTU 3.5-character gap is measured with ~1 ms tokio timers. At 19200 baud the gap is 1.8 ms, so on a loaded
    // host one frame can split in two. Upgrade path: a tolerance knob that widens the gap.
    loop {
        // RTU: one frame is what arrives before a silence of 3.5 characters
        let bytes = tokio::select! {
            _ = stop.cancelled() => break,
            r = async { match line.framing {
                Framing::Rtu => net::read_silence(&mut stream, gap).await,
                Framing::Mbap => stream.read(&mut buf).await.map(|n| buf[..n].to_vec()),
            } } => match r { Ok(b) if !b.is_empty() => b, _ => break },
        };
        let replied = match line.framing {
            Framing::Mbap => conn.feed(&dev, &store, &log, &bytes),
            Framing::Rtu => Ok(device::rtu(&dev, &store, &log, &bytes).unwrap_or_default()),
        };
        match replied {
            Err(Close(why)) => {
                log.log(
                    "error",
                    "modbus connection",
                    format!("closing the connection: {why}"),
                );
                break;
            }
            Ok(bytes) if bytes.is_empty() => {}
            Ok(bytes) => {
                if !matches!(
                    tokio::time::timeout(WRITE_TIMEOUT, stream.write_all(&bytes)).await,
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags() -> Tags {
        let mut t = Tags::default();
        t.add_internal("bi", Kind::Binary).unwrap();
        t.add_internal("an", Kind::Analog).unwrap();
        t
    }

    fn parse(inner: &str, opts: &Opts) -> Result<Server, ConfigError> {
        let xml = format!(
            "<modbus-server><endpoint>tcp://127.0.0.1:1</endpoint><event-logging>/dev/null</event-logging>{inner}</modbus-server>"
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        Server::parse(doc.root_element(), &mut tags(), opts)
    }

    fn err(inner: &str) -> String {
        parse(inner, &Opts::default()).err().expect("an error").0
    }

    fn reg(addr: u16, extra: &str) -> String {
        format!(
            "<holding-register><address>{addr}</address><tag>an</tag>{extra}</holding-register>"
        )
    }

    #[test]
    fn the_four_tables_are_read_from_their_elements() {
        let s = parse(
            "<coil><address>1</address><tag>bi</tag></coil>
             <discrete-input><address>2</address><tag>bi</tag></discrete-input>
             <holding-register><address>3</address><tag>an</tag></holding-register>
             <input-register><address>4</address><tag>an</tag></input-register>",
            &Opts::default(),
        )
        .unwrap();
        let d = s.device();
        assert_eq!(s.endpoint, "tcp://127.0.0.1:1");
        assert_eq!(d.coils.keys().collect::<Vec<_>>(), [&1]);
        assert_eq!(d.discretes.keys().collect::<Vec<_>>(), [&2]);
        assert_eq!(d.holding.keys().collect::<Vec<_>>(), [&3]);
        assert_eq!(d.input.keys().collect::<Vec<_>>(), [&4]);
        assert_eq!(d.holding[&3].tag, "an");
    }

    #[test]
    fn a_range_needs_both_keys_else_the_stock_default() {
        let range = |extra: &str| {
            parse(&reg(3, extra), &Opts::default())
                .unwrap()
                .device()
                .holding[&3]
                .range
        };
        assert_eq!(
            range("<max-value>1000</max-value><min-value>0</min-value>"),
            Range {
                min: 0.0,
                max: 1000.0
            }
        );
        assert_eq!(
            range("<min-value>-5.5</min-value><max-value>7.25</max-value>"),
            Range {
                min: -5.5,
                max: 7.25
            }
        );
        assert_eq!(range("<max-value>1000</max-value>"), DEFAULT_RANGE);
        assert_eq!(range("<min-value>0</min-value>"), DEFAULT_RANGE);
        assert_eq!(range(""), DEFAULT_RANGE);
        assert_eq!(
            DEFAULT_RANGE,
            Range {
                min: -1000.0,
                max: 2000.0
            }
        );
        assert!(
            err(&reg(3, "<max-value>x</max-value><min-value>0</min-value>"))
                .contains("not a valid number")
        );
    }

    #[test]
    fn missing_keys_are_named() {
        let doc = roxmltree::Document::parse("<modbus-server/>").unwrap();
        let e = Server::parse(doc.root_element(), &mut tags(), &Opts::default())
            .err()
            .unwrap();
        assert!(e.0.contains("<modbus-server> has no <endpoint>"), "{e}");
        assert!(err("<coil><tag>bi</tag></coil>").contains("<coil> has no <address>"));
        assert!(err("<coil><address>1</address></coil>").contains("<coil> has no <tag>"));
        assert!(err("<coil><address>70000</address><tag>bi</tag></coil>")
            .contains("not a valid number"));
    }

    #[test]
    fn unknown_tags_are_skipped_wrong_kinds_refused_and_a_later_element_replaces_an_earlier() {
        let skip = "<coil><address>1</address><tag>nope</tag></coil>";
        assert!(parse(skip, &Opts::default())
            .unwrap()
            .device()
            .coils
            .is_empty());
        assert!(parse(
            skip,
            &Opts {
                strict: true,
                ..Opts::default()
            }
        )
        .is_err());
        assert!(err("<coil><address>1</address><tag>an</tag></coil>")
            .contains("is Analog but its mapping needs Binary"));
        assert!(
            err(&reg(3, "").replace("an", "bi")).contains("is Binary but its mapping needs Analog")
        );
        let twice = "<coil><address>1</address><tag>bi</tag></coil><coil><address>1</address><tag>bi</tag></coil>";
        assert_eq!(
            parse(twice, &Opts::default()).unwrap().device().coils.len(),
            1
        );
        let a = format!(
            "{}{}",
            reg(3, "<max-value>1</max-value><min-value>0</min-value>"),
            reg(3, "")
        );
        assert_eq!(
            parse(&a, &Opts::default()).unwrap().device().holding[&3].range,
            DEFAULT_RANGE
        );
    }

    #[test]
    fn the_flags_reach_the_device_and_unit_id_counts_only_under_strict() {
        let uid = "<unit-id>7</unit-id>";
        let d = parse(uid, &Opts::default()).unwrap().device();
        assert_eq!((d.strict, d.unit, d.wrap), (false, None, false));
        let strict = Opts {
            strict: true,
            ..Opts::default()
        };
        let d = parse(uid, &strict).unwrap().device();
        assert_eq!((d.strict, d.unit), (true, Some(7)));
        assert_eq!(parse("", &strict).unwrap().device().unit, None);
        assert!(err_with("<unit-id>300</unit-id>", &strict).contains("not a valid number"));
        assert!(parse("<unit-id>300</unit-id>", &Opts::default()).is_ok());
        let wrap = Opts {
            compat_wrap: true,
            ..Opts::default()
        };
        assert!(parse("", &wrap).unwrap().device().wrap);
    }

    fn err_with(inner: &str, opts: &Opts) -> String {
        parse(inner, opts).err().expect("an error").0
    }

    fn on(ep: &str, keys: &str) -> Result<Server, ConfigError> {
        let xml = format!(
            "<modbus-server><endpoint>{ep}</endpoint><event-logging>/dev/null</event-logging>{keys}</modbus-server>"
        );
        let doc = roxmltree::Document::parse(&xml).unwrap();
        Server::parse(doc.root_element(), &mut tags(), &Opts::default())
    }

    #[test]
    fn the_line_keys_default_to_stock_and_are_read_from_the_server() {
        let l = on("/dev/ttyS0", "").unwrap().line;
        assert_eq!(l, Line::default());
        assert_eq!((l.serial.baud, l.framing), (9600, Framing::Mbap));
        let l = on(
            "/dev/ttyS0",
            "<baud>19200</baud><parity>even</parity><stop-bits>2</stop-bits><framing>rtu</framing><unit-id>1</unit-id>",
        )
        .unwrap()
        .line;
        assert_eq!(l.framing, Framing::Rtu);
        let want = net::Serial {
            baud: 19200,
            parity: net::Parity::Even,
            stop_bits: 2,
        };
        assert_eq!(l.serial, want);
        let odd = on("/dev/ttyS0", "<parity>odd</parity><parity>none</parity>").unwrap();
        assert_eq!(odd.line.serial.parity, net::Parity::Odd);
        assert_eq!(
            on("/dev/ttyS0", "<parity>none</parity>")
                .unwrap()
                .line
                .serial
                .parity,
            net::Parity::None
        );
        assert_eq!(
            on("/dev/ttyS0", "<framing>mbap</framing>")
                .unwrap()
                .line
                .framing,
            Framing::Mbap
        );
        assert_eq!(
            on("/dev/ttyS0", "<stop-bits>1</stop-bits>")
                .unwrap()
                .line
                .serial
                .stop_bits,
            1
        );
    }

    #[test]
    fn a_bad_line_key_is_refused_naming_the_endpoint() {
        for (keys, said) in [
            ("<baud>fast</baud>", "<baud> `fast` is not a valid number"),
            ("<baud>0</baud>", "<baud> 0 is not between 1 and 4000000"),
            ("<baud>4000001</baud>", "<baud> 4000001 is not between"),
            (
                "<parity>mark</parity>",
                "<parity> `mark` is not none or even or odd",
            ),
            ("<stop-bits>3</stop-bits>", "<stop-bits> `3` is not 1 or 2"),
            (
                "<framing>ascii</framing>",
                "<framing> `ascii` is not mbap or rtu",
            ),
        ] {
            let e = on("/dev/ttyS0", keys).err().expect(keys).0;
            assert!(e.starts_with("endpoint `/dev/ttyS0`: "), "{e}");
            assert!(e.contains(said), "{e}");
        }
        assert!(on("/dev/ttyS0", "<baud>1</baud>").is_ok());
        assert!(on("/dev/ttyS0", "<baud>4000000</baud>").is_ok());
    }

    #[test]
    fn rtu_needs_a_serial_endpoint_and_makes_the_unit_id_the_slave_address() {
        let e = on("tcp://127.0.0.1:1", "<framing>rtu</framing>")
            .err()
            .unwrap()
            .0;
        assert!(
            e.contains("endpoint `tcp://127.0.0.1:1`: <framing> rtu needs a serial endpoint"),
            "{e}"
        );
        assert!(on("tcp://127.0.0.1:1", "<baud>1200</baud>").is_ok());
        let rtu = on("/dev/ttyS0", "<framing>rtu</framing><unit-id>7</unit-id>").unwrap();
        assert_eq!(rtu.device().unit, Some(7));
        for (id, ok) in [
            ("", false),
            ("<unit-id>0</unit-id>", false),
            ("<unit-id>248</unit-id>", false),
            ("<unit-id>247</unit-id>", true),
            ("<unit-id>1</unit-id>", true),
        ] {
            let r = on("/dev/ttyS0", &format!("<framing>rtu</framing>{id}"));
            assert_eq!(r.is_ok(), ok, "{id}");
            if !ok {
                let e = r.err().unwrap().0;
                assert!(
                    e.contains(
                        "endpoint `/dev/ttyS0`: <framing> rtu needs a <unit-id> from 1 to 247"
                    ),
                    "{e}"
                );
            }
        }
        assert!(
            on("/dev/ttyS0", "<framing>rtu</framing><unit-id>x</unit-id>")
                .err()
                .unwrap()
                .0
                .contains("not a valid number")
        );
        let mbap = on("/dev/ttyS0", "<unit-id>7</unit-id>").unwrap();
        assert_eq!(mbap.device().unit, None);
    }
}
