pub mod collect;
pub mod graph;
pub mod imports;
pub mod library;
pub mod name;
pub mod options;
pub mod order;
pub mod overlay;
pub mod workflow;

use collect::Collection;

pub fn targets(declared: &[String], present: &[impl AsRef<str>]) -> bool {
    declared.is_empty()
        || declared
            .iter()
            .any(|target| present.iter().any(|has| meets(has.as_ref(), target)))
}

pub fn meets(declared: &str, required: &str) -> bool {
    declared
        .strip_prefix(required)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn answers<'a>(
    path: &str,
    mut provides: impl Iterator<Item = &'a str>,
    required: &str,
) -> bool {
    path == required || provides.any(|has| meets(has, required))
}

pub struct Resolved {
    pub shipped: overlay::Index,
    pub collected: Collection,
    pub hashes: std::collections::BTreeMap<String, String>,
    pub scap: Option<crate::scap::pinned::Measured>,
    pub clones: Vec<crate::provenance::build::Cloned>,
}
