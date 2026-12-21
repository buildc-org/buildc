use crate::emit::{Part, Table};
use crate::plugin::{Enabled, Plugin};
use common::json::Json;

pub const PREFIX: &str = "plugin:";

pub struct Why<'a> {
    enabled: &'a Enabled,
    root_library: Option<&'a str>,
    host: super::Confinement,
    backends: Vec<(String, Vec<String>)>,
}

pub fn of<'a>(list: &'a crate::model::image::List, name: &str) -> Option<Why<'a>> {
    let enabled = list
        .plugins
        .iter()
        .find(|enabled| enabled.plugin.name == name)?;
    Some(Why {
        enabled,
        root_library: list.root_library.as_deref(),
        host: super::Confinement::of_host(),
        backends: super::backends_by_option(
            &enabled.plugin,
            &enabled.foreign_backends,
            enabled.library.as_deref(),
            &list.resolver,
            list.schema_version,
            &list.repo_src,
        ),
    })
}

fn images(plugin: &Plugin) -> impl Iterator<Item = (&str, &str, &Option<String>)> {
    std::iter::once(plugin)
        .chain(&plugin.children)
        .filter_map(|held| Some((held.name.as_str(), held.run.as_ref()?)))
        .flat_map(|(name, run)| {
            std::iter::once((name, run.image.as_str(), &run.digest)).chain(
                run.uses
                    .iter()
                    .map(move |used| (name, used.image.as_str(), &used.digest)),
            )
        })
}

fn digest(image: &str, digest: &Option<String>) -> String {
    match (
        image == crate::parse::plugin::TARGET_IMAGE,
        super::digested(image),
        digest,
    ) {
        (true, _, _) => "the build that the command names".into(),
        (false, true, _) => "named in plugin.kdl".into(),
        (false, false, Some(digest)) => digest.clone(),
        (false, false, None) => "not recorded; `buildc generate` records it".into(),
    }
}

