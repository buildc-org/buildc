use crate::model::remote::Collection;
use crate::parse::component::Summary;
use crate::parse::disk::Disk;
use crate::{layout, parse};
use std::collections::BTreeSet;
use std::path::Path;

pub struct Provider {
    pub owner: Option<String>,
    pub name: String,
    pub here: bool,
    pub declares: Summary,
}

impl Provider {
    pub fn qualified(&self) -> String {
        match &self.owner {
            Some(owner) => format!("{owner}/{}", self.name),
            None => self.name.clone(),
        }
    }

    pub fn about(&self) -> String {
        let requires = format!("(requires {})", self.declares.requires.join(", "));
        match (
            self.declares.description.is_empty(),
            self.declares.requires.is_empty(),
        ) {
            (_, true) => self.declares.description.clone(),
            (true, false) => requires,
            (false, false) => format!("{} {requires}", self.declares.description),
        }
    }
}

pub struct Index {
    held: Vec<Provider>,
    plugins: Vec<Provider>,
    unread: Vec<Unread>,
    sourced: bool,
    unreached: Option<String>,
}

pub struct Unread {
    pub name: String,
    pub remote: bool,
}

impl Index {
    pub fn local(root: &Path, sources: &[Collection], disk: &Disk) -> Self {
        Self {
            held: own(root, disk),
            plugins: Vec::new(),
            unread: Vec::new(),
            sourced: !sources.is_empty(),
            unreached: None,
        }
    }

    pub fn scan(root: &Path, sources: &[Collection], disk: &Disk, fetch: bool) -> Self {
        let mut out = own(root, disk);
        let fetched = catalog(root, sources, fetch);
        let unreached = fetched.as_ref().err().cloned();
        let reached = fetched.is_ok();
        let found = fetched
            .or_else(|_| catalog(root, sources, false))
            .unwrap_or_default();
        out.extend(found);
        Self {
            held: out,
            plugins: Vec::new(),
            unreached,
            unread: match fetch && reached {
                true => Vec::new(),
                false => sources
                    .iter()
                    .filter(|collection| {
                        !crate::collection::cached(root, collection)
                            .is_some_and(|dir| crate::layout::library_components(&dir).is_dir())
                    })
                    .map(|collection| Unread {
                        name: collection.name.clone(),
                        remote: matches!(collection.at, crate::model::remote::At::Git(_)),
                    })
                    .collect(),
            },
            sourced: !sources.is_empty(),
        }
    }

    pub fn unread(&self) -> &[Unread] {
        &self.unread
    }

    pub fn unreached(&self) -> Option<&str> {
        self.unreached.as_deref()
    }

    pub fn sourced(&self) -> bool {
        self.sourced
    }

    pub fn matching(&self, path: &str) -> Vec<&Provider> {
        let matching: Vec<&Provider> = self
            .held
            .iter()
            .filter(|provider| provider.qualified() == path || provider.name == path)
            .collect();
        // A component this repository holds wins, as `add component` chooses it.
        let local: Vec<&Provider> = matching
            .iter()
            .copied()
            .filter(|provider| provider.here)
            .collect();
        match local.is_empty() {
            true => matching,
            false => local,
        }
    }

    pub fn unsearched(&self) -> String {
        if let Some(why) = &self.unreached {
            return format!("A declared library could not be read. Nothing searched it: {why}");
        }
        let named: Vec<String> = self
            .unread
            .iter()
            .map(|held| format!("`{}`", held.name))
            .collect();
        let remote = self.unread.iter().any(|held| held.remote);
        let local = self.unread.iter().any(|held| !held.remote);
        let fetch = |plural: bool| match (remote, local) {
            (true, false) if plural => ": `buildc generate` fetches them",
            (true, false) => ": `buildc generate` fetches it",
            (false, true) => {
                ": a local library is a folder of this repository. Check its `source` path"
            }
            (true, true) => {
                ": `buildc generate` fetches the remote libraries; a local library is a folder of \
                 this repository"
            }
            (false, false) => "",
        };
        match named.len() {
            0 => String::new(),
            1 => format!(
                "The {} library is declared and nothing read it{}",
                named.join(", "),
                fetch(false)
            ),
            _ => format!(
                "The {} libraries are declared and nothing read them{}",
                named.join(", "),
                fetch(true)
            ),
        }
    }

    pub fn of(&self, capability: &str) -> Vec<&Provider> {
        providing(&self.held, capability)
    }

    pub fn plugins_of(&self, capability: &str) -> Vec<&Provider> {
        self.plugins
            .iter()
            .filter(|held| {
                held.declares
                    .provides
                    .iter()
                    .any(|name| crate::resolve::meets(name, capability))
            })
            .collect()
    }

    pub fn add_plugins(
        &mut self,
        plugins: &[(Option<String>, crate::plugin::Plugin)],
        root_library: Option<&str>,
    ) {
        for (library, plugin) in plugins {
            // Only an extension provides a capability here. A backend provides one only when `buildc.kdl` names that backend.
            let provides = std::iter::once(plugin)
                .chain(plugin.extensions())
                .flat_map(|held| held.provides.iter().cloned())
                .collect();
            self.plugins.push(Provider {
                owner: Some(
                    library
                        .as_deref()
                        .unwrap_or(crate::resolve::library::own_library(root_library))
                        .to_string(),
                ),
                name: plugin.name.clone(),
                here: library.is_none(),
                declares: Summary {
                    provides,
                    ..Summary::default()
                },
            });
        }
    }

