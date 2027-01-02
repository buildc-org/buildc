use crate::diag::{Issues, Source};
use crate::layout;
use crate::parse::schema::{check_doc, Arg, Kind, Node, Prop, Say};
use crate::parse::{kids, prop, string_arg, string_args, syntax_issue};
use crate::provenance::origins::quoted;
use kdl::KdlDocument;
use std::collections::BTreeMap;
use std::path::Path;

pub const FILE: &str = "buildc.lock.kdl";

#[rustfmt::skip]
const LOCKED: Node = Node::new("component",
    "One remote component that the build reads, by its path in its library.")
    .example("\"hardware/nvidia/cuda\" library=\"stable\" source=\"https://github.com/buildc-org/library\" pin=\"v2\" commit=\"0123456789abcdef0123456789abcdef01234567\" content=\"sha256:…\"").minimal()
    .arg(Arg::Str, Say::new("`component` needs the path of the component", "no path given",
        "`component \"browser\"`, the path in its library"))
    .unique(Say::new("`{}` is locked twice in one build", "a second entry would disagree",
        "a build holds one entry for each component; run `buildc generate` to rewrite the lock"))
    .props(&[
        Prop { name: "library", kind: Kind::Str,
            desc: "The library the build reads the component from, as `libraries` in `buildc.kdl` names it.",
            say: Say::new("`library` must be a string", "not a string", ""),
            missing: Say::new("a lock entry records no `library`", "library unknown", "run `buildc generate` to rewrite the lock") },
        Prop { name: "source", kind: Kind::Str,
            desc: "The Git repository that holds the component.",
            say: Say::new("`source` must be a string", "not a string", ""),
            missing: Say::new("a lock entry records no `source`", "repository unknown", "run `buildc generate` to rewrite the lock") },
        Prop { name: "pin", kind: Kind::Str,
            desc: "The `pin=` that the build's tree sets on the component. The entry applies only while the tree sets this pin.",
            say: Say::new("`pin` must be a string", "not a string", ""),
            missing: Say::NONE },
        Prop { name: "commit", kind: Kind::Str,
            desc: "The commit the build reads the component at.",
            say: Say::new("`commit` must be a string", "not a string", ""),
            missing: Say::new("a lock entry records no `commit`", "revision unknown", "run `buildc generate` to rewrite the lock") },
        Prop { name: "content", kind: Kind::Str,
            desc: "The hash of the component directory at that commit.",
            say: Say::new("`content` must be a string", "not a string", ""),
            missing: Say::new("a lock entry records no `content` hash", "nothing to compare against", "run `buildc generate` to rewrite the lock") },
    ], Say::new("unknown lock entry property `{}`", "not part of the schema",
        "a lock entry takes `library`, `source`, `pin`, `commit` and `content`"));

#[rustfmt::skip]
const BUILD: Node = Node::new("build", "The remote components of one build.")
    .example("\"build-name\"").minimal()
    .arg(Arg::Str, Say::new("`build` needs the name of a build", "no name given",
        "`build \"build-name\"`, a name in `builds` in `buildc.kdl`"))
    .unique(Say::new("`{}` is locked twice", "a second block would disagree",
        "the lock holds one block for each build; run `buildc generate` to rewrite it"))
    .children(&[LOCKED], Say::new("unknown node `{}` in a build's lock", "not part of the schema",
        "a build's lock holds one `component` entry for each remote component"));

