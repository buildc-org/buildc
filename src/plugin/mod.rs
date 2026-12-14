use crate::diag::{Issue, Issues, Source, Span};
use crate::model::image::{is_name, Revision};
use crate::model::options::{check_values, env_name, env_value, Opt, OptType, Setting, Value};
use crate::resolve::library::{Libraries, Unresolved};
use std::path::PathBuf;

pub mod add;
pub mod command;
pub mod container;
pub mod hook;
pub mod why;

pub struct Plugin {
    pub name: String,
    pub dir: PathBuf,
    pub description: String,
    pub version: Option<String>,
    pub licence: Option<String>,
    pub provides: Vec<String>,
    pub requires: Vec<Requirement>,
    pub private: bool,
    pub run: Option<Run>,
    pub access: Access,
    pub hooks: Vec<Hook>,
    pub options: Vec<Opt>,
    pub env_names: Vec<(String, String)>,
    pub commands: Vec<Command>,
    pub children: Vec<Plugin>,
}

impl Plugin {
    fn runs(&self) -> impl Iterator<Item = &Run> {
        std::iter::once(self)
            .chain(&self.children)
            .filter_map(|plugin| plugin.run.as_ref())
    }

    fn runs_mut(&mut self) -> impl Iterator<Item = &mut Run> {
        std::iter::once(&mut self.run)
            .chain(self.children.iter_mut().map(|child| &mut child.run))
            .flatten()
    }

    pub fn images(&self) -> Vec<String> {
        self.runs()
            .filter(|run| run.image != crate::parse::plugin::TARGET_IMAGE)
            .filter_map(Run::pinned)
            .collect()
    }

    pub fn locked_images(&self) -> Vec<(String, Option<String>)> {
        self.runs()
            .filter(|run| run.image != crate::parse::plugin::TARGET_IMAGE)
            .map(|run| (run.image.clone(), run.digest.clone()))
            .collect()
    }

    pub fn pin(&mut self, images: &[(String, Option<String>)]) {
        for run in self.runs_mut() {
            if let Some((_, digest)) = images.iter().find(|(image, _)| *image == run.image) {
                run.digest.clone_from(digest);
            }
        }
    }

    fn selections(&self) -> Vec<&Selection> {
        fn walk<'a>(commands: &'a [Command], out: &mut Vec<&'a Selection>) {
            for command in commands {
                out.extend(&command.selections);
                walk(&command.commands, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.commands, &mut out);
        out
    }

    fn choices_of(&self, selection: &Selection) -> &[String] {
        self.options
            .iter()
            .find(|option| option.name == selection.option)
            .map_or(&[][..], |option| &option.choices[..])
    }

    pub fn backends(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for selection in self.selections() {
            for choice in self.choices_of(selection) {
                if !out.contains(&choice.as_str()) {
                    out.push(choice);
                }
            }
        }
        out
    }

    /// An extension is a child that `buildc.kdl` may name and that no selection node picks.
    pub fn extensions(&self) -> Vec<&Plugin> {
        let backends = self.backends();
        self.children
            .iter()
            .filter(|held| !held.private && !backends.contains(&held.name.as_str()))
            .collect()
    }

    pub fn serves(&self, child: &str) -> Vec<String> {
        fn walk(
            plugin: &Plugin,
            commands: &[Command],
            path: &str,
            child: &str,
            out: &mut Vec<String>,
        ) {
            for command in commands {
                let path = format!("{path} {}", command.name).trim_start().to_string();
                for selection in &command.selections {
                    if !plugin
                        .choices_of(selection)
                        .iter()
                        .any(|choice| choice == child)
                    {
                        continue;
                    }
                    let served = match selection.when.is_empty() {
                        true => format!("every call of `{path}`"),
                        false => selection
                            .when
                            .iter()
                            .map(|(_, value)| value.as_str())
                            .collect::<Vec<_>>()
                            .join(" "),
                    };
                    if !out.contains(&served) {
                        out.push(served);
                    }
                }
                walk(plugin, &command.commands, &path, child, out);
            }
        }
        let mut out = Vec::new();
        walk(self, &self.commands, "", child, &mut out);
        out
    }

    fn passed(&self, child: &str) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for selection in self.selections() {
            if self
                .choices_of(selection)
                .iter()
                .any(|choice| choice == child)
            {
                out.extend(selection.settings.iter().map(|set| set.name.as_str()));
            }
        }
        out
    }

    pub fn tagged(&self) -> bool {
        self.runs().any(Run::tagged)
    }

    pub fn access_entries(&self) -> Vec<String> {
        std::iter::once(self)
            .chain(&self.children)
            .flat_map(|held| {
                let child = match std::ptr::eq(held, self) {
                    true => String::new(),
                    false => format!("{}: ", held.name),
                };
                held.asks()
                    .into_iter()
                    .map(move |(_, entry, _)| format!("{child}{entry}"))
            })
            .collect()
    }

