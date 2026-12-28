//! Loading the sceptre-generated `config.xml` (SPEC 3.1): one `<field-device>` under `<SCEPTRE>`. Points and tags are
//! typed here once; each `<comms>` child is handed to the module its tag names (`proto::REGISTRY`).

use super::helics::{self, HelicsCfg};
use super::ladder::{Backing, Ladder};
use super::logic::Logic;
use super::proto::{self, Runner, Start};
use super::store::{Layout, Store};
use super::unread;
use crate::hint::show;
use crate::model::{Kind, Value};
use roxmltree::Node;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Command-line switches every module sees.
#[derive(Clone, Copy, Default)]
pub struct Opts {
    /// Refuse stock quirks and soft failures: an unknown tag in a mapping is an error, not a warning.
    pub strict: bool,
    /// Modbus server, SPEC Q4: a value outside its register's range wraps to 16 bits as stock arm64 does, instead of clamping.
    pub compat_wrap: bool,
    /// DNP3 outstation (ferrofire-z9mh.20): sweep a tag the provider has not published yet as ONLINE 0, as stock does, instead of
    /// leaving its points RESTART.
    pub compat_startup: bool,
}

impl Opts {
    /// A problem the stock device logs and carries on past: a `WARN` line, or an error under `--strict`.
    pub fn warn(&self, msg: String) -> Result<(), ConfigError> {
        match self.strict {
            true => Err(ConfigError(msg)),
            false => {
                tracing::warn!("{msg}");
                Ok(())
            }
        }
    }
}

/// Every tag of the device and its kind. Modules look their mappings up here and may add device-local tags.
#[derive(Clone, Default)]
pub struct Tags {
    pub(super) kinds: HashMap<String, Kind>,
    pub(super) internal: Vec<(String, Value)>,
    /// Tags a module feeds that no `<tag>` element of its own names (see `unread`).
    pub(super) fed: Vec<String>,
}

impl Tags {
    pub fn kind(&self, tag: &str) -> Option<Kind> {
        self.kinds.get(tag).copied()
    }

    /// Register a device-local tag (a client module's point). Its name must be new.
    pub fn add_internal(&mut self, name: &str, kind: Kind) -> Result<(), ConfigError> {
        if self.kinds.contains_key(name) {
            return Err(Self::twice(name));
        }
        self.kinds.insert(name.to_string(), kind);
        let zero = match kind {
            Kind::Binary => Value::Binary(false),
            Kind::Analog => Value::Analog(0.0),
        };
        self.internal.push((name.to_string(), zero));
        Ok(())
    }

    fn twice(name: &str) -> ConfigError {
        ConfigError(format!("tag `{}` is defined twice", show(name)))
    }

    /// Register a `<tags>` entry. Stock never checks for a repeat (`FieldDevice.cpp:56-96`): the later one replaces the earlier
    /// (`DataManager.hpp:118-126` overwrites the tag's point). The same kind twice is a warning; another kind is an error.
    fn insert(&mut self, name: &str, kind: Kind, opts: &Opts) -> Result<(), ConfigError> {
        match self.kinds.insert(name.to_string(), kind) {
            Some(k) if k != kind => Err(Self::twice(name)),
            Some(_) => opts.warn(format!(
                "tag `{}` is defined twice; the later definition is used",
                show(name)
            )),
            None => Ok(()),
        }
    }

    /// Check a protocol mapping `tag` of kind `want`: `Ok(false)` (after a warning) for an unknown tag, which the caller skips;
    /// an error for a tag of the wrong kind, such as a coil on an analog tag.
    pub fn mapped(&self, tag: &str, want: Kind, opts: &Opts) -> Result<bool, ConfigError> {
        match self.kind(tag) {
            Some(k) if k == want => Ok(true),
            Some(k) => Err(ConfigError(format!(
                "tag `{}` is {k:?} but its mapping needs {want:?}",
                show(tag)
            ))),
            None => {
                opts.warn(format!("mapping for unknown tag `{}` skipped", show(tag)))?;
                Ok(false)
            }
        }
    }
}

// ---- XML helpers shared by every module ----------------------------------------------------------------------

/// The first child element called `name`.
pub fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

/// Trimmed text of the child `name`.
pub fn text(n: Node, name: &str) -> Option<String> {
    child(n, name).map(|c| c.text().unwrap_or("").trim().to_string())
}

/// Text of the child `name`, which the config must have.
pub fn require(n: Node, name: &str) -> Result<String, ConfigError> {
    text(n, name).ok_or_else(|| ConfigError(format!("<{}> has no <{name}>", n.tag_name().name())))
}

/// Parsed number in the child `name`; `Ok(None)` when the child is absent.
pub fn number<T: std::str::FromStr>(n: Node, name: &str) -> Result<Option<T>, ConfigError> {
    text(n, name)
        .map(|t| {
            t.parse()
                .map_err(|_| ConfigError(format!("<{name}> `{}` is not a valid number", show(&t))))
        })
        .transpose()
}

/// A `true` / `false` key, `default` when absent.
pub fn flag(n: Node, key: &str, default: bool) -> Result<bool, ConfigError> {
    match text(n, key).as_deref() {
        None => Ok(default),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(v) => Err(ConfigError(format!(
            "<{key}> `{}` is not true or false",
            show(v)
        ))),
    }
}

/// A number key that must lie in `range`.
pub fn bounded<T: std::str::FromStr + PartialOrd + std::fmt::Display + Copy>(
    n: Node,
    key: &str,
    default: T,
    range: std::ops::RangeInclusive<T>,
) -> Result<T, ConfigError> {
    let v = number::<T>(n, key)?.unwrap_or(default);
    match range.contains(&v) {
        true => Ok(v),
        false => Err(ConfigError(format!(
            "<{key}> {v} is not between {} and {}",
            range.start(),
            range.end()
        ))),
    }
}

// ---- the device ----------------------------------------------------------------------------------------------

/// One `<input>` element: a DISH subscription to the provider.
pub struct InputSpec {
    pub endpoint: String,
    /// Point names it subscribes to.
    pub points: Vec<String>,
}

impl From<Section> for InputSpec {
    fn from((endpoint, points): Section) -> InputSpec {
        InputSpec {
            endpoint,
            points: points.into_iter().map(|(_, name, _)| name).collect(),
        }
    }
}

/// One `<output>` element: a REQ client to the provider. Its position in `Config::outputs` is its owner index.
pub struct OutputSpec {
    pub endpoint: String,
}

/// The shape of `<ladder>`: the program file, an optional program name and `(variable, tag)` overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct LadderSpec {
    pub file: String,
    pub program: Option<String>,
    pub map: Vec<(String, String)>,
}

fn ladder_spec(fd: Node) -> Result<Option<LadderSpec>, ConfigError> {
    let mut found = fd.children().filter(|c| c.has_tag_name("ladder"));
    let Some(l) = found.next() else {
        return Ok(None);
    };
    if found.next().is_some() {
        return Err(ConfigError("more than one <ladder> in the device".into()));
    }
    let mut map: Vec<(String, String)> = vec![];
    for v in child(l, "map")
        .iter()
        .flat_map(|m| m.children())
        .filter(|c| c.has_tag_name("var"))
    {
        let attr = |a: &str| {
            v.attribute(a)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ConfigError(format!("<ladder> <var> has no `{a}`")))
        };
        let (name, tag) = (attr("name")?, attr("tag")?);
        if map.iter().any(|(n, _)| n == name) {
            return Err(ConfigError(format!("<ladder> maps `{}` twice", show(name))));
        }
        map.push((name.into(), tag.into()));
    }
    Ok(Some(LadderSpec {
        file: require(l, "file")?,
        program: text(l, "program"),
        map,
    }))
}