#[rustfmt::skip]
const PLUGIN: Node = Node::new("plugin",
    "One plugin from a remote library, or one local plugin that names an image by its tag. The lock names a backend from another library by its path under the plugin, as `disk/bootc-anywhere`.")
    .example("\"plugin-name\" library=\"buildc\" source=\"https://github.com/buildc-org/library\" commit=\"0123456789abcdef0123456789abcdef01234567\" content=\"sha256:…\"").minimal()
    .arg(Arg::Str, Say::new("`plugin` needs the name of the plugin", "no name given",
        "`plugin \"plugin-name\"`, the name in its library"))
    .unique(Say::new("`{}` is locked twice", "a second entry would disagree",
        "the lock holds one entry for each plugin; run `buildc generate` to rewrite it"))
    .props(&[
        Prop { name: "library", kind: Kind::Str,
            desc: "The library that holds the plugin, as `libraries` in `buildc.kdl` names it. A plugin in the plugins folder of the repository has none.",
            say: Say::new("`library` must be a string", "not a string", ""),
            missing: Say::NONE },
        Prop { name: "source", kind: Kind::Str,
            desc: "The Git repository that holds a remote plugin.",
            say: Say::new("`source` must be a string", "not a string", ""),
            missing: Say::NONE },
        Prop { name: "commit", kind: Kind::Str,
            desc: "The commit that a remote plugin is read at.",
            say: Say::new("`commit` must be a string", "not a string", ""),
            missing: Say::NONE },
        Prop { name: "content", kind: Kind::Str,
            desc: "The hash of a remote plugin's directory at that commit, child plugins included.",
            say: Say::new("`content` must be a string", "not a string", ""),
            missing: Say::NONE },
    ], Say::new("unknown lock entry property `{}`", "not part of the schema",
        "a plugin entry takes `library`, `source`, `commit` and `content`"))
    .children(&[
        Node::new("image", "One image that the plugin or an enabled child runs.")
            .example("\"ghcr.io/example/tool:1\" digest=\"sha256:…\"")
            .arg(Arg::Str, Say::new("`image` needs a reference", "no image given", ""))
            .props(&[
                Prop { name: "digest", kind: Kind::Str,
                    desc: "The digest that the tag named when buildc last resolved it. Every run uses this digest.",
                    say: Say::new("`digest` must be a string", "not a string", ""),
                    missing: Say::NONE },
            ], Say::new("unknown image property `{}`", "not part of the schema",
                "a locked image takes `digest`")),
        Node::new("access", "The access of a remote plugin that the user agreed to.")
            .about("A child's entry starts with the child's name.")
            .example("\"writes out/\" \"kvm\" \"child: root\"")
            .arg(Arg::Strs, Say::new("`access` needs its entries", "no entry given", ""))
            .once("a plugin's lock holds one `access` list"),
    ], Say::new("unknown node `{}` in a plugin's lock", "not part of the schema",
        "a plugin's lock holds `image` entries and one `access` list"));

#[rustfmt::skip]
pub(crate) const LOCK_FILE: Node = Node::new("buildc.lock.kdl",
    "The commit and content hash of every remote component that each build reads and of every remote plugin.")
    .about("`buildc update` moves each unpinned remote component to the commit of its library \
        `version` and records the commit. `buildc generate` records an entry that is missing and \
        moves no entry. Every other command reads a remote component at the commit its entry \
        records. If the cache lacks that commit, as in a new clone, then the command fetches it.")
    .children(&[BUILD, PLUGIN], Say::new("unknown node `{}` in the lock", "not part of the schema",
        "the lock holds one `build` block for each build and one `plugin` entry for each remote plugin"))
    .notes(&[
        "The user does not edit the file. `buildc update` and `buildc generate` rewrite it from the builds.",
        "If a component's content at its commit no longer matches its entry, then every command \
         that reads the build refuses it.",
        "A component that `pin=` names at a commit stays at that commit. `buildc update` reads \
         a tag that `pin=` names again, and every other command reads the commit its entry \
         records.",
        "An entry recorded under another `pin=` does not apply, so the component counts as \
         unlocked until `buildc generate` records it.",
        "If a library's remote does not answer, then `buildc update` keeps the commit that the \
         cache holds and says so.",
        "A component of a local library has no entry, because the user edits it in place.",
        "A plugin entry applies to every build. Its `image` entries name the images that the \
         plugin and its enabled children run.",
        "`buildc update` resolves each image tag again and moves its digest when the tag has \
         moved. `buildc generate` resolves only a tag that the lock does not record. An image \
         that `plugin.kdl` names by its digest keeps that digest.",
        "If `buildc update` moves a remote plugin that asks for access outside its `access` \
         list, then `buildc update` asks the user to agree before writing the lock. Without a terminal, \
         `--agree` agrees. Without it, `buildc update --all` keeps that plugin at its entry \
         and moves the rest. `buildc update plugin` then refuses and changes nothing.",
        "`buildc generate` records a missing remote plugin entry with no `access` list. A \
         remote plugin runs no hook and no command while its `access` list lacks an entry that \
         its manifest asks for.",
        "A local plugin has an entry only when it names an image by its tag. The entry holds no \
         commit, content or access because the user edits a local plugin in place.",
    ]);

