//! `ferrofire bundle`: a model (and the case files it names) appended to a ferrofire executable, so one file is a provider.
//!
//! Layout: base bytes, then per file `u32 LE name length, name, u64 LE length, bytes` (the payload), then a trailer of
//! `u64 LE payload length`, the SHA-256 of the payload and the magic `FFBNDL01`. Detection reads the trailer only; a
//! trailer whose length or checksum does not hold is an error, never a run of a partial model.

use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"FFBNDL01";
/// The payload name of the bundled bench result.
const BENCH_FILE: &str = "bench.json";
const TRAILER: u64 = 8 + 32 + 8;

/// The machine an executable is built for.
#[derive(Clone, Copy, Debug, PartialEq, clap::ValueEnum)]
pub enum Arch {
    #[value(name = "x86_64")]
    X86_64,
    #[value(name = "aarch64")]
    Aarch64,
}

impl Arch {
    /// The machine named in a request.
    pub fn parse(s: &str) -> Result<Arch, &'static str> {
        clap::ValueEnum::from_str(s, false).map_err(|_| "arch is x86_64 or aarch64")
    }

    fn machine(self) -> u16 {
        match self {
            Arch::X86_64 => 0x3E,
            Arch::Aarch64 => 0xB7,
        }
    }

    fn of(machine: u16) -> String {
        match machine {
            0x3E => "x86_64".into(),
            0xB7 => "aarch64".into(),
            m => format!("machine 0x{m:X}"),
        }
    }
}

impl std::fmt::Display for Arch {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(Arch::of(self.machine()).as_str())
    }
}

/// The files a bundled executable carries: the model first, then the `power.case` files it names.
#[derive(Debug, PartialEq)]
pub struct Bundle {
    pub files: Vec<(String, Vec<u8>)>,
    /// First 16 hex digits of the payload checksum; names the extraction directory.
    pub id: String,
}

impl Bundle {
    /// The bench result bundled beside the model (`ferrofire bundle --bench`), if there is one.
    pub fn bench(&self) -> Option<crate::bench::Report> {
        let (_, bytes) = self.files.iter().find(|(n, _)| n == BENCH_FILE)?;
        serde_json::from_slice(bytes).ok()
    }

    /// Write the files under a per-bundle temp directory and return the model's path.
    pub fn extract(&self) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("ferrofire-bundle-{}", self.id));
        for (name, bytes) in &self.files {
            safe_name(name)?;
            let p = dir.join(name);
            let parent = p.parent().expect("a file under dir");
            std::fs::create_dir_all(parent)
                .and_then(|()| place(&p, bytes))
                .map_err(|e| format!("{}: {e}", p.display()))?;
        }
        Ok(dir.join(&self.files[0].0))
    }
}