/// The `<ladder><file>` of the first device in `xml`, for `ferrofire watch`; `None` when there is none or the config does not parse.
pub fn ladder_file(xml: &str) -> Option<String> {
    let xml = normalise(xml);
    let doc = roxmltree::Document::parse(&xml).ok()?;
    let fd = device_of(doc.root_element()).ok()?;
    text(child(fd, "ladder")?, "file")
}

/// What the config.xml of a device says of the provider's tags.
pub struct Aliases {
    pub name: String,
    /// Tag of the device -> provider tag.
    pub points: HashMap<String, String>,
    /// The provider tags of its `<output>` sections: what it can write.
    pub outputs: Vec<String>,
    /// It has a `<logic>` line or a `<ladder>`.
    pub logic: bool,
    /// The endpoints of its `<input>` sections: where it hears the provider.
    pub inputs: Vec<String>,
    /// The elements of its `<comms>`, such as `dnp3-server`.
    pub comms: Vec<String>,
    /// The scan period.
    pub cycle_ms: u64,
    /// Of the text, as `Config::file_sha256`.
    pub sha256: String,
}

/// Read [`Aliases`] with no protocol module and no ladder program loaded, so it works on a host that has only this file.
pub fn aliases(xml: &str) -> Result<Aliases, ConfigError> {
    let text_sha = crate::watch::hex(xml.as_bytes());
    let xml = normalise(xml);
    let doc = parse_xml(&xml)?;
    let fd = device_of(doc.root_element())?;
    let inputs = sections(fd, "input")?;
    let (mut layout, ids) = point_layout(&inputs, &sections(fd, "output")?, None);
    let (mut tags, opts) = (Tags::default(), Opts::default());
    add_tags(fd, &ids, &mut tags, &mut layout, &opts)?;
    let logic = has_logic(fd, &tags, &opts)?;
    let owned = layout.points.into_iter().filter(|p| p.2.is_some());
    let comms = child(fd, "comms").into_iter().flat_map(|c| c.children());
    Ok(Aliases {
        name: require(fd, "name")?,
        points: layout.external.into_iter().collect(),
        outputs: owned.map(|p| p.0).collect(),
        logic,
        inputs: inputs.into_iter().map(|i| i.0).collect(),
        comms: (comms.filter(Node::is_element))
            .map(|n| n.tag_name().name().to_string())
            .collect(),
        cycle_ms: cycle_time(fd)?,
        sha256: text_sha,
    })
}

/// Whether the device has a `<logic>` line or a `<ladder>`.
fn has_logic(fd: Node, tags: &Tags, opts: &Opts) -> Result<bool, ConfigError> {
    let logic = Logic::parse(&text(fd, "logic").unwrap_or_default(), &tags.kinds, opts)?;
    Ok(!logic.targets().is_empty() || child(fd, "ladder").is_some())
}

fn parse_xml(xml: &str) -> Result<roxmltree::Document<'_>, ConfigError> {
    roxmltree::Document::parse(xml)
        .map_err(|e| ConfigError(format!("config is not valid XML: {e}")))
}

pub struct Config {
    pub name: String,
    pub cycle_ms: u64,
    pub store: Store,
    pub logic: Logic,
    pub ladder_spec: Option<LadderSpec>,
    /// The loaded program: `Some` after `parse_in` when the config has a `<ladder>`.
    pub ladder: Option<Ladder>,
    pub inputs: Vec<InputSpec>,
    pub outputs: Vec<OutputSpec>,
    /// `(comms tag, module)`.
    pub modules: Vec<(String, Runner)>,
    /// The `<helics>` map, if the device joins a HELICS federation.
    pub helics: Option<super::helics::HelicsCfg>,
    /// The endpoint of the control port (`--control`); `None`: no control port.
    pub control: Option<String>,
    /// `<control reopen="true"/>`: the control port takes `REOPEN=`.
    pub reopen: bool,
    /// SHA-256 of the config file `fd::load` read; `None` for a config from a string.
    pub file_sha256: Option<String>,
}

/// The generator closes `<modbus-client>` with `</modbus-tcp-client>`; stock's parser lets it pass and roxmltree does not.
pub fn normalise(xml: &str) -> String {
    xml.replace("</modbus-tcp-client>", "</modbus-client>")
}

/// Directories the stock loader tries, in order.
pub const SEARCH: &[&str] = &[".", "..", "/etc/sceptre/", "/usr/share", "/usr/local/share"];

/// An absolute path as is, else `name` under the first of `dirs` that has it.
pub fn find_in(name: &str, dirs: &[&str]) -> Option<PathBuf> {
    let direct = PathBuf::from(name);
    if direct.is_absolute() {
        return direct.exists().then_some(direct);
    }
    dirs.iter()
        .map(|d| PathBuf::from(d).join(name))
        .find(|p| p.exists())
}

/// Points of one `<input>` / `<output>`: `(id, name, kind)`.
type PointDef = (Option<String>, String, Kind);

fn points_of(n: Node) -> Result<Vec<PointDef>, ConfigError> {
    n.children()
        .filter(|c| c.has_tag_name("binary") || c.has_tag_name("analog"))
        .map(|c| {
            let kind = match c.tag_name().name() {
                "binary" => Kind::Binary,
                _ => Kind::Analog,
            };
            Ok((text(c, "id"), require(c, "name")?, kind))
        })
        .collect()
}

/// Every `<tag>` element of the device with its endpoint and points.
fn sections(fd: Node, tag: &str) -> Result<Vec<(String, Vec<PointDef>)>, ConfigError> {
    fd.children()
        .filter(|c| c.has_tag_name(tag))
        .map(|c| Ok((require(c, "endpoint")?, points_of(c)?)))
        .collect()
}

fn kind_named(t: &str) -> Result<Kind, ConfigError> {
    match t {
        "binary" => Ok(Kind::Binary),
        "analog" => Ok(Kind::Analog),
        _ => Err(ConfigError(format!(
            "tag type `{}` is neither binary nor analog",
            show(t)
        ))),
    }
}

/// `<internal-tag>`: `<status>` makes a bool, `<value>` a double; the text, if any, is its initial value.
fn internal_tag(n: Node) -> Option<(String, Value)> {
    let name = text(n, "name")?;
    if let Some(s) = text(n, "status") {
        return Some((name, Value::Binary(s == "true" || s == "1")));
    }
    let x = text(n, "value")?;
    Some((name, Value::Analog(x.parse().unwrap_or(0.0))))
}

/// The `<field-device>` element: the root itself, or its child.
fn device_of<'a, 'i>(root: Node<'a, 'i>) -> Result<Node<'a, 'i>, ConfigError> {
    let fd = match root.has_tag_name("field-device") {
        true => Some(root),
        false => child(root, "field-device"),
    };
    fd.ok_or_else(|| ConfigError("no <field-device> in the config".into()))
}

pub(super) type Section = (String, Vec<PointDef>);

