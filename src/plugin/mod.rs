use crate::diag::{Issue, Issues, Source, Span};
use crate::model::image::{is_name, Revision};
use crate::model::options::{
    check_values, env_name, env_value, is_null, Opt, OptType, Setting, Value,
};
use crate::resolve::library::{Libraries, Unresolved};
use std::path::PathBuf;

pub mod add;
pub mod command;
pub mod container;
pub mod hook;
mod protocol;
pub mod why;

pub struct Plugin {
    pub name: String,
    pub dir: PathBuf,
    pub description: String,
    pub version: Option<String>,
    pub licence: Option<String>,
    pub provides: Vec<String>,
    pub requires: Vec<Requirement>,
    pub targets: Vec<String>,
    pub private: bool,
    pub run: Option<Run>,
    pub access: Access,
    pub hooks: Vec<Hook>,
    pub options: Vec<Opt>,
    pub env_names: Vec<(String, String)>,
    pub entry: Option<Command>,
    pub commands: Vec<Command>,
    pub children: Vec<Plugin>,
}

impl Plugin {
    pub(crate) fn option_type(&self, name: &str) -> Option<OptType> {
        self.options
            .iter()
            .find(|option| option.name == name)
            .map(|option| option.ty)
    }

    /// The entry's params also carry a flag for each plugin option.
    /// buildc.kdl sets a plugin option and a selection node does not.
    pub(crate) fn inputs(&self) -> impl Iterator<Item = &Param> {
        self.entry
            .iter()
            .flat_map(|entry| &entry.params)
            .filter(move |param| self.option_type(&param.name).is_none())
    }

    pub(crate) fn input(&self, name: &str) -> Option<&Param> {
        self.inputs().find(|param| param.name == name)
    }

    fn default_of<'a>(&'a self, input: &'a Param) -> Option<&'a [Value]> {
        let entry = self.entry.as_ref()?;
        match input.flag {
            true => entry
                .options
                .iter()
                .find(|option| option.name == input.name)
                // An option that reads an install answer has no default of its own and the selection node must pass it.
                .filter(|option| !entry.from_install.contains(&option.name))
                .map(|option| &option.default[..]),
            false => (!input.default.is_empty()).then_some(&input.default[..]),
        }
    }

    pub(crate) fn own_commands(&self) -> impl Iterator<Item = &Command> {
        self.entry
            .iter()
            .chain(self.commands.iter().filter(|command| !command.is_entry))
    }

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

    fn held(&self) -> impl Iterator<Item = (&String, &Option<String>)> {
        self.runs().flat_map(Run::held)
    }

    pub(crate) fn targets_listed(&self) -> String {
        self.targets
            .iter()
            .map(|target| format!("`{target}`"))
            .collect::<Vec<_>>()
            .join(" or ")
    }

    pub(crate) fn serves_only(&self, target: &str) -> String {
        let lacks = match self.targets.len() {
            1 => "does not provide it",
            _ => "provides none of them",
        };
        format!(
            "serves only a target that provides {}. `{target}` {lacks}",
            self.targets_listed()
        )
    }

    pub fn images(&self) -> Vec<String> {
        self.held()
            .filter_map(|(image, digest)| pinned(image, digest.as_deref()))
            .collect()
    }

    pub fn locked_images(&self) -> Vec<(String, Option<String>)> {
        self.held()
            .map(|(image, digest)| (image.clone(), digest.clone()))
            .collect()
    }

