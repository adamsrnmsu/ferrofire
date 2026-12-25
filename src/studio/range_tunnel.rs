//! `ferrofire studio range tunnel`: one `mm cc tunnel` for each TCP endpoint Studio dials, then the `reach` map of
//! `<dir>/range.yaml`. Only this command runs `mm`. Studio itself does not.

use std::collections::BTreeMap;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::process::{Command, ExitStatus};

use super::range::{self, Range, Reach};
use super::range_live::tcp_ip;

/// One endpoint of the range: its `reach` key, the VM that serves it and the address the VM connects to.
#[derive(Debug, PartialEq)]
struct Target {
    key: String,
    vm: String,
    addr: SocketAddr,
}

/// The keys are those of `Range::dial`: `host` for a provider REP and a control port, `host/protocol` for the rest.
fn targets(r: &Range) -> Vec<(String, String, String)> {
    let mut out = vec![];
    for n in &r.nodes {
        let e = &n.endpoints;
        let rep = e.rep.as_ref().filter(|_| n.role == "provider");
        for ep in e.control.iter().chain(rep) {
            out.push((n.host.clone(), n.host.clone(), ep.clone()));
        }
        for (proto, ep) in &e.protocols {
            out.push((format!("{}/{proto}", n.host), n.host.clone(), ep.clone()));
        }
    }
    out
}

/// What `cc tunnel` can carry. It is TCP only, minimega splits its address at `:`, `all` as a VM name is its
/// wildcard, and a number is a VM ID.
fn checked(key: String, vm: String, ep: &str) -> Result<Target, String> {
    if key.ends_with("/bacnet") {
        return Err(format!("{key}: BACnet is UDP, cc tunnel carries TCP only"));
    }
    if vm == "all" {
        return Err(format!("{key}: a VM named `all` is every VM to minimega"));
    }
    if vm.parse::<i64>().is_ok() {
        return Err(format!("{key}: a VM named `{vm}` is a VM ID to minimega"));
    }
    match tcp_ip(ep)? {
        addr if addr.is_ipv4() => Ok(Target { key, vm, addr }),
        _ => Err(format!("{key}: cc tunnel takes no IPv6 address ({ep})")),
    }
}