/// Leave `bytes` at `p` without ever exposing a partial file: untouched if already identical, else written beside it and renamed.
fn place(p: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(p).is_ok_and(|have| have == bytes) {
        return Ok(());
    }
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Whether `name` is a relative path of plain components only (no `..`, no `.`, not absolute, not empty).
pub(crate) fn plain_relative(name: &str) -> bool {
    !name.is_empty()
        && (Path::new(name).components()).all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// A relative path that stays under its directory.
fn safe_name(name: &str) -> Result<(), String> {
    if !plain_relative(name) {
        return Err(format!(
            "bundle: `{name}` is not a relative path inside the model's directory"
        ));
    }
    Ok(())
}

/// The files a model names: `power: case:` and `power: feeder:` of a v1 model, the `feeder` block's `file` of a diagram.
fn case_files(yaml: &str) -> Result<Vec<String>, String> {
    // a v1 model does not parse as a diagram
    if let Ok(d) = crate::model::diagram::parse(yaml) {
        return Ok(feeder_files(&d));
    }
    #[derive(serde::Deserialize)]
    struct Power {
        case: Option<String>,
        feeder: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Peek {
        power: Option<Power>,
    }
    let peek: Peek = serde_saphyr::from_str(yaml).map_err(|e| e.to_string())?;
    Ok(peek
        .power
        .into_iter()
        .flat_map(|p| [p.case, p.feeder])
        .flatten()
        .collect())
}

fn feeder_files(d: &crate::model::diagram::Diagram) -> Vec<String> {
    use crate::model::diagram::Param;
    (d.blocks.iter())
        .filter(|b| b.ty == "feeder" && !b.disabled)
        .filter_map(|b| match b.params.get("file") {
            Some(Param::Text(f)) => Some(f.clone()),
            _ => None,
        })
        .collect()
}

fn le_u64(b: &[u8]) -> u64 {
    u64::from_le_bytes(b.try_into().expect("8 bytes"))
}

/// The base's machine type from its ELF header.
fn machine(base: &[u8]) -> Result<u16, String> {
    match base {
        [0x7F, b'E', b'L', b'F', _, 1, ..] if base.len() >= 20 => {
            Ok(u16::from_le_bytes([base[18], base[19]]))
        }
        // a 64-bit Mach-O: what `ferrofire` and `ferrofire studio` on a Mac would take as their own base
        [0xCF, 0xFA, 0xED, 0xFE, ..] => Err("base is a macOS (Mach-O) executable: a bundle needs a Linux (ELF) ferrofire as its base (--base, or for studio --base-x86-64 / --base-aarch64)".into()),
        _ => Err("base is not a little-endian ELF executable".into()),
    }
}

/// The base executable's bytes, checked against `target`, with any bundle it already carries cut off.
fn read_base(base: &Path, target: Arch) -> Result<Vec<u8>, String> {
    let mut bytes = std::fs::read(base).map_err(|e| format!("{}: {e}", base.display()))?;
    let m = machine(&bytes).map_err(|e| format!("{}: {e}", base.display()))?;
    if m != target.machine() {
        return Err(format!(
            "base {} is {}, target is {target}",
            base.display(),
            Arch::of(m)
        ));
    }
    if let Some((len, _)) = trailer(&bytes, bytes.len() as u64)? {
        bytes.truncate(bytes.len() - TRAILER as usize - len as usize); // re-bundling a bundled base
    }
    Ok(bytes)
}

/// The `bench.json` record for the report at `path`, refused if it is not a bench report.
fn bench_record(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice::<crate::bench::Report>(&bytes)
        .map_err(|e| format!("{}: not a bench report: {e}", path.display()))?;
    let mut out = vec![];
    out.extend((BENCH_FILE.len() as u32).to_le_bytes());
    out.extend(BENCH_FILE.as_bytes());
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend(bytes);
    Ok(out)
}

/// The payload for `model` (whose text is `yaml`): itself, then the case and feeder files it names; refused if the
/// model does not load.
fn payload(model: &Path, yaml: &str) -> Result<Vec<u8>, String> {
    let dir = model.parent().unwrap_or(Path::new("."));
    crate::model::Model::load_in(yaml, Some(dir))
        .map_err(|e| format!("{}: {e}", model.display()))?;
    let name = model
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("model path has no file name")?;
    let mut out = vec![];
    for (i, n) in std::iter::once(name.to_string())
        .chain(case_files(yaml)?)
        .enumerate()
    {
        safe_name(&n)?;
        // the model itself is the text that was checked, not a second read of the file
        let content = match i {
            0 => yaml.as_bytes().to_vec(),
            _ => std::fs::read(dir.join(&n)).map_err(|e| format!("{n}: {e}"))?,
        };
        out.extend((n.len() as u32).to_le_bytes());
        out.extend(n.as_bytes());
        out.extend((content.len() as u64).to_le_bytes());
        out.extend(content);
    }
    Ok(out)
}

/// Pack `model` (and its case files) into a copy of `base` for `target`, written to `out` with mode 0755.
pub fn write(base: &Path, model: &Path, target: Arch, out: &Path) -> Result<(), String> {
    write_with(base, model, target, out, None)
}

/// `write`, also carrying the bench report at `bench` as `bench.json`.
pub fn write_with(
    base: &Path,
    model: &Path,
    target: Arch,
    out: &Path,
    bench: Option<&Path>,
) -> Result<(), String> {
    let yaml = std::fs::read_to_string(model).map_err(|e| format!("{}: {e}", model.display()))?;
    write_text(base, model, &yaml, target, out, bench)
}

/// `write_with` for a model whose text is `yaml`: `model` names it and gives the directory of its case files, and
/// the file on disk is not read.
pub fn write_text(
    base: &Path,
    model: &Path,
    yaml: &str,
    target: Arch,
    out: &Path,
    bench: Option<&Path>,
) -> Result<(), String> {
    let mut bytes = read_base(base, target)?;
    let mut payload = payload(model, yaml)?;
    if let Some(b) = bench {
        payload.extend(bench_record(b)?);
    }
    bytes.extend(&payload);
    bytes.extend((payload.len() as u64).to_le_bytes());
    bytes.extend(Sha256::digest(&payload));
    bytes.extend(MAGIC);
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    std::fs::write(out, &bytes).map_err(io)?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o755)).map_err(io)
}

/// The payload length and checksum if the last bytes of a `file_len`-byte file (`tail`, at least the trailer) are the magic.
fn trailer(tail: &[u8], file_len: u64) -> Result<Option<(u64, [u8; 32])>, String> {
    let n = file_len;
    let end = tail.len();
    if n < TRAILER || &tail[end - 8..] != MAGIC {
        return Ok(None);
    }
    let t = &tail[end - TRAILER as usize..];
    let len = le_u64(&t[..8]);
    if len > n - TRAILER {
        return Err(format!(
            "bundle trailer says {len} payload bytes, the file has {}",
            n - TRAILER
        ));
    }
    Ok(Some((len, t[8..40].try_into().expect("32 bytes"))))
}

/// `len` bytes ending `back` bytes before the end of `exe`, and the file's size.
fn read_at(exe: &Path, back: u64, len: u64) -> Result<(Vec<u8>, u64), String> {
    let io = |e: std::io::Error| format!("{}: {e}", exe.display());
    let mut f = std::fs::File::open(exe).map_err(io)?;
    let n = f.metadata().map_err(io)?.len();
    f.seek(SeekFrom::Start(n.saturating_sub(back)))
        .map_err(io)?;
    let mut buf = vec![0; len as usize];
    f.read_exact(&mut buf).map_err(io)?;
    Ok((buf, n))
}

/// The bundle in `exe`, if its last bytes are the trailer; an error if the trailer or the payload is damaged.
pub fn embedded(exe: &Path) -> Result<Option<Bundle>, String> {
    let size = std::fs::metadata(exe)
        .map_err(|e| format!("{}: {e}", exe.display()))?
        .len();
    if size < TRAILER {
        return Ok(None);
    }
    let (tail, _) = read_at(exe, TRAILER, TRAILER)?;
    let Some((len, sum)) = trailer(&tail, size)? else {
        return Ok(None);
    };
    let (payload, _) = read_at(exe, TRAILER + len, len)?;
    if Sha256::digest(&payload)[..] != sum {
        return Err(format!("bundle checksum mismatch in {}", exe.display()));
    }
    Ok(Some(Bundle {
        files: files(&payload)?,
        id: sum[..8].iter().map(|b| format!("{b:02x}")).collect(),
    }))
}

/// Split `len, name, len, bytes` records; a short record is an error.
fn files(mut p: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    fn take<'a>(p: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
        if n > p.len() {
            return Err("bundle payload is truncated".into());
        }
        let (a, b) = p.split_at(n);
        *p = b;
        Ok(a)
    }
    let mut out = vec![];
    while !p.is_empty() {
        let n = u32::from_le_bytes(take(&mut p, 4)?.try_into().expect("4 bytes")) as usize;
        let name = String::from_utf8(take(&mut p, n)?.to_vec()).map_err(|e| e.to_string())?;
        let n = le_u64(take(&mut p, 8)?) as usize;
        out.push((name, take(&mut p, n)?.to_vec()));
    }
    if out.is_empty() {
        return Err("bundle has no model".into());
    }
    Ok(out)
}
