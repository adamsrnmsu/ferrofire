//! The plain words Studio and MCP show for each block type (`help.yaml`), joined onto the registry.

use super::{registry, BlockType, ParamKind, Port};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Help {
    about: String,
    connects: String,
    #[serde(default)]
    groups: Vec<Group>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    title: String,
    settings: Vec<Setting>,
}

/// The words of one parameter.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Setting {
    name: String,
    /// Its name for a reader who does not know the short one.
    label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    /// What an empty field means.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    empty: Option<String>,
    /// The words it takes, when only some are allowed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    choices: Vec<String>,
    /// What it changes.
    help: String,
}

static HELP: LazyLock<BTreeMap<String, Help>> = LazyLock::new(|| {
    serde_saphyr::from_str(include_str!("help.yaml")).expect("help.yaml is checked by a test")
});

/// A block type as `GET /api/blocks` sends it: the registry's row with its help.
#[derive(Serialize)]
pub struct BlockInfo {
    name: &'static str,
    group: &'static str,
    doc: &'static str,
    /// What the block is, for a reader who knows nothing about the field.
    about: &'static str,
    /// What it may be wired to.
    connects: &'static str,
    ports: &'static [Port],
    /// In the order of the help, so the params of one section stand together.
    params: Vec<ParamInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shape: Option<&'static str>,
}

#[derive(Serialize)]
struct ParamInfo {
    required: bool,
    kind: ParamKind,
    /// The title of the group it is shown in.
    section: &'static str,
    #[serde(flatten)]
    words: &'static Setting,
}

fn info(t: &'static BlockType) -> BlockInfo {
    let h = &HELP[t.name];
    let settings = (h.groups.iter()).flat_map(|g| g.settings.iter().map(move |s| (g, s)));
    let param = |(g, s): (&'static Group, &'static Setting)| {
        let p = t.params.iter().find(|p| p.name == s.name)?;
        Some(ParamInfo {
            required: p.required,
            kind: p.kind,
            section: &g.title,
            words: s,
        })
    };
    BlockInfo {
        name: t.name,
        group: t.group,
        doc: t.doc,
        about: &h.about,
        connects: &h.connects,
        ports: t.ports,
        params: settings.filter_map(param).collect(),
        shape: t.shape,
    }
}

/// Every block type with its help, in registry order.
pub fn catalog() -> Vec<BlockInfo> {
    registry().iter().map(info).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_covers_every_block_and_param_and_nothing_else() {
        let names = |i: &mut dyn Iterator<Item = &str>| {
            let mut v: Vec<String> = i.map(str::to_string).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(
            names(&mut HELP.keys().map(String::as_str)),
            names(&mut registry().iter().map(|t| t.name))
        );
        for t in registry() {
            let h = &HELP[t.name];
            let settings = || h.groups.iter().flat_map(|g| &g.settings);
            assert_eq!(
                names(&mut settings().map(|s| s.name.as_str())),
                names(&mut t.params.iter().map(|p| p.name)),
                "{}",
                t.name
            );
            let mut texts = settings().map(|s| &s.help).chain([&h.about, &h.connects]);
            assert!(texts.all(|s| s.ends_with('.')), "{}", t.name);
        }
        assert_eq!(catalog().len(), registry().len());
    }
}
