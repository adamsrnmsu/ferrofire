//! Starter templates: a manifest (`data/templates/<name>/template.yaml`) plus model files compiled into the binary.
//! `write_to` puts a template's files in a directory under a chosen name; studio and the CLI both go through it.

use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Power,
    Water,
    Industrial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    Diagram,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataMode {
    Bundled,
    Fetch,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub citation: String,
    pub url: String,
    pub licence: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSpec {
    pub from: String,
    #[serde(rename = "as")]
    pub as_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Data {
    pub mode: DataMode,
    pub file: String,
    pub command: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub title: String,
    pub category: Category,
    pub form: Form,
    pub description: String,
    pub source: Source,
    pub try_first: Vec<String>,
    pub files: Vec<FileSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Data>,
}

pub struct Template {
    pub manifest: Manifest,
    /// (`files[].from`, contents)
    files: Vec<(&'static str, &'static str)>,
}

#[derive(Debug)]
pub struct Written {
    pub files: Vec<String>,
    pub notice: Option<String>,
}

/// (name, manifest text, [(`from`, contents)]). A test checks it against the `data/templates/` directory.
type Row = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);
const TABLE: &[Row] = &[
    (
        "ieee9",
        include_str!("../data/templates/ieee9/template.yaml"),
        &[(
            "../../models/ieee9.yaml",
            include_str!("../data/models/ieee9.yaml"),
        )],
    ),
    (
        "banshee-feeder1",
        include_str!("../data/templates/banshee-feeder1/template.yaml"),
        &[(
            "banshee-feeder1.yaml",
            include_str!("../data/templates/banshee-feeder1/banshee-feeder1.yaml"),
        )],
    ),
    (
        "banshee-microgrid",
        include_str!("../data/templates/banshee-microgrid/template.yaml"),
        &[
            (
                "banshee-microgrid.yaml",
                include_str!("../data/templates/banshee-microgrid/banshee-microgrid.yaml"),
            ),
            (
                "banshee-microgrid-rtu.xml",
                include_str!("../data/templates/banshee-microgrid/banshee-microgrid-rtu.xml"),
            ),
            (
                "banshee-microgrid-test.yml",
                include_str!("../data/templates/banshee-microgrid/banshee-microgrid-test.yml"),
            ),
        ],
    ),
    (
        "ieee13",
        include_str!("../data/templates/ieee13/template.yaml"),
        &[(
            "ieee13.yaml",
            include_str!("../data/templates/ieee13/ieee13.yaml"),
        )],
    ),
    (
        "ieee123",
        include_str!("../data/templates/ieee123/template.yaml"),
        &[(
            "ieee123.yaml",
            include_str!("../data/templates/ieee123/ieee123.yaml"),
        )],
    ),
    (
        "ieee8500",
        include_str!("../data/templates/ieee8500/template.yaml"),
        &[(
            "ieee8500.yaml",
            include_str!("../data/templates/ieee8500/ieee8500.yaml"),
        )],
    ),
    (
        "ieee14",
        include_str!("../data/templates/ieee14/template.yaml"),
        &[(
            "ieee14.yaml",
            include_str!("../data/templates/ieee14/ieee14.yaml"),
        )],
    ),
    (
        "kundur-two-area",
        include_str!("../data/templates/kundur-two-area/template.yaml"),
        &[(
            "kundur-two-area.yaml",
            include_str!("../data/templates/kundur-two-area/kundur-two-area.yaml"),
        )],
    ),
    (
        "quadruple-tank",
        include_str!("../data/templates/quadruple-tank/template.yaml"),
        &[(
            "quadruple-tank.yaml",
            include_str!("../data/templates/quadruple-tank/quadruple-tank.yaml"),
        )],
    ),
    (
        "wind-collector",
        include_str!("../data/templates/wind-collector/template.yaml"),
        &[(
            "wind-collector.yaml",
            include_str!("../data/templates/wind-collector/wind-collector.yaml"),
        )],
    ),
    (
        "lock-and-dam",
        include_str!("../data/templates/lock-and-dam/template.yaml"),
        &[(
            "../../models/lock-and-dam.yaml",
            include_str!("../data/models/lock-and-dam.yaml"),
        )],
    ),
    (
        "pump-station",
        include_str!("../data/templates/pump-station/template.yaml"),
        &[(
            "../../models/pump-station.yaml",
            include_str!("../data/models/pump-station.yaml"),
        )],
    ),
    (
        "net1",
        include_str!("../data/templates/net1/template.yaml"),
        &[(
            "net1.yaml",
            include_str!("../data/templates/net1/net1.yaml"),
        )],
    ),
    (
        "water-network",
        include_str!("../data/templates/water-network/template.yaml"),
        &[(
            "water-network.yaml",
            include_str!("../data/templates/water-network/water-network.yaml"),
        )],
    ),
    (
        "waterway",
        include_str!("../data/templates/waterway/template.yaml"),
        &[(
            "../../models/waterway.yaml",
            include_str!("../data/models/waterway.yaml"),
        )],
    ),
];

impl Template {
    /// Parse a manifest; `files` must hold the contents of every `files[].from`.
    pub fn parse(
        manifest: &str,
        files: &[(&'static str, &'static str)],
    ) -> Result<Template, String> {
        let manifest: Manifest = serde_saphyr::from_str(manifest).map_err(|e| e.to_string())?;
        for f in &manifest.files {
            if !files.iter().any(|(from, _)| *from == f.from) {
                return Err(format!("{}: no contents for {}", manifest.name, f.from));
            }
        }
        Ok(Template {
            manifest,
            files: files.to_vec(),
        })
    }
}

/// Every template, power then water then industrial, by name within a category.
pub fn all() -> Vec<Template> {
    let mut v: Vec<Template> = TABLE
        .iter()
        .map(|(name, m, files)| Template::parse(m, files).unwrap_or_else(|e| panic!("{name}: {e}")))
        .collect();
    v.sort_by(|a, b| {
        (a.manifest.category, &a.manifest.name).cmp(&(b.manifest.category, &b.manifest.name))
    });
    v
}

pub fn find(name: &str) -> Option<Template> {
    all().into_iter().find(|t| t.manifest.name == name)
}

/// `^[a-z0-9][a-z0-9_-]{0,63}$`: the rule for template, diagram and model names.
pub(crate) fn name_ok(n: &str) -> bool {
    let b = n.as_bytes();
    (1..=64).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

fn marker(template: &str) -> String {
    format!("# template: {template}\n")
}

/// The files to write for `name`: (file name, text). A `form: model` file starts with `# template: <template>` so a
/// load error can find its template again (`hint_for`).
pub fn instantiate(t: &Template, name: &str) -> Result<Vec<(String, String)>, String> {
    if !name_ok(name) {
        return Err(format!(
            "bad name `{name}` (use [a-z0-9][a-z0-9_-]{{0,63}})"
        ));
    }
    let mut out = vec![];
    for f in &t.manifest.files {
        let text = t
            .files
            .iter()
            .find(|(from, _)| *from == f.from)
            .map(|(_, c)| *c);
        let mut text = text.unwrap_or_default().replace("{name}", name);
        if t.manifest.form == Form::Model && out.is_empty() {
            text.insert_str(0, &marker(&t.manifest.name));
        }
        out.push((f.as_name.replace("{name}", name), text));
    }
    Ok(out)
}

/// For a fetch-mode template whose data file is not in `dir` yet: how to get it.
pub fn missing_data(t: &Template, dir: &Path, name: &str) -> Option<String> {
    let d = t
        .manifest
        .data
        .as_ref()
        .filter(|d| d.mode == DataMode::Fetch)?;
    let file = d.file.replace("{name}", name);
    if dir.join(&file).exists() {
        return None;
    }
    let made = d.file.replace("{name}", &t.manifest.name);
    Some(format!(
        "{file} is missing: run `{}`, then copy target/{}/{made} to {}",
        d.command,
        t.manifest.name,
        dir.join(&file).display()
    ))
}

/// Refuse when `dir` is not a directory or any of `files` is already in it.
fn check_target(dir: &Path, files: &[(String, String)]) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{}: not a directory", dir.display()));
    }
    // symlink_metadata sees dangling symlinks, which exists() does not
    match files
        .iter()
        .find(|(f, _)| dir.join(f).symlink_metadata().is_ok())
    {
        Some((f, _)) => Err(format!("{} already exists", dir.join(f).display())),
        None => Ok(()),
    }
}