impl Why<'_> {
    pub fn parts(&self) -> Vec<Part> {
        let enabled = self.enabled;
        let plugin = &enabled.plugin;
        let mut out = vec![Part::Heading(format!("{PREFIX}{}", plugin.name))];
        if !plugin.description.is_empty() {
            out.push(Part::Text(plugin.description.clone()));
        }
        out.push(Part::Heading("Where it comes from".into()));
        out.push(Part::Text(format!(
            "Version {} from {}, {}. Licence {}.",
            plugin.version.as_deref().unwrap_or("undeclared"),
            crate::resolve::library::plugin_source(enabled.library.as_deref(), self.root_library),
            enabled.origin(),
            plugin.licence.as_deref().unwrap_or("undeclared"),
        )));
        if !plugin.targets.is_empty() {
            out.push(Part::Text(format!(
                "It serves only a target that provides {}.",
                plugin.targets_listed()
            )));
        }
        let images: Vec<(Vec<String>, bool)> = images(plugin)
            .map(|(name, image, held)| {
                (
                    vec![name.to_string(), image.to_string(), digest(image, held)],
                    false,
                )
            })
            .collect();
        if !images.is_empty() {
            out.push(Part::Table(Table {
                title: "Images".into(),
                header: &["Plugin", "Image", "Digest"],
                rows: images,
            }));
        }
        let access: Vec<(Vec<String>, bool)> = super::add::access_rows(plugin, self.host)
            .into_iter()
            .map(|row| (row, false))
            .collect();
        out.push(Part::Heading("Access".into()));
        out.push(Part::Text(super::add::intro(plugin, !access.is_empty())));
        if !access.is_empty() {
            out.push(Part::Table(Table {
                title: String::new(),
                header: &["Container", "Permission", "Description"],
                rows: access,
            }));
        }
        let unagreed = &self.enabled.unagreed;
        if !unagreed.is_empty() {
            out.push(Part::Text(format!(
                "buildc.lock.kdl records no agreement to {}. `buildc update plugin {}` asks for it.",
                crate::said(unagreed),
                plugin.name
            )));
        }
        if !plugin.children.is_empty() {
            out.push(Part::Heading("Children".into()));
            out.push(Part::Text(self.roles().join(", ")));
        }
        if !self.backends.is_empty() {
            out.push(Part::Heading("Backends by option".into()));
            for (option, found) in &self.backends {
                out.push(Part::Text(format!("`{option}`: {}", found.join(", "))));
            }
        }
        out
    }

    fn roles(&self) -> Vec<String> {
        let enabled = self.enabled;
        let backends = enabled.plugin.backends();
        enabled
            .plugin
            .children
            .iter()
            .map(|child| {
                let mut said = vec![match backends.contains(&child.name.as_str()) {
                    true => "backend",
                    false => "extension",
                }];
                if child.private {
                    said.push("private");
                }
                if enabled.active.contains(&child.name) {
                    said.push("enabled");
                }
                format!("{} ({})", child.name, said.join(", "))
            })
            .collect()
    }

    pub fn markdown(&self) -> String {
        crate::emit::why::markdown(&self.parts())
    }

    pub fn json(&self) -> Json {
        let enabled = self.enabled;
        let plugin = &enabled.plugin;
        Json::object([
            ("plugin", Json::string(&plugin.name)),
            ("description", Json::string(&plugin.description)),
            ("version", Json::optional(plugin.version.clone())),
            ("licence", Json::optional(plugin.licence.clone())),
            ("library", Json::optional(enabled.library.clone())),
            ("origin", Json::string(enabled.origin())),
            (
                "images",
                Json::array(images(plugin).map(|(name, image, held)| {
                    let pinned = super::pinned(image, held.as_deref());
                    Json::object([
                        ("plugin", Json::string(name)),
                        ("image", Json::string(image)),
                        (
                            "digest",
                            Json::optional(pinned.and_then(|pinned| {
                                pinned
                                    .rsplit_once('@')
                                    .map(|(_, digest)| digest.to_string())
                            })),
                        ),
                    ])
                })),
            ),
            ("targets", Json::strings(plugin.targets.iter().cloned())),
            ("access", Json::strings(plugin.access_entries())),
            (
                "unagreed",
                Json::strings(self.enabled.unagreed.iter().cloned()),
            ),
            ("children", Json::strings(self.roles())),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::image::Revision;
    use crate::plugin::{probe, Access};

    fn remote(plugin: crate::plugin::Plugin) -> Enabled {
        Enabled {
            plugin,
            library: Some("stable".into()),
            pin: None,
            revision: Some(Revision {
                source: "https://example.invalid/plugins".into(),
                commit: "a".repeat(40),
            }),
            env: Vec::new(),
            options: Vec::new(),
            parent_on: true,
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: Vec::new(),
        }
    }

    #[test]
    fn the_access_table_names_a_child_under_its_plugin_and_the_confinement_that_it_leaves() {
        let mut plugin = probe(Access::default(), false);
        let mut child = probe(Access::default(), false);
        child.name = "qemu".into();
        child.access.display = true;
        plugin.children.push(child);
        let enabled = remote(plugin);
        let why = Why {
            enabled: &enabled,
            root_library: None,
            host: crate::plugin::Confinement {
                selinux: true,
                apparmor: false,
            },
            backends: Vec::new(),
        };
        let said = why.markdown();
        assert!(
            said.contains("The probe plugin containers require the following permissions:"),
            "{said}"
        );
        assert!(
            said.contains("| probe.qemu | display | opens a window on the display of the user |"),
            "{said}"
        );
        assert!(
            said.contains("|  | selinux off | runs outside the host's SELinux confinement. SELinux does not let a confined container open a window on the desktop. |"),
            "{said}"
        );
    }

    #[test]
    fn a_remote_plugin_names_the_access_that_its_lock_entry_does_not_hold() {
        let mut plugin = probe(
            Access {
                network: true,
                kvm: true,
                ..Access::default()
            },
            false,
        );
        let mut child = probe(Access::default(), false);
        child.name = "qemu".into();
        child.access.display = true;
        plugin.children.push(child);
        let mut enabled = remote(plugin);
        enabled.unagreed = vec!["kvm".into(), "qemu: display".into()];
        let why = Why {
            enabled: &enabled,
            root_library: None,
            host: crate::plugin::Confinement::default(),
            backends: Vec::new(),
        };
        let said = why.markdown();
        assert!(
            said.contains("buildc.lock.kdl records no agreement to kvm and qemu: display."),
            "{said}"
        );
        assert!(
            said.contains("|  | kvm | uses the hardware virtualisation of this host |"),
            "{said}"
        );
        assert!(said.contains("## Children\n\nqemu (extension)\n"), "{said}");
        let mut agreed = enabled;
        agreed.unagreed.clear();
        let local = Why {
            enabled: &agreed,
            root_library: None,
            host: crate::plugin::Confinement::default(),
            backends: Vec::new(),
        };
        assert!(!local.markdown().contains("records no agreement"));
    }

    #[test]
    fn a_plugin_names_the_targets_that_it_serves() {
        let mut plugin = probe(Access::default(), false);
        plugin.targets = vec!["lineage/fedora".to_string(), "distro/centos".to_string()];
        let enabled = remote(plugin);
        let why = Why {
            enabled: &enabled,
            root_library: None,
            host: crate::plugin::Confinement {
                selinux: true,
                apparmor: false,
            },
            backends: Vec::new(),
        };
        let said = why.markdown();
        assert!(
            said.contains(
                "It serves only a target that provides `lineage/fedora` or `distro/centos`."
            ),
            "{said}"
        );
        assert_eq!(
            common::json::strings(&why.json(), "targets"),
            ["lineage/fedora", "distro/centos"]
        );
    }
}