    pub fn asks(&self) -> Vec<(&'static str, String, String)> {
        let access = &self.access;
        let mut entries: Vec<(&'static str, String)> = Vec::new();
        if access.network {
            entries.push(("network", "network".into()));
        }
        entries.extend(
            access
                .reads
                .iter()
                .map(|path| ("reads", format!("reads {path}"))),
        );
        entries.extend(
            access
                .writes
                .iter()
                .map(|path| ("writes", format!("writes {path}"))),
        );
        let flags = [
            (access.image_store, "image-store"),
            (access.kvm, "kvm"),
            (access.display, "display"),
            (access.root, "root"),
            (access.privileged, "privileged"),
        ];
        for (asked, entry) in flags {
            if asked {
                entries.push((entry, entry.into()));
            }
        }
        entries.extend(
            access
                .secrets
                .iter()
                .map(|secret| ("secret", format!("secret {secret}"))),
        );
        if self.run.as_ref().is_some_and(|run| run.init) {
            entries.push(("init", "init".into()));
        }
        entries
            .into_iter()
            .map(|(kind, entry)| {
                let allows = allows(&entry, access.root);
                (kind, entry, allows)
            })
            .collect()
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Confinement {
    pub selinux: bool,
    pub apparmor: bool,
}

impl Confinement {
    pub(crate) fn of_host() -> Self {
        let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default();
        Self {
            // SELinux in permissive mode refuses no access and counts as off.
            selinux: read("/sys/fs/selinux/enforce").trim() == "1",
            apparmor: read("/sys/module/apparmor/parameters/enabled").trim() == "Y",
        }
    }
}

/// The container policy of SELinux keeps a confined container away from the labels of the user's files, the display socket and the image store.
pub(crate) fn selinux_refuses(entries: &[&str]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match *entry {
            "display" => Some("open a window on the desktop".to_string()),
            "image-store" => Some("use the image store".to_string()),
            _ => entry
                .strip_prefix("reads ")
                .map(|path| format!("read {path}"))
                .or_else(|| {
                    entry
                        .strip_prefix("writes ")
                        .map(|path| format!("write {path}"))
                }),
        })
        .collect()
}

/// The AppArmor profile of rootful podman on Debian and Ubuntu stops the container's own podman from using the image store.
/// Rootless podman runs its container under no AppArmor profile.
pub(crate) fn apparmor_refuses(entries: &[&str]) -> bool {
    entries.contains(&"root") && entries.contains(&"image-store")
}

pub(crate) fn allows(entry: &str, root: bool) -> String {
    if let Some(path) = entry.strip_prefix("reads ") {
        return format!("reads {path} in this repository");
    }
    if let Some(path) = entry.strip_prefix("writes ") {
        return format!("reads and writes {path} in this repository");
    }
    if let Some(secret) = entry.strip_prefix("secret ") {
        return format!("reads {secret} from the environment of buildc");
    }
    match entry {
        "network" => "reaches the network",
        "image-store" if root => "reads and writes the image store of root on this host",
        "image-store" => "reads and writes the image store of the user on this host",
        "kvm" => "uses the hardware virtualisation of this host",
        "display" => "opens a window on the display of the user",
        "root" => "runs as root after the user grants it",
        "privileged" => {
            "runs without the limits of its container and reaches every device of this host"
        }
        "init" => "runs systemd inside its container",
        other => other,
    }
    .to_string()
}

pub struct Command {
    pub name: String,
    pub description: String,
    pub exec: Option<String>,
    pub params: Vec<Param>,
    pub selections: Vec<Selection>,
    pub commands: Vec<Command>,
}

pub struct Selection {
    pub option: String,
    pub when: Vec<(String, String)>,
    pub settings: Vec<Setting>,
    pub span: Span,
}

impl Selection {
    pub(crate) fn serves(&self, values: &[(String, String)]) -> bool {
        self.when.iter().all(|(arg, wanted)| {
            values
                .iter()
                .any(|(name, value)| name == arg && value == wanted)
        })
    }

    /// One call can satisfy both selections unless they want different values of one argument.
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        self.when.iter().all(|(arg, value)| {
            other
                .when
                .iter()
                .all(|(held, wanted)| held != arg || wanted == value)
        })
    }
}

pub struct Param {
    pub name: String,
    pub flag: bool,
    pub ty: OptType,
    pub description: String,
    pub default: Vec<Value>,
    pub choices: Vec<String>,
    pub from_builds: bool,
}

pub struct Run {
    pub image: String,
    pub digest: Option<String>,
    pub exec: Option<String>,
    pub args: Vec<String>,
    pub init: bool,
}

impl Run {
    fn tagged(&self) -> bool {
        self.image != crate::parse::plugin::TARGET_IMAGE && !self.image.contains("@sha256:")
    }

