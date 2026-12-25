//! The armed push of a field device config, and its one-level undo (spec 2026-12-24, range config push). The path comes
//! from `push:` of the range directory, never from a request. Every push or undo that reaches [`run`] leaves an audit line, and the
//! line for a write comes before the write. The file is written beside its target and renamed, so `ferrofire watch` never
//! sees half a file.

use super::range::{self, Range};
use super::range_arm::ArmGate;
use crate::fd::config::{Config, Opts};
use crate::watch::hex;
use axum::http::StatusCode;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

/// Host -> (the file the last push wrote, symlinks resolved; the hash it wrote). In memory: gone when Studio stops.
pub type Undos = Mutex<BTreeMap<String, (PathBuf, String)>>;

type Fail = (StatusCode, String);

/// The push path of a host, as the sync route tells it; `why` says why a push cannot work.
#[derive(Debug, Serialize)]
pub struct Target {
    pub path: String,
    pub why: Option<String>,
}

pub fn target(path: &Path) -> Target {
    Target {
        path: path.display().to_string(),
        why: resolve(path).and_then(|real| writable(&real)).err(),
    }
}

/// The file behind `path`: it must exist and be a regular file. Studio never creates a new target.
fn resolve(path: &Path) -> Result<PathBuf, String> {
    let real = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match real.is_file() {
        true => Ok(real),
        false => Err(format!("{}: not a regular file", path.display())),
    }
}

/// A push renames a new file over `real`, so it is the folder that must be writable.
fn writable(real: &Path) -> Result<(), String> {
    let dir = real.parent().unwrap_or(Path::new("/"));
    match crate::sys::writable(dir) {
        true => Ok(()),
        false => Err(format!("{}: the folder is not writable", dir.display())),
    }
}

fn unprocessable(why: String) -> Fail {
    (StatusCode::UNPROCESSABLE_ENTITY, why)
}

fn conflict(why: &str) -> Fail {
    (StatusCode::CONFLICT, why.into())
}

/// A backup, write or rename that failed: the target is unchanged.
fn failed(path: &Path, e: std::io::Error) -> Fail {
    (StatusCode::BAD_GATEWAY, format!("{}: {e}", path.display()))
}

fn read(path: &Path) -> Result<Vec<u8>, Fail> {
    std::fs::read(path).map_err(|e| failed(path, e))
}

/// One push of `host` (`sha` is the hash the person saw) or, with no `sha`, one undo. Returns the hash now in the file.
/// The caller has passed the arm gate.
pub fn run(
    r: &Range,
    gate: &Arc<ArmGate>,
    undos: &Undos,
    host: &str,
    sha: Option<&str>,
) -> Result<String, Fail> {
    let path = r.push.get(host);
    let mut points = vec![path.map_or(String::new(), |p| p.display().to_string())];
    let what = if sha.is_some() { "push" } else { "undo" };
    let out = match gate.claim(&format!("push:{host}")) {
        None => Err(conflict("another push of this host runs")),
        Some(_claim) => match sha {
            Some(sha) => push(r, gate, undos, host, sha, &mut points),
            None => undo(r, gate, undos, host, &mut points),
        },
    };
    let result = match &out {
        Ok(_) => format!("{what} ok"),
        Err((StatusCode::BAD_GATEWAY, e)) => format!("{what} failed: {e}"),
        Err((_, e)) => format!("{what} refused: {e}"),
    };
    let _ = gate.audit("studio", host, &points, &result);
    out
}

/// The line that must be on disk before a byte of the target changes.
fn attempt(gate: &ArmGate, host: &str, points: &[String], what: &str) -> Result<(), Fail> {
    gate.audit("studio", host, points, &format!("{what} attempt"))
        .map_err(|e| unprocessable(format!("nothing written, the audit line failed: {e}")))
}