    pub fn pin(&mut self, images: &[(String, Option<String>)]) {
        let digest_of = |image: &str| {
            images
                .iter()
                .find(|(held, _)| held == image)
                .map(|(_, digest)| digest.clone())
        };
        for run in self.runs_mut() {
            if let Some(digest) = digest_of(&run.image) {
                run.digest = digest;
            }
            for used in &mut run.uses {
                if let Some(digest) = digest_of(&used.image) {
                    used.digest = digest;
                }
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

    fn choices_of(&self, selection: &Selection) -> Vec<&str> {
        self.children
            .iter()
            .filter(|child| fits(selection, child).is_ok())
            .map(|child| child.name.as_str())
            .collect()
    }

    /// The plugin's own options never hold a command option.
    /// Only a flag of the call sets a command option.
    pub(crate) fn per_call(&self, selection: &Selection) -> bool {
        !self
            .options
            .iter()
            .any(|option| option.name == selection.option)
    }

    pub fn backends(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for selection in self.selections() {
            for choice in self.choices_of(selection) {
                if !out.contains(&choice) {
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
                    if plugin.per_call(selection) || !plugin.choices_of(selection).contains(&child)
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

    pub fn tagged(&self) -> bool {
        self.held().any(|(image, _)| !digested(image))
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
                .ports
                .iter()
                .map(|port| ("port", format!("port {port}"))),
        );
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
            (access.terminal, "terminal"),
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
                .map(|secret| ("secret", format!("secret {}", secret.name))),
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
    if let Some(port) = entry.strip_prefix("port ") {
        return format!(
            "takes connections on its port {port} from this host and reaches the network"
        );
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
        "terminal" => "takes over the terminal of the user",
        "root" => "runs as root after the user grants it",
        "privileged" => {
            "runs without the limits of its container and reaches every device of this host"
        }
        "init" => "runs systemd inside its container",
        other => other,
    }
    .to_string()
}

#[derive(Clone, Default)]
pub struct Command {
    pub name: String,
    pub is_entry: bool,
    pub runs_default: Option<Span>,
    pub description: String,
    pub exec: Option<String>,
    pub params: Vec<Param>,
    pub options: Vec<Opt>,
    pub env_names: Vec<(String, String)>,
    pub from_install: Vec<String>,
    pub selections: Vec<Selection>,
    pub commands: Vec<Command>,
}

pub(crate) fn fits(selection: &Selection, child: &Plugin) -> Result<(), (String, String)> {
    fits_call(selection, child, &[])
}

pub(crate) fn fits_call(
    selection: &Selection,
    child: &Plugin,
    given: &[(String, String)],
) -> Result<(), (String, String)> {
    for set in &selection.settings {
        let Some(held) = child.input(&set.name) else {
            return Err((set.name.clone(), String::new()));
        };
        let raw = set
            .values
            .first()
            .and_then(crate::model::options::Value::as_string);
        let reads_one_of = |names: &[String]| {
            raw.is_some_and(|raw| names.iter().any(|name| raw == format!("{{{name}}}")))
        };
        // The target image resolves from the argument that takes the build.
        // A backend argument that takes a build or a file reads one argument of the same kind whole.
        if (held.from_builds && !reads_one_of(&selection.build_args))
            || (held.files.is_some() && !reads_one_of(&selection.file_args))
        {
            return Err((set.name.clone(), String::new()));
        }
        let Some(raw) = raw else {
            continue;
        };
        let passed = match raw
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            Some(arg) => selection
                .when
                .iter()
                .chain(given)
                .find(|(held, _)| held == arg)
                .map(|(_, value)| value.as_str()),
            // A value that holds a placeholder inside other text gets its value only when the call runs.
            None => (!raw.contains('{')).then_some(raw),
        };
        if let Some(passed) = passed.filter(|passed| {
            !held.choices.is_empty() && !held.choices.iter().any(|choice| choice == passed)
        }) {
            return Err((set.name.clone(), passed.to_string()));
        }
    }
    Ok(())
}

pub(crate) fn unpassed<'a>(selection: &Selection, child: &'a Plugin) -> Option<&'a str> {
    child
        .inputs()
        .find(|held| {
            child.default_of(held).is_none()
                && !selection.settings.iter().any(|set| set.name == held.name)
        })
        .map(|held| held.name.as_str())
}

#[derive(Clone, Default)]
pub struct Selection {
    pub option: String,
    pub when: Vec<(String, String)>,
    pub settings: Vec<Setting>,
    pub build_args: Vec<String>,
    pub file_args: Vec<String>,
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

#[derive(Clone)]
pub struct Param {
    pub name: String,
    pub flag: bool,
    pub ty: OptType,
    pub description: String,
    pub default: Vec<Value>,
    pub choices: Vec<String>,
    pub from_builds: bool,
    pub reference: bool,
    pub files: Option<Files>,
    pub group: Option<String>,
}

#[derive(Clone)]
pub struct Files {
    pub within: String,
    pub patterns: Vec<String>,
}

pub struct Run {
    pub image: String,
    pub digest: Option<String>,
    pub exec: Option<String>,
    pub args: Vec<String>,
    pub init: bool,
    pub uses: Vec<UsedImage>,
}

pub struct UsedImage {
    pub image: String,
    pub digest: Option<String>,
    pub span: crate::diag::Span,
}

impl UsedImage {
    pub fn name(&self) -> &str {
        let repository = untagged(self.image.split('@').next().unwrap_or(&self.image));
        repository.rsplit('/').next().unwrap_or(repository)
    }

    pub fn pinned(&self) -> Option<String> {
        pinned(&self.image, self.digest.as_deref())
    }

    pub(crate) fn locked(&self, plugin: &str) -> Result<String, String> {
        self.pinned().ok_or_else(|| {
            format!(
                "plugin `{plugin}` uses `{}` by its tag and buildc.lock.kdl records no digest for it; `buildc generate` records the digest",
                self.image
            )
        })
    }
}

impl Run {
    fn held(&self) -> impl Iterator<Item = (&String, &Option<String>)> {
        std::iter::once((&self.image, &self.digest))
            .chain(self.uses.iter().map(|used| (&used.image, &used.digest)))
            .filter(|(image, _)| *image != crate::parse::plugin::TARGET_IMAGE)
    }

    pub(crate) fn tagged(&self) -> bool {
        self.image != crate::parse::plugin::TARGET_IMAGE && !digested(&self.image)
    }

    pub fn pinned(&self) -> Option<String> {
        pinned(&self.image, self.digest.as_deref())
    }
}

fn pinned(image: &str, digest: Option<&str>) -> Option<String> {
    match image == crate::parse::plugin::TARGET_IMAGE || digested(image) {
        true => Some(image.to_string()),
        false => digest.map(|digest| format!("{}@{digest}", untagged(image))),
    }
}

pub(crate) fn digested(image: &str) -> bool {
    image.contains("@sha256:")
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
    let transport = match container::is_local(image) {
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
    resolve_where(plugin, Option::is_none)
}

fn resolve_where(plugin: &mut Plugin, moves: impl Fn(&Option<String>) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    for run in plugin.runs_mut() {
        let starts = run.tagged().then_some((&run.image, &mut run.digest));
        let uses = run
            .uses
            .iter_mut()
            .filter(|used| !digested(&used.image))
            .map(|used| (&used.image, &mut used.digest));
        for (image, digest) in starts
            .into_iter()
            .chain(uses)
            .filter(|(_, digest)| moves(digest))
        {
            match (resolved(image), &digest) {
                (Ok(found), _) => *digest = Some(found),
                (Err(why), Some(kept)) => out.push(format!(
                    "`{image}` keeps {kept} because its tag could not be resolved: {why}"
                )),
                (Err(why), None) => out.push(format!(
                    "`{image}` could not be resolved and buildc.lock.kdl records no digest for it: {why}"
                )),
            }
        }
    }
    out
}

#[derive(Default)]
pub struct Access {
    pub network: bool,
    pub ports: Vec<u16>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub image_store: bool,
    pub kvm: bool,
    pub display: bool,
    pub terminal: bool,
    pub root: bool,
    pub privileged: bool,
    pub secrets: Vec<Secret>,
}

pub struct Secret {
    pub name: String,
    pub optional: bool,
}

pub use buildc_plugin::message::Hook;

/// An entry with no values serves every call of its command.
pub struct Wanted {
    pub name: String,
    pub library: Option<String>,
    pub version: Option<String>,
    pub span: Span,
    pub children: Vec<Wanted>,
    pub settings: Vec<Setting>,
    /// The parser cannot tell a plugin from a misspelt node.
    /// These issues count only when a library holds the plugin.
    pub issues: Issues,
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
    pub active: Vec<String>,
    pub child_options: Vec<(String, String, String)>,
    pub unagreed: Vec<String>,
    pub foreign_backends: Vec<ForeignBackend>,
}

/// A library other than the library of the parent holds this backend. The backend holds its own entry and its own agreement in buildc.lock.kdl.
pub struct ForeignBackend {
    pub name: String,
    pub library: Option<String>,
    pub revision: Option<Revision>,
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

    pub(crate) fn own_access(&self) -> Vec<String> {
        own_entries(&self.plugin, &self.foreign_backends)
    }

    pub(crate) fn own_images(&self) -> Vec<(String, Option<String>)> {
        std::iter::once(&self.plugin)
            .chain(self.plugin.children.iter().filter(|child| {
                !self
                    .foreign_backends
                    .iter()
                    .any(|held| held.name == child.name)
            }))
            .filter_map(|plugin| plugin.run.as_ref())
            .flat_map(Run::held)
            .map(|(image, digest)| (image.clone(), digest.clone()))
            .collect()
    }

    pub(crate) fn foreign_path(&self, held: &ForeignBackend) -> String {
        foreign_path(&self.plugin.name, &held.name)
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
        std::iter::once(&self.plugin).chain(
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

pub(crate) fn child_path(name: &str) -> Option<(&str, &str)> {
    name.split_once('/')
}

fn copied(plugin: &Plugin) -> Option<String> {
    let folder = plugin.dir.ancestors().nth(plugin.name.split('/').count())?;
    let file = folder.join(crate::provenance::origins::FILE);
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
    wanted: &mut [Wanted],
    libraries: &Libraries,
    schema_version: Option<u32>,
    src: &Source,
    issues: &mut Issues,
) -> Vec<Enabled> {
    let enabled: Vec<Enabled> = wanted
        .iter_mut()
        .filter_map(|want| {
            let (library, dir) = match libraries.plugin(&want.name, want.library.as_deref()) {
                Ok(found) => found,
                Err(why) => {
                    issues.push(unresolved(want, why, libraries.own_library(), src));
                    return None;
                }
            };
            issues.extend(std::mem::take(&mut want.issues));
            let want = &*want;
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
            let mut plugin =
                crate::parse::plugin::load_enabled(&dir, &want.name, schema_version, src, issues)?;
            if plugin.private {
                issues.push(
                    Issue::new(
                        format!("the parent of plugin `{}` lists it as private and buildc.kdl cannot name it", want.name),
                        src,
                    )
                    .at(want.span, "a private child")
                    .help("enable the parent, which runs its private children itself"),
                );
                return None;
            }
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
            if let Some(held) = locked {
                plugin.pin(&held.images);
            }
            let (foreign, elsewhere) = attach(&mut plugin, library.as_deref(), want, libraries, schema_version, src, issues);
            let active = narrow(&mut plugin, want, &foreign, &elsewhere, src, issues);
            settings(&plugin, &want.settings, src, issues);
            for child in &want.children {
                if let Some(held) = plugin.children.iter().find(|held| held.name == child.name) {
                    settings(held, &child.settings, src, issues);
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
            let mut unagreed: Vec<String> = match (&library, &revision) {
                (Some(_), Some(_)) => {
                    let agreed = locked.map_or(&[][..], |held| &held.access[..]);
                    own_entries(&plugin, &foreign)
                        .into_iter()
                        .filter(|entry| !agreed.contains(entry))
                        .collect()
                }
                _ => Vec::new(),
            };
            for held in foreign.iter().filter(|held| held.library.is_some() && held.revision.is_some()) {
                let path = foreign_path(&plugin.name, &held.name);
                let agreed = libraries
                    .lock()
                    .plugin(held.library.as_deref(), &path)
                    .map_or(&[][..], |entry| &entry.access[..]);
                let Some(child) = plugin.children.iter().find(|child| child.name == held.name) else {
                    continue;
                };
                unagreed.extend(
                    child
                        .access_entries()
                        .into_iter()
                        .filter(|entry| !agreed.contains(entry))
                        .map(|entry| format!("{}: {entry}", held.name)),
                );
            }
            Some(Enabled {
                plugin,
                library,
                pin: want.version.clone(),
                revision,
                env,
                options,
                active,
                child_options,
                unagreed,
                foreign_backends: foreign,
            })
        })
        .collect();
    clashes(&enabled, wanted, src, issues);
    enabled
}

fn own_entries(plugin: &Plugin, foreign: &[ForeignBackend]) -> Vec<String> {
    plugin
        .access_entries()
        .into_iter()
        .filter(|entry| {
            !foreign
                .iter()
                .any(|held| entry.starts_with(&format!("{}: ", held.name)))
        })
        .collect()
}

fn foreign_path(parent: &str, backend: &str) -> String {
    format!("{parent}/{backend}")
}

pub(crate) fn defined_images(list: &crate::model::image::List, issues: &mut Issues) {
    let Some(registry) = list.registry.as_deref() else {
        return;
    };
    let ours = format!("{}/", registry.to_lowercase());
    for (_, dir) in list
        .resolver
        .plugins()
        .into_iter()
        .filter(|(library, _)| library.is_none())
    {
        let mut ignored = Issues::default();
        let Some(plugin) =
            crate::parse::plugin::load(&dir, list.schema_version, &list.repo_src, &mut ignored)
        else {
            continue;
        };
        let named = |one: &Plugin| match one.dir == plugin.dir {
            true => plugin.name.clone(),
            false => format!("{}.{}", plugin.name, one.name),
        };
        for one in std::iter::once(&plugin).chain(&plugin.children) {
            let Some(run) = &one.run else {
                continue;
            };
            if !run.image.to_lowercase().starts_with(&ours) || one.dir.join(IMAGE_FILE).is_file() {
                continue;
            }
            let manifest = one
                .dir
                .join(crate::layout::PLUGIN_FILE)
                .display()
                .to_string();
            issues.push(
                Issue::new(
                    format!(
                        "plugin `{}` runs `{}` from the registry of this repository and holds no `{IMAGE_FILE}` that builds it",
                        named(one),
                        run.image
                    ),
                    &Source::new(&manifest, ""),
                )
                .help(format!(
                    "add `{IMAGE_FILE}` beside `plugin.kdl` so the repository builds the image it publishes"
                )),
            );
        }
    }
}

const IMAGE_FILE: &str = "image.kdl";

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
                    false => format!("{}.{}", one.plugin.name, held.name),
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
        for command in &one.plugin.commands {
            let name = command.name.as_str();
            if crate::command::is_word(name) {
                issues.push(
                    Issue::new(
                        format!("plugin `{plugin}` adds the command `{name}` and buildc has its own command `{name}`"),
                        src,
                    )
                    .at(span(plugin), "takes a buildc command's name")
                    .help("drop the plugin from buildc.kdl, or copy it with `buildc copy plugin` and rename its command"),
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
        if let Some((parent, child)) = child_path(plugin) {
            let twice = enabled.iter().any(|other| {
                let foreign = other.foreign_backends.iter().map(|held| &held.name);
                other.plugin.name == parent
                    && other.active.iter().chain(foreign).any(|name| name == child)
            });
            if twice {
                issues.push(
                    Issue::new(
                        format!("plugin `{plugin}` is enabled by its path and under `{parent}`"),
                        src,
                    )
                    .at(span(parent), "enables it")
                    .at(span(plugin), "and enables it again")
                    .help(format!("drop `\"{plugin}\"`, or name the other children of `{parent}` in its block")),
                );
            }
        }
    }
}

fn attach(
    plugin: &mut Plugin,
    library: Option<&str>,
    want: &Wanted,
    libraries: &Libraries,
    schema_version: Option<u32>,
    src: &Source,
    issues: &mut Issues,
) -> (Vec<ForeignBackend>, Vec<String>) {
    let mut named: Vec<Named> = Vec::new();
    for selection in plugin.selections() {
        if named
            .iter()
            .any(|held| held.option.as_deref() == Some(selection.option.as_str()))
        {
            continue;
        }
        let set = want
            .settings
            .iter()
            .find(|set| set.name == selection.option);
        let value = set
            .and_then(|set| set.values.first())
            .or_else(|| {
                plugin
                    .options
                    .iter()
                    .find(|option| option.name == selection.option)
                    .and_then(|option| option.default.first())
            })
            .and_then(crate::model::options::Value::as_string);
        if let Some(value) = value {
            named.push(Named {
                option: Some(selection.option.clone()),
                value: value.to_string(),
                span: set.map_or(want.span, |set| set.span),
                library: set.and_then(|set| set.backend_library.clone()),
            });
        }
    }
    let available: Vec<Named> = want
        .children
        .iter()
        .filter(|child| !plugin.children.iter().any(|held| held.name == child.name))
        .map(|child| Named {
            option: None,
            value: child.name.clone(),
            span: child.span,
            library: child.library.clone(),
        })
        .collect();
    let own: Vec<String> = plugin
        .children
        .iter()
        .map(|held| held.name.clone())
        .collect();
    let mut foreign = Vec::new();
    let mut elsewhere = Vec::new();
    for Named {
        option,
        value,
        span,
        library: named_library,
    } in named.iter().chain(&available)
    {
        if own.contains(value) {
            if named_library.is_some() {
                issues.push(
                    Issue::new(
                        format!(
                            "`{value}` is a child of plugin `{}` in its own library and takes no `library=`",
                            plugin.name
                        ),
                        src,
                    )
                    .at(*span, "a child of the plugin's own library")
                    .help("drop `library=`"),
                );
            }
            continue;
        }
        if plugin.children.iter().any(|held| held.name == *value) {
            continue;
        }
        let held = match named_library {
            Some(_) => match foreign_holder(
                libraries,
                &plugin.name,
                library,
                value,
                named_library.as_deref(),
            ) {
                Ok(held) => held,
                Err((why, label)) => {
                    issues.push(Issue::new(why, src).at(*span, label));
                    continue;
                }
            },
            None => None,
        };
        let Some((from, dir)) = held else {
            let holders: Vec<String> = backend_holders(libraries, &plugin.name, library, value)
                .into_iter()
                .map(|(from, _)| from.unwrap_or_else(|| libraries.own_library().to_string()))
                .collect();
            if !holders.is_empty() {
                elsewhere.push(value.clone());
                issues.push(in_other_library(
                    &format!("backend `{value}` of plugin `{}`", plugin.name),
                    &holders,
                    "the library of its plugin",
                    *span,
                    src,
                ));
            } else if let Some(option) = option {
                issues.push(
                    Issue::new(
                        format!(
                            "option `{option}` of plugin `{}` names `{value}`, and no declared library holds `plugins/{}/{value}`",
                            plugin.name, plugin.name
                        ),
                        src,
                    )
                    .at(*span, "no such backend")
                    .help(candidates(plugin, &foreign, option, library, libraries, schema_version, src)),
                );
            }
            continue;
        };
        let path = format!("{}/{value}", plugin.name);
        let (dir, revision) = match libraries.revise_plugin(from.as_deref(), &path, dir) {
            Ok(found) => found,
            Err(why) => {
                issues.push(Issue::new(why, src).at(*span, "not readable at its locked commit"));
                continue;
            }
        };
        let Some(mut child) = crate::parse::plugin::load_child(&dir, schema_version, src, issues)
        else {
            continue;
        };
        if let Some(locked) = libraries.lock().plugin(from.as_deref(), &path) {
            child.pin(&locked.images);
        }
        plugin.children.push(child);
        foreign.push(ForeignBackend {
            name: value.clone(),
            library: from,
            revision,
        });
    }
    for Named {
        option,
        value,
        span,
        ..
    } in &named
    {
        let Some(option) = option else {
            continue;
        };
        let Some(child) = plugin.children.iter().find(|held| held.name == *value) else {
            continue;
        };
        for selection in plugin
            .selections()
            .into_iter()
            .filter(|selection| selection.option == *option)
        {
            let unfit = fits(selection, child).err().or_else(|| {
                unpassed(selection, child).map(|name| (name.to_string(), String::new()))
            });
            if let Some((name, passed)) = unfit {
                issues.push(
                    Issue::new(refused(&plugin.name, value, &name, &passed), src)
                        .at(*span, "a backend that cannot serve this call")
                        .help(candidates(
                            plugin,
                            &foreign,
                            option,
                            library,
                            libraries,
                            schema_version,
                            src,
                        )),
                );
            }
        }
    }
    (foreign, elsewhere)
}

type Holder = (Option<String>, PathBuf);

struct Named {
    option: Option<String>,
    value: String,
    span: Span,
    library: Option<String>,
}

pub(crate) fn foreign_holder(
    libraries: &Libraries,
    parent: &str,
    parent_library: Option<&str>,
    backend: &str,
    written: Option<&str>,
) -> Result<Option<Holder>, (String, &'static str)> {
    let mut holders = backend_holders(libraries, parent, parent_library, backend);
    if let Some(written) = written {
        let named = libraries.written(written);
        return holders
            .into_iter()
            .find(|(from, _)| from.as_deref() == named)
            .map(Some)
            .ok_or_else(|| {
                (
                    format!("library `{written}` holds no `plugins/{parent}/{backend}`"),
                    "not in that library",
                )
            });
    }
    if holders.is_empty() {
        return Ok(None);
    }
    if let Some(at) = libraries.serving(&holders, |(from, _)| from.as_deref()) {
        return Ok(Some(holders.swap_remove(at)));
    }
    Err((format!(
        "the libraries {} each hold `plugins/{parent}/{backend}`; `library=` on the node that names `{backend}` chooses one. `libraries default=` settles every such backend",
        crate::said(
            &holders
                .iter()
                .map(|(from, _)| format!("`{}`", from.as_deref().unwrap_or(libraries.own_library())))
                .collect::<Vec<_>>()
        )
    ), "held by several libraries"))
}

pub(crate) fn backend_holders(
    libraries: &Libraries,
    parent: &str,
    parent_library: Option<&str>,
    backend: &str,
) -> Vec<Holder> {
    libraries
        .plugin_children(parent)
        .into_iter()
        .filter(|(from, name, _)| from.as_deref() != parent_library && name == backend)
        .map(|(from, _, dir)| (from, dir))
        .collect()
}

pub(crate) fn refused(parent: &str, backend: &str, option: &str, passed: &str) -> String {
    match passed.is_empty() {
        true => format!("backend `{backend}` of plugin `{parent}` takes no value for `{option}` that this call can pass"),
        false => format!("backend `{backend}` of plugin `{parent}` does not accept `{option}` `{passed}`"),
    }
}

pub(crate) fn serves_every<'a>(
    selections: impl IntoIterator<Item = &'a Selection>,
    option: &str,
    child: &Plugin,
) -> bool {
    selections
        .into_iter()
        .filter(|selection| selection.option == option)
        .all(|selection| fits(selection, child).is_ok())
}

pub(crate) fn backends_by_option(
    plugin: &Plugin,
    foreign: &[ForeignBackend],
    library: Option<&str>,
    libraries: &Libraries,
    schema_version: Option<u32>,
    src: &Source,
) -> Vec<(String, Vec<String>)> {
    let mut ignored = Issues::default();
    let others: Vec<(String, Plugin)> = libraries
        .plugin_children(&plugin.name)
        .into_iter()
        .filter(|(from, name, _)| {
            from.as_deref() != library && !plugin.children.iter().any(|held| held.name == *name)
        })
        .filter_map(|(from, _, dir)| {
            let child = crate::parse::plugin::load_child(&dir, schema_version, src, &mut ignored)?;
            Some((
                from.unwrap_or_else(|| libraries.own_library().to_string()),
                child,
            ))
        })
        .collect();
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for selection in plugin.selections() {
        let option = selection.option.as_str();
        if out.iter().any(|(held, _)| held == option) {
            continue;
        }
        let serves = |child: &Plugin| serves_every(plugin.selections(), option, child);
        let found = plugin
            .children
            .iter()
            .filter(|child| serves(child))
            .map(|child| {
                let from = foreign
                    .iter()
                    .find(|held| held.name == child.name)
                    .map(|held| held.library.as_deref().unwrap_or(libraries.own_library()));
                labelled(child, from)
            })
            .chain(
                others
                    .iter()
                    .filter(|(_, child)| serves(child))
                    .map(|(from, child)| labelled(child, Some(from))),
            )
            .collect();
        out.push((option.to_string(), found));
    }
    out
}

fn labelled(child: &Plugin, library: Option<&str>) -> String {
    let mut out = format!("`{}`", child.name);
    if let Some(library) = library {
        out.push_str(&format!(" ({library})"));
    }
    if !child.targets.is_empty() {
        out.push_str(&format!(" for {}", child.targets_listed()));
    }
    out
}

pub(crate) fn candidates(
    plugin: &Plugin,
    foreign: &[ForeignBackend],
    option: &str,
    library: Option<&str>,
    libraries: &Libraries,
    schema_version: Option<u32>,
    src: &Source,
) -> String {
    let found = backends_by_option(plugin, foreign, library, libraries, schema_version, src)
        .into_iter()
        .find(|(held, _)| held == option)
        .map(|(_, found)| found)
        .unwrap_or_default();
    match found.is_empty() {
        true => format!(
            "no enabled library holds a backend of `{}` that serves option `{option}`",
            plugin.name
        ),
        false => format!(
            "the backends that serve option `{option}` are {}",
            crate::said(&found)
        ),
    }
}

fn narrow(
    plugin: &mut Plugin,
    want: &Wanted,
    foreign: &[ForeignBackend],
    elsewhere: &[String],
    src: &Source,
    issues: &mut Issues,
) -> Vec<String> {
    let backends: Vec<String> = plugin.backends().into_iter().map(str::to_string).collect();
    let nameable: Vec<String> = plugin
        .children
        .iter()
        .filter(|held| !held.private)
        .map(|held| format!("`{}`", held.name))
        .collect();
    let mut active = Vec::new();
    let extensions: Vec<&Wanted> = want
        .children
        .iter()
        .filter(|child| {
            !foreign.iter().any(|held| held.name == child.name) && !elsewhere.contains(&child.name)
        })
        .collect();
    for child in &extensions {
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
    if extensions.is_empty() {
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
        .filter_map(|option| {
            let values = set
                .iter()
                .find(|set| set.name == option.name)
                .map_or(&option.default, |set| &set.values);
            (!is_null(values)).then(|| (option.name.clone(), env_value(option.ty, values)))
        })
        .collect()
}

/// A child's option takes the child's name as a prefix so that it cannot collide with an option of the parent.
pub(crate) fn variable(plugin: &Plugin, child: Option<&str>, option: &str) -> String {
    let child = child.or_else(|| child_path(&plugin.name).map(|(_, child)| child));
    match plugin.env_names.iter().find(|(held, _)| held == option) {
        Some((_, variable)) => variable.clone(),
        None => match child {
            Some(child) => env_name(&format!("{child}-{option}")),
            None => env_name(option),
        },
    }
}

/// Every tool that a plugin starts inherits the plugin's environment.
/// Every local user can read podman's `-e` values in the process list.
pub(crate) fn declared_env<'a>(
    declared: impl IntoIterator<Item = &'a (String, String)>,
    env: &[(String, String)],
) -> Vec<(String, String)> {
    let variables: Vec<&String> = declared.into_iter().map(|(_, variable)| variable).collect();
    env.iter()
        .filter(|(name, _)| variables.contains(&name))
        .cloned()
        .collect()
}

pub(crate) fn typed_options(
    type_of: impl Fn(&str) -> Option<OptType>,
    values: &[(String, String)],
) -> Result<buildc_plugin::message::Map<String, buildc_plugin::message::Value>, String> {
    use buildc_plugin::message::Value as Json;
    let mut options = buildc_plugin::message::Map::new();
    for (name, value) in values {
        let typed = match type_of(name) {
            None => continue,
            // A secret reaches the container only as a podman secret.
            Some(OptType::Secret) => continue,
            Some(OptType::String | OptType::Password) => Json::from(value.as_str()),
            Some(OptType::Bool) => match value.as_str() {
                "true" | "1" => Json::Bool(true),
                "false" | "0" => Json::Bool(false),
                other => {
                    return Err(format!(
                        "option `{name}` holds `{other}`. That value is no bool"
                    ))
                }
            },
            Some(OptType::List) => Json::Array(value.split_whitespace().map(Json::from).collect()),
        };
        options.insert(name.clone(), typed);
    }
    Ok(options)
}

fn variables(plugin: &Plugin, child: Option<&str>, set: &[Setting]) -> Vec<(String, String)> {
    plugin
        .options
        .iter()
        .filter_map(|option| {
            let name = variable(plugin, child, &option.name);
            let values = set
                .iter()
                .find(|set| set.name == option.name)
                .map_or(&option.default, |set| &set.values);
            (!is_null(values)).then(|| (name, env_value(option.ty, values)))
        })
        .collect()
}

fn unresolved(want: &Wanted, why: Unresolved, own: &str, src: &Source) -> Issue {
    if let Unresolved::Absent { elsewhere, .. } = &why {
        if !elsewhere.is_empty() {
            let holders: Vec<String> = elsewhere
                .iter()
                .map(|library| library.as_deref().unwrap_or(own).to_string())
                .collect();
            let what = format!("plugin `{}`", want.name);
            return in_other_library(&what, &holders, "the default library", want.span, src);
        }
    }
    let (problem, label, help) =
        why.said("plugin", crate::layout::PLUGIN_FILE, &want.name, Some(own));
    let names_a_plugin = want.library.is_some() || want.version.is_some();
    if names_a_plugin {
        return Issue::new(problem, src).at(want.span, label).help(help);
    }
    let issue = Issue::new(
        format!(
            "`{}` is not a valid node of buildc or available plugins",
            want.name.escape_debug()
        ),
        src,
    )
    .at(want.span, "unknown node");
    match &why {
        Unresolved::Absent { unread, .. } if !unread.is_empty() => issue.help(help),
        _ => issue,
    }
}

fn in_other_library(what: &str, holders: &[String], read: &str, span: Span, src: &Source) -> Issue {
    let held: Vec<String> = holders.iter().map(|name| format!("`{name}`")).collect();
    let fixes: Vec<String> = holders
        .iter()
        .map(|name| format!("`library={name:?}`"))
        .collect();
    Issue::new(
        format!(
            "{what} is in library {} and not in {read}",
            crate::said(&held)
        ),
        src,
    )
    .at(span, "in another library")
    .help(format!(
        "add {}; a name with no `library=` reads {read}",
        fixes.join(" or ")
    ))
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
        targets: Vec::new(),
        private: false,
        run: Some(Run {
            image: "registry.fedoraproject.org/fedora:44".into(),
            digest: Some(format!("sha256:{}", "0".repeat(64))),
            exec: Some("/bin/sh".into()),
            args: Vec::new(),
            init,
            uses: Vec::new(),
        }),
        access,
        hooks: Vec::new(),
        options: Vec::new(),
        env_names: Vec::new(),
        entry: None,
        commands: Vec::new(),
        children: Vec::new(),
    }
}

#[cfg(test)]
pub(crate) fn takes(plugin: &mut Plugin, args: Vec<Opt>, options: Vec<Opt>) {
    let mut entry = Command {
        name: plugin.name.clone(),
        is_entry: true,
        ..Command::default()
    };
    let args = args.into_iter().map(|input| (input, false));
    let options = options.into_iter().map(|input| (input, true));
    for (input, flag) in args.chain(options) {
        entry.params.push(Param {
            name: input.name.clone(),
            flag,
            ty: input.ty,
            description: String::new(),
            default: Vec::new(),
            choices: input.choices.clone(),
            from_builds: false,
            reference: false,
            files: None,
            group: None,
        });
        if flag {
            entry.options.push(input);
        }
    }
    plugin.entry = Some(entry);
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_backend_is_named_with_its_library_and_the_targets_it_serves() {
        let mut child = super::probe(super::Access::default(), false);
        child.name = "bootc".into();
        assert_eq!(super::labelled(&child, None), "`bootc`");
        child.name = "image-builder".into();
        child.targets = vec!["lineage/fedora".into()];
        assert_eq!(
            super::labelled(&child, None),
            "`image-builder` for `lineage/fedora`"
        );
        child.name = "bootc-anywhere".into();
        child.targets = vec!["lineage/fedora".into(), "lineage/debian".into()];
        assert_eq!(
            super::labelled(&child, Some("contrib")),
            "`bootc-anywhere` (contrib) for `lineage/fedora` or `lineage/debian`"
        );
    }

    #[test]
    fn a_used_image_is_locked_and_pinned_with_the_image_that_the_run_starts() {
        let mut plugin = super::probe(super::Access::default(), false);
        plugin.run.as_mut().unwrap().image = "ghcr.io/example/tool:1".into();
        plugin.run.as_mut().unwrap().digest = None;
        plugin.run.as_mut().unwrap().uses = vec![super::UsedImage {
            image: "ghcr.io/example/live:2".into(),
            digest: None,
            span: crate::diag::Span::default(),
        }];
        assert!(plugin.tagged());
        let locked = plugin.locked_images();
        assert_eq!(
            locked,
            [
                ("ghcr.io/example/tool:1".to_string(), None),
                ("ghcr.io/example/live:2".to_string(), None)
            ]
        );
        let digest = Some(format!("sha256:{}", "2".repeat(64)));
        plugin.pin(&[("ghcr.io/example/live:2".to_string(), digest.clone())]);
        assert_eq!(plugin.run.as_ref().unwrap().uses[0].digest, digest);
        assert_eq!(plugin.run.as_ref().unwrap().uses[0].name(), "live");
        assert_eq!(
            plugin.images(),
            [format!("ghcr.io/example/live@sha256:{}", "2".repeat(64))]
        );
    }

    #[test]
    fn a_parent_lock_entry_holds_its_own_images_and_never_a_foreign_backend_image() {
        let with_image = |name: &str, image: &str| {
            let mut held = super::probe(super::Access::default(), false);
            held.name = name.into();
            held.run.as_mut().unwrap().image = image.into();
            held
        };
        let mut parent = with_image("disk", "ghcr.io/example/disk:1");
        parent.children = vec![
            with_image("near", "ghcr.io/example/near:1"),
            with_image("far", "ghcr.io/contrib/far:1"),
            with_image("builds", crate::parse::plugin::TARGET_IMAGE),
        ];
        let enabled = super::Enabled {
            plugin: parent,
            library: None,
            pin: None,
            revision: None,
            env: Vec::new(),
            options: Vec::new(),
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: vec![super::ForeignBackend {
                name: "far".into(),
                library: Some("contrib".into()),
                revision: None,
            }],
        };
        let images: Vec<String> = enabled
            .own_images()
            .into_iter()
            .map(|(image, _)| image)
            .collect();
        assert_eq!(images, ["ghcr.io/example/disk:1", "ghcr.io/example/near:1"]);
    }

    #[test]
    fn a_local_plugin_is_named_with_its_version_library_licence_and_pin() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-summary-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
            "schema-version 1\nlibraries default=\"mine\" {\n    local {\n        mine { source \".\" }\n    }\n}\ndisk\n",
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
            "schema-version 1\ndisk {\n    timeout \"90\"\n    qemu {\n        memory \"4G\"\n    }\n}\n",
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
    fn a_files_value_names_its_folder_and_its_patterns() {
        let load = |args: &str| {
            let root = std::env::temp_dir().join(format!(
                "buildc-plugin-files-arg-{}-{}",
                std::process::id(),
                args.len()
            ));
            let _ = std::fs::remove_dir_all(&root);
            crate::init::put(&root.join("buildc.kdl"), "schema-version 1\nvm\n").unwrap();
            crate::init::put(
                &root.join("plugins/vm/plugin.kdl"),
                &format!(
                    "schema-version 1\ndescription \"Boots\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
                     option \"dir\" type=\"string\" {{\n    default \"out/\"\n}}\n\
                     commands {{\n    command \"run\" {{\n        description \"boot\"\n        \
                     args {{\n            {args}\n        }}\n    }}\n}}\n"
                ),
            )
            .unwrap();
            let (list, issues) = crate::model::image::List::load(&root);
            std::fs::remove_dir_all(&root).unwrap();
            (list, issues.plain())
        };
        let (list, said) =
            load("image from=\"files\" in=\"{dir}\" { match \"*.qcow2\" \"*.raw\" }");
        assert_eq!(said, "");
        let files = list.plugins[0].plugin.commands[0].params[0]
            .files
            .as_ref()
            .expect("the value takes files");
        assert_eq!(files.within, "{dir}");
        assert_eq!(files.patterns, ["*.qcow2", "*.raw"]);

        for (args, said) in [
            ("image from=\"files\" in=\"out/\"", "lacks `in` or `match`"),
            ("image in=\"out/\" { match \"*.raw\" }", "takes no files"),
            (
                "image from=\"files\" in=\"../\" { match \"*.raw\" }",
                "outside the repository",
            ),
            (
                "image from=\"files\" in=\"out/\" { match \"*.raw\"; choices \"a\" }",
                "lists `choices`",
            ),
        ] {
            let (_, issues) = load(args);
            assert!(issues.contains(said), "{args}: {issues}");
        }
    }

    #[test]
    fn each_secret_node_says_whether_its_names_are_optional() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-optional-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\nvm\n").unwrap();
        crate::init::put(
            &root.join("plugins/vm/plugin.kdl"),
            "schema-version 1\ndescription \"Boots\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             access {\n    secret \"REGISTRY_TOKEN\"\n    \
             secret \"VM_PASSWORD_HASH\" \"REGISTRY_TOKEN\" optional=#true\n}\n",
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(
            said.contains("secret `REGISTRY_TOKEN` is declared twice"),
            "{said}"
        );
        let declared: Vec<(&str, bool)> = list.plugins[0]
            .plugin
            .access
            .secrets
            .iter()
            .map(|secret| (secret.name.as_str(), secret.optional))
            .collect();
        assert_eq!(
            declared,
            [("REGISTRY_TOKEN", false), ("VM_PASSWORD_HASH", true)]
        );
    }

    #[test]
    fn access_refuses_git_an_empty_path_a_secret_that_is_no_variable_and_no_port() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-access-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Disks\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             access {\n    writes \".git/hooks\"\n    reads \"\"\n    secret \"A=B\"\n    \
             port \"2222\" \"0\" \"ssh\" \"65536\"\n}\n",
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
        for port in ["0", "ssh", "65536"] {
            assert!(
                said.contains(&format!("`{port}` is not a port number")),
                "{said}"
            );
        }
        let access = &list.plugins[0].plugin.access;
        assert!(access.writes.is_empty() && access.reads.is_empty() && access.secrets.is_empty());
        assert_eq!(access.ports, [2222]);
    }

    #[test]
    fn a_plugin_command_that_takes_a_taken_name_fails_check() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\none\ntwo\nthree\n",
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
        assert!(said.contains("buildc.kdl:4:1]"), "{said}");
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
    fn a_used_image_takes_its_digest_from_the_lock_and_its_plugin_entry_records_it() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-uses-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             run {\n    image \"registry.fedoraproject.org/fedora:44\"\n    uses \"ghcr.io/example/live:1\"\n}\n\
             access {\n    image-store\n}\n",
        )
        .unwrap();
        let run_digest = format!("sha256:{}", "1".repeat(64));
        let used_digest = format!("sha256:{}", "2".repeat(64));
        crate::init::put(
            &root.join("buildc.lock.kdl"),
            &format!(
                "plugin \"disk\" {{\n    image \"registry.fedoraproject.org/fedora:44\" digest=\"{run_digest}\"\n    \
                 image \"ghcr.io/example/live:1\" digest=\"{used_digest}\"\n}}\n"
            ),
        )
        .unwrap();
        let (list, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        let enabled = &list.plugins[0];
        let used = &enabled.plugin.run.as_ref().unwrap().uses[0];
        assert_eq!(used.digest, Some(used_digest.clone()));
        assert_eq!(
            enabled.own_images(),
            [
                (
                    "registry.fedoraproject.org/fedora:44".to_string(),
                    Some(run_digest)
                ),
                ("ghcr.io/example/live:1".to_string(), Some(used_digest)),
            ]
        );
    }

    #[test]
    fn a_tagged_used_image_takes_the_digest_that_skopeo_resolves_and_a_pinned_one_is_never_asked() {
        let dir = std::env::temp_dir().join(format!("buildc-resolve-uses-{}", std::process::id()));
        let log = dir.join("skopeo.log");
        let digest = format!("sha256:{}", "4".repeat(64));
        super::stand_in(
            &dir.join("bin"),
            "skopeo",
            &format!("echo \"$@\" >> '{}'\necho {digest}", log.display()),
        );
        let mut plugin = super::probe(super::Access::default(), false);
        let pinned = format!("ghcr.io/example/kept@sha256:{}", "5".repeat(64));
        // The run image holds a digest. resolve_unlocked then asks skopeo about the tagged used image alone.
        plugin.run.as_mut().unwrap().digest = Some(digest.clone());
        plugin.run.as_mut().unwrap().uses = vec![
            super::UsedImage {
                image: "ghcr.io/example/live:1".into(),
                digest: None,
                span: crate::diag::Span::default(),
            },
            super::UsedImage {
                image: pinned.clone(),
                digest: None,
                span: crate::diag::Span::default(),
            },
        ];
        let system = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{system}", dir.join("bin").display()));
        let said = super::resolve_unlocked(&mut plugin);
        std::env::set_var("PATH", system);
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(said, Vec::<String>::new());
        assert_eq!(
            calls,
            "inspect --format {{.Digest}} docker://ghcr.io/example/live:1\n"
        );
        let uses = &plugin.run.as_ref().unwrap().uses;
        assert_eq!(uses[0].digest, Some(digest));
        assert_eq!(uses[1].digest, None);
        assert_eq!(uses[1].pinned(), Some(pinned));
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
            &format!("schema-version 1\nname \"Root\"\nbuilds {{\n    one \"./one\"\n}}\ndisk version=\"{pin}\"\n"),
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
    fn an_option_of_a_child_keeps_its_variable_when_its_path_enables_the_child() {
        let mut child = super::probe(super::Access::default(), false);
        child.name = "qemu".into();
        let under_parent = super::variable(&child, Some("qemu"), "memory");
        child.name = "vm/qemu".into();
        assert_eq!(super::variable(&child, None, "memory"), under_parent);
        assert_eq!(under_parent, "OPT_QEMU_MEMORY");
    }

    #[test]
    fn a_manifest_reads_its_hooks_its_values_and_a_variable_that_starts_with_an_underscore() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             hooks \"check\" \"generate\"\n\
             option \"timeout\" type=\"string\" env=\"_TIMEOUT\" {\n    description \"T\"\n    default \"60\"\n}\n\
             option \"size\" type=\"string\" {\n    description \"S\"\n    default \"4G\"\n}\n\
             option \"quiet\" type=\"bool\" {\n    default #false\n}\n\
             commands {\n    command \"build\" {\n        description \"B\"\n\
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
            [
                ("_TIMEOUT".to_string(), "60".to_string()),
                ("OPT_SIZE".to_string(), "4G".to_string()),
                ("OPT_QUIET".to_string(), "0".to_string())
            ]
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
                ("timeout", true, false),
                ("size", true, false),
                ("quiet", true, false)
            ]
        );
        use crate::model::options::OptType;
        let types: Vec<OptType> = params.iter().map(|param| param.ty).collect();
        assert!(matches!(
            types[..],
            [
                OptType::String,
                OptType::String,
                OptType::String,
                OptType::Bool
            ]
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
            ..super::Selection::default()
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
    fn a_command_value_is_a_named_node_in_args() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-values-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             commands {\n    command \"build\" {\n        arg \"kind\"\n\
                     args {\n            type \"qcow2\"\n            Target\n            size\n            size\n        }\n        flags {\n            force\n        }\n    }\n}\n",
        )
        .unwrap();
        let (_, issues) = crate::model::image::List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        for refusal in [
            "unknown node `arg` in command",
            "unknown node `flags` in command",
            "the node names the value and takes nothing on its line",
            "`Target` is not a name",
            "`size` is declared twice",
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\ndisk\n").unwrap();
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
