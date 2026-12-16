//! The OPC UA gateway (docs/opc-gateway-spec.md): `opc_gateway.json` in, field device configuration out. `ferrofire opc` runs that
//! configuration as a field device: a fep client for each RTU and an `<opcua-server>` over their tags.

pub mod client;
pub mod config;
pub mod top;
pub mod translate;

use crate::fd;
use tokio_util::sync::CancellationToken;

#[derive(clap::Args)]
pub struct Cli {
    /// The gateway configuration, in the schema of the Python gateway (docs/opc-gateway-spec.md section 4)
    #[arg(long, default_value = "/etc/sceptre/opc_gateway.json")]
    config: String,
    /// Load the configuration, print the field device XML that it becomes and exit: 0 when it loads, else 1
    #[arg(long)]
    check: bool,
    /// Warnings (unknown keys, a rounded DNP3 poll interval) are errors
    #[arg(long)]
    strict: bool,
    /// Serve the control port (STATUS, LOG and the stock command interface verbs) at this endpoint, as `field-device --control`;
    /// bare: tcp://127.0.0.1:1340. It has no authentication: bind a non-loopback address on a private network only
    #[arg(long, num_args = 0..=1, default_missing_value = fd::control::DEFAULT)]
    control: Option<String>,
    #[command(subcommand)]
    client: Option<Client>,
}

/// An OPC UA client for the nodes of a gateway (anonymous, security None, application name `ferrofire-opc`). It replaces
/// `uals`, `uaread` and `uawrite`. It exits 1 on an error or a Bad status.
#[derive(clap::Subcommand)]
enum Client {
    /// List the nodes of namespace 2 (the gateway's), each with value and status
    Ls {
        #[command(flatten)]
        at: At,
    },
    /// Read nodes: value and status. A name is `ns=2;s=<name>`; any other node id is as written (`ns=3;i=7`)
    Read {
        #[command(flatten)]
        at: At,
        #[arg(required = true)]
        nodes: Vec<String>,
    },
    /// Write a Double to a node; prints the status code
    Write {
        #[command(flatten)]
        at: At,
        node: String,
        #[arg(allow_negative_numbers = true)]
        value: f64,
    },
}

#[derive(clap::Args)]
struct At {
    /// The server
    #[arg(short, long, default_value = "opc.tcp://127.0.0.1:4840")]
    url: String,
}

impl Client {
    fn url(&self) -> &str {
        match self {
            Client::Ls { at } | Client::Read { at, .. } | Client::Write { at, .. } => &at.url,
        }
    }

    /// The output of the command, and whether every status in it is Good.
    async fn run(self, session: &opcua::client::Session) -> Result<(String, bool), String> {
        let (ids, write) = match self {
            Client::Ls { .. } => (client::ls(session).await?, None),
            Client::Read { nodes, .. } => (
                nodes
                    .iter()
                    .map(|n| client::parse_node(n))
                    .collect::<Result<_, _>>()?,
                None,
            ),
            Client::Write { node, value, .. } => (vec![client::parse_node(&node)?], Some(value)),
        };
        if let Some(v) = write {
            let status = client::write(session, &ids[0], v).await?;
            return Ok((status.to_string(), status.is_good()));
        }
        let values = client::read(session, &ids).await?;
        let good = values.iter().all(|v| v.status().is_good());
        let lines: Vec<_> = ids
            .iter()
            .zip(&values)
            .map(|(i, v)| client::line(i, v))
            .collect();
        Ok((lines.join("\n"), good))
    }
}

/// Run a client command; returns the process exit code.
fn ask(c: Client) -> i32 {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let done = rt.map_err(|e| e.to_string()).and_then(|rt| {
        rt.block_on(async {
            let url = c.url().to_string();
            let (session, handle) = client::connect(&url, "ferrofire-opc", client::WAIT).await?;
            let done = c.run(&session).await;
            client::bye(session, handle).await;
            done
        })
    });
    match done {
        Ok((out, good)) => {
            println!("{out}");
            i32::from(!good)
        }
        Err(e) => {
            eprintln!("ferrofire opc: {e}");
            1
        }
    }
}

/// The field device XML of the gateway file `path`, and the field device that it loads as. Warnings go to the log; under
/// `strict` they are an error.
pub fn load(path: &str, strict: bool) -> Result<(String, fd::config::Config), String> {
    let json = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let cfg = config::Config::parse(&json).map_err(|e| format!("{path}: {e}"))?;
    let (xml, more) = translate::translate(&cfg);
    let warnings: Vec<_> = cfg.warnings.iter().chain(&more).collect();
    for w in &warnings {
        tracing::warn!("{path}: {w}");
    }
    if strict && !warnings.is_empty() {
        return Err(format!(
            "{path}: {} warning(s), errors under --strict",
            warnings.len()
        ));
    }
    let opts = fd::config::Opts {
        strict,
        ..Default::default()
    };
    let device = fd::config::Config::parse(&xml, fd::proto::REGISTRY, &opts)
        .map_err(|e| format!("{path}: the field device configuration does not load: {e}"))?;
    Ok((xml, device))
}

/// Entry point of `ferrofire opc`; returns the process exit code.
pub fn main(cli: Cli) -> i32 {
    if let Some(c) = cli.client {
        return ask(c);
    }
    crate::trace::init();
    let (xml, mut device) = match load(&cli.config, cli.strict) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("{e}");
            return 1;
        }
    };
    if cli.check {
        print!("{xml}");
        return 0;
    }
    device.control = cli.control;
    crate::log::start("opc");
    let code = match fd::run(device, CancellationToken::new(), true) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!("{e}");
            1
        }
    };
    crate::log::stop();
    code
}