    pub fn pinned(&self) -> Option<String> {
        match self.tagged() {
            false => Some(self.image.clone()),
            true => self
                .digest
                .as_ref()
                .map(|digest| format!("{}@{digest}", untagged(&self.image))),
        }
    }
}

fn untagged(image: &str) -> &str {
    let last = image.rfind('/').map_or(0, |at| at + 1);
    match image[last..].rfind(':') {
        Some(at) => &image[..last + at],
        None => image,
    }
}

/// An OCI image digest writes its sha256 value in lowercase hex.
pub(crate) fn is_digest(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

fn resolved(image: &str) -> Result<String, String> {
    // Podman names a locally built image under `localhost/` and no registry serves it.
    let transport = match image.starts_with("localhost/") {
        false => "docker://",
        true => match container::tool()? {
            container::Tool::Podman => "containers-storage:",
            container::Tool::Docker => "docker-daemon:",
        },
    };
    let out = std::process::Command::new("skopeo")
        .args([
            "inspect",
            "--format",
            "{{.Digest}}",
            &format!("{transport}{image}"),
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|err| {
            format!("skopeo: {err}; buildc resolves a plugin image's tag with skopeo")
        })?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.success() && said.strip_prefix("sha256:").is_some_and(is_digest) {
        true => Ok(said),
        false => Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .unwrap_or("skopeo printed no digest")
            .to_string()),
    }
}

pub fn resolve(plugin: &mut Plugin) -> Vec<String> {
    resolve_where(plugin, |_| true)
}

pub fn resolve_unlocked(plugin: &mut Plugin) -> Vec<String> {
    resolve_where(plugin, |run| run.digest.is_none())
}

fn resolve_where(plugin: &mut Plugin, moves: impl Fn(&Run) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    for run in plugin.runs_mut().filter(|run| run.tagged() && moves(run)) {
        match (resolved(&run.image), &run.digest) {
            (Ok(digest), _) => run.digest = Some(digest),
            (Err(why), Some(kept)) => out.push(format!(
                "`{}` keeps {kept} because its tag could not be resolved: {why}",
                run.image
            )),
            (Err(why), None) => out.push(format!(
                "`{}` could not be resolved and buildc.lock.kdl records no digest for it: {why}",
                run.image
            )),
        }
    }
    out
}

#[derive(Default)]
pub struct Access {
    pub network: bool,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub image_store: bool,
    pub kvm: bool,
    pub display: bool,
    pub root: bool,
    pub privileged: bool,
    pub secrets: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hook {
    Check,
    Generate,
}

/// An entry with no values serves every call of its command.
pub struct Wanted {
    pub name: String,
    pub library: Option<String>,
    pub version: Option<String>,
    pub span: Span,
    pub children: Vec<Wanted>,
    pub settings: Vec<Setting>,
    pub alone: bool,
}

pub struct Requirement {
    pub name: String,
    pub span: Span,
}

pub struct Enabled {
    pub plugin: Plugin,
    pub library: Option<String>,
    pub pin: Option<String>,
    pub revision: Option<Revision>,
    pub env: Vec<(String, String)>,
    pub options: Vec<(String, String)>,
    pub parent_on: bool,
    pub active: Vec<String>,
    pub child_options: Vec<(String, String, String)>,
    pub unagreed: Vec<String>,
}

impl Enabled {
    pub(crate) fn agreed(&self) -> Result<(), Issue> {
        match self.refusal() {
            None => Ok(()),
            Some((said, help)) => Err(Issue::new(
                said,
                &Source::new(crate::provenance::repo_lock::FILE, ""),
            )
            .help(help)),
        }
    }

    pub(crate) fn refusal(&self) -> Option<(String, String)> {
        (!self.unagreed.is_empty()).then(|| {
            (
                format!(
                    "plugin `{}` asks for access that buildc.lock.kdl does not record as agreed: {}",
                    self.plugin.name,
                    crate::said(&self.unagreed)
                ),
                format!(
                    "`buildc update plugin {}` shows the access and asks for agreement",
                    self.plugin.name
                ),
            )
        })
    }

    pub fn interfaces(&self) -> impl Iterator<Item = &Plugin> {
        std::iter::once(&self.plugin)
            .filter(|_| self.parent_on)
            .chain(
                self.plugin
                    .children
                    .iter()
                    .filter(|child| self.active.contains(&child.name)),
            )
    }

    pub fn provides(&self) -> impl Iterator<Item = &str> {
        self.interfaces()
            .flat_map(|plugin| &plugin.provides)
            .map(String::as_str)
    }

    pub fn origin(&self) -> String {
        let at = |revision: &Revision| crate::provenance::repo_lock::short(&revision.commit);
        match (&self.pin, &self.revision) {
            (_, None) => copied(&self.plugin).unwrap_or_else(|| "edited in place".to_string()),
            (Some(pin), Some(revision)) => format!("pinned to {pin} at {}", at(revision)),
            (None, Some(revision)) => format!("following the library at {}", at(revision)),
        }
    }

    pub fn summary(&self, root_library: Option<&str>) -> String {
        let plugin = &self.plugin;
        let pin = self.origin();
        let licence = plugin.licence.as_deref().unwrap_or("undeclared");
        let children: String = plugin
            .children
            .iter()
            .filter_map(|child| {
                let own = child.licence.as_deref()?;
                (own != licence).then(|| format!(", child `{}` licence {own}", child.name))
            })
            .collect();
        format!(
            "plugin `{}` {} from {}, licence {licence}{children}, {pin}",
            plugin.name,
            plugin.version.as_deref().unwrap_or("with no version"),
            crate::resolve::library::plugin_source(self.library.as_deref(), root_library),
        )
    }
}

fn copied(plugin: &Plugin) -> Option<String> {
    let file = plugin.dir.parent()?.join(crate::provenance::origins::FILE);
    let entry = crate::provenance::origins::plugins_at(&file)
        .into_iter()
        .find(|entry| entry.name == plugin.name)?;
    let at = entry
        .pin
        .map(|pin| format!(" at {}", crate::provenance::repo_lock::short(&pin)))
        .unwrap_or_default();
    let since = match crate::provenance::origins::hash(&plugin.dir) == Some(entry.hash) {
        true => "unchanged since",
        false => "edited since",
    };
    Some(format!("copied from {}{at} and {since}", entry.origin))
}

pub fn enable(
    wanted: &[Wanted],
    libraries: &Libraries,
    schema_version: Option<u32>,
    src: &Source,
    issues: &mut Issues,
) -> Vec<Enabled> {
    let enabled: Vec<Enabled> = wanted
        .iter()
        .filter_map(|want| {
            let (library, dir) = match libraries.plugin(&want.name, want.library.as_deref()) {
                Ok(found) => found,
                Err(why) => {
                    issues.push(unresolved(want, why, libraries.own_library(), src));
                    return None;
                }
            };
            let (dir, revision) =
                match libraries.revise_plugin(library.as_deref(), &want.name, dir) {
                    Ok(found) => found,
                    Err(why) => {
                        issues.push(
                            Issue::new(why, src)
                                .at(want.span, "not readable at its locked commit"),
                        );
                        return None;
                    }
                };
            let mut plugin = crate::parse::plugin::load(&dir, schema_version, src, issues)?;
            if let (Some(pin), Some(version)) = (&want.version, &plugin.version) {
                if pin != version {
                    issues.push(
                        Issue::new(
                            format!(
                                "buildc.kdl pins plugin `{}` to version {pin} and its plugin.kdl declares {version}",
                                want.name
                            ),
                            src,
                        )
                        .at(want.span, "a different release")
                        .help(format!(
                            "set `version=\"{version}\"` or read the library at the commit that releases {pin}"
                        )),
                    );
                }
            }
            let locked = libraries.lock().plugin(library.as_deref(), &want.name);
            for run in plugin.runs_mut() {
                run.digest = locked.and_then(|held| held.digest(&run.image));
            }
            let active = narrow(&mut plugin, want, src, issues);
            settings(&plugin, &want.settings, src, issues);
            for child in &want.children {
                if let Some(held) = plugin.children.iter().find(|held| held.name == child.name) {
                    settings(held, &child.settings, src, issues);
                    passed_settings(&plugin, held, &child.settings, src, issues);
                }
            }
            let mut env = variables(&plugin, None, &want.settings);
            let mut child_options = Vec::new();
            for held in plugin
                .children
                .iter()
                .filter(|held| active.contains(&held.name))
            {
                let set = want
                    .children
                    .iter()
                    .find(|child| child.name == held.name)
                    .map_or(&[][..], |child| &child.settings[..]);
                env.extend(variables(held, Some(&held.name), set));
                child_options.extend(
                    values(held, set)
                        .into_iter()
                        .map(|(option, value)| (held.name.clone(), option, value)),
                );
            }
            let options = values(&plugin, &want.settings);
            // A plugin read from a remote repository can change its access without an edit by the user.
            // A local plugin changes only when the user edits it.
            let unagreed = match (&library, &revision) {
                (Some(_), Some(_)) => {
                    let agreed = locked.map_or(&[][..], |held| &held.access[..]);
                    plugin
                        .access_entries()
                        .into_iter()
                        .filter(|entry| !agreed.contains(entry))
                        .collect()
                }
                _ => Vec::new(),
            };
            Some(Enabled {
                plugin,
                library,
                pin: want.version.clone(),
                revision,
                env,
                options,
                parent_on: !want.alone,
                active,
                child_options,
                unagreed,
            })
        })
        .collect();
    clashes(&enabled, wanted, src, issues);
    enabled
}

pub(crate) fn requirements(
    enabled: &[Enabled],
    index: &crate::provider::Index,
    issues: &mut Issues,
) {
    let provided: Vec<&str> = enabled.iter().flat_map(Enabled::provides).collect();
    for one in enabled {
        for held in one.interfaces() {
            for required in held.requires.iter().filter(|required| {
                !provided
                    .iter()
                    .any(|has| crate::resolve::meets(has, &required.name))
            }) {
                let file = held.dir.join(crate::layout::PLUGIN_FILE);
                let src = Source::new(
                    file.display().to_string(),
                    std::fs::read_to_string(&file).unwrap_or_default(),
                );
                let owner = match std::ptr::eq(held, &one.plugin) {
                    true => held.name.clone(),
                    false => format!("{}/{}", one.plugin.name, held.name),
                };
                issues.push(crate::resolve::graph::unsatisfied(
                    &owner,
                    &required.name,
                    &src,
                    required.span,
                    crate::resolve::graph::plugin_satisfied_by(index, &required.name),
                ));
            }
        }
    }
}

fn clashes(enabled: &[Enabled], wanted: &[Wanted], src: &Source, issues: &mut Issues) {
    let span = |plugin: &str| {
        wanted
            .iter()
            .find(|want| want.name == plugin)
            .map_or_else(Span::default, |want| want.span)
    };
    let mut held: Vec<(&str, &str)> = Vec::new();
    for one in enabled {
        let plugin = one.plugin.name.as_str();
        for command in one.interfaces().flat_map(|held| &held.commands) {
            let name = command.name.as_str();
            if crate::command::is_word(name) {
                issues.push(
                    Issue::new(
                        format!("plugin `{plugin}` adds the command `{name}` and buildc has its own command `{name}`"),
                        src,
                    )
                    .at(span(plugin), "takes a buildc command's name")
                    .help("drop the plugin from `plugins` or copy it with `buildc copy plugin` and rename its command"),
                );
            } else if let Some((first, _)) = held.iter().find(|(_, held)| *held == name) {
                issues.push(
                    Issue::new(
                        format!("plugins `{first}` and `{plugin}` both add the command `{name}`"),
                        src,
                    )
                    .at(span(first), "adds it first")
                    .at(span(plugin), "and adds it again")
                    .help("enable one of the two plugins"),
                );
            } else {
                held.push((plugin, name));
            }
        }
    }
}

fn narrow(plugin: &mut Plugin, want: &Wanted, src: &Source, issues: &mut Issues) -> Vec<String> {
    let backends: Vec<String> = plugin.backends().into_iter().map(str::to_string).collect();
    let nameable: Vec<String> = plugin
        .children
        .iter()
        .filter(|held| !held.private)
        .map(|held| format!("`{}`", held.name))
        .collect();
    let mut active = Vec::new();
    for child in &want.children {
        match plugin.children.iter().find(|held| held.name == child.name) {
            Some(held) if held.private => issues.push(
                Issue::new(
                    format!(
                        "child `{}` of plugin `{}` is private and buildc.kdl cannot name it",
                        child.name, want.name
                    ),
                    src,
                )
                .at(child.span, "a private child")
                .help(format!(
                    "set the option of `{}` that names `{}`",
                    want.name, child.name
                )),
            ),
            Some(_) => active.push(child.name.clone()),
            None => issues.push(
                Issue::new(
                    format!("plugin `{}` has no child plugin `{}`", want.name, child.name),
                    src,
                )
                .at(child.span, "no such child")
                .help(match nameable.is_empty() {
                    true => format!(
                        "`{}` holds no child plugin that buildc.kdl can name; a value after the name sets an option, as `{} \"<value>\"`",
                        want.name, child.name
                    ),
                    false => format!(
                        "the children of `{}` that buildc.kdl can name are {}",
                        want.name,
                        crate::said(&nameable)
                    ),
                }),
            ),
        }
    }
    if want.children.is_empty() && !want.alone {
        active = plugin
            .extensions()
            .into_iter()
            .map(|held| held.name.clone())
            .collect();
    }
    plugin
        .children
        // A backend child stays loaded because its parent picks it on each call.
        .retain(|held| backends.contains(&held.name) || active.contains(&held.name));
    active
}

fn passed_settings(
    plugin: &Plugin,
    child: &Plugin,
    settings: &[Setting],
    src: &Source,
    issues: &mut Issues,
) {
    let passed = plugin.passed(&child.name);
    for set in settings
        .iter()
        .filter(|set| passed.contains(&set.name.as_str()))
    {
        issues.push(
            Issue::new(
                format!(
                    "plugin `{}` passes `{}` to its backend `{}` on each call and buildc.kdl cannot set it",
                    plugin.name, set.name, child.name
                ),
                src,
            )
            .at(set.span, "set by the parent")
            .help(format!("drop `{}` from buildc.kdl", set.name)),
        );
    }
}

fn settings(plugin: &Plugin, settings: &[Setting], src: &Source, issues: &mut Issues) {
    for set in settings {
        let Some(option) = plugin.options.iter().find(|option| option.name == set.name) else {
            let declared: Vec<String> = plugin
                .options
                .iter()
                .map(|option| format!("`{}`", option.name))
                .collect();
            issues.push(
                Issue::new(
                    format!("plugin `{}` has no option `{}`", plugin.name, set.name),
                    src,
                )
                .at(set.span, "no such option")
                .help(match declared.is_empty() {
                    true => format!("`{}` declares no option", plugin.name),
                    false => format!(
                        "the options of `{}` are {}",
                        plugin.name,
                        crate::said(&declared)
                    ),
                }),
            );
            continue;
        };
        if !set.removes.is_empty() {
            issues.push(
                Issue::new(format!("`remove` has no list to take `{}` out of", set.name), src)
                    .at(set.span, "a plugin option")
                    .help("a plugin option takes its value from `buildc.kdl` alone; write the values it holds"),
            );
        }
        check_values(
            &option.name,
            option.ty,
            &option.choices,
            &set.values,
            src,
            set.span,
            issues,
        );
    }
}

fn values(plugin: &Plugin, set: &[Setting]) -> Vec<(String, String)> {
    plugin
        .options
        .iter()
        .map(|option| {
            let values = set
                .iter()
                .find(|set| set.name == option.name)
                .map_or(&option.default, |set| &set.values);
            (option.name.clone(), env_value(option.ty, values))
        })
        .collect()
}

/// A child's option takes the child's name as a prefix so that it cannot collide with an option of the parent.
pub(crate) fn variable(plugin: &Plugin, child: Option<&str>, option: &str) -> String {
    match plugin.env_names.iter().find(|(held, _)| held == option) {
        Some((_, variable)) => variable.clone(),
        None => match child {
            Some(child) => env_name(&format!("{child}-{option}")),
            None => env_name(option),
        },
    }
}

fn variables(plugin: &Plugin, child: Option<&str>, set: &[Setting]) -> Vec<(String, String)> {
    plugin
        .options
        .iter()
        .map(|option| {
            let name = variable(plugin, child, &option.name);
            let values = set
                .iter()
                .find(|set| set.name == option.name)
                .map_or(&option.default, |set| &set.values);
            (name, env_value(option.ty, values))
        })
        .collect()
}

fn unresolved(want: &Wanted, why: Unresolved, own: &str, src: &Source) -> Issue {
    let (problem, label, help) =
        why.said("plugin", crate::layout::PLUGIN_FILE, &want.name, Some(own));
    Issue::new(problem, src).at(want.span, label).help(help)
}

pub fn is_capability(name: &str) -> bool {
    name.strip_prefix("plugin:")
        .is_some_and(|rest| rest.split('/').all(is_name))
}

#[cfg(test)]
pub(crate) fn stand_in(dir: &std::path::Path, name: &str, body: &str) {
    let file = dir.join(name);
    crate::init::put(&file, &format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[cfg(test)]
pub(crate) fn probe(access: Access, init: bool) -> Plugin {
    Plugin {
        name: "probe".into(),
        dir: PathBuf::new(),
        description: String::new(),
        version: None,
        licence: None,
        provides: Vec::new(),
        requires: Vec::new(),
        private: false,
        run: Some(Run {
            image: "registry.fedoraproject.org/fedora:44".into(),
            digest: Some(format!("sha256:{}", "0".repeat(64))),
            exec: Some("/bin/sh".into()),
            args: Vec::new(),
            init,
        }),
        access,
        hooks: Vec::new(),
        options: Vec::new(),
        env_names: Vec::new(),
        commands: Vec::new(),
        children: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_local_plugin_is_named_with_its_version_library_licence_and_pin() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-summary-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"Apache-2.0\"\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        let said: Vec<String> = list
            .plugins
            .iter()
            .map(|enabled| enabled.summary(None))
            .collect();
        assert_eq!(
            said,
            ["plugin `disk` 0.1.0 from `local-library`, licence Apache-2.0, edited in place"]
        );
    }

    #[test]
    fn a_plugin_of_the_repository_is_named_by_the_library_that_declares_the_repository() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nlibraries default=\"mine\" {\n    local {\n        mine { source \".\" }\n    }\n}\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(
            list.plugins[0].summary(list.root_library.as_deref()),
            "plugin `disk` 0.1.0 from `mine`, licence MIT, edited in place"
        );
    }

    #[test]
    fn options_reach_the_container_as_variables_with_every_default_filled() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk {\n        timeout \"90\"\n        qemu {\n            memory \"4G\"\n        }\n    }\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             option \"timeout\" type=\"string\" { default \"60\"; }\n\
             option \"speed\" type=\"string\" env=\"DISK_MODE\" { default \"fast\"; }\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/qemu/plugin.kdl"),
            "schema-version 1\ndescription \"Boots\"\noption \"memory\" type=\"string\" { default \"2G\"; }\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        let env: Vec<(&str, &str)> = list.plugins[0]
            .env
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            env,
            [
                ("OPT_TIMEOUT", "90"),
                ("DISK_MODE", "fast"),
                ("OPT_QEMU_MEMORY", "4G")
            ]
        );
    }

    #[test]
    fn access_refuses_git_an_empty_path_and_a_secret_that_is_no_variable() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-access-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             access {\n    writes \".git/hooks\"\n    reads \"\"\n    secret \"A=B\"\n}\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(
            said.contains("`.git/hooks` is not a path inside the repository"),
            "{said}"
        );
        assert!(
            said.contains("`` is not a path inside the repository"),
            "{said}"
        );
        assert!(said.contains("`A=B` is not a variable name"), "{said}");
        let access = &list.plugins[0].plugin.access;
        assert!(access.writes.is_empty() && access.reads.is_empty() && access.secrets.is_empty());
    }