#[derive(Clone, Debug, PartialEq)]
pub struct Locked {
    pub path: String,
    pub library: String,
    pub source: String,
    pub pin: Option<String>,
    pub commit: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LockedPlugin {
    pub name: String,
    pub library: Option<String>,
    pub remote: Option<LockedRemote>,
    pub images: Vec<(String, Option<String>)>,
    pub access: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LockedRemote {
    pub source: String,
    pub commit: String,
    pub content: String,
}

impl LockedPlugin {
    pub fn digest(&self, image: &str) -> Option<String> {
        self.images
            .iter()
            .find(|(held, _)| held == image)
            .and_then(|(_, digest)| digest.clone())
    }

    fn at(&self) -> String {
        match &self.remote {
            Some(remote) => format!(" at {}", short(&remote.commit)),
            None => String::new(),
        }
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct Lock {
    pub builds: BTreeMap<String, Vec<Locked>>,
    pub plugins: Vec<LockedPlugin>,
}

impl Lock {
    pub fn read(root: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(root.join(FILE)) else {
            return Self::default();
        };
        let Ok(doc) = raw.parse::<KdlDocument>() else {
            return Self::default();
        };
        let mut builds = BTreeMap::new();
        for block in doc
            .nodes()
            .iter()
            .filter(|n| n.name().value() == BUILD.name)
        {
            let Some(build) = string_arg(block) else {
                continue;
            };
            let entries = kids(block)
                .iter()
                .filter(|n| n.name().value() == LOCKED.name)
                .filter_map(|node| {
                    Some(Locked {
                        path: string_arg(node)?.to_string(),
                        library: prop(node, "library")?.to_string(),
                        source: prop(node, "source")?.to_string(),
                        pin: prop(node, "pin").map(str::to_string),
                        commit: prop(node, "commit")?.to_string(),
                        content: prop(node, "content")?.to_string(),
                    })
                })
                .collect();
            builds.insert(build.to_string(), entries);
        }
        let plugins = doc
            .nodes()
            .iter()
            .filter(|n| n.name().value() == PLUGIN.name)
            .filter_map(|node| {
                let held = |key: &str| prop(node, key).map(str::to_string);
                let remote = match (held("source"), held("commit"), held("content")) {
                    (Some(source), Some(commit), Some(content)) => Some(LockedRemote {
                        source,
                        commit,
                        content,
                    }),
                    _ => None,
                };
                let named = |name: &'static str| {
                    kids(node)
                        .iter()
                        .filter(move |kid| kid.name().value() == name)
                };
                Some(LockedPlugin {
                    name: string_arg(node)?.to_string(),
                    library: held("library"),
                    remote,
                    images: named("image")
                        .filter_map(|kid| {
                            let digest = prop(kid, "digest").map(str::to_string);
                            Some((string_arg(kid)?.to_string(), digest))
                        })
                        .collect(),
                    access: named("access")
                        .flat_map(string_args)
                        .map(str::to_string)
                        .collect(),
                })
            })
            .collect();
        Self { builds, plugins }
    }

    pub fn plugin(&self, library: Option<&str>, name: &str) -> Option<&LockedPlugin> {
        self.plugins
            .iter()
            .find(|held| held.library.as_deref() == library && held.name == name)
    }

    pub fn find(
        &self,
        build: &str,
        library: &str,
        path: &str,
        pin: Option<&str>,
    ) -> Option<&Locked> {
        self.builds
            .get(build)?
            .iter()
            .find(|held| held.library == library && held.path == path && held.pin.as_deref() == pin)
    }

    pub fn most_recorded_commit(&self, library: &str, source: &str) -> Option<&str> {
        self.library_commit(library, source)
            .or_else(|| self.most_recorded(library, source, |_| true))
    }

    /// A component with its own pin does not move with its library.
    pub fn library_commit(&self, library: &str, source: &str) -> Option<&str> {
        self.most_recorded(library, source, |held| held.pin.is_none())
    }

    fn most_recorded(
        &self,
        library: &str,
        source: &str,
        counts: impl Fn(&Locked) -> bool,
    ) -> Option<&str> {
        let components = self
            .components()
            .filter(|held| held.library == library && held.source == source && counts(held))
            .map(|held| held.commit.as_str());
        let plugins = self
            .plugins
            .iter()
            .filter(|held| held.library.as_deref() == Some(library))
            .filter_map(|held| held.remote.as_ref())
            .filter(|remote| remote.source == source)
            .map(|remote| remote.commit.as_str());
        let mut entries: BTreeMap<&str, usize> = BTreeMap::new();
        for commit in components.chain(plugins) {
            *entries.entry(commit).or_default() += 1;
        }
        entries
            .into_iter()
            .max_by_key(|(_, count)| *count)
            .map(|(commit, _)| commit)
    }

    pub fn names_library(&self, library: &str) -> bool {
        self.components().any(|held| held.library == library)
            || self
                .plugins
                .iter()
                .any(|held| held.library.as_deref() == Some(library))
    }

    pub fn components(&self) -> impl Iterator<Item = &Locked> {
        self.builds.values().flatten()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        for (build, entries) in self.builds.iter().filter(|(_, held)| !held.is_empty()) {
            let mut entries = entries.clone();
            entries.sort_by(|a, b| (&a.path, &a.library).cmp(&(&b.path, &b.library)));
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("build {} {{\n", quoted(build)));
            for held in &entries {
                let pin = held
                    .pin
                    .as_deref()
                    .map(|pin| format!(" pin={}", quoted(pin)))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "    component {} library={} source={}{pin} commit={} content={}\n",
                    quoted(&held.path),
                    quoted(&held.library),
                    quoted(&held.source),
                    quoted(&held.commit),
                    quoted(&held.content),
                ));
            }
            out.push_str("}\n");
        }
        let mut plugins = self.plugins.clone();
        plugins.sort_by(|a, b| (&a.name, &a.library).cmp(&(&b.name, &b.library)));
        for held in &plugins {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("plugin {}", quoted(&held.name)));
            if let Some(library) = &held.library {
                out.push_str(&format!(" library={}", quoted(library)));
            }
            if let Some(remote) = &held.remote {
                out.push_str(&format!(
                    " source={} commit={} content={}",
                    quoted(&remote.source),
                    quoted(&remote.commit),
                    quoted(&remote.content),
                ));
            }
            if held.images.is_empty() && held.access.is_empty() {
                out.push('\n');
                continue;
            }
            out.push_str(" {\n");
            for (image, digest) in &held.images {
                let digest = digest
                    .as_deref()
                    .map(|digest| format!(" digest={}", quoted(digest)))
                    .unwrap_or_default();
                out.push_str(&format!("    image {}{digest}\n", quoted(image)));
            }
            if !held.access.is_empty() {
                let entries: Vec<String> = held.access.iter().map(|entry| quoted(entry)).collect();
                out.push_str(&format!("    access {}\n", entries.join(" ")));
            }
            out.push_str("}\n");
        }
        out
    }

    pub fn write(&self, root: &Path) -> Result<bool, String> {
        let path = root.join(FILE);
        let text = self.render();
        let held = std::fs::read_to_string(&path).ok();
        if held.as_deref() == Some(text.as_str()) || (held.is_none() && text.is_empty()) {
            return Ok(false);
        }
        match text.is_empty() {
            true => crate::init::remove(&path)?,
            false => crate::init::put(&path, &text)?,
        }
        Ok(true)
    }
}