/// `mm namespace <namespace> <args>`: the exit status, stdout and stderr.
fn mm(namespace: &str, args: &[&str]) -> Result<(ExitStatus, String, String), String> {
    let out = Command::new("mm")
        .args(["namespace", namespace])
        .args(args)
        .output()
        .map_err(|e| format!("cannot run `mm`: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    Ok((out.status, text(&out.stdout), text(&out.stderr)))
}

/// `mm -e` exits 0 when minimega refuses a command, so any text on stderr is a failure too.
fn tunnel(namespace: &str, t: &Target, port: u16) -> Result<Result<(), String>, String> {
    let (port, ip, dst) = (
        port.to_string(),
        t.addr.ip().to_string(),
        t.addr.port().to_string(),
    );
    let args = ["cc", "tunnel", &t.vm, &port, &ip, &dst];
    let (status, _, err) = mm(namespace, &args)?;
    let opened = status.success()
        && (err.is_empty()
            || only_not_found(&err, &t.vm) && listed(namespace, &t.vm, [&port, &ip, &dst])?);
    Ok(match opened {
        true => Ok(()),
        false => Err(format!(
            "mm namespace {namespace} {}: {status} {err}",
            args.join(" ")
        )),
    })
}

/// In a cluster `cc tunnel` runs on every host of the namespace, and each host without the VM says it is not there.
fn only_not_found(err: &str, vm: &str) -> bool {
    let tail = format!("): vm not found: {vm}");
    err.lines()
        .all(|l| l.starts_with("Error (") && l.ends_with(&tail))
}

/// Whether `cc tunnel list` shows this tunnel, so the host of the VM opened it.
fn listed(namespace: &str, vm: &str, tunnel: [&str; 3]) -> Result<bool, String> {
    let (_, out, _) = mm(namespace, &["cc", "tunnel", "list", vm])?;
    Ok(out.lines().any(|l| {
        let cells: Vec<&str> = l.split('|').map(str::trim).collect();
        cells.windows(3).any(|w| w == tunnel)
    }))
}

/// The lines of `text` outside its top level `reach:` block.
fn without_reach(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.lines() {
        // a block ends at the next line that starts a key or a comment
        inside = line.starts_with("reach:")
            || (inside && (line.is_empty() || line.starts_with(char::is_whitespace)));
        if !inside {
            out += line;
            out += "\n";
        }
    }
    out
}

/// `text` with its top level `reach:` block replaced by `reach`; every other line stays.
fn with_reach(text: &str, reach: &BTreeMap<String, String>) -> Result<String, String> {
    let mut out = without_reach(text);
    out += "reach:\n";
    for (k, v) in reach {
        // a JSON string is a YAML string: a host named `true` or `1` stays a string
        out += &format!("  {}: {}\n", quoted(k), quoted(v));
    }
    let same = serde_saphyr::from_str::<Reach>(&out).is_ok_and(|r| r.reach == *reach);
    match same && other_keys(text) == other_keys(&out) {
        true => Ok(out),
        false => Err("cannot edit range.yaml: change its `reach` map by hand".into()),
    }
}

/// Every top level key of `text` but `reach`, or None when it is not a map.
fn other_keys(text: &str) -> Option<BTreeMap<String, serde_json::Value>> {
    let doc = serde_saphyr::from_str::<Option<BTreeMap<String, serde_json::Value>>>(text);
    let mut map = doc.ok()?.unwrap_or_default();
    map.remove("reach");
    Some(map)
}

fn quoted(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

/// The text of `<dir>/range.yaml` and what it holds; both empty when there is no file.
fn read_reach(path: &Path) -> Result<(String, Reach), String> {
    if !path.exists() {
        return Ok(Default::default());
    }
    let text = range::read_small(path)?;
    let reach = serde_saphyr::from_str::<Option<Reach>>(&text)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((text, reach.unwrap_or_default()))
}

/// The new map. An old entry whose address a new tunnel now holds is dropped: Studio would dial the wrong VM with it.
fn merge(reach: &mut BTreeMap<String, String>, opened: BTreeMap<String, String>) {
    reach.retain(|_, at| !opened.values().any(|new| new == at));
    reach.extend(opened);
}

/// Open the tunnels of the range in `dir`. `host_ip` is where the minimega host listens; the ports count up from
/// `base_port`. The `reach` map gets every tunnel that opened and keeps the other entries, see `merge`.
pub fn run(
    dir: &Path,
    namespace: &str,
    host_ip: IpAddr,
    base_port: u16,
    out: &mut dyn Write,
) -> Result<(), String> {
    check_namespace(namespace)?;
    let path = dir.join("range.yaml");
    let (text, mut old) = read_reach(&path)?;
    let r = range::load(dir);
    say_issues(&r, out)?;
    let (opened, failed) = open(namespace, targets(&r), host_ip, base_port, out)?;
    let count = opened.len();
    if count > 0 {
        merge(&mut old.reach, opened);
        std::fs::write(&path, with_reach(&text, &old.reach)?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    verdict(count, failed)
}

fn check_namespace(namespace: &str) -> Result<(), String> {
    if !range::name_ok(namespace) || namespace.starts_with('-') {
        return Err(format!(
            "namespace `{namespace}` must match [A-Za-z0-9._-]+"
        ));
    }
    Ok(())
}

fn say_issues(r: &Range, out: &mut dyn Write) -> Result<(), String> {
    for i in r.issues.iter().filter(|i| i.severity != "info") {
        say(out, &format!("{}: {}", i.severity, i.msg))?;
    }
    Ok(())
}

fn verdict(opened: usize, failed: usize) -> Result<(), String> {
    match (opened, failed) {
        (0, 0) => Err("the range has no endpoint to tunnel".into()),
        (_, 0) => Ok(()),
        _ => Err(format!("{failed} tunnels failed")),
    }
}

fn say(out: &mut dyn Write, line: &str) -> Result<(), String> {
    writeln!(out, "{line}").map_err(|e| e.to_string())
}

/// Run `mm` for each endpoint: the `reach` entries of the tunnels that opened, and how many did not.
fn open(
    namespace: &str,
    targets: Vec<(String, String, String)>,
    host_ip: IpAddr,
    base_port: u16,
    out: &mut dyn Write,
) -> Result<(BTreeMap<String, String>, usize), String> {
    let mut next = Some(base_port);
    let (mut opened, mut failed) = (BTreeMap::new(), 0);
    for (key, vm, ep) in targets {
        let t = match checked(key, vm, &ep) {
            Ok(t) => t,
            Err(why) => {
                say(out, &format!("skipped {why}"))?;
                continue;
            }
        };
        let Some(port) = next else {
            // counted, not returned: the tunnels that are open still go into the map
            say(out, &format!("{}: no port left above --base-port", t.key))?;
            failed += 1;
            continue;
        };
        match one(namespace, &t, SocketAddr::new(host_ip, port), out)? {
            Some(at) => {
                opened.insert(t.key, at);
            }
            None => failed += 1,
        }
        next = port.checked_add(1);
    }
    Ok((opened, failed))
}

/// One tunnel that listens at `at`: its `reach` value, or None when minimega refused it.
fn one(
    namespace: &str,
    t: &Target,
    at: SocketAddr,
    out: &mut dyn Write,
) -> Result<Option<String>, String> {
    match tunnel(namespace, t, at.port())? {
        Ok(()) => {
            say(out, &format!("{} -> {at} ({})", t.key, t.addr))?;
            Ok(Some(at.to_string()))
        }
        Err(why) => {
            say(out, &why)?;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(kv: &[(&str, &str)]) -> BTreeMap<String, String> {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn with_reach_replaces_only_the_reach_block() {
        let old =
            "# ours\nreach:\n  a: 1.1.1.1:1\n\n  b: 1.1.1.1:2\ncontrol:\n  a: tcp://1.1.1.1:3\n";
        let new = with_reach(old, &map(&[("true", "2.2.2.2:4")])).unwrap();
        assert_eq!(
            new,
            "# ours\ncontrol:\n  a: tcp://1.1.1.1:3\nreach:\n  \"true\": \"2.2.2.2:4\"\n"
        );
        // a flow map over lines at column 0 cannot be cut out by lines
        assert!(with_reach("reach: {a: x,\nb: y}\n", &map(&[("a", "z")])).is_err());
    }

    #[test]
    fn merge_drops_an_old_entry_whose_port_a_new_tunnel_holds() {
        let mut reach = map(&[("failed", "h:2"), ("by-hand", "g:2"), ("b", "h:1")]);
        merge(&mut reach, map(&[("a", "h:1"), ("b", "h:2")]));
        assert_eq!(
            reach,
            map(&[("by-hand", "g:2"), ("a", "h:1"), ("b", "h:2")])
        );
    }

    #[test]
    fn checked_refuses_what_cc_tunnel_cannot_carry() {
        let t = |key: &str, vm: &str, ep: &str| checked(key.into(), vm.into(), ep);
        assert!(t("r/modbus", "r", "tcp://10.0.0.1:502").is_ok());
        assert!(t("r/bacnet", "r", "tcp://10.0.0.1:47808").is_err());
        assert!(t("all", "all", "tcp://10.0.0.1:1").is_err());
        assert!(t("1", "1", "tcp://10.0.0.1:1").is_err());
        assert!(t("r", "r", "tcp://[::1]:1").is_err());
        assert!(t("r", "r", "tcp://name:1").is_err());
    }
}