/// Points of every section (outputs first, so an output's kind and owner win for a name both list) and the `id -> (name, kind)` map.
fn point_layout(
    inputs: &[Section],
    outputs: &[Section],
    helics: Option<&HelicsCfg>,
) -> (Layout, HashMap<String, (String, Kind)>) {
    let owned = outputs.iter().enumerate().map(|(i, o)| (Some(i), o));
    let all = owned.chain(inputs.iter().map(|i| (None, i)));
    let (mut layout, mut ids) = (Layout::default(), HashMap::new());
    for (owner, (_, pts)) in all {
        for (id, name, kind) in pts {
            layout.points.push((name.clone(), *kind, owner));
            if let Some(id) = id {
                ids.entry(id.clone()).or_insert((name.clone(), *kind));
            }
        }
    }
    // command points share one owner after the outputs; subscribed points are unowned, like inputs
    let h = helics.into_iter();
    let cmds = h.clone().flat_map(|h| &h.commands).flat_map(|c| &c.points);
    let subs = h.flat_map(|h| &h.subs);
    for (owner, p) in cmds
        .map(|p| (Some(outputs.len()), p))
        .chain(subs.map(|p| (None, p)))
    {
        layout.points.push((p.name.clone(), p.kind, owner));
        if let Some(id) = &p.id {
            ids.entry(id.clone()).or_insert((p.name.clone(), p.kind));
        }
    }
    (layout, ids)
}

/// Say which writable tags nothing uses, and hand the store the list for its first-write lines. A `<ladder>` whose program
/// was not loaded (`parse` without a directory) says nothing: what it uses is not known.
fn unread_tags(
    fd: Node,
    layout: &Layout,
    (logic, spec, ladder): (&Logic, &Option<LadderSpec>, &Option<Ladder>),
    fed: &[String],
    outputs: bool,
) -> unread::Unread {
    if spec.is_some() && ladder.is_none() {
        return Default::default();
    }
    let mut used = logic.tags();
    used.extend(fed.iter().map(String::as_str));
    used.extend(
        ladder
            .iter()
            .flat_map(|l| &l.bridge)
            .map(|b| b.tag.as_str()),
    );
    let unread = unread::find(fd, layout, &used, outputs);
    for w in unread::warnings(fd, &unread) {
        tracing::warn!("{w}");
    }
    unread
}

/// The device's `<logic>`, its cycle time in ms, and its `<ladder>` shape and program (see `load_ladder`).
type Programs = (Logic, u64, (Option<LadderSpec>, Option<Ladder>));

/// Parse the [`Programs`] of `fd`.
fn programs(
    fd: Node,
    base: Option<&Path>,
    tags: &Tags,
    at: (&[Section], &[Section], &Layout),
    opts: &Opts,
) -> Result<Programs, ConfigError> {
    let logic = Logic::parse(&text(fd, "logic").unwrap_or_default(), &tags.kinds, opts)?;
    let cycle_ms = cycle_time(fd)?;
    let ladder = load_ladder(fd, base, tags, at, &logic, cycle_ms)?;
    Ok((logic, cycle_ms, ladder))
}

/// The `<ladder>` shape and, given a `base` directory, the program it names loaded against `tags`.
fn load_ladder(
    fd: Node,
    base: Option<&Path>,
    tags: &Tags,
    (inputs, outputs, layout): (&[Section], &[Section], &Layout),
    logic: &Logic,
    cycle_ms: u64,
) -> Result<(Option<LadderSpec>, Option<Ladder>), ConfigError> {
    let spec = ladder_spec(fd)?;
    let backing = backing(inputs, outputs, layout);
    let load = |(spec, base): (&LadderSpec, &Path)| {
        Ladder::load(spec, base, tags, &backing, &logic.targets(), cycle_ms)
    };
    let ladder = spec.as_ref().zip(base).map(load).transpose()?;
    Ok((spec, ladder))
}

/// An attribute of `<control>` that allows a verb: off unless the config says `true`.
fn allowed(fd: Node, verb: &str) -> Result<bool, ConfigError> {
    match child(fd, "control").and_then(|c| c.attribute(verb)) {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(v) => Err(ConfigError(format!(
            "<control {verb}> `{}` is not true or false",
            show(v)
        ))),
    }
}

/// Apply what `<control>` allows: the store remembers for `REWIND=`; the answer is for `REOPEN=`.
fn verbs(fd: Node, store: &Store) -> Result<bool, ConfigError> {
    if allowed(fd, "rewind")? {
        store.allow_rewind();
    }
    allowed(fd, "reopen")
}

/// `<cycle-time>` in ms: 1000 when absent or 0.
fn cycle_time(fd: Node) -> Result<u64, ConfigError> {
    Ok(number(fd, "cycle-time")?.filter(|c| *c > 0).unwrap_or(1000))
}

/// The tags only an `<input>` point backs.
fn backing(inputs: &[Section], outputs: &[Section], layout: &Layout) -> Backing {
    let lists =
        |s: &[Section], p: &str| s.iter().any(|(_, pts)| pts.iter().any(|(_, n, _)| n == p));
    let input_only = (layout.external.iter())
        .filter(|(_, p)| lists(inputs, p) && !lists(outputs, p))
        .map(|(t, _)| t.clone())
        .collect();
    Backing { input_only }
}

/// Start every `<comms>` child that has a module.
fn start_comms(
    fd: Node,
    tags: &mut Tags,
    opts: &Opts,
    registry: &[(&str, Start)],
) -> Result<Vec<(String, Runner)>, ConfigError> {
    let mut modules = vec![];
    for node in child(fd, "comms")
        .into_iter()
        .flat_map(|c| c.children().filter(Node::is_element))
    {
        let tag = node.tag_name().name();
        if let Some(run) = proto::start_module(tag, node, tags, opts, registry)? {
            modules.push((tag.to_string(), run));
        }
    }
    Ok(modules)
}

impl Config {
    pub fn parse(
        xml: &str,
        registry: &[(&str, Start)],
        opts: &Opts,
    ) -> Result<Config, ConfigError> {
        Config::parse_at(xml, Path::new("."), registry, opts, None)
    }

    /// `parse` for a config read from `xml_dir`, which a `<helics><config>` path and the `<ladder>` program's files are
    /// relative to; also loads the `<ladder>` program.
    pub fn parse_in(
        xml: &str,
        xml_dir: &Path,
        registry: &[(&str, Start)],
        opts: &Opts,
    ) -> Result<Config, ConfigError> {
        Config::parse_at(xml, xml_dir, registry, opts, Some(xml_dir))
    }

    fn parse_at(
        xml: &str,
        xml_dir: &Path,
        registry: &[(&str, Start)],
        opts: &Opts,
        base: Option<&Path>,
    ) -> Result<Config, ConfigError> {
        let xml = normalise(xml);
        let doc = parse_xml(&xml)?;
        Config::from_device(
            device_of(doc.root_element())?,
            xml_dir,
            registry,
            opts,
            base,
        )
    }

