//! The `<ladder>` element at load: read the program file, build its private model and check every `%I`/`%Q` variable
//! against the device's tags (docs/field-device-ladder.md), then step it once per scan cycle.

use super::config::{ConfigError, LadderSpec, Tags};
use super::store::{same, Store};
use crate::hint::show;
use crate::model::diagram::ladder::{ext_ports, is_st, solo_model, Program, VarType};
use crate::model::diagram::{tc6, Dir, Port};
use crate::model::{Checkpoint, Kind, Model, Value};
use serde::de::IgnoredAny;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// What backs a device's tags, as far as a `%Q` variable cares.
#[derive(Clone, Default)]
pub struct Backing {
    /// Tags whose point only an `<input>` lists: the provider would overwrite a ladder write.
    pub input_only: HashSet<String>,
}

/// One variable wired to one tag.
pub struct Bind {
    pub var: String,
    pub tag: String,
    pub dir: Dir,
    pub kind: Kind,
}

/// A loaded program: its model (tags are the variable names), its wiring to the store and its step.
pub struct Ladder {
    pub model: Model,
    pub bridge: Vec<Bind>,
    pub dt: f64,
    /// No scan yet: the first one sends every `%Q` value, so a restart re-syncs the provider.
    first: bool,
    /// What the program was loaded against, for `reload`.
    source: Source,
}

/// What `Ladder::load` was given: the running device's side of the program, which a reload does not change.
#[derive(Clone)]
struct Source {
    spec: LadderSpec,
    base: PathBuf,
    tags: Tags,
    backing: Backing,
    logic_targets: Vec<String>,
    cycle_ms: u64,
}

/// `programs:` or a bare map of name to program, as studio writes them.
#[derive(serde::Deserialize)]
struct Wrapped {
    programs: BTreeMap<String, Program>,
}

fn named(err: impl std::fmt::Display, path: &Path) -> ConfigError {
    ConfigError(format!("{}: {err}", path.display()))
}

/// The programs a file holds as `(name, program)`; a bare program has the name `None`.
pub fn parse_file(text: &str) -> Result<Vec<(Option<String>, Program)>, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('<') {
        let all = tc6::import(text.trim_start())?;
        return Ok(all.into_iter().map(|(n, p)| (Some(n), p)).collect());
    }
    let first = match serde_saphyr::from_str::<Program>(text) {
        Ok(p) => return Ok(vec![(None, p)]),
        Err(e) => e,
    };
    let map = serde_saphyr::from_str::<Wrapped>(text)
        .map(|w| w.programs)
        .or_else(|_| serde_saphyr::from_str::<BTreeMap<String, Program>>(text));
    match map {
        Ok(map) => Ok(map.into_iter().map(|(n, p)| (Some(n), p)).collect()),
        // after the parsers, so that a `{...}` of JSON is never skipped as an ST pragma; the load checks the text
        Err(_) if is_st(text) => Ok(vec![(None, Program::from_st(text.into()))]),
        Err(e) => Err(format!(
            "not a ladder program: {first}; nor a map of programs: {e}"
        )),
    }
}

/// A file read while its writer still works on it can lack its end. XML, JSON (`{`) and ST (no `END_PROGRAM`) then do
/// not parse; block YAML cut at the end of a line does, as a shorter program, so its last line must be the YAML end
/// marker `...`.
fn whole(text: &str) -> Result<(), String> {
    let text = text.trim_start_matches('\u{feff}').trim();
    // a YAML map can look like ST (a key `program a`); `parse_file` reads it as YAML, so it needs the marker
    let st = is_st(text) && serde_saphyr::from_str::<BTreeMap<String, IgnoredAny>>(text).is_err();
    match st || text.starts_with(['<', '{']) || text.lines().last() == Some("...") {
        true => Ok(()),
        false => Err(
            "the last line of a YAML program must be `...` to load it into a running device, \
             so that a half-written file is not taken for a shorter program"
                .into(),
        ),
    }
}