fn remote(
    image: &crate::model::image::Image,
) -> impl Iterator<
    Item = (
        &crate::model::image::Entry,
        &crate::model::image::Held,
        &crate::model::image::Revision,
    ),
> {
    image.entries.iter().filter_map(|entry| {
        let held = entry.held.as_ref()?;
        Some((entry, held, held.remote.as_ref()?))
    })
}

pub fn of(list: &crate::model::image::List, before: &Lock, agreed: &[&str]) -> Lock {
    let builds = list
        .images
        .iter()
        .map(|image| {
            let entries = remote(image)
                .filter_map(|(entry, held, revision)| {
                    Some(Locked {
                        path: entry.path.clone(),
                        library: held.library.clone(),
                        source: revision.source.clone(),
                        pin: entry.pin.clone(),
                        commit: revision.commit.clone(),
                        content: content(&held.components.join(&entry.path))?,
                    })
                })
                .collect();
            (image.id.clone(), entries)
        })
        .collect();
    let plugins = list
        .plugins
        .iter()
        .flat_map(|enabled| {
            let name = enabled.plugin.name.as_str();
            // Only a plugin that this run follows takes the access that its manifest asks for.
            // Every other plugin keeps the access of its lock entry.
            let follows = agreed.contains(&name);
            let kept = |library: Option<&str>, name: &str| {
                before
                    .plugin(library, name)
                    .map(|held| held.access.clone())
                    .unwrap_or_default()
            };
            let access = match follows {
                true => enabled.own_access(),
                false => kept(enabled.library.as_deref(), name),
            };
            locked_plugin(enabled, access)
                .into_iter()
                .chain(locked_foreign(
                    enabled,
                    |library, path, asked| match follows {
                        true => asked,
                        false => kept(library, path),
                    },
                ))
                .collect::<Vec<_>>()
        })
        .collect();
    Lock { builds, plugins }
}