    fn from_device(
        fd: Node,
        xml_dir: &Path,
        registry: &[(&str, Start)],
        opts: &Opts,
        base: Option<&Path>,
    ) -> Result<Config, ConfigError> {
        let (inputs, outputs) = (sections(fd, "input")?, sections(fd, "output")?);
        let helics = helics_of(fd, xml_dir, &inputs, &outputs)?;
        let (mut layout, ids) = point_layout(&inputs, &outputs, helics.as_ref());
        let mut tags = Tags::default();
        add_tags(fd, &ids, &mut tags, &mut layout, opts)?;
        let modules = start_comms(fd, &mut tags, opts, registry)?;
        layout.internal.extend(tags.internal.iter().cloned());
        let at = (&inputs[..], &outputs[..], &layout);
        let (logic, cycle_ms, (ladder_spec, ladder)) = programs(fd, base, &tags, at, opts)?;
        let uses = (&logic, &ladder_spec, &ladder);
        let unread = unread_tags(fd, &layout, uses, &tags.fed, !outputs.is_empty());
        let store = Store::new(layout);
        store.watch_unread(unread);
        let reopen = verbs(fd, &store)?;
        Ok(Config {
            name: require(fd, "name")?,
            cycle_ms,
            store,
            logic,
            ladder_spec,
            ladder,
            inputs: inputs
                .into_iter()
                .map(|(endpoint, p)| InputSpec {
                    endpoint,
                    points: p.into_iter().map(|(_, n, _)| n).collect(),
                })
                .collect(),
            outputs: outputs
                .into_iter()
                .map(|(endpoint, _)| OutputSpec { endpoint })
                .collect(),
            modules,
            helics,
            control: None,
            reopen,
            file_sha256: None,
        })
    }
}

#[cfg(feature = "helics")]
fn helics_of(
    fd: Node,
    xml_dir: &Path,
    inputs: &[Section],
    outputs: &[Section],
) -> Result<Option<HelicsCfg>, ConfigError> {
    helics::section(fd)
        .map(|n| helics::parse(n, xml_dir, inputs, outputs))
        .transpose()
}

#[cfg(not(feature = "helics"))]
fn helics_of(
    fd: Node,
    _: &Path,
    _: &[Section],
    _: &[Section],
) -> Result<Option<HelicsCfg>, ConfigError> {
    helics::section(fd).map_or(Ok(None), |_| {
        Err(ConfigError(
            "<helics>: built without the helics feature".into(),
        ))
    })
}

/// `<tags>`: aliases onto points (an alias to an unknown id is logged and dropped) and device-local tags.
fn add_tags(
    fd: Node,
    ids: &HashMap<String, (String, Kind)>,
    tags: &mut Tags,
    layout: &mut Layout,
    opts: &Opts,
) -> Result<(), ConfigError> {
    let Some(section) = child(fd, "tags") else {
        return Ok(());
    };
    for n in section.children().filter(Node::is_element) {
        match n.tag_name().name() {
            "external-tag" => external_tag(n, ids, tags, layout, opts)?,
            "internal-tag" => local_tag(n, tags, layout, opts)?,
            other => opts.warn(format!(
                "unknown element <{}> in <tags> ignored",
                show(other)
            ))?,
        }
    }
    Ok(())
}

fn external_tag(
    n: Node,
    ids: &HashMap<String, (String, Kind)>,
    tags: &mut Tags,
    layout: &mut Layout,
    opts: &Opts,
) -> Result<(), ConfigError> {
    let (name, io) = (require(n, "name")?, require(n, "io")?);
    let want = kind_named(&require(n, "type")?)?;
    let Some((point, kind)) = ids.get(&io) else {
        return opts.warn(format!(
            "Cannot map an alias: tag `{}` names unknown io `{}`",
            show(&name),
            show(&io)
        ));
    };
    if *kind != want {
        return Err(ConfigError(format!(
            "tag `{}` is {want:?} but point `{}` is {kind:?}",
            show(&name),
            show(point)
        )));
    }
    drop_shadowed_internal(&name, want, tags, layout, opts)?;
    tags.insert(&name, want, opts)?;
    layout.external.retain(|(n, _)| *n != name);
    layout.external.push((name, point.clone()));
    Ok(())
}

/// An internal tag of the same name and kind as an external one is dropped (stock prefers the external, `DataManager.hpp:128-140`).
fn drop_shadowed_internal(
    name: &str,
    kind: Kind,
    tags: &mut Tags,
    layout: &mut Layout,
    opts: &Opts,
) -> Result<(), ConfigError> {
    let Some(i) = layout.internal.iter().position(|(n, _)| n == name) else {
        return Ok(());
    };
    if tags.kind(name) == Some(kind) {
        opts.warn(format!(
            "tag `{}` is both external and internal; the external one is used",
            show(name)
        ))?;
        layout.internal.remove(i);
        tags.kinds.remove(name);
    }
    Ok(())
}

