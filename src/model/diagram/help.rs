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
    params: BTreeMap<String, String>,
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
    params: Vec<ParamInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shape: Option<&'static str>,
}

#[derive(Serialize)]
struct ParamInfo {
    name: &'static str,
    required: bool,
    kind: ParamKind,
    /// What the parameter changes.
    help: &'static str,
}

fn info(t: &'static BlockType) -> BlockInfo {
    let h = &HELP[t.name];
    let param = |p: &'static super::ParamSpec| ParamInfo {
        name: p.name,
        required: p.required,
        kind: p.kind,
        help: &h.params[p.name],
    };
    BlockInfo {
        name: t.name,
        group: t.group,
        doc: t.doc,
        about: &h.about,
        connects: &h.connects,
        ports: t.ports,
        params: t.params.iter().map(param).collect(),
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
            assert_eq!(
                names(&mut h.params.keys().map(String::as_str)),
                names(&mut t.params.iter().map(|p| p.name)),
                "{}",
                t.name
            );
            let mut texts = h.params.values().chain([&h.about, &h.connects]);
            assert!(texts.all(|s| s.ends_with('.')), "{}", t.name);
        }
        assert_eq!(catalog().len(), registry().len());
    }
}