fn locked_plugin(enabled: &crate::plugin::Enabled, access: Vec<String>) -> Option<LockedPlugin> {
    let plugin = &enabled.plugin;
    let (remote, access) = match (&enabled.library, &enabled.revision) {
        (Some(_), Some(revision)) => {
            let remote = LockedRemote {
                source: revision.source.clone(),
                commit: revision.commit.clone(),
                content: content(&plugin.dir)?,
            };
            (Some(remote), access)
        }
        _ if plugin.tagged() => (None, Vec::new()),
        _ => return None,
    };
    Some(LockedPlugin {
        name: plugin.name.clone(),
        library: enabled.library.clone(),
        remote,
        images: enabled.own_images(),
        access,
    })
}

fn locked_foreign(
    enabled: &crate::plugin::Enabled,
    access: impl Fn(Option<&str>, &str, Vec<String>) -> Vec<String>,
) -> Vec<LockedPlugin> {
    enabled
        .foreign_backends
        .iter()
        .filter_map(|held| {
            let child = enabled
                .plugin
                .children
                .iter()
                .find(|child| child.name == held.name)?;
            let path = enabled.foreign_path(held);
            let remote = match (&held.library, &held.revision) {
                (Some(_), Some(revision)) => Some(LockedRemote {
                    source: revision.source.clone(),
                    commit: revision.commit.clone(),
                    content: content(&child.dir)?,
                }),
                _ if child.tagged() => None,
                _ => return None,
            };
            let asked = match remote {
                Some(_) => access(held.library.as_deref(), &path, child.access_entries()),
                None => Vec::new(),
            };
            Some(LockedPlugin {
                name: path,
                library: held.library.clone(),
                remote,
                images: child.locked_images(),
                access: asked,
            })
        })
        .collect()
}

pub fn record_plugin(
    root: &Path,
    enabled: &crate::plugin::Enabled,
) -> Result<Option<crate::create::Change>, String> {
    let held: Vec<LockedPlugin> = locked_plugin(enabled, enabled.own_access())
        .into_iter()
        .chain(locked_foreign(enabled, |_, _, asked| asked))
        .collect();
    recorded(root, held, &enabled.plugin.name)
}

pub fn record_foreign(
    root: &Path,
    enabled: &crate::plugin::Enabled,
    backend: &str,
) -> Result<Option<crate::create::Change>, String> {
    let held: Vec<LockedPlugin> = locked_foreign(enabled, |_, _, asked| asked)
        .into_iter()
        .filter(|held| held.name == format!("{}/{backend}", enabled.plugin.name))
        .collect();
    recorded(root, held, &format!("{}.{backend}", enabled.plugin.name))
}

fn recorded(
    root: &Path,
    held: Vec<LockedPlugin>,
    name: &str,
) -> Result<Option<crate::create::Change>, String> {
    if held.is_empty() {
        return Ok(None);
    }
    let existed = root.join(FILE).exists();
    let mut lock = Lock::read(root);
    lock.plugins.retain(|other| {
        !held
            .iter()
            .any(|new| (&other.library, &other.name) == (&new.library, &new.name))
    });
    lock.plugins.extend(held);
    if !lock.write(root)? {
        return Ok(None);
    }
    Ok(Some(match existed {
        true => crate::create::Change::Updated(format!("plugin `{name}` recorded")),
        false => crate::create::Change::Created,
    }))
}

pub fn record(
    root: &Path,
    list: &crate::model::image::List,
    agreed: &[&str],
) -> Result<Option<crate::create::Change>, String> {
    let existed = root.join(FILE).exists();
    let before = Lock::read(root);
    let lock = of(list, &before, agreed);
    let mut moved: Vec<String> = lock
        .builds
        .iter()
        .flat_map(|(build, entries)| {
            entries
                .iter()
                .filter(|entry| {
                    before.find(build, &entry.library, &entry.path, entry.pin.as_deref())
                        != Some(*entry)
                })
                .map(|entry| format!("`{}`", entry.path))
        })
        .chain(
            lock.plugins
                .iter()
                .filter(|held| before.plugin(held.library.as_deref(), &held.name) != Some(*held))
                .map(|held| format!("plugin `{}`", held.name)),
        )
        .collect();
    moved.sort();
    moved.dedup();
    if !lock.write(root)? {
        return Ok(None);
    }
    Ok(Some(match (existed, moved.is_empty()) {
        (false, _) => crate::create::Change::Created,
        (true, true) => crate::create::Change::Updated(String::new()),
        (true, false) => {
            crate::create::Change::Updated(format!("{} recorded", crate::said(&moved)))
        }
    }))
}