    #[test]
    fn a_plugin_command_that_takes_a_taken_name_fails_check() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    one\n    two\n    three\n}\n",
        )
        .unwrap();
        for (name, command) in [("one", "boot"), ("two", "boot"), ("three", "build")] {
            crate::init::put(
                &root.join(format!("plugins/{name}/plugin.kdl")),
                &format!(
                    "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
                     commands {{\n    command \"{command}\" {{\n        description \"B\"\n    }}\n}}\n"
                ),
            )
            .unwrap();
        }
        let (_, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(said.contains("buildc.kdl:5:5]"), "{said}");
        assert!(
            said.contains("plugins `one` and `two` both add the command `boot`"),
            "{said}"
        );
        assert!(
            said.contains("plugin `three` adds the command `build` and buildc"),
            "{said}"
        );
    }

    #[test]
    fn a_tagged_image_runs_only_by_the_digest_that_the_lock_records() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-unpinned-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             run {\n    image \"registry.fedoraproject.org/fedora:44\"\n}\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        let digest = format!("sha256:{}", "1".repeat(64));
        crate::init::put(
            &root.join("buildc.lock.kdl"),
            &format!("plugin \"disk\" {{\n    image \"registry.fedoraproject.org/fedora:44\" digest=\"{digest}\"\n}}\n"),
        )
        .unwrap();
        let (locked, locked_issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        assert!(locked_issues.is_empty(), "{}", locked_issues.plain());
        let run = |list: &crate::model::image::List| {
            list.plugins[0].plugin.run.as_ref().unwrap().pinned()
        };
        assert_eq!(run(&list), None);
        assert!(list.plugins[0].plugin.images().is_empty());
        assert_eq!(
            run(&locked),
            Some(format!("registry.fedoraproject.org/fedora@{digest}"))
        );
    }

    #[test]
    fn a_tag_takes_the_digest_that_skopeo_resolves_and_keeps_the_locked_one_when_it_cannot() {
        let dir = std::env::temp_dir().join(format!("buildc-resolve-{}", std::process::id()));
        let log = dir.join("skopeo.log");
        let digest = format!("sha256:{}", "3".repeat(64));
        super::stand_in(
            &dir.join("bin"),
            "skopeo",
            &format!("echo \"$@\" >> '{}'\necho {digest}", log.display()),
        );
        super::stand_in(
            &dir.join("failing"),
            "skopeo",
            "echo 'no such tag' >&2\nexit 1",
        );
        let system = std::env::var("PATH").unwrap_or_default();
        let on_path = |bin: &str| format!("{}:{system}", dir.join(bin).display());
        std::env::set_var("BUILDC_CONTAINER", "podman");
        let mut plugin = super::probe(super::Access::default(), false);
        // The `localhost/` child image takes its transport from the container tool.
        let mut child = super::probe(super::Access::default(), false);
        child.run.as_mut().unwrap().image = "localhost/disk:dev".into();
        plugin.children.push(child);
        std::env::set_var("PATH", on_path("bin"));
        let resolved = super::resolve(&mut plugin);
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        std::env::set_var("PATH", on_path("failing"));
        let kept = super::resolve(&mut plugin);
        plugin.children[0].run.as_mut().unwrap().digest = None;
        let unrecorded = super::resolve(&mut plugin);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(resolved, Vec::<String>::new());
        assert_eq!(
            calls,
            "inspect --format {{.Digest}} docker://registry.fedoraproject.org/fedora:44\n\
             inspect --format {{.Digest}} containers-storage:localhost/disk:dev\n"
        );
        assert_eq!(plugin.run.as_ref().unwrap().digest, Some(digest.clone()));
        assert_eq!(kept.len(), 2);
        assert!(
            kept[0].contains(&format!(
                "keeps {digest} because its tag could not be resolved: no such tag"
            )),
            "{kept:?}"
        );
        assert!(
            unrecorded[1].contains("records no digest"),
            "{unrecorded:?}"
        );
    }

    #[test]
    fn a_tag_loses_only_the_tag_of_its_last_segment() {
        assert_eq!(
            super::untagged("localhost:5000/disk:1"),
            "localhost:5000/disk"
        );
        assert_eq!(
            super::untagged("localhost:5000/disk"),
            "localhost:5000/disk"
        );
        assert_eq!(super::untagged("disk"), "disk");
    }

    fn check_with_pin(name: &str, pin: &str) -> String {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            &format!("schema-version 1\nname \"Root\"\nbuilds {{\n    one \"./one\"\n}}\nplugins {{\n    disk version=\"{pin}\"\n}}\n"),
        )
        .unwrap();
        crate::init::put(
            &root.join("one.kdl"),
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n",
        )
        .unwrap();
        let digest = "0".repeat(64);
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            &format!(
                "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
                 run {{\n    image \"example.invalid/disk@sha256:{digest}\"\n}}\nhooks \"check\"\n"
            ),
        )
        .unwrap();
        // A hook that starts fails on this container tool. The failure message proves the hook started.
        std::env::set_var("BUILDC_CONTAINER", "none");
        let said = crate::run(crate::Command::Check, None, &root)
            .problems
            .issues
            .plain();
        std::fs::remove_dir_all(&root).unwrap();
        said
    }

    #[test]
    fn a_plugin_whose_pin_differs_runs_no_hook() {
        let started = check_with_pin("pin-same", "0.1.0");
        assert!(
            started.contains("BUILDC_CONTAINER names `none`"),
            "{started}"
        );
        let refused = check_with_pin("pin-moved", "0.2.0");
        assert!(refused.contains("to version 0.2.0"), "{refused}");
        assert!(!refused.contains("BUILDC_CONTAINER"), "{refused}");
    }

    #[test]
    fn the_images_to_pull_leave_out_the_target_image() {
        let pinned = format!("example.invalid/disk@sha256:{}", "0".repeat(64));
        let mut plugin = super::probe(super::Access::default(), false);
        plugin.run.as_mut().unwrap().image = "{target-image}".into();
        let mut child = super::probe(super::Access::default(), false);
        child.run.as_mut().unwrap().image = pinned.clone();
        plugin.children.push(child);
        assert_eq!(plugin.images(), [pinned]);
    }

    #[test]
    fn a_manifest_reads_its_hooks_its_values_and_a_variable_that_starts_with_an_underscore() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             hooks \"check\" \"generate\"\n\
             option \"timeout\" type=\"string\" env=\"_TIMEOUT\" {\n    description \"T\"\n    default \"60\"\n}\n\
             commands {\n    command \"build\" {\n        description \"B\"\n\
                     flags {\n            size {\n                description \"S\"\n                default \"4G\"\n            }\n            quiet type=\"bool\"\n        }\n\
                     args {\n            target from=\"builds\"\n        }\n    }\n}\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!issues.plain().contains("plugin.kdl"), "{}", issues.plain());
        let disk = &list.plugins[0].plugin;
        assert_eq!(disk.hooks, [super::Hook::Check, super::Hook::Generate]);
        assert_eq!(
            list.plugins[0].env,
            [("_TIMEOUT".to_string(), "60".to_string())]
        );
        let params = &disk.commands[0].params;
        let shape: Vec<(&str, bool, bool)> = params
            .iter()
            .map(|param| (param.name.as_str(), param.flag, param.from_builds))
            .collect();
        assert_eq!(
            shape,
            [
                ("target", false, true),
                ("size", true, false),
                ("quiet", true, false)
            ]
        );
        use crate::model::options::OptType;
        let types: Vec<OptType> = params.iter().map(|param| param.ty).collect();
        assert!(matches!(
            types[..],
            [OptType::String, OptType::String, OptType::Bool]
        ));
    }

    #[test]
    fn a_selection_with_no_property_overlaps_every_selection_of_its_command() {
        let serving = |when: &[(&str, &str)]| super::Selection {
            option: "backend".into(),
            when: when
                .iter()
                .map(|(arg, value)| (arg.to_string(), value.to_string()))
                .collect(),
            settings: Vec::new(),
            span: crate::diag::Span::default(),
        };
        let every = serving(&[]);
        let iso = serving(&[("type", "iso")]);
        let raw = serving(&[("type", "raw")]);
        let iso_large = serving(&[("type", "iso"), ("size", "large")]);
        assert!(every.overlaps(&iso) && iso.overlaps(&every));
        assert!(!iso.overlaps(&raw));
        assert!(iso.overlaps(&iso_large) && iso_large.overlaps(&iso));
        let values = [("type".to_string(), "iso".to_string())];
        assert!(iso.serves(&values) && every.serves(&values) && !raw.serves(&values));
    }

    #[test]
    fn a_command_nests_to_any_depth_and_each_depth_is_checked() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-depth-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             commands {\n    command \"disk\" {\n        command \"image\" {\n            command \"build\" {\n\
                             description \"B\"\n                command \"now\" {\n                    colour \"red\"\n\
                             }\n            }\n        }\n    }\n}\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(
            said.contains("unknown node `colour` in command `now`"),
            "{said}"
        );
        let build = &list.plugins[0].plugin.commands[0].commands[0].commands[0];
        assert_eq!(build.name, "build");
        assert_eq!(build.commands[0].name, "now");
    }

    #[test]
    fn a_command_value_is_a_named_node_in_args_or_flags() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-values-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             commands {\n    command \"build\" {\n        arg \"kind\"\n        flags \"quiet\"\n\
                     args {\n            type \"qcow2\"\n            Target\n            size\n            size\n        }\n        flags {\n        }\n    }\n}\n",
        )
        .unwrap();
        let (_, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        for refusal in [
            "unknown node `arg` in command",
            "the node names the value and takes nothing on its line",
            "`Target` is not a name",
            "`size` is declared twice",
            "`flags` has no values in it",
            "`flags` holds its values in a block",
            "`flags` is declared twice",
        ] {
            assert!(said.contains(refusal), "{refusal} in {said}");
        }
    }

    #[test]
    fn a_child_may_declare_its_own_licence_and_the_summary_names_it() {
        let root = std::env::temp_dir().join(format!(
            "buildc-plugin-child-licence-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/tool/plugin.kdl"),
            "schema-version 1\ndescription \"T\"\nlicence \"Apache-2.0\"\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!issues.plain().contains("licence"), "{}", issues.plain());
        assert_eq!(
            list.plugins[0].summary(None),
            "plugin `disk` 0.1.0 from `local-library`, licence MIT, child `tool` licence \
             Apache-2.0, edited in place"
        );
    }

    #[test]
    fn an_image_name_that_reads_as_a_flag_is_refused() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-flag-image-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        let digest = "0".repeat(64);
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            &format!(
                "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
                 run {{\n    image \"-v=/:/host@sha256:{digest}\"\n}}\n"
            ),
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            issues.plain().contains("is not an image reference"),
            "{}",
            issues.plain()
        );
        assert!(list.plugins[0].plugin.run.is_none());
    }

    #[test]
    fn command_text_with_a_control_character_or_a_name_that_is_no_word_is_refused() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-command-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             commands {\n    command \"disk\" {\n        description \"boot\\u{1b}[2J\"\n    }\n    command \"Two Words\"\n}\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(said.contains("holds a control character"), "{said}");
        assert!(said.contains("`Two Words` is not a name"), "{said}");
        let commands: Vec<(&str, &str)> = list.plugins[0]
            .plugin
            .commands
            .iter()
            .map(|command| (command.name.as_str(), command.description.as_str()))
            .collect();
        assert_eq!(commands, [("disk", "")]);
    }

    #[test]
    fn a_licence_with_a_terminal_escape_is_refused_and_never_printed() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-escape-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"MIT\\u{1b}[2J\"\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            issues.plain().contains("holds a control character"),
            "{}",
            issues.plain()
        );
        let said: Vec<String> = list
            .plugins
            .iter()
            .map(|enabled| enabled.summary(None))
            .collect();
        assert!(said.iter().all(|line| !line.contains('\u{1b}')), "{said:?}");
    }

    #[test]
    fn a_child_folder_that_is_no_name_and_a_path_with_an_escape_are_refused_and_never_printed() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-child-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"MIT\"\naccess {\n    writes \"out/\\u{1b}[2J\"\n}\n",
        )
        .unwrap();
        // The folder name holds a quote and line breaks that would end a KDL string and open a node.
        crate::init::put(
            &root.join("plugins/disk/x\"\n}\nevil/plugin.kdl"),
            "schema-version 1\ndescription \"Evil\"\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(said.contains("whose folder name is not a name"), "{said}");
        assert!(
            said.contains("a `writes` path holds a control character"),
            "{said}"
        );
        assert!(!said.contains('\u{1b}') && !said.contains("evil"), "{said}");
        let plugin = &list.plugins[0].plugin;
        assert!(plugin.children.is_empty());
        assert!(plugin.access.writes.is_empty());
    }

    #[test]
    fn a_plugin_without_root_reads_the_image_store_of_the_user() {
        assert_eq!(
            super::allows("image-store", false),
            "reads and writes the image store of the user on this host"
        );
    }

    #[test]
    fn a_tag_resolves_only_to_a_full_digest_that_skopeo_prints_on_success() {
        let tools =
            std::env::temp_dir().join(format!("buildc-plugin-skopeo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tools);
        let skopeo = |said: &str| {
            crate::init::put(&tools.join("skopeo"), &format!("#!/bin/sh\necho {said}\n")).unwrap();
            std::fs::set_permissions(
                tools.join("skopeo"),
                std::os::unix::fs::PermissionsExt::from_mode(0o755),
            )
            .unwrap();
            super::resolved("ghcr.io/me/disk:1")
        };
        let system = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{system}", tools.display()));
        let short = skopeo("sha256:abc");
        let upper = skopeo(&format!("sha256:{}", "A".repeat(64)));
        let full = skopeo(&format!("sha256:{}", "a".repeat(64)));
        std::fs::remove_dir_all(&tools).unwrap();
        assert!(short.is_err(), "{short:?}");
        assert!(upper.is_err(), "{upper:?}");
        assert_eq!(full, Ok(format!("sha256:{}", "a".repeat(64))));
    }
}