/// Write every file to a new temp name (never over an existing one), then rename them all; on failure remove only the temp files this call made.
fn put(dir: &Path, files: &[(String, String)]) -> Result<(), String> {
    let tmp = |f: &str| dir.join(format!(".{f}.tmp"));
    let made = std::cell::RefCell::new(Vec::new());
    let go = || -> Result<(), String> {
        for (f, text) in files {
            use std::io::Write;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(tmp(f))
                .and_then(|mut h| {
                    made.borrow_mut().push(tmp(f));
                    h.write_all(text.as_bytes())
                })
                .map_err(|e| format!("{f}: {e}"))?;
        }
        for (f, _) in files {
            std::fs::rename(tmp(f), dir.join(f)).map_err(|e| format!("{f}: {e}"))?;
        }
        Ok(())
    };
    go().inspect_err(|_| {
        for p in made.borrow().iter() {
            let _ = std::fs::remove_file(p);
        }
    })
}

/// `put` after `check_target`: write `files` into `dir`, none of which may exist yet.
pub(crate) fn put_new(dir: &Path, files: &[(String, String)]) -> Result<(), String> {
    check_target(dir, files)?;
    put(dir, files)
}

/// Write the template into `dir` as `name`. Refuses (and writes nothing) when `dir` is not a directory or any target exists.
pub fn write_to(t: &Template, name: &str, dir: &Path) -> Result<Written, String> {
    let files = instantiate(t, name)?;
    put_new(dir, &files)?;
    Ok(Written {
        files: files.into_iter().map(|(f, _)| f).collect(),
        notice: missing_data(t, dir, name),
    })
}