/// The program `want` names, or the only one.
fn pick(mut all: Vec<(Option<String>, Program)>, want: Option<&str>) -> Result<Program, String> {
    let names = || {
        all.iter()
            .filter_map(|(n, _)| n.as_deref())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let at = match want {
        _ if all.len() == 1 && all[0].0.is_none() => Some(0),
        Some(w) => all.iter().position(|(n, _)| n.as_deref() == Some(w)),
        None if all.len() == 1 => Some(0),
        None => None,
    };
    match (at, want) {
        (Some(i), _) => Ok(all.swap_remove(i).1),
        (None, Some(w)) => Err(format!(
            "no program `{}` in the file; it holds: {}",
            show(w),
            names()
        )),
        (None, None) => Err(format!(
            "the file holds several programs, name one in <program>: {}",
            names()
        )),
    }
}

impl Ladder {
    /// Read and check the program `spec` names; `base` is the config's directory, `logic_targets` the tags `<logic>` writes.
    pub fn load(
        spec: &LadderSpec,
        base: &Path,
        tags: &Tags,
        backing: &Backing,
        logic_targets: &[&str],
        cycle_ms: u64,
    ) -> Result<Ladder, ConfigError> {
        Source {
            spec: spec.clone(),
            base: base.into(),
            tags: tags.clone(),
            backing: backing.clone(),
            logic_targets: logic_targets.iter().map(|t| t.to_string()).collect(),
            cycle_ms,
        }
        .build(|_| Ok(()))
    }

    /// Read the program file again, check it as `load` does, and go on with it: variables, timers and counters keep their
    /// state (`Model::adopt`). Call it between two scans. On an error the old program stays. A YAML file must be `whole`.
    pub fn reload(&mut self) -> Result<(), String> {
        let mut new = self
            .source
            .clone()
            .build(whole)
            .map_err(|e| e.to_string())?;
        new.model.adopt(&mut self.model)?;
        new.first = self.first;
        *self = new;
        Ok(())
    }

    /// Variables, timers and counters, and whether a first scan is still to come.
    pub fn checkpoint(&self) -> (Checkpoint, bool) {
        (self.model.checkpoint(), self.first)
    }

    pub fn restore(&mut self, (c, first): &(Checkpoint, bool)) {
        self.model.restore(c);
        self.first = *first;
    }

    /// One scan: copy each mapped tag into its `%I` variable, step the model once, queue every `%Q` value that differs from what
    /// the tag holds (or has queued); the first scan queues them all. Reads see the store as the cycle began: `<logic>`'s same-cycle writes sit in the queue
    /// until the end of the cycle, so neither engine sees the other's result.
    pub fn scan(&mut self, store: &Store) {
        let reads: Vec<(String, Value)> = self
            .bridge
            .iter()
            .filter(|b| b.dir == Dir::In)
            .filter_map(|b| Some((b.var.clone(), store.get(&b.tag)?)))
            .collect();
        self.model.apply_writes(&reads);
        self.model.step(self.dt);
        let first = std::mem::take(&mut self.first);
        for b in self.bridge.iter().filter(|b| b.dir == Dir::Out) {
            let Some(new) = self.model.get(&b.var) else {
                continue;
            };
            let seen = store.queued(&b.tag);
            let now = seen.or_else(|| store.get(&b.tag));
            if first || !now.is_some_and(|c| same(&c, &new)) {
                // The ladder wins over a queued write (Modbus, protocol, a stale one) of a different value, unlike `<logic>`, which
                // skips a queued tag. `write_if_queued` makes the replace atomic: a write landing since `queued()` is not lost
                // mid-scan, and the ladder overrides it on the next scan. Kind matches by construction.
                let _ = store.write_if_queued(&b.tag, new, seen);
            }
        }
    }
}

impl Source {
    /// `check` sees the text of the file before it is parsed.
    fn build(self, check: fn(&str) -> Result<(), String>) -> Result<Ladder, ConfigError> {
        let path = self.base.join(&self.spec.file);
        let text = std::fs::read_to_string(&path).map_err(|e| named(e, &path))?;
        check(&text).map_err(|e| named(e, &path))?;
        let all = parse_file(&text).map_err(|e| named(e, &path))?;
        if all.is_empty() {
            return Err(named("the file holds no programs", &path));
        }
        let p = pick(all, self.spec.program.as_deref()).map_err(|e| named(e, &path))?;
        let dt = self.cycle_ms as f64 / 1000.0;
        let model = solo_model(&p, dt).map_err(|e| named(e, &path))?;
        let targets: Vec<&str> = self.logic_targets.iter().map(String::as_str).collect();
        let bridge = bind(&p, &self.spec, &self.tags, &self.backing, &targets)?;
        Ok(Ladder {
            model,
            bridge,
            dt,
            first: true,
            source: self,
        })
    }
}

/// A `<map>` entry must name an `%I`/`%Q` variable of the program.
fn check_map(p: &Program, spec: &LadderSpec, ports: &[(String, Port)]) -> Result<(), ConfigError> {
    for (name, _) in &spec.map {
        if !p.vars.iter().any(|v| v.name == *name) {
            return Err(refuse(
                name,
                "is in <map> but the program has no such variable",
            ));
        }
        if !ports.iter().any(|(n, _)| n == name) {
            return Err(refuse(
                name,
                "is internal (no %I or %Q address) and may not be in <map>",
            ));
        }
    }
    Ok(())
}

/// Why `tag` may not take a `%Q` write, given the other binds so far.
fn out_refusal(
    tag: &str,
    backing: &Backing,
    logic: &[&str],
    done: &[Bind],
) -> Option<&'static str> {
    if backing.input_only.contains(tag) {
        Some("is backed only by an <input> point, which the provider would overwrite")
    } else if logic.contains(&tag) {
        Some("is also written by a <logic> line")
    } else if done.iter().any(|b| b.dir == Dir::Out && b.tag == tag) {
        Some("is also written by another %Q variable")
    } else {
        None
    }
}

/// Wire every `%I`/`%Q` variable to a tag, refusing each mismatch by naming the variable.
fn bind(
    p: &Program,
    spec: &LadderSpec,
    tags: &Tags,
    backing: &Backing,
    logic_targets: &[&str],
) -> Result<Vec<Bind>, ConfigError> {
    let ports = ext_ports(p);
    check_map(p, spec, &ports)?;
    let mut out: Vec<Bind> = vec![];
    for (var, port) in ports {
        let mapped = spec.map.iter().find(|(n, _)| *n == var);
        let tag = mapped.map_or(var.clone(), |(_, t)| t.clone());
        let ty = p.vars.iter().find(|v| v.name == var).map(|v| v.ty);
        let kind = if ty == Some(VarType::Bool) {
            Kind::Binary
        } else {
            Kind::Analog
        };
        match tags.kind(&tag) {
            None => {
                return Err(refuse(
                    &var,
                    &format!(
                        "has no tag `{}` ({})",
                        show(&tag),
                        no_tag_hint(mapped.is_some())
                    ),
                ));
            }
            Some(k) if k != kind => {
                return Err(refuse(
                    &var,
                    &format!("is {kind:?} but tag `{}` is {k:?}", show(&tag)),
                ))
            }
            Some(_) => {}
        }
        if port.dir == Dir::Out {
            if let Some(why) = out_refusal(&tag, backing, logic_targets, &out) {
                return Err(refuse(
                    &var,
                    &format!("writes tag `{}`, which {why}", show(&tag)),
                ));
            }
        }
        out.push(Bind {
            var,
            tag,
            dir: port.dir,
            kind,
        });
    }
    Ok(out)
}

fn no_tag_hint(mapped: bool) -> &'static str {
    if mapped {
        "the <map> target is not a device tag"
    } else {
        "add a <map> entry; TC6 names are lowercased"
    }
}