pub fn unhashable(list: &crate::model::image::List) -> Vec<String> {
    let mut out = Vec::new();
    for enabled in &list.plugins {
        let (Some(library), Some(revision)) = (&enabled.library, &enabled.revision) else {
            continue;
        };
        if content(&enabled.plugin.dir).is_none() {
            out.push(format!(
                "plugin `{}` from `{library}` at {} has content that cannot be hashed, and {FILE} \
                 cannot record it",
                enabled.plugin.name,
                short(&revision.commit)
            ));
        }
    }
    for image in &list.images {
        for (entry, held, revision) in remote(image) {
            if content(&held.components.join(&entry.path)).is_none() {
                out.push(format!(
                    "`{}` reads `{}` from `{}` at {}, whose content cannot be hashed, so {FILE} \
                     cannot record it",
                    image.id,
                    entry.path,
                    held.library,
                    short(&revision.commit)
                ));
            }
        }
    }
    out
}

pub fn unlocked(root: &Path, list: &crate::model::image::List) -> Vec<String> {
    let held = Lock::read(root);
    let now = of(list, &held, &[]);
    let mut out = unhashable(list);
    for plugin in &now.plugins {
        if held.plugin(plugin.library.as_deref(), &plugin.name) != Some(plugin) {
            out.push(format!(
                "{FILE} does not record plugin `{}` from {}{} as it is now; `buildc generate` records it",
                plugin.name,
                crate::resolve::library::plugin_source(
                    plugin.library.as_deref(),
                    list.root_library.as_deref()
                ),
                plugin.at()
            ));
        }
    }
    for enabled in &list.plugins {
        if let Some((said, help)) = enabled.refusal() {
            out.push(format!("{said}; {help}"));
        }
    }
    for (build, entries) in &now.builds {
        for entry in entries {
            if held.find(build, &entry.library, &entry.path, entry.pin.as_deref()) != Some(entry) {
                out.push(format!(
                    "{FILE} does not record `{}` that `{build}` reads from `{}` at {}; `buildc \
                     generate` records it",
                    entry.path,
                    entry.library,
                    short(&entry.commit)
                ));
            }
        }
    }
    out
}

/// Each call asks the remote of every locked library and every locked tag pin over the network.
/// One question serves every component that reads one library at one tag or at its version.
pub fn moved(root: &Path, list: &crate::model::image::List) -> Vec<String> {
    let lock = Lock::read(root);
    let mut asked: BTreeMap<(String, Option<String>, String), Vec<&str>> = BTreeMap::new();
    for image in &list.images {
        for (entry, held, revision) in remote(image) {
            if entry
                .pin
                .as_deref()
                .is_some_and(crate::collection::is_commit)
            {
                continue;
            }
            let Some(locked) =
                lock.find(&image.id, &held.library, &entry.path, entry.pin.as_deref())
            else {
                continue;
            };
            asked
                .entry((
                    held.library.clone(),
                    entry.pin.clone(),
                    revision.source.clone(),
                ))
                .or_default()
                .push(locked.commit.as_str());
        }
    }
    let mut out = Vec::new();
    for ((library, tag, url), locked) in asked {
        let selector = match &tag {
            Some(tag) => format!("refs/tags/{tag}"),
            None => match list
                .libraries
                .iter()
                .find(|held| held.name == library)
                .and_then(crate::model::remote::Collection::pin)
            {
                Some(pin) => pin.selector().to_string(),
                None => continue,
            },
        };
        let Some(remote) = crate::collection::remote_commit(root, &url, &selector) else {
            out.push(format!(
                "`{library}` could not be compared, because {url} did not answer for `{selector}`"
            ));
            continue;
        };
        if locked.iter().all(|commit| *commit == remote) {
            continue;
        }
        out.push(match &tag {
            Some(tag) => format!(
                "`{library}` is locked at {} for `pin=\"{tag}\"`, and the tag is at {} at the \
                 remote; `buildc update` moves the components that pin it",
                crate::said(&dedup(&locked)),
                short(&remote)
            ),
            None => format!(
                "`{library}` is locked at {}, and its `{selector}` is at {} at the remote; `buildc \
                 update` moves the unpinned components",
                crate::said(&dedup(&locked)),
                short(&remote)
            ),
        });
    }
    out
}

fn dedup(commits: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for commit in commits {
        let commit = short(commit);
        if !out.contains(&commit) {
            out.push(commit);
        }
    }
    out
}

pub(crate) fn short(commit: &str) -> String {
    commit.chars().take(12).collect()
}