/// The config file of `host` as it is now, when it is the one the person saw and the device would load it from `path`.
fn source(r: &Range, host: &str, path: &Path, sha: &str) -> Result<String, Fail> {
    let config = (r.nodes.iter().find(|n| n.host == host)).and_then(|n| n.config.as_ref());
    let (Some(dir), Some(config)) = (&r.dir, config) else {
        return Err(unprocessable("the host has no config file".into()));
    };
    let xml = range::read_small(&dir.join(&config.path)).map_err(unprocessable)?;
    if hex(xml.as_bytes()) != sha {
        return Err(conflict("the file changed: look at it again, then push"));
    }
    // the folder the device resolves a relative file from: that of the path as named, symlinks not resolved
    let beside = path.parent().unwrap_or(Path::new("/"));
    let opts = Opts {
        strict: false,
        compat_wrap: false,
        compat_startup: false,
    };
    Config::parse_in(&xml, beside, crate::fd::proto::REGISTRY, &opts)
        .map_err(|e| unprocessable(format!("the device would refuse this file: {e}")))?;
    Ok(xml)
}

fn push(
    r: &Range,
    gate: &ArmGate,
    undos: &Undos,
    host: &str,
    sha: &str,
    points: &mut Vec<String>,
) -> Result<String, Fail> {
    let path = (r.push.get(host))
        .ok_or_else(|| unprocessable("range.yaml names no push path for this host".into()))?;
    let real = resolve(path).map_err(unprocessable)?;
    let xml = source(r, host, path, sha)?;
    let old = hex(&read(&real)?);
    points.extend([format!("old={old}"), format!("new={sha}")]);
    if old == sha {
        return Err(unprocessable(
            "nothing to push: the target already holds this file".into(),
        ));
    }
    attempt(gate, host, points, "push")?;
    replace(&real, xml.as_bytes(), undos, host).map_err(|e| failed(&real, e))?;
    let pushed = (real, sha.to_string());
    undos.lock().unwrap().insert(host.into(), pushed);
    Ok(sha.into())
}

/// `<real>.studio-undo`
fn backup(real: &Path) -> PathBuf {
    let mut name = real.as_os_str().to_os_string();
    name.push(".studio-undo");
    name.into()
}

/// Write `bytes` over `real`, keeping its mode and group: a temporary file beside it, then the old file to the backup, then
/// a rename.
/// The undo entry of the host goes before the backup does, so a failure here never leaves an undo that changes nothing.
fn replace(real: &Path, bytes: &[u8], undos: &Undos, host: &str) -> std::io::Result<()> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let mut name = real.as_os_str().to_os_string();
    name.push(format!(
        ".studio-tmp-{}-{}",
        std::process::id(),
        N.fetch_add(1, SeqCst)
    ));
    let tmp = PathBuf::from(name);
    let done = write_new(&tmp, real, bytes).and_then(|()| {
        undos.lock().unwrap().remove(host);
        let back = backup(real);
        // an old backup may be read only, or a link to some other file
        let _ = std::fs::remove_file(&back);
        write_new(&back, real, &std::fs::read(real)?)?;
        std::fs::rename(&tmp, real)
    });
    done.inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn write_new(tmp: &Path, like: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let like = std::fs::metadata(like)?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmp)?;
    f.write_all(bytes)?;
    // the device may read the file through its group; best effort, since Studio may not be a member of it
    let _ = std::os::unix::fs::fchown(&f, None, Some(like.gid()));
    f.set_permissions(like.permissions())?;
    f.sync_all()
}

fn undo(
    r: &Range,
    gate: &ArmGate,
    undos: &Undos,
    host: &str,
    points: &mut Vec<String>,
) -> Result<String, Fail> {
    let entry = undos.lock().unwrap().get(host).cloned();
    let (real, pushed) = entry.ok_or_else(|| conflict("no push of this Studio run to undo"))?;
    if r.push.get(host).and_then(|p| resolve(p).ok()) != Some(real.clone()) {
        return Err(conflict(
            "range.yaml no longer names the file that was pushed",
        ));
    }
    if hex(&read(&real)?) != pushed {
        return Err(conflict(
            "the file changed after the push: undo would lose that change",
        ));
    }
    let back = backup(&real);
    let old = hex(&read(&back)?);
    points.extend([format!("old={pushed}"), format!("new={old}")]);
    attempt(gate, host, points, "undo")?;
    std::fs::rename(&back, &real).map_err(|e| failed(&real, e))?;
    undos.lock().unwrap().remove(host);
    Ok(old)
}