    pub fn fitting(&self, capability: &str, present: &[impl AsRef<str>]) -> Vec<&Provider> {
        self.of(capability)
            .into_iter()
            .filter(|held| crate::resolve::targets(&held.declares.targets, present))
            // A base provides capabilities like any other component. An image holds one base. A base therefore never fits as the provider of a capability.
            .filter(|held| {
                !held
                    .declares
                    .provides
                    .iter()
                    .any(|name| name == crate::parse::component::BASE_IMAGE)
            })
            .collect()
    }

    pub fn first_fitting(
        &self,
        capability: &str,
        present: &[impl AsRef<str>],
    ) -> Option<&Provider> {
        self.fitting(capability, present).into_iter().next()
    }

    pub fn declaring_key(&self, kind: &str) -> Vec<&Provider> {
        self.held
            .iter()
            .filter(|held| held.declares.keys.iter().any(|has| has == kind))
            .collect()
    }

    pub fn claiming(&self, numbers: &BTreeSet<String>) -> Vec<&Provider> {
        self.held
            .iter()
            .filter(|held| {
                held.declares
                    .satisfies
                    .iter()
                    .any(|number| numbers.contains(number))
            })
            .collect()
    }

    pub fn holders(&self, name: &str) -> usize {
        self.held.iter().filter(|held| held.name == name).count()
    }

    pub fn at(&self, dir: &str) -> Option<&Provider> {
        self.held
            .iter()
            .find(|held| held.owner.is_none() && held.name == dir)
    }
}

pub fn catalog(root: &Path, sources: &[Collection], fetch: bool) -> Result<Vec<Provider>, String> {
    let mut listed: Vec<Provider> = Vec::new();
    for collection in sources {
        let tree = match fetch {
            true => crate::collection::tree(root, collection)?,
            false => match crate::collection::cached(root, collection) {
                Some(dir) => dir,
                None => continue,
            },
        };
        let tree = crate::layout::library_components(&tree);
        if let Err(err) = std::fs::read_dir(&tree) {
            if !fetch {
                continue;
            }
            return Err(format!("`{}`: {}: {err}", collection.name, tree.display()));
        }
        for name in crate::collection::members(&tree) {
            listed.push(Provider {
                owner: Some(collection.name.clone()),
                declares: crate::parse::component::summary(
                    &layout::manifest_at(&tree.join(&name)),
                    &name,
                ),
                name,
                here: false,
            });
        }
    }
    listed.sort_by(|a, b| (&a.name, &a.owner).cmp(&(&b.name, &b.owner)));
    Ok(listed)
}

fn own(root: &Path, disk: &Disk) -> Vec<Provider> {
    disk.components()
        .map(|dir| Provider {
            owner: None,
            name: dir.to_string(),
            here: true,
            declares: parse::component::summary(&layout::manifest(root, dir), dir),
        })
        .collect()
}

fn providing<'a>(held: &'a [Provider], capability: &str) -> Vec<&'a Provider> {
    held.iter()
        .filter(|held| {
            crate::resolve::answers(
                &held.name,
                held.declares.provides.iter().map(String::as_str),
                capability,
            )
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_unsearched_note_names_each_library_and_its_fix() {
        let index = |unread: &[(&str, bool)], unreached: Option<&str>| Index {
            held: Vec::new(),
            plugins: Vec::new(),
            unread: unread
                .iter()
                .map(|(name, remote)| Unread {
                    name: name.to_string(),
                    remote: *remote,
                })
                .collect(),
            sourced: true,
            unreached: unreached.map(str::to_string),
        };
        assert_eq!(index(&[], None).unsearched(), "");
        assert!(index(&[("one", true)], None)
            .unsearched()
            .starts_with("The `one` library is declared"));
        assert!(index(&[("one", true), ("two", true)], None)
            .unsearched()
            .starts_with("The `one`, `two` libraries are declared"));
        assert!(index(&[("one", true), ("two", true)], None)
            .unsearched()
            .contains("fetches them"));
        assert!(index(&[("one", true)], Some("offline"))
            .unsearched()
            .ends_with("Nothing searched it: offline"));
        assert!(index(&[("mine", false)], None)
            .unsearched()
            .contains("a local library is a folder of this repository"));
    }

    pub(crate) fn two_providers(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("buildc-providers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("components/both/component.kdl"),
            "schema-version 1\n\ntargets \"fedora\"\n\nprovides \"x\" \"y\"\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("components/other/component.kdl"),
            "schema-version 1\n\ntargets \"fedora\"\n\nprovides \"y\"\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn an_entry_finds_the_component_it_names() {
        let root = two_providers("at");
        let index = Index::local(&root, &[], &Disk::scan(&root));
        let found = index.at("other").map(|held| held.name.as_str());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, Some("other"));
    }
}