fn local_tag(
    n: Node,
    tags: &mut Tags,
    layout: &mut Layout,
    opts: &Opts,
) -> Result<(), ConfigError> {
    let Some((name, v)) = internal_tag(n) else {
        return opts.warn("internal-tag without <name> and <status>/<value> ignored".into());
    };
    let kind = match v {
        Value::Binary(_) => Kind::Binary,
        Value::Analog(_) => Kind::Analog,
    };
    if layout.external.iter().any(|(n, _)| *n == name) && tags.kind(&name) == Some(kind) {
        return opts.warn(format!(
            "tag `{}` is both external and internal; the external one is used",
            show(&name)
        ));
    }
    tags.insert(&name, kind, opts)?;
    layout.internal.retain(|(n, _)| *n != name);
    layout.internal.push((name, v));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fd::proto::fake;
    use crate::fd::proto::testkit::err_of as err;

    const RTU1: &str = include_str!("../../tests/conformance/rtu-1.xml");

    fn parse(xml: &str) -> Result<Config, ConfigError> {
        Config::parse(xml, fake::REGISTRY, &Opts::default())
    }

    fn strict(xml: &str) -> Result<Config, ConfigError> {
        Config::parse(
            xml,
            fake::REGISTRY,
            &Opts {
                strict: true,
                ..Opts::default()
            },
        )
    }

    /// A device around `body`.
    fn device(body: &str) -> String {
        format!("<SCEPTRE><field-device><name>d</name>{body}</field-device></SCEPTRE>")
    }

    /// The stock fd-client samples load unchanged, under `--strict` too (ww-7mw.1).
    #[cfg(feature = "proto-modbus")]
    #[test]
    fn the_stock_modbus_client_sample_loads() {
        let xml = include_str!("../../tests/conformance/modbus-client.xml");
        let c = Config::parse(
            xml,
            crate::fd::proto::REGISTRY,
            &Opts {
                strict: true,
                ..Opts::default()
            },
        )
        .unwrap();
        assert_eq!(c.modules.len(), 1);
        assert_eq!(c.store.get("load-power"), Some(Value::Analog(0.0)));
        assert_eq!(c.store.get("gen-status"), Some(Value::Binary(false)));
    }

    #[cfg(all(feature = "proto-modbus", feature = "proto-dnp3"))]
    #[test]
    fn the_stock_dnp3_client_sample_and_a_generated_fd_client_config_load() {
        let strict = Opts {
            strict: true,
            ..Opts::default()
        };
        let xml = include_str!("../../tests/conformance/dnp3-client.xml");
        let c = Config::parse(xml, crate::fd::proto::REGISTRY, &strict).unwrap();
        assert_eq!(c.modules.len(), 1);
        assert_eq!(c.store.get("brkr"), Some(Value::Binary(false)));
        assert_eq!(c.store.get("load-mw-setpoint"), Some(Value::Analog(0.0)));
        // fd_client.mako output: a DNP3 and a Modbus client, the latter closed as </modbus-tcp-client>
        let xml = include_str!("../../tests/conformance/fd-client-generated.xml");
        let c = Config::parse(xml, crate::fd::proto::REGISTRY, &strict).unwrap();
        let names: Vec<_> = c.modules.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["dnp3-client", "modbus-client"]);
        assert_eq!(c.store.get("var_rtu-1_O0"), Some(Value::Binary(false)));
        assert_eq!(c.store.get("var_rtu-2_I0"), Some(Value::Analog(0.0)));
    }

    #[test]
    fn stock_sample_loads() {
        let (head, rest) = RTU1.split_once("<comms>").unwrap();
        let tail = rest.split_once("</comms>").unwrap().1;
        let cfg = parse(&format!(
            "{head}<comms><fake-server><tag>lock_h</tag></fake-server></comms>{tail}"
        ))
        .unwrap();
        assert_eq!((cfg.name.as_str(), cfg.cycle_ms), ("rtu-1", 200));
        assert_eq!(cfg.inputs[0].endpoint, "udp://*;239.0.0.1:40000");
        assert_eq!(cfg.inputs[0].points, ["lock.height", "lowergate.open"]);
        assert_eq!(cfg.outputs[0].endpoint, "tcp://127.0.0.1:5555");
        assert_eq!(cfg.modules.len(), 1);
        assert_eq!(cfg.modules[0].0, "fake-server");
        let s = &cfg.store;
        assert_eq!(s.get_f64("lock_h"), Some(0.0));
        assert!(s.publish("lock.height", 5.0, 1));
        assert_eq!(s.get_f64("lock_h"), Some(5.0));
        assert_eq!(s.get_f64("uvalve"), Some(0.0));
        assert_eq!(s.get("lgate"), Some(Value::Analog(0.0)));
    }

    #[cfg(feature = "external")]
    #[test]
    fn stock_104_element_starts_the_module() {
        crate::fd::proto::external::manifest::tests::global();
        let comms = |tag: &str| device(&format!("<comms><{tag}><port>2404</port></{tag}></comms>"));
        let cfg = parse(&comms("iec60870-5-104-server")).unwrap();
        assert_eq!(cfg.modules.len(), 1);
        assert_eq!(cfg.modules[0].0, "iec60870-5-104-server");
        // no manifest serves this one
        let e = err(parse(&comms("bacnet-server")));
        assert!(
            e.contains(
                "<bacnet-server> is served only by an installed module (see docs/modules.md)"
            ),
            "{e}"
        );
    }

    #[test]
    fn real_stock_modbus_sample_needs_the_feature() {
        let e = err(parse(RTU1));
        assert!(
            e.contains("<modbus-server> needs the `proto-modbus` feature"),
            "{e}"
        );
    }

    #[test]
    fn defaults_and_shapes() {
        let c = parse(&device("")).unwrap();
        assert_eq!(c.cycle_ms, 1000);
        assert!(c.inputs.is_empty() && c.outputs.is_empty() && c.modules.is_empty());
        assert_eq!(
            parse(&device("<cycle-time>0</cycle-time>"))
                .unwrap()
                .cycle_ms,
            1000
        );
        assert_eq!(
            parse(&device("<cycle-time> 50 </cycle-time>"))
                .unwrap()
                .cycle_ms,
            50
        );
        assert!(err(parse(&device("<cycle-time>fast</cycle-time>")))
            .contains("<cycle-time> `fast` is not a valid number"));
        let c = parse("<field-device><name>root</name></field-device>").unwrap();
        assert_eq!(c.name, "root");
    }

    #[test]
    fn rewind_is_off_unless_the_control_element_says_true() {
        let on = |body: &str| parse(&device(body)).map(|c| c.store.rewind_span().is_some());
        for off in [
            "",
            "<control/>",
            "<control reopen=\"true\" rewind=\"false\"/>",
        ] {
            assert!(!on(off).unwrap(), "{off}");
        }
        assert!(on("<control rewind=\"true\"/>").unwrap());
        assert!(err(on("<control rewind=\"1\"/>"))
            .contains("<control rewind> `1` is not true or false"));
    }

    #[test]
    fn reopen_is_off_unless_the_control_element_says_true() {
        let reopen = |body: &str| parse(&device(body)).map(|c| c.reopen);
        for off in ["", "<control/>", "<control reopen=\"false\"/>"] {
            assert!(!reopen(off).unwrap(), "{off}");
        }
        assert!(reopen("<control reopen=\"true\"/>").unwrap());
        assert!(err(reopen("<control reopen=\"yes\"/>"))
            .contains("<control reopen> `yes` is not true or false"));
    }

    #[test]
    fn structural_errors() {
        assert!(err(parse("<a><b></a>")).contains("not valid XML"));
        assert!(err(parse("<SCEPTRE/>")).contains("no <field-device>"));
        assert!(err(parse("<SCEPTRE><field-device/></SCEPTRE>"))
            .contains("<field-device> has no <name>"));
        assert!(err(parse(&device(
            "<input><analog><name>a</name></analog></input>"
        )))
        .contains("<input> has no <endpoint>"));
        assert!(err(parse(&device(
            "<input><endpoint>e</endpoint><analog><id>I</id></analog></input>"
        )))
        .contains("<analog> has no <name>"));
    }

    const IO: &str = "<input><endpoint>udp://a</endpoint><analog><id>I0</id><name>p.a</name></analog><binary><id>I1</id><name>p.b</name></binary><analog><name>noid</name></analog></input>\
        <output><endpoint>tcp://x</endpoint><analog><id>O0</id><name>p.o</name></analog></output>\
        <output><endpoint>tcp://y</endpoint><binary><id>O1</id><name>p.q</name></binary></output>";

    #[test]
    fn tags_alias_points_with_their_kinds() {
        let tags =
            "<tags><external-tag><name>ta</name><io>I0</io><type>analog</type></external-tag>\
            <external-tag><name>tb</name><io>I1</io><type>binary</type></external-tag>\
            <external-tag><name>to</name><io>O0</io><type>analog</type></external-tag>\
            <external-tag><name>tq</name><io>O1</io><type>binary</type></external-tag>\
            <internal-tag><name>n</name><value>2.5</value></internal-tag>\
            <internal-tag><name>s</name><status>true</status></internal-tag>\
            <internal-tag><name>z</name><status>false</status></internal-tag>\
            <internal-tag><name>v</name><value>junk</value></internal-tag></tags>";
        let c = parse(&device(&format!("{IO}{tags}"))).unwrap();
        assert_eq!(c.outputs.len(), 2);
        let s = &c.store;
        let all: Vec<_> = s.snapshot().into_iter().map(|(t, _)| t).collect();
        assert_eq!(all, ["ta", "tb", "to", "tq", "n", "s", "z", "v"]);
        assert_eq!(s.get_bool("tb"), Some(false));
        assert_eq!(
            (
                s.get_f64("n"),
                s.get_bool("s"),
                s.get_bool("z"),
                s.get_f64("v")
            ),
            (Some(2.5), Some(true), Some(false), Some(0.0))
        );
        s.write("to", Value::Analog(1.0)).unwrap();
        s.write("tq", Value::Binary(true)).unwrap();
        s.write("ta", Value::Analog(1.0)).unwrap();
        assert_eq!(s.pending(0).len(), 2); // ta (unowned) + to
        assert_eq!(s.pending(1).len(), 2); // ta + tq
        assert_eq!(c.inputs[0].points, ["p.a", "p.b", "noid"]);
    }

    #[test]
    fn a_point_in_both_an_input_and_an_output_is_shared_and_owned_by_the_output() {
        let io = "<input><endpoint>udp://a</endpoint><analog><id>I0</id><name>p</name></analog></input>\
            <output><endpoint>tcp://x</endpoint><analog><id>O0</id><name>p</name></analog></output>";
        let tags =
            "<tags><external-tag><name>ti</name><io>I0</io><type>analog</type></external-tag>\
            <external-tag><name>to</name><io>O0</io><type>analog</type></external-tag></tags>";
        let c = parse(&device(&format!("{io}{tags}"))).unwrap();
        c.store.publish("p", 3.0, 1);
        assert_eq!(c.store.get_f64("to"), Some(3.0));
        c.store.write("ti", Value::Analog(1.0)).unwrap();
        assert_eq!(c.store.pending(0).len(), 1);
        assert_eq!(c.store.pending(1).len(), 0);
    }

    #[test]
    fn tag_errors() {
        let ext = |name: &str, io: &str, ty: &str| {
            format!("{IO}<tags><external-tag><name>{name}</name><io>{io}</io><type>{ty}</type></external-tag></tags>")
        };
        assert!(err(parse(&device(&ext("t", "I0", "binary"))))
            .contains("tag `t` is Binary but point `p.a` is Analog"));
        assert!(
            err(parse(&device(&ext("t", "I0", "string")))).contains("neither binary nor analog")
        );
        let dup = format!(
            "{}<internal-tag><name>t</name><value>1</value></internal-tag>",
            ext("t", "I0", "analog")
        )
        .replace("</tags>", "");
        let dup = format!("{dup}</tags>");
        // an external and an internal tag of one name: the external one wins (DataManager.hpp:128-140), with a warning
        let c = parse(&device(&dup)).unwrap();
        c.store.publish("p.a", 3.0, 1);
        assert_eq!(c.store.get_f64("t"), Some(3.0));
        assert!(err(strict(&device(&dup))).contains("both external and internal"));
        let rev = format!(
            "{IO}<tags><internal-tag><name>t</name><value>1</value></internal-tag>{}</tags>",
            "<external-tag><name>t</name><io>I0</io><type>analog</type></external-tag>"
        );
        let c = parse(&device(&rev)).unwrap();
        c.store.publish("p.a", 3.0, 1);
        assert_eq!(c.store.get_f64("t"), Some(3.0));
        assert!(err(strict(&device(&rev))).contains("both external and internal"));
        let mixed = format!(
            "{IO}<tags><internal-tag><name>t</name><status>1</status></internal-tag>{}</tags>",
            "<external-tag><name>t</name><io>I0</io><type>analog</type></external-tag>"
        );
        assert!(err(parse(&device(&mixed))).contains("tag `t` is defined twice"));
        assert!(err(parse(&device(
            "<tags><external-tag><name>t</name><type>analog</type></external-tag></tags>"
        )))
        .contains("<external-tag> has no <io>"));
    }

    /// Tag `t` defined as `first` on an input and again as `second` on an output.
    fn twice(first: &str, second: &str) -> String {
        let io = |k: &str| {
            if k == "analog" {
                ("I0", "O0")
            } else {
                ("I1", "O1")
            }
        };
        let tag = |k: &str, id: &str| {
            format!("<external-tag><name>t</name><io>{id}</io><type>{k}</type></external-tag>")
        };
        format!(
            "{IO}<tags>{}{}</tags>",
            tag(first, io(first).0),
            tag(second, io(second).1)
        )
    }

    /// Stock never rejects a repeated tag: `FieldDevice.cpp:56-96` adds every `<external-tag>` and `<internal-tag>` with no
    /// lookup, and `DataManager.hpp:118-126` (`mTagToPoint[tag] = point`) lets the later one replace the earlier. So the later
    /// definition wins and the store holds the tag once.
    #[test]
    fn a_tag_defined_twice_with_the_same_kind_loads_with_a_warning() {
        let c = parse(&device(&twice("analog", "analog"))).unwrap();
        assert_eq!(c.store.get("t"), Some(Value::Analog(0.0)));
        c.store.publish("p.a", 5.0, 1);
        assert_eq!(
            c.store.get_f64("t"),
            Some(0.0),
            "the first definition is replaced"
        );
        c.store.publish("p.o", 7.0, 2);
        assert_eq!(c.store.get_f64("t"), Some(7.0), "the later definition wins");
    }

    #[test]
    fn an_internal_tag_defined_twice_loads_with_a_warning_and_the_later_wins() {
        let xml = device(
            "<tags><internal-tag><name>t</name><value>1</value></internal-tag><internal-tag><name>t</name><value>2</value></internal-tag></tags>",
        );
        assert_eq!(parse(&xml).unwrap().store.get_f64("t"), Some(2.0));
        assert!(err(strict(&xml)).contains("defined twice"));
    }

    #[test]
    fn a_tag_defined_twice_is_an_error_under_strict() {
        let e = err(strict(&device(&twice("analog", "analog"))));
        assert!(e.contains("tag `t` is defined twice"), "{e}");
    }

    #[test]
    fn a_tag_defined_twice_with_different_kinds_is_an_error() {
        let e = err(parse(&device(&twice("analog", "binary"))));
        assert!(e.contains("tag `t` is defined twice"), "{e}");
    }

    /// `qa/conformance/stock/bacnet-server.xml` repeats `generator-1_bus-1.active` and `bus-1.gen_mw`. BACnet itself is served by an
    /// installed module, so the `<comms>` section is swapped for the fake module; the `<tags>` are what this checks.
    #[test]
    fn stock_bacnet_sample_loads() {
        let xml = include_str!("../../qa/conformance/stock/bacnet-server.xml");
        let (head, rest) = xml.split_once("<comms>").unwrap();
        let tail = rest.split_once("</comms>").unwrap().1;
        let c = parse(&format!(
            "{head}<comms><fake-server><tag>x</tag></fake-server></comms>{tail}"
        ))
        .unwrap();
        assert!(c.store.get("generator-1_bus-1.active").is_some());
        // `bus-1.gen_mw` is I0 then O2, both the point of that name: the tag reads it
        c.store.publish("bus-1.gen_mw", 9.0, 1);
        assert_eq!(c.store.get_f64("bus-1.gen_mw"), Some(9.0));
    }

    #[test]
    fn unknown_alias_and_odd_tags_are_warnings_but_strict_errors() {
        let t = "<tags><external-tag><name>t</name><io>NOPE</io><type>analog</type></external-tag><internal-tag><name>bad</name></internal-tag><weird/></tags>";
        let c = parse(&device(t)).unwrap();
        assert!(c.store.snapshot().is_empty());
        assert!(err(strict(&device("<tags><external-tag><name>t</name><io>NOPE</io><type>analog</type></external-tag></tags>"))).contains("Cannot map an alias: tag `t` names unknown io `NOPE`"));
        assert!(err(strict(&device(
            "<tags><internal-tag><name>bad</name></internal-tag></tags>"
        )))
        .contains("internal-tag without"));
        assert!(err(strict(&device("<tags><weird/></tags>"))).contains("unknown element <weird>"));
    }

    fn comms(inner: &str) -> String {
        device(&format!("<tags><internal-tag><name>n</name><value>0</value></internal-tag><internal-tag><name>s</name><status>false</status></internal-tag></tags><comms>{inner}</comms>"))
    }

    #[test]
    fn comms_children_go_to_their_module() {
        let c = parse(&comms(
            "<fake-server><tag>n</tag></fake-server><fake-server><tag>n</tag></fake-server>",
        ))
        .unwrap();
        assert_eq!(c.modules.len(), 2);
        assert!(
            err(parse(&comms("<fake-server><tag>s</tag></fake-server>")))
                .contains("tag `s` is Binary but its mapping needs Analog")
        );
        assert!(err(parse(&comms("<fake-server/>"))).contains("<fake-server> has no <tag>"));
        assert_eq!(
            parse(&comms("<fake-server><tag>ghost</tag></fake-server>"))
                .unwrap()
                .modules
                .len(),
            1
        );
        assert!(err(strict(&comms(
            "<fake-server><tag>ghost</tag></fake-server>"
        )))
        .contains("mapping for unknown tag `ghost` skipped"));
        assert_eq!(parse(&comms("<mystery/>")).unwrap().modules.len(), 0);
        assert!(err(parse(&comms("<dnp3-server/>"))).contains("`proto-dnp3`"));
    }

    #[test]
    fn logic_sees_every_tag_and_its_errors_fail_the_load() {
        let c = parse(&comms("").replace("</comms>", "</comms><logic>n = 1</logic>")).unwrap();
        let _ = c;
        assert!(err(parse(
            &comms("").replace("</comms>", "</comms><logic>n = ((</logic>")
        ))
        .contains("logic line 1"));
    }

    const LADDER: &str = "<ladder><file>seal.json</file><program>seal</program><map><var name=\"start\" tag=\"var_I1\"/><var name=\"motor\" tag=\"var_O1\"/></map></ladder>";

    #[test]
    fn ladder_element_is_parsed() {
        let c = parse(&device(LADDER)).unwrap();
        let l = c.ladder_spec.unwrap();
        assert_eq!(l.file, "seal.json");
        assert_eq!(l.program.as_deref(), Some("seal"));
        assert_eq!(
            l.map,
            vec![
                ("start".to_string(), "var_I1".to_string()),
                ("motor".to_string(), "var_O1".to_string())
            ]
        );
        let bare = parse(&device("<ladder><file> a.xml </file></ladder>")).unwrap();
        let l = bare.ladder_spec.unwrap();
        assert_eq!((l.file.as_str(), l.program, l.map), ("a.xml", None, vec![]));
    }

    #[test]
    fn ladder_without_file_is_an_error() {
        assert!(err(parse(&device("<ladder/>"))).contains("<file>"));
    }

    #[test]
    fn duplicate_ladder_is_an_error() {
        let two = "<ladder><file>a</file></ladder><ladder><file>b</file></ladder>";
        assert!(err(parse(&device(two))).contains("more than one <ladder>"));
    }

    #[test]
    fn map_var_without_name_or_tag_is_an_error() {
        let no_tag = "<ladder><file>a</file><map><var name=\"x\"/></map></ladder>";
        assert!(err(parse(&device(no_tag))).contains("`tag`"));
        let no_name = "<ladder><file>a</file><map><var tag=\"t\"/></map></ladder>";
        assert!(err(parse(&device(no_name))).contains("`name`"));
        let empty_tag = "<ladder><file>a</file><map><var name=\"x\" tag=\" \"/></map></ladder>";
        assert!(err(parse(&device(empty_tag))).contains("`tag`"));
        let empty_name = "<ladder><file>a</file><map><var name=\"\" tag=\"t\"/></map></ladder>";
        assert!(err(parse(&device(empty_name))).contains("`name`"));
    }

    #[test]
    fn map_var_attributes_are_trimmed() {
        let padded = "<ladder><file>a</file><map><var name=\" x \" tag=\" t \"/></map></ladder>";
        let l = parse(&device(padded)).unwrap().ladder_spec.unwrap();
        assert_eq!(l.map, vec![("x".to_string(), "t".to_string())]);
    }

    #[test]
    fn duplicate_map_name_is_an_error() {
        let two = "<ladder><file>a</file><map><var name=\"x\" tag=\"t\"/><var name=\"x\" tag=\"u\"/></map></ladder>";
        assert!(err(parse(&device(two))).contains("`x`"));
    }

    #[test]
    fn stock_config_has_no_ladder() {
        assert!(parse(&device("")).unwrap().ladder_spec.is_none());
        #[cfg(feature = "proto-modbus")]
        assert!(
            Config::parse(RTU1, crate::fd::proto::REGISTRY, &Opts::default())
                .unwrap()
                .ladder_spec
                .is_none()
        );
    }

    #[test]
    fn ladder_file_reads_the_first_device() {
        assert_eq!(ladder_file(&device(LADDER)).as_deref(), Some("seal.json"));
        assert_eq!(ladder_file(&device("")), None);
        assert_eq!(ladder_file("<nope"), None);
        assert_eq!(ladder_file(&device("<ladder/>")), None);
    }

    #[test]
    fn the_generators_mismatched_client_close_tag_loads() {
        let xml = "<field-device><name>c</name><comms><modbus-client><x/></modbus-tcp-client></comms></field-device>";
        let e = err(parse(xml));
        assert!(
            e.contains("<modbus-client> needs the `proto-modbus` feature"),
            "{e}"
        );
        assert_eq!(
            normalise("a</modbus-tcp-client>b</modbus-tcp-client>"),
            "a</modbus-client>b</modbus-client>"
        );
    }

    #[test]
    fn find_in_prefers_absolute_then_searches_in_order() {
        let base = std::env::temp_dir().join(format!("fd-find-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("c.xml"), "").unwrap();
        std::fs::write(b.join("c.xml"), "").unwrap();
        std::fs::write(b.join("only-b.xml"), "").unwrap();
        let dirs = [a.to_str().unwrap(), b.to_str().unwrap()];
        assert_eq!(find_in("c.xml", &dirs), Some(a.join("c.xml")));
        assert_eq!(find_in("only-b.xml", &dirs), Some(b.join("only-b.xml")));
        assert_eq!(find_in("nope.xml", &dirs), None);
        let abs = b.join("c.xml");
        assert_eq!(
            find_in(abs.to_str().unwrap(), &dirs[..1]),
            Some(abs.clone())
        );
        assert_eq!(find_in(base.join("nope").to_str().unwrap(), &dirs), None);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn tags_mapped_and_add_internal() {
        let mut t = Tags::default();
        t.add_internal("n", Kind::Analog).unwrap();
        t.add_internal("s", Kind::Binary).unwrap();
        assert!(t.add_internal("n", Kind::Analog).is_err());
        assert_eq!(t.kind("s"), Some(Kind::Binary));
        let o = Opts::default();
        assert_eq!(t.mapped("n", Kind::Analog, &o), Ok(true));
        assert_eq!(t.mapped("nope", Kind::Analog, &o), Ok(false));
        assert!(t.mapped("s", Kind::Analog, &o).is_err());
        assert_eq!(
            t.internal,
            [
                ("n".to_string(), Value::Analog(0.0)),
                ("s".to_string(), Value::Binary(false))
            ]
        );
    }

    // ---- <helics> ----

    #[cfg(feature = "helics")]
    /// A scratch dir holding an empty `rtu.json`; the config path must exist.
    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ff-helics-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("rtu.json"), "{}").unwrap();
        d
    }

    #[cfg(feature = "helics")]
    fn helics_in(dir: &std::path::Path, body: &str) -> Result<Config, ConfigError> {
        let xml = device(&format!("<helics><config>rtu.json</config>{body}</helics>"));
        Config::parse_in(&xml, dir, fake::REGISTRY, &Opts::default())
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_map_parses_with_defaults() {
        use crate::fd::helics::{Format, Pace};
        let d = scratch("ok");
        let c = helics_in(
            &d,
            "<subscribe><analog><id>I0</id><name>tank.level</name></analog>\
             <binary><name>b</name><key>k/b</key></binary></subscribe>\
             <command><endpoint>rtu/out</endpoint><analog><id>O0</id><name>valve</name></analog></command>",
        )
        .unwrap();
        let h = c.helics.unwrap();
        assert_eq!(h.pace, Pace::Realtime);
        assert_eq!(h.config, d.join("rtu.json"));
        assert_eq!(h.library, None);
        assert_eq!(h.subs[0].key, "tank.level");
        assert_eq!(h.subs[1].key, "k/b");
        assert_eq!(h.commands[0].endpoint, "rtu/out");
        assert_eq!(h.commands[0].format, Format::Text);
        assert_eq!(h.commands[0].points[0].name, "valve");
        assert_eq!(
            h.commands[0].points[0].key, "",
            "a command point has no subscription key"
        );
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_command_format_is_text_or_json() {
        use crate::fd::helics::Format;
        let d = scratch("fmt");
        let cmd = |f: &str| {
            let body = format!(
                "<command><endpoint>e</endpoint>{f}<analog><name>p</name></analog></command>"
            );
            helics_in(&d, &body)
        };
        let format = |f: &str| cmd(f).unwrap().helics.unwrap().commands[0].format;
        assert_eq!(format("<format>text</format>"), Format::Text);
        assert_eq!(format("<format> json </format>"), Format::Json);
        for bad in ["<format>JSON</format>", "<format/>"] {
            let e = err(cmd(bad));
            assert!(e.contains("neither text nor json"), "{e}");
        }
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_command_points_share_one_owner_after_the_outputs() {
        let d = scratch("own");
        let xml = device(
            "<output><endpoint>e</endpoint><analog><name>o</name></analog></output>\
             <helics><config>rtu.json</config>\
             <command><endpoint>a</endpoint><analog><id>A</id><name>c1</name></analog></command>\
             <command><endpoint>b</endpoint><analog><name>c2</name></analog></command>\
             <subscribe><analog><name>s</name></analog></subscribe></helics>\
             <tags><external-tag><name>t1</name><io>A</io><type>analog</type></external-tag></tags>",
        );
        let c = Config::parse_in(&xml, &d, fake::REGISTRY, &Opts::default()).unwrap();
        c.store.write("t1", Value::Analog(1.0)).unwrap();
        assert_eq!(c.store.pending_owned(1).len(), 1);
        assert!(c.store.pending_owned(0).is_empty());
        assert_eq!(c.helics.unwrap().commands.len(), 2);
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_requires_config() {
        let xml = device("<helics><pace>latest</pace></helics>");
        let e = err(Config::parse_in(
            &xml,
            &scratch("req"),
            fake::REGISTRY,
            &Opts::default(),
        ));
        assert!(e.contains("no <config>"), "{e}");
        let e = err(helics_in(&std::env::temp_dir().join("ff-nowhere"), ""));
        assert!(e.contains("HELICS config"), "{e}");
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_duplicate_points_are_load_errors() {
        let d = scratch("dup");
        let io = |tag: &str| {
            format!("<{tag}><endpoint>e</endpoint><analog><name>p</name></analog></{tag}>")
        };
        let sub = "<subscribe><analog><name>p</name></analog></subscribe>";
        let cmd = "<command><endpoint>c</endpoint><analog><name>p</name></analog></command>";
        let with = |before: &str, body: &str| {
            let xml = device(&format!(
                "{before}<helics><config>rtu.json</config>{body}</helics>"
            ));
            Config::parse_in(&xml, &d, fake::REGISTRY, &Opts::default())
        };
        let e = err(with(&io("input"), sub));
        assert!(e.contains("`p`") && e.contains("subscribe"), "{e}");
        let e = err(with(&io("output"), cmd));
        assert!(e.contains("`p`") && e.contains("command"), "{e}");
        assert!(with("", &format!("{sub}{cmd}")).is_ok());
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_bad_values_are_load_errors() {
        let d = scratch("bad");
        let e = err(helics_in(&d, "<pace>fast</pace>"));
        assert!(e.contains("`fast`"), "{e}");
        let e = err(helics_in(
            &d,
            "<subscribe><analog><name>a</name><key>k</key></analog><analog><name>b</name><key>k</key></analog></subscribe>",
        ));
        assert!(e.contains("`k`"), "{e}");
        for t in ["name", "core", "broker", "period"] {
            let e = err(helics_in(&d, &format!("<{t}>x</{t}>")));
            assert!(e.contains("set it in the HELICS config"), "{e}");
        }
        let e = err(helics_in(&d, "<subscribee/>"));
        assert!(e.contains("did you mean `subscribe`"), "{e}");
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_empty_texts_and_repeats_are_load_errors() {
        let d = scratch("rep");
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let a = |n: &str| format!("<analog><name>{n}</name></analog>");
        let cmd = |n: &str, e: &str| format!("<command><endpoint>{e}</endpoint>{}</command>", a(n));
        for (body, want) in [
            (
                "<subscribe><analog><name></name></analog></subscribe>".to_string(),
                "empty <name>",
            ),
            (
                "<subscribe><analog><name>a</name><key/></analog></subscribe>".to_string(),
                "empty <key>",
            ),
            (
                "<command><endpoint/></command>".to_string(),
                "empty <endpoint>",
            ),
            (
                "<subscribe><analog><name>p</name><key>k1</key></analog><analog><name>p</name><key>k2</key></analog></subscribe>".to_string(),
                "twice in <subscribe>",
            ),
            (
                format!("{}{}", cmd("p", "e1"), cmd("p", "e2")),
                "twice in <command>",
            ),
            (
                format!(
                    "<subscribe><binary><name>p</name></binary></subscribe>{}",
                    cmd("p", "e")
                ),
                "different kind",
            ),
        ] {
            let e = err(helics_in(&d, &body));
            assert!(e.contains(want), "{want}: {e}");
        }
        let xml = device("<helics><config></config></helics>");
        let e = err(Config::parse_in(&xml, &d, fake::REGISTRY, &Opts::default()));
        assert!(e.contains("empty <config>"), "{e}");
        let xml = device("<helics><config>sub</config></helics>");
        let e = err(Config::parse_in(&xml, &d, fake::REGISTRY, &Opts::default()));
        assert!(e.contains("not a file"), "{e}");
    }

    #[cfg(feature = "helics")]
    #[test]
    fn helics_is_not_flagged_unknown_under_strict() {
        let xml = device(&format!(
            "<helics><config>{}</config><pace>latest</pace><subscribe/><command><endpoint>e</endpoint></command></helics>",
            scratch("strict").join("rtu.json").display()
        ));
        assert!(strict(&xml).unwrap().helics.is_some());
    }

    #[cfg(not(feature = "helics"))]
    #[test]
    fn without_the_feature_a_helics_section_fails() {
        let e = err(parse(&device("<helics><config>x.json</config></helics>")));
        assert!(e.contains("built without the helics feature"), "{e}");
    }
}