pub fn content(dir: &Path) -> Option<String> {
    crate::provenance::origins::hash(dir).map(|hash| format!("sha256:{hash}"))
}

pub fn check(root: &Path, issues: &mut Issues) {
    let path = root.join(FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    let src = Source::new(FILE, raw.clone());
    match raw.parse::<KdlDocument>() {
        Ok(doc) => check_doc(&doc, &LOCK_FILE, &src, issues),
        Err(err) => issues.push(syntax_issue(&err, FILE, &src)),
    }
}

pub(crate) fn mismatch(build: &str, held: &Locked, found: Option<&str>) -> String {
    let said = match found {
        Some(found) => format!("its content is {found}"),
        None => "its content cannot be hashed".to_string(),
    };
    format!(
        "`{build}` locks `{}` from `{}` at {} with content {}, and {said}; the cached tree of {} \
         at that commit differs from what was recorded, so remove `{}` and run the command again \
         to fetch it",
        held.path,
        held.library,
        held.commit,
        held.content,
        held.source,
        layout::SOURCES_CACHE
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locked(path: &str) -> Locked {
        Locked {
            path: path.into(),
            library: "stable".into(),
            source: "https://github.com/buildc-org/library".into(),
            pin: None,
            commit: "a".repeat(40),
            content: "sha256:abc".into(),
        }
    }

    #[test]
    fn a_written_lock_reads_back_as_what_was_written() {
        let root = std::env::temp_dir().join(format!("buildc-repo-lock-{}", std::process::id()));
        let mut lock = Lock::default();
        lock.builds.insert(
            "workstation".into(),
            vec![locked("browser"), locked("apps/editor")],
        );
        let pinned = Locked {
            pin: Some("v2".into()),
            ..locked("browser")
        };
        lock.builds.insert("server".into(), vec![pinned.clone()]);
        assert_eq!(lock.write(&root), Ok(true));
        assert_eq!(lock.write(&root), Ok(false));

        let read = Lock::read(&root);
        assert_eq!(read.builds["workstation"].len(), 2);
        assert_eq!(
            read.find("server", "stable", "browser", Some("v2")),
            Some(&pinned)
        );
        assert_eq!(read.find("server", "stable", "browser", None), None);
        assert_eq!(read.find("server", "testing", "browser", Some("v2")), None);
        let mut issues = Issues::default();
        check(&root, &mut issues);
        assert!(issues.is_empty(), "{}", issues.plain());
        let text = std::fs::read_to_string(root.join(FILE)).unwrap();
        let (_, workstation) = text.split_once("build \"workstation\"").unwrap();
        assert!(
            workstation.find("apps/editor") < workstation.find("\"browser\""),
            "{text}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_empty_lock_is_removed() {
        let root =
            std::env::temp_dir().join(format!("buildc-repo-lock-empty-{}", std::process::id()));
        let mut lock = Lock::default();
        lock.builds
            .insert("workstation".into(), vec![locked("browser")]);
        lock.write(&root).unwrap();
        lock.builds.insert("workstation".into(), Vec::new());
        assert_eq!(lock.write(&root), Ok(true));
        assert!(!root.join(FILE).exists());
        assert_eq!(Lock::default().write(&root), Ok(false));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_most_recorded_commit_counts_one_library_at_one_source() {
        let at = |library: &str, source: &str, commit: char| Locked {
            library: library.into(),
            source: source.into(),
            commit: commit.to_string().repeat(40),
            ..locked("browser")
        };
        let mut lock = Lock::default();
        lock.builds.insert(
            "workstation".into(),
            vec![
                at("stable", "here", 'a'),
                at("stable", "here", 'a'),
                at("stable", "here", 'b'),
                at("stable", "there", 'c'),
                at("stable", "there", 'c'),
                at("stable", "there", 'c'),
                at("testing", "here", 'd'),
                at("testing", "here", 'd'),
                at("testing", "here", 'd'),
            ],
        );
        let commit = "a".repeat(40);
        assert_eq!(
            lock.most_recorded_commit("stable", "here"),
            Some(commit.as_str())
        );
    }

    #[test]
    fn a_component_with_its_own_pin_does_not_set_the_library_commit() {
        let at = |pin: Option<&str>, commit: char| Locked {
            pin: pin.map(Into::into),
            commit: commit.to_string().repeat(40),
            ..locked("browser")
        };
        let mut lock = Lock::default();
        lock.builds.insert(
            "workstation".into(),
            vec![at(Some("v1"), 'a'), at(Some("v1"), 'a'), at(None, 'b')],
        );
        let Locked {
            library, source, ..
        } = at(None, 'b');
        let (pinned, unpinned) = ("a".repeat(40), "b".repeat(40));
        for commit in [
            lock.library_commit(&library, &source),
            lock.most_recorded_commit(&library, &source),
        ] {
            assert_eq!(commit, Some(unpinned.as_str()));
        }
        lock.builds
            .insert("workstation".into(), vec![at(Some("v1"), 'a')]);
        assert_eq!(lock.library_commit(&library, &source), None);
        assert_eq!(
            lock.most_recorded_commit(&library, &source),
            Some(pinned.as_str())
        );
    }

    #[test]
    fn a_component_or_a_plugin_records_its_library() {
        let mut lock = Lock {
            plugins: vec![LockedPlugin {
                name: "vm".into(),
                library: Some("plugins".into()),
                remote: None,
                images: Vec::new(),
                access: Vec::new(),
            }],
            ..Lock::default()
        };
        lock.builds
            .insert("workstation".into(), vec![locked("browser")]);
        assert!(lock.names_library("stable"));
        assert!(lock.names_library("plugins"));
        assert!(!lock.names_library("testing"));
    }

    #[test]
    fn an_entry_without_its_commit_is_reported() {
        let root =
            std::env::temp_dir().join(format!("buildc-repo-lock-bad-{}", std::process::id()));
        crate::init::put(
            &root.join(FILE),
            "build \"w\" {\n    component \"browser\" library=\"stable\" source=\"x\" content=\"sha256:0\"\n}\n",
        )
        .unwrap();
        let mut issues = Issues::default();
        check(&root, &mut issues);
        assert!(
            issues.plain().contains("records no `commit`"),
            "{}",
            issues.plain()
        );
        assert_eq!(Lock::read(&root).builds["w"], Vec::new());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_local_plugin_entry_reads_back_with_its_digest_and_without_a_commit() {
        let root =
            std::env::temp_dir().join(format!("buildc-repo-lock-local-{}", std::process::id()));
        let digest = format!("sha256:{}", "1".repeat(64));
        let pinned = format!("quay.io/example/qemu@sha256:{}", "2".repeat(64));
        let lock = Lock {
            plugins: vec![
                LockedPlugin {
                    name: "disk".into(),
                    library: None,
                    remote: None,
                    images: vec![
                        ("ghcr.io/me/disk:1".into(), Some(digest.clone())),
                        (pinned.clone(), None),
                    ],
                    access: Vec::new(),
                },
                LockedPlugin {
                    name: "vm".into(),
                    library: Some("stable".into()),
                    remote: Some(LockedRemote {
                        source: "https://example.invalid/plugins".into(),
                        commit: "a".repeat(40),
                        content: "sha256:0".into(),
                    }),
                    images: Vec::new(),
                    access: vec!["kvm".into(), "qemu: writes out/".into()],
                },
            ],
            ..Lock::default()
        };
        lock.write(&root).unwrap();
        let read = Lock::read(&root);
        let mut issues = Issues::default();
        check(&root, &mut issues);
        let text = std::fs::read_to_string(root.join(FILE)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(read, lock, "{text}");
        let local = read.plugin(None, "disk").unwrap();
        assert_eq!(local.digest("ghcr.io/me/disk:1"), Some(digest));
        assert_eq!(local.digest(&pinned), None);
        assert_eq!(read.plugin(Some("stable"), "disk"), None);
    }

    #[test]
    fn plugins_render_in_name_order_apart_and_each_is_found_by_its_library_and_name() {
        let locked = |name: &str| LockedPlugin {
            name: name.to_string(),
            library: Some("stable".to_string()),
            remote: Some(LockedRemote {
                source: "https://example.invalid/plugins".to_string(),
                commit: "a".repeat(40),
                content: "sha256:0".to_string(),
            }),
            images: Vec::new(),
            access: Vec::new(),
        };
        let lock = Lock {
            plugins: vec![locked("vm"), locked("disk")],
            ..Lock::default()
        };
        assert_eq!(lock.plugin(Some("stable"), "vm"), Some(&lock.plugins[0]));
        assert_eq!(lock.plugin(Some("other"), "vm"), None);
        let line = |name: &str| {
            format!(
                "plugin \"{name}\" library=\"stable\" source=\"https://example.invalid/plugins\" commit=\"{}\" content=\"sha256:0\"\n",
                "a".repeat(40)
            )
        };
        assert_eq!(lock.render(), format!("{}\n{}", line("disk"), line("vm")));
    }
}