fn refuse(var: &str, why: &str) -> ConfigError {
    ConfigError(format!("<ladder> variable `{}` {why}", show(var)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fd::proto::testkit::err_of as err;

    const SEAL: &str = "vars:
  - {name: start, address: '%IX0.0', type: BOOL}
  - {name: stop, address: '%IX0.1', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: seal, type: BOOL}
rungs:
  - - parallel: [[{contact: start}], [{contact: seal}]]
    - {contact: stop, nc: true}
    - {coil: motor}
";

    /// A fresh directory holding `files`.
    fn dir(test: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ff-fdladder-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (n, b) in files {
            std::fs::write(d.join(n), b).unwrap();
        }
        d
    }

    fn tags(list: &[(&str, Kind)]) -> Tags {
        Tags {
            kinds: list.iter().map(|(n, k)| (n.to_string(), *k)).collect(),
            ..Tags::default()
        }
    }

    fn seal_tags() -> Tags {
        tags(&[
            ("start", Kind::Binary),
            ("stop", Kind::Binary),
            ("motor", Kind::Binary),
        ])
    }

    fn spec(file: &str, program: Option<&str>, map: &[(&str, &str)]) -> LadderSpec {
        LadderSpec {
            file: file.into(),
            program: program.map(Into::into),
            map: map
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        }
    }

    fn load_with(
        d: &Path,
        s: &LadderSpec,
        t: &Tags,
        b: &Backing,
        logic: &[&str],
    ) -> Result<Ladder, ConfigError> {
        Ladder::load(s, d, t, b, logic, 500)
    }

    fn load(d: &Path, s: &LadderSpec, t: &Tags) -> Result<Ladder, ConfigError> {
        load_with(d, s, t, &Backing::default(), &[])
    }

    fn seal_in(test: &str) -> std::path::PathBuf {
        dir(test, &[("p.yaml", SEAL.as_bytes())])
    }

    #[test]
    fn loads_studio_json_program() {
        let json = r#"{"vars":[{"name":"start","address":"%IX0.0","type":"BOOL"},{"name":"motor","address":"%QX0.0","type":"BOOL"}],"rungs":[[{"contact":"start"},{"coil":"motor"}]]}"#;
        let d = dir("json", &[("p.json", json.as_bytes())]);
        let l = load(&d, &spec("p.json", None, &[]), &seal_tags()).unwrap();
        assert_eq!(l.bridge.len(), 2);
        assert_eq!(l.dt, 0.5);
    }

    #[test]
    fn loads_a_bare_yaml_program_whatever_program_says() {
        let d = seal_in("bare");
        let l = load(&d, &spec("p.yaml", Some("whatever"), &[]), &seal_tags()).unwrap();
        let tags: Vec<_> = l
            .bridge
            .iter()
            .map(|b| (b.var.as_str(), b.tag.as_str(), b.dir))
            .collect();
        assert_eq!(
            tags,
            [
                ("start", "start", Dir::In),
                ("stop", "stop", Dir::In),
                ("motor", "motor", Dir::Out)
            ]
        );
        assert!(l.bridge.iter().all(|b| b.kind == Kind::Binary));
    }

    #[test]
    fn loads_yaml_programs_map_by_name() {
        let body: String = SEAL.lines().map(|l| format!("    {l}\n")).collect();
        let wrapped = format!("programs:\n  a:\n{body}  b:\n{body}");
        let bare_map = format!(
            "a:\n{}",
            SEAL.lines().map(|l| format!("  {l}\n")).collect::<String>()
        );
        let d = dir(
            "map",
            &[
                ("w.yaml", wrapped.as_bytes()),
                ("m.yaml", bare_map.as_bytes()),
            ],
        );
        let t = seal_tags();
        assert!(load(&d, &spec("w.yaml", Some("b"), &[]), &t).is_ok());
        assert!(load(&d, &spec("m.yaml", None, &[]), &t).is_ok());
        let e = err(load(&d, &spec("w.yaml", None, &[]), &t));
        assert!(e.contains("several") && e.contains("a, b"), "{e}");
        let e = err(load(&d, &spec("w.yaml", Some("c"), &[]), &t));
        assert!(e.contains("`c`") && e.contains("a, b"), "{e}");
        let d = dir("empty", &[("e.yaml", b"programs: {}\n")]);
        for w in [None, Some("x")] {
            let e = err(load(&d, &spec("e.yaml", w, &[]), &t));
            assert!(e.contains("holds no programs"), "{e}");
        }
        let bad = "programs:\n  a:\n    vars: 5\n";
        let d = dir("badmap", &[("b.yaml", bad.as_bytes())]);
        let e = err(load(&d, &spec("b.yaml", None, &[]), &t));
        assert!(
            e.contains("nor a map of programs") && e.contains("vars"),
            "{e}"
        );
    }

    /// `start_stop_ton.xml` is hand-written from memory of the TC6 schema, not saved by OpenPLC Editor: unverified (bead ferrofire-d5o).
    #[test]
    fn loads_openplc_tc6_file() {
        let xml = include_bytes!("../../tests/fixtures/tc6/start_stop_ton.xml");
        let d = dir("tc6", &[("p.xml", xml)]);
        let t = tags(&[
            ("start", Kind::Binary),
            ("stop", Kind::Binary),
            ("high", Kind::Binary),
            ("motor", Kind::Binary),
            ("alarm", Kind::Binary),
        ]);
        let l = load(&d, &spec("p.xml", None, &[]), &t).unwrap();
        assert_eq!(l.bridge.len(), 5);
        let e = err(load(&d, &spec("p.xml", Some("nope"), &[]), &t));
        assert!(e.contains("start_stop_ton"), "{e}");
    }

    #[test]
    fn bad_tc6_names_the_file() {
        let d = dir("badtc6", &[("p.xml", b"<project/>")]);
        let e = err(load(&d, &spec("p.xml", None, &[]), &seal_tags()));
        assert!(e.contains("p.xml"), "{e}");
    }

    #[test]
    fn missing_and_bad_files_name_the_file() {
        let d = dir("missing", &[("junk.yaml", b"nonsense: [")]);
        let e = err(load(&d, &spec("gone.yaml", None, &[]), &seal_tags()));
        assert!(e.contains("gone.yaml"), "{e}");
        let e = err(load(&d, &spec("junk.yaml", None, &[]), &seal_tags()));
        assert!(
            e.contains("junk.yaml") && e.contains("not a ladder program"),
            "{e}"
        );
    }

    #[test]
    fn a_program_the_checks_refuse_names_the_file_and_variable() {
        let bad = SEAL.replace("{coil: motor}", "{coil: ghost}");
        let d = dir("check", &[("p.yaml", bad.as_bytes())]);
        let e = err(load(&d, &spec("p.yaml", None, &[]), &seal_tags()));
        assert!(e.contains("p.yaml") && e.contains("ghost"), "{e}");
    }

    #[test]
    fn unmapped_variable_is_refused() {
        let d = seal_in("unmapped");
        let t = tags(&[("start", Kind::Binary), ("stop", Kind::Binary)]);
        let e = err(load(&d, &spec("p.yaml", None, &[]), &t));
        assert!(e.contains("`motor`") && e.contains("no tag"), "{e}");
    }

    #[test]
    fn mapped_to_unknown_tag_does_not_say_add_a_map_entry() {
        let d = seal_in("badmap");
        let s = spec("p.yaml", None, &[("start", "nope")]);
        let e = err(load(&d, &s, &seal_tags()));
        assert!(e.contains("`nope`") && !e.contains("add a <map>"), "{e}");
        assert!(e.contains("not a device tag"), "{e}");
    }

    #[test]
    fn unmapped_error_hints_at_lowercased_tc6_names() {
        let d = seal_in("hint");
        let t = tags(&[("start", Kind::Binary), ("stop", Kind::Binary)]);
        let e = err(load(&d, &spec("p.yaml", None, &[]), &t));
        assert!(e.contains("lowercased"), "{e}");
    }

    #[test]
    fn map_entry_overrides_the_name() {
        let d = seal_in("override");
        let t = tags(&[
            ("var_I1", Kind::Binary),
            ("stop", Kind::Binary),
            ("var_O1", Kind::Binary),
        ]);
        let l = load(
            &d,
            &spec("p.yaml", None, &[("start", "var_I1"), ("motor", "var_O1")]),
            &t,
        )
        .unwrap();
        assert_eq!(l.bridge[0].tag, "var_I1");
        assert_eq!(l.bridge[2].tag, "var_O1");
    }

    #[test]
    fn unknown_tag_is_refused() {
        let d = seal_in("unknowntag");
        let e = err(load(
            &d,
            &spec("p.yaml", None, &[("start", "nope")]),
            &seal_tags(),
        ));
        assert!(e.contains("`start`") && e.contains("`nope`"), "{e}");
    }

    #[test]
    fn kind_mismatch_is_refused_both_ways() {
        let d = seal_in("kind");
        let t = tags(&[
            ("start", Kind::Analog),
            ("stop", Kind::Binary),
            ("motor", Kind::Binary),
        ]);
        let e = err(load(&d, &spec("p.yaml", None, &[]), &t));
        assert!(
            e.contains("`start`") && e.contains("Binary") && e.contains("Analog"),
            "{e}"
        );
        let int = "vars:\n  - {name: w, address: '%IW0', type: INT}\n  - {name: q, address: '%QW0', type: INT}\nrungs:\n  - - {move: w, to: q}\n";
        let d = dir("kindint", &[("p.yaml", int.as_bytes())]);
        let t = tags(&[("w", Kind::Analog), ("q", Kind::Binary)]);
        let e = err(load(&d, &spec("p.yaml", None, &[]), &t));
        assert!(e.contains("`q`"), "{e}");
        let t = tags(&[("w", Kind::Analog), ("q", Kind::Analog)]);
        let l = load(&d, &spec("p.yaml", None, &[]), &t).unwrap();
        assert!(l.bridge.iter().all(|b| b.kind == Kind::Analog));
    }

    #[test]
    fn input_only_backing_is_refused_for_q() {
        let d = seal_in("inputonly");
        let b = Backing {
            input_only: ["motor".to_string()].into(),
        };
        let e = err(load_with(
            &d,
            &spec("p.yaml", None, &[]),
            &seal_tags(),
            &b,
            &[],
        ));
        assert!(e.contains("`motor`") && e.contains("<input>"), "{e}");
        // an input-only tag is fine to read
        let b = Backing {
            input_only: ["start".to_string()].into(),
        };
        assert!(load_with(&d, &spec("p.yaml", None, &[]), &seal_tags(), &b, &[]).is_ok());
    }

    #[test]
    fn two_q_on_one_tag_is_refused() {
        let two = "vars:\n  - {name: a, address: '%QX0.0', type: BOOL}\n  - {name: b, address: '%QX0.1', type: BOOL}\nrungs: []\n";
        let d = dir("twoq", &[("p.yaml", two.as_bytes())]);
        let t = tags(&[("m", Kind::Binary)]);
        let e = err(load(
            &d,
            &spec("p.yaml", None, &[("a", "m"), ("b", "m")]),
            &t,
        ));
        assert!(e.contains("`b`") && e.contains("another %Q"), "{e}");
    }

    #[test]
    fn map_entry_for_missing_var_is_refused() {
        let d = seal_in("mapmissing");
        let e = err(load(
            &d,
            &spec("p.yaml", None, &[("ghost", "start")]),
            &seal_tags(),
        ));
        assert!(
            e.contains("`ghost`") && e.contains("no such variable"),
            "{e}"
        );
    }

    #[test]
    fn map_entry_for_internal_var_is_refused() {
        let d = seal_in("mapinternal");
        let e = err(load(
            &d,
            &spec("p.yaml", None, &[("seal", "start")]),
            &seal_tags(),
        ));
        assert!(e.contains("`seal`") && e.contains("internal"), "{e}");
    }

    #[test]
    fn logic_and_ladder_on_one_tag_is_refused() {
        let d = seal_in("logicq");
        let e = err(load_with(
            &d,
            &spec("p.yaml", None, &[]),
            &seal_tags(),
            &Backing::default(),
            &["motor"],
        ));
        assert!(e.contains("`motor`") && e.contains("<logic>"), "{e}");
        // a <logic> line writing a tag the ladder only reads is fine
        assert!(load_with(
            &d,
            &spec("p.yaml", None, &[]),
            &seal_tags(),
            &Backing::default(),
            &["start"]
        )
        .is_ok());
    }

    #[test]
    fn two_i_vars_may_share_a_tag() {
        let d = seal_in("sharedi");
        let t = tags(&[("x", Kind::Binary), ("motor", Kind::Binary)]);
        let l = load(
            &d,
            &spec("p.yaml", None, &[("start", "x"), ("stop", "x")]),
            &t,
        )
        .unwrap();
        assert_eq!(l.bridge.len(), 3);
    }

    #[test]
    fn bom_crlf_and_leading_blank_lines_are_sniffed() {
        let yaml = format!("\u{feff}\r\n\r\n{}", SEAL.replace('\n', "\r\n"));
        let xml = format!(
            "\u{feff}\r\n  {}",
            std::str::from_utf8(include_bytes!(
                "../../tests/fixtures/tc6/start_stop_ton.xml"
            ))
            .unwrap()
            .replace('\n', "\r\n")
        );
        let d = dir(
            "sniff",
            &[("y.yaml", yaml.as_bytes()), ("x.xml", xml.as_bytes())],
        );
        assert!(load(&d, &spec("y.yaml", None, &[]), &seal_tags()).is_ok());
        let t = tags(&[
            ("start", Kind::Binary),
            ("stop", Kind::Binary),
            ("high", Kind::Binary),
            ("motor", Kind::Binary),
            ("alarm", Kind::Binary),
        ]);
        assert!(load(&d, &spec("x.xml", None, &[]), &t).is_ok());
    }

    #[test]
    fn relative_file_resolves_against_the_base_not_the_cwd() {
        let d = dir("rel", &[("p.yaml", SEAL.as_bytes())]);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let sub = d.join("sub");
        let l = load(&sub, &spec("../p.yaml", None, &[]), &seal_tags());
        assert!(l.is_ok());
        let e = err(load(&sub, &spec("p.yaml", None, &[]), &seal_tags()));
        assert!(e.contains("sub"), "{e}");
    }

    #[test]
    fn empty_program_loads() {
        let d = dir("empty", &[("p.yaml", b"vars: []\nrungs: []\n")]);
        let l = load(&d, &spec("p.yaml", None, &[]), &Tags::default()).unwrap();
        assert!(l.bridge.is_empty());
    }

    /// `parse_in` attaches the engine; `parse` (string-only) leaves it off and the shape in place.
    #[test]
    fn parse_in_loads_the_program_and_parse_does_not() {
        use crate::fd::config::{Config, Opts};
        use crate::fd::proto::fake;
        let xml = "<SCEPTRE><field-device><name>d</name>
            <input><endpoint>udp://127.0.0.1:1</endpoint><binary><id>i1</id><name>sw</name></binary></input>
            <output><endpoint>tcp://127.0.0.1:1</endpoint><binary><id>o1</id><name>mo</name></binary></output>
            <tags><external-tag><name>start</name><io>i1</io><type>binary</type></external-tag>
            <external-tag><name>stop</name><io>i1</io><type>binary</type></external-tag>
            <external-tag><name>motor</name><io>o1</io><type>binary</type></external-tag></tags>
            <ladder><file>p.yaml</file></ladder></field-device></SCEPTRE>";
        let d = seal_in("parse_in");
        let c = Config::parse_in(xml, &d, fake::REGISTRY, &Opts::default()).unwrap();
        assert_eq!(c.ladder.unwrap().bridge.len(), 3);
        let c = Config::parse(xml, fake::REGISTRY, &Opts::default()).unwrap();
        assert!(c.ladder.is_none() && c.ladder_spec.is_some());
        // an <input>-only point cannot take a %Q variable
        let bad = xml.replace("<io>o1</io>", "<io>i1</io>");
        let e = Config::parse_in(&bad, &d, fake::REGISTRY, &Opts::default())
            .err()
            .unwrap()
            .0;
        assert!(e.contains("`motor`") && e.contains("<input>"), "{e}");
    }

    // ---- the scan ----

    use crate::fd::store::Layout;

    /// A store of device-local tags (`apply_internal` plays the end of the cycle).
    fn local(list: &[(&str, Value)]) -> Store {
        Store::new(Layout {
            internal: list.iter().map(|(n, v)| (n.to_string(), *v)).collect(),
            ..Layout::default()
        })
    }

    fn put(s: &Store, tag: &str, v: Value) {
        s.write(tag, v).unwrap();
        s.apply_internal();
    }

    fn b(x: bool) -> Value {
        Value::Binary(x)
    }

    /// One scan then the end of the cycle; what the tag holds afterwards.
    fn scan(l: &mut Ladder, s: &Store) {
        l.scan(s);
        s.apply_internal();
    }

    const TANK: &str = "vars:
  - {name: start, address: '%IX0.0', type: BOOL}
  - {name: stop, address: '%IX0.1', type: BOOL}
  - {name: high, address: '%IX0.2', type: BOOL}
  - {name: motor, address: '%QX0.0', type: BOOL}
  - {name: alarm, address: '%QX0.1', type: BOOL}
rungs:
  - - parallel: [[{contact: start}], [{contact: motor}]]
    - {contact: stop, nc: true}
    - {coil: motor}
  - - {contact: high}
    - {timer: TON, instance: t1, preset_ms: PT}
    - {coil: alarm}
";

    /// The same program inside a plc block (scan 5 at dt 0.1, a 500 ms scan), as `data/models/tank-start-stop.yaml` has it.
    fn reference(pt: u32, scan_steps: u32, dt: f64) -> Model {
        let prog: String = TANK
            .replace("PT", &pt.to_string())
            .lines()
            .map(|l| format!("      {l}\n"))
            .collect();
        let yaml = format!(
            "version: 2\ndt: {dt}\nprograms:\n  p:\n{prog}blocks:
  - {{id: plc1, type: plc, params: {{program: p, scan: {scan_steps}}}}}
  - {{id: i1, type: input, params: {{tag: start, kind: binary, default: 0}}}}
  - {{id: i2, type: input, params: {{tag: stop, kind: binary, default: 0}}}}
  - {{id: i3, type: input, params: {{tag: high, kind: binary, default: 0}}}}
  - {{id: o1, type: output, params: {{tag: motor, kind: binary}}}}
  - {{id: o2, type: output, params: {{tag: alarm, kind: binary}}}}
wires:
  - {{from: i1.out, to: plc1.start}}
  - {{from: i2.out, to: plc1.stop}}
  - {{from: i3.out, to: plc1.high}}
  - {{from: plc1.motor, to: o1.in}}
  - {{from: plc1.alarm, to: o2.in}}
"
        );
        Model::load(&yaml).unwrap()
    }

    fn tank_tags() -> Vec<(&'static str, Value)> {
        ["start", "stop", "high", "motor", "alarm"]
            .map(|t| (t, b(false)))
            .into()
    }

    fn tank_ladder(pt: u32, cycle_ms: u64, test: &str) -> (Ladder, Store) {
        let d = dir(
            test,
            &[("p.yaml", TANK.replace("PT", &pt.to_string()).as_bytes())],
        );
        let t = tags(
            &tank_tags()
                .into_iter()
                .map(|(n, _)| (n, Kind::Binary))
                .collect::<Vec<_>>(),
        );
        let l = Ladder::load(
            &spec("p.yaml", None, &[]),
            &d,
            &t,
            &Backing::default(),
            &[],
            cycle_ms,
        )
        .unwrap();
        (l, local(&tank_tags()))
    }

    /// Per scan: start/stop pulses and a `high` trace go in; motor and alarm after the scan equal the plc block's after its first
    /// step of the scan (the step that scans) -- the order is "inputs, step, outputs queued on this same cycle".
    #[test]
    fn seal_in_matches_the_plc_block_scan_for_scan() {
        let (mut l, s) = tank_ladder(3000, 500, "tank");
        let mut m = reference(3000, 5, 0.1);
        let set = |m: &mut Model, t: &str, v: bool| {
            m.apply_writes(&[(t.into(), b(v))]);
        };
        let mut got = vec![];
        for n in 0..30 {
            let inputs = [("start", n == 2), ("stop", n == 20), ("high", n >= 8)];
            for (t, v) in inputs {
                put(&s, t, b(v));
                set(&mut m, t, v);
            }
            scan(&mut l, &s);
            m.step(0.1);
            let want = (m.get("motor"), m.get("alarm"));
            let have = (s.get("motor"), s.get("alarm"));
            assert_eq!(have, want, "scan {n}");
            got.push(have);
            for _ in 0..4 {
                m.step(0.1);
            }
        }
        // the trace is not trivially all-false: the motor seals in and drops, the alarm rises on the 7th true scan (n = 14)
        assert_eq!(got[1], (Some(b(false)), Some(b(false))));
        assert_eq!(got[2].0, Some(b(true)));
        assert_eq!(got[19].0, Some(b(true)));
        assert_eq!(got[20].0, Some(b(false)));
        assert_eq!(got[13].1, Some(b(false)));
        assert_eq!(got[14].1, Some(b(true)));
    }

    #[test]
    fn ton_on_a_700ms_cycle_fires_on_the_sixth_true_scan() {
        let (mut l, s) = tank_ladder(3000, 700, "ton700");
        put(&s, "high", b(true));
        let alarm: Vec<bool> = (0..8)
            .map(|_| {
                scan(&mut l, &s);
                s.get("alarm") == Some(b(true))
            })
            .collect();
        assert_eq!(alarm, [false, false, false, false, false, true, true, true]);
    }

    #[test]
    fn unchanged_output_is_not_requeued_and_a_queued_value_is_compared() {
        let (mut l, s) = tank_ladder(3000, 500, "requeue");
        l.scan(&s);
        assert_eq!(
            s.queued("motor"),
            Some(b(false)),
            "the first scan sends all"
        );
        s.apply_internal();
        l.scan(&s);
        assert!(!s.is_queued("motor"), "motor is already false");
        put(&s, "start", b(true));
        l.scan(&s);
        assert_eq!(s.queued("motor"), Some(b(true)));
        s.apply_internal();
        put(&s, "start", b(false));
        l.scan(&s); // sealed in
        assert!(!s.is_queued("motor"));
        // a queued value that the ladder no longer wants is replaced (provider down: the queue holds the old one)
        put(&s, "stop", b(true));
        s.write("motor", b(true)).unwrap();
        l.scan(&s);
        assert_eq!(s.queued("motor"), Some(b(false)));
        // and a queued value equal to the ladder's is left alone
        let (mut l, s) = tank_ladder(3000, 500, "requeue2");
        put(&s, "start", b(true));
        s.write("motor", b(true)).unwrap();
        l.scan(&s);
        assert_eq!(s.queued("motor"), Some(b(true)));
    }

    #[test]
    fn ladder_reads_the_store_not_logic_writes_of_the_same_cycle() {
        let (mut l, s) = tank_ladder(3000, 500, "snapshot");
        scan(&mut l, &s); // the first scan sends every %Q: get it out of the way
        s.write("start", b(true)).unwrap(); // what <logic> queued this cycle
        l.scan(&s);
        assert!(!s.is_queued("motor"), "the ladder still sees start = false");
        s.apply_internal();
        scan(&mut l, &s);
        assert_eq!(s.get("motor"), Some(b(true)));
    }

    #[test]
    fn int_input_nan_and_range() {
        let prog = "vars: [{name: a, address: '%IW0', type: INT}, {name: b, address: '%QW0', type: INT}]\nrungs: [[{move: a, to: b}]]";
        let d = dir("int", &[("p.yaml", prog.as_bytes())]);
        let t = tags(&[("a", Kind::Analog), ("b", Kind::Analog)]);
        let mut l = Ladder::load(
            &spec("p.yaml", None, &[]),
            &d,
            &t,
            &Backing::default(),
            &[],
            100,
        )
        .unwrap();
        let s = local(&[("a", Value::Analog(0.0)), ("b", Value::Analog(7.0))]);
        for (x, want) in [(1e9, 32767.0), (-1e9, -32768.0), (2.7, 2.0), (-2.7, -2.0)] {
            put(&s, "a", Value::Analog(x));
            scan(&mut l, &s);
            assert_eq!(s.get("b"), Some(Value::Analog(want)), "{x}");
        }
        put(&s, "a", Value::Analog(f64::NAN));
        scan(&mut l, &s);
        let nan = s.get_f64("b").unwrap();
        // the plc input latch's own treatment of NaN, whatever it is: the same number a plc block gives
        let mut m = solo_model(&parse_file(prog).unwrap().remove(0).1, 0.1).unwrap();
        m.apply_writes(&[("a".into(), Value::Analog(f64::NAN))]);
        m.step(0.1);
        assert_eq!(Some(Value::Analog(nan)), m.get("b"));
    }

    #[test]
    fn real_pair_on_analog_tags_matches_the_plc_block() {
        let prog = "vars: [{name: a, address: '%ID0', type: REAL}, {name: b, address: '%QD0', type: REAL}]\nrungs: [[{math: MUL, a: a, b: 1.5, to: b}]]";
        let d = dir("real", &[("p.yaml", prog.as_bytes())]);
        let load = |t: &Tags| {
            Ladder::load(
                &spec("p.yaml", None, &[]),
                &d,
                t,
                &Backing::default(),
                &[],
                100,
            )
        };
        let e = load(&tags(&[("a", Kind::Analog), ("b", Kind::Binary)])).err();
        let e = e.expect("binary tag").to_string();
        assert!(e.contains("is Analog but tag `b` is Binary"), "{e}");
        let mut l = load(&tags(&[("a", Kind::Analog), ("b", Kind::Analog)])).unwrap();
        let s = local(&[("a", Value::Analog(0.0)), ("b", Value::Analog(7.0))]);
        let mut m = solo_model(&parse_file(prog).unwrap().remove(0).1, 0.1).unwrap();
        for x in [2.5, -0.125, 1e9] {
            put(&s, "a", Value::Analog(x));
            m.apply_writes(&[("a".into(), Value::Analog(x))]);
            scan(&mut l, &s);
            m.step(0.1);
            m.step(0.1);
            assert_eq!(s.get("b"), Some(Value::Analog(x * 1.5)));
            assert_eq!(m.get("b"), s.get("b"), "{x}");
        }
    }

    #[test]
    fn an_unwired_tag_is_skipped() {
        let (mut l, _) = tank_ladder(3000, 500, "unwired");
        let s = local(&[("start", b(true))]); // no stop/high/motor/alarm in this store
        l.scan(&s);
        assert_eq!(s.get("motor"), None);
    }

    // ---- Structured Text ----

    /// `TANK` with a 3 s preset, as ST.
    const TANK_ST: &str = "(* tank *)
// start/stop with an alarm
{attribute 'x'}
Program tank
VAR
  start AT %IX0.0 : BOOL;
  stop AT %IX0.1 : BOOL;
  high AT %IX0.2 : BOOL;
  motor AT %QX0.0 : BOOL;
  alarm AT %QX0.1 : BOOL;
  t1 : TON;
END_VAR
motor := (start OR motor) AND NOT stop;
t1(IN := high, PT := T#3s);
alarm := t1.Q;
END_PROGRAM
";

    fn load_tank(d: &Path, file: &str, program: Option<&str>) -> Ladder {
        let t = tank_tags().into_iter().map(|(n, _)| (n, Kind::Binary));
        let t = tags(&t.collect::<Vec<_>>());
        load(d, &spec(file, program, &[]), &t).unwrap()
    }

    /// The `.st` file, and the same text as JSON and YAML `{st:}`, against the plc block of the rungs. 500 ms cycle.
    #[test]
    fn st_seal_in_matches_the_plc_block_scan_for_scan() {
        let json = serde_json::json!({ "st": TANK_ST }).to_string();
        let yaml: String = TANK_ST.lines().map(|l| format!("      {l}\n")).collect();
        let yaml = format!("programs:\n  program:\n    st: |\n{yaml}");
        let bom = format!("\u{feff}\r\n{}", TANK_ST.replace('\n', "\r\n"));
        let d = dir(
            "st-tank",
            &[
                ("p.st", bom.as_bytes()),
                ("p.json", json.as_bytes()),
                ("p.yaml", yaml.as_bytes()),
            ],
        );
        for (file, program) in [("p.st", Some("any")), ("p.json", None), ("p.yaml", None)] {
            let mut l = load_tank(&d, file, program);
            let s = local(&tank_tags());
            let mut m = reference(3000, 5, 0.1);
            let mut on = 0;
            for n in 0..30 {
                for (t, v) in [("start", n == 2), ("stop", n == 20), ("high", n >= 8)] {
                    put(&s, t, b(v));
                    m.apply_writes(&[(t.into(), b(v))]);
                }
                scan(&mut l, &s);
                m.step(0.1);
                let want = (m.get("motor"), m.get("alarm"));
                assert_eq!((s.get("motor"), s.get("alarm")), want, "{file} scan {n}");
                on += usize::from(want == (Some(b(true)), Some(b(true))));
                for _ in 0..4 {
                    m.step(0.1);
                }
            }
            assert_eq!(on, 6, "scans 14 to 19");
        }
    }

    /// A map whose program is named `program` is YAML, not ST, also with a space before the colon.
    #[test]
    fn a_yaml_map_key_program_is_not_st() {
        let body: String = SEAL.lines().map(|l| format!("  {l}\n")).collect();
        for key in ["program:", "Program :"] {
            let text = format!("{key}\n{body}");
            assert!(!is_st(&text), "{key}");
            assert!(whole(&text).is_err(), "{key}: it still needs `...`");
            let all = parse_file(&text).unwrap();
            assert_eq!(all[0].1.st, None);
        }
        // the sniff alone takes this key for ST, the YAML readers go first
        let text = format!("program a:\n{body}");
        assert_eq!(
            parse_file(&text).unwrap()[0].0.as_deref(),
            Some("program a")
        );
        assert!(whole(&text).is_err(), "it still needs `...`");
    }

    #[test]
    fn st_is_sniffed_by_its_first_word() {
        for t in [
            "PROGRAM p",
            "(* a *) {b} // c\n  program\tp",
            "{a} (* PROGRAM p",
        ] {
            assert!(is_st(t), "{t}");
        }
        for t in [
            "PROGRAMS p",
            "PROGRAM",
            "{\"st\": ",
            "// PROGRAM p",
            "vars: []",
            "\u{e9}\u{e9}\u{e9}\u{e9} x",
        ] {
            assert!(!is_st(t), "{t}");
        }
    }

    #[test]
    fn st_load_errors_name_the_file_line_and_column() {
        let bad = TANK_ST.replace("alarm := t1.Q;", "alarm := ghost;");
        let d = dir("st-bad", &[("p.st", bad.as_bytes())]);
        let e = err(load(&d, &spec("p.st", None, &[]), &seal_tags()));
        assert!(
            e.contains("p.st") && e.contains("line 15, column 10") && e.contains("ghost"),
            "{e}"
        );
    }

    #[test]
    fn st_unclosed_comment_is_reported_as_st() {
        let bad = format!("(* head\n{}", TANK_ST.replace("*)", ""));
        let d = dir("st-comment", &[("p.st", bad.as_bytes())]);
        let e = err(load(&d, &spec("p.st", None, &[]), &seal_tags()));
        assert!(
            e.contains("p.st") && e.contains("line 1, column 1: `*)` is missing"),
            "{e}"
        );
    }

    #[test]
    fn st_type_mismatch_with_a_tag_is_refused() {
        let d = dir("st-kind", &[("p.st", TANK_ST.as_bytes())]);
        let t = tags(
            &tank_tags()
                .into_iter()
                .map(|(n, _)| match n {
                    "high" => (n, Kind::Analog),
                    _ => (n, Kind::Binary),
                })
                .collect::<Vec<_>>(),
        );
        let e = err(load(&d, &spec("p.st", None, &[]), &t));
        assert!(
            e.contains("`high` is Binary but tag `high` is Analog"),
            "{e}"
        );
    }

    #[test]
    fn st_reload_keeps_the_timer_and_refuses_a_cut_file() {
        let d = dir("st-reload", &[("p.st", TANK_ST.as_bytes())]);
        let mut l = load_tank(&d, "p.st", None);
        let s = local(&tank_tags());
        put(&s, "high", b(true));
        for _ in 0..4 {
            scan(&mut l, &s);
        }
        let v2 = format!(
            "{}CONFIGURATION c\nEND_CONFIGURATION\n",
            TANK_ST.replace("alarm := t1.Q;", "alarm := t1.Q;\nmotor := high;")
        );
        // cut in the statements, before END_PROGRAM and inside the CONFIGURATION
        for end in ["motor := high;", "END_PROG", "CONFIGURATION c\n"] {
            let cut = &v2[..v2.find(end).unwrap() + end.len()];
            std::fs::write(d.join("p.st"), cut).unwrap();
            let e = l.reload().unwrap_err();
            assert!(e.contains("p.st") && e.contains("line "), "{end}: {e}");
        }
        scan(&mut l, &s);
        assert_eq!(s.get("motor"), Some(b(false)), "the old program runs on");
        std::fs::write(d.join("p.st"), v2).unwrap();
        l.reload().unwrap();
        // 5 true scans so far; the TON fires on the 7th, so it kept its time
        scan(&mut l, &s);
        assert_eq!(s.get("alarm"), Some(b(false)));
        assert_eq!(s.get("motor"), Some(b(true)), "the new program runs");
        scan(&mut l, &s);
        assert_eq!(s.get("alarm"), Some(b(true)));
    }

    #[test]
    fn json_and_xml_need_no_end_marker() {
        for t in [
            "{\"rungs\": []}",
            " <project/>\n",
            "\u{feff}{}",
            "a: 1\n...",
            "a: 1\n...\n\n",
        ] {
            assert_eq!(whole(t), Ok(()), "{t:?}");
        }
        for t in ["", "a: 1", "a: 1\n..", "a: 1\n  ...", "...\na: 1"] {
            assert!(whole(t).is_err(), "{t:?}");
        }
    }

    /// PT 3000 ms at 500 ms fires on the 7th true scan: 4 before the swap and 3 after.
    #[test]
    fn reload_keeps_the_timer_and_a_refused_file_keeps_the_old_program() {
        let (mut l, s) = tank_ladder(3000, 500, "reload");
        let file = l.source.base.join("p.yaml");
        // block YAML without its end marker may be a part of the file
        let e = l.reload().unwrap_err();
        assert!(e.contains("p.yaml") && e.contains("`...`"), "{e}");
        let v2 = format!("{}...\n", TANK.replace("PT", "3000"));
        std::fs::write(&file, &v2).unwrap();
        l.reload().unwrap();
        assert!(l.first, "a reload before the first scan is not a scan");
        put(&s, "start", b(true));
        put(&s, "high", b(true));
        for _ in 0..4 {
            scan(&mut l, &s);
        }
        put(&s, "start", b(false));
        // every cut of the new file is refused
        for (end, _) in v2.char_indices().filter(|&(i, _)| i <= v2.len() - 2) {
            std::fs::write(&file, &v2[..end]).unwrap();
            assert!(l.reload().is_err(), "cut at {end} was loaded");
        }
        std::fs::write(&file, "nonsense: [\n...").unwrap();
        let e = l.reload().unwrap_err();
        assert!(e.contains("p.yaml"), "{e}");
        scan(&mut l, &s);
        std::fs::write(&file, &v2).unwrap();
        l.reload().unwrap();
        assert!(!l.first, "no second sync of every %Q");
        scan(&mut l, &s);
        assert_eq!(s.get("alarm"), Some(b(false)), "6 true scans");
        scan(&mut l, &s);
        assert_eq!(s.get("alarm"), Some(b(true)), "7th true scan");
        assert_eq!(
            s.get("motor"),
            Some(b(true)),
            "the seal-in held over the swap"
        );
    }
}