/// A model file written from a template starts with `# template: <t>`; the missing-data message for `t`, if any.
pub fn hint_for(model_yaml: &str, dir: &Path, name: &str) -> Option<String> {
    let line = model_yaml.lines().next()?;
    let t = find(line.strip_prefix("# template: ")?.trim())?;
    missing_data(&t, dir, name)
}

/// A load error for the model file `path` (whose text is `yaml`), plus the missing-data hint when there is one.
pub fn load_error(e: String, yaml: &str, path: &str) -> String {
    let p = Path::new(path);
    let name = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let dir = p.parent().unwrap_or(Path::new(""));
    match hint_for(yaml, dir, name) {
        Some(h) => format!("{path}: {e}\n{h}"),
        None => format!("{path}: {e}"),
    }
}

#[derive(Args)]
pub struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the starter templates
    List {
        /// The manifests as JSON
        #[arg(long)]
        json: bool,
    },
    /// Write a template's files into a directory
    New {
        /// Template name (see `template list`)
        template: String,
        /// Existing directory to write into
        dir: String,
        /// Name for the new model (default: the template name)
        #[arg(long = "as", value_name = "NAME")]
        name: Option<String>,
    },
}

pub fn run(cli: Cli) -> Result<String, String> {
    match cli.cmd {
        Cmd::List { json: true } => {
            let m: Vec<_> = all().into_iter().map(|t| t.manifest).collect();
            serde_json::to_string_pretty(&m).map_err(|e| e.to_string())
        }
        Cmd::List { json: false } => {
            let all = all();
            let w = all.iter().map(|t| t.manifest.name.len()).max().unwrap_or(0);
            Ok(all
                .iter()
                .map(|t| {
                    let m = &t.manifest;
                    format!(
                        "{:<10} {:<w$} {}",
                        format!("{:?}", m.category).to_lowercase(),
                        m.name,
                        m.title
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Cmd::New {
            template,
            dir,
            name,
        } => {
            let t = find(&template).ok_or(format!(
                "no template `{template}` (see `ferrofire template list`)"
            ))?;
            let w = write_to(&t, name.as_deref().unwrap_or(&template), Path::new(&dir))?;
            let mut out = w
                .files
                .iter()
                .map(|f| format!("wrote {dir}/{f}"))
                .collect::<Vec<_>>();
            out.extend(w.notice);
            Ok(out.join("\n"))
        }
    }
}

pub fn main(cli: Cli) {
    match run(cli) {
        Ok(out) => println!("{out}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}
