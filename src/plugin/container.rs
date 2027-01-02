use crate::copy;
use crate::init::Scratch;
use crate::plugin::{Access, Plugin, Run};
use common::prompt::Prompt;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const REPO: &str = "/repo";
const GITLINK_MODE: &str = "160000 ";
pub(crate) const PLAN: &str = "/plan/plan.json";
/// A container tool that runs as root keeps its images here.
const ROOT_STORE: &str = "/var/lib/containers/storage";
const WAYLAND_DIR: &str = "/tmp/wl";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Podman,
    Docker,
}

impl Tool {
    pub fn program(self) -> &'static str {
        match self {
            Self::Podman => "podman",
            Self::Docker => "docker",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        match name {
            "podman" => Some(Self::Podman),
            "docker" => Some(Self::Docker),
            _ => None,
        }
    }
}

/// The container tool keeps an image under localhost/ in its local store. No registry serves such an image.
pub(crate) fn is_local(image: &str) -> bool {
    image.starts_with("localhost/")
}

pub fn tool() -> Result<Tool, String> {
    if let Some(named) = std::env::var_os("BUILDC_CONTAINER") {
        let named = named.to_string_lossy();
        return Tool::named(&named).ok_or_else(|| {
            format!("BUILDC_CONTAINER names `{named}` but buildc runs a plugin with `podman` or `docker` only")
        });
    }
    if let Some(file) = config_file() {
        if let Some(tool) = crate::parse::config::container(&file)? {
            return Ok(tool);
        }
    }
    [Tool::Podman, Tool::Docker]
        .into_iter()
        .find(|tool| on_path(tool.program()))
        .ok_or_else(|| {
            "buildc runs a plugin in a container and finds neither podman nor docker on PATH"
                .to_string()
        })
}

fn config_file() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|dir| dir.join("buildc").join("config.kdl"))
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

/// How the target image reaches the root store.
pub enum Handoff<'a> {
    Load {
        archive: &'a Path,
        image: &'a str,
        tag: Option<&'a str>,
    },
    /// A pinned reference that the root store pulls. `podman load` would give the image a new digest that the reference no longer names.
    Pull {
        reference: &'a str,
        tag: Option<&'a str>,
    },
}

pub struct Launch<'a> {
    pub plugin: &'a Plugin,
    pub env: &'a [(String, String)],
    pub repo: &'a Path,
    pub args: Vec<String>,
    /// The plan file sits inside the repository or in a private scratch folder because the container tool can relabel it for good.
    pub plan: Option<&'a Path>,
    pub image: Option<String>,
    pub exec: Option<String>,
    pub handoff: Option<Handoff<'a>>,
    pub writable: bool,
    pub stdin: bool,
    pub terminal: bool,
    pub files: &'a [(PathBuf, String)],
    /// The user agreed to run this call without SELinux separation.
    pub unconfined: bool,
    pub typed_secrets: &'a [(String, String)],
}

pub struct Host {
    pub image_store: Option<PathBuf>,
    pub wayland: Option<(PathBuf, String)>,
    pub desktop: bool,
    pub secrets: Option<PathBuf>,
    pub ports: Vec<(u16, u16)>,
}

impl Host {
    fn of(tool: Tool, access: &Access, secrets: Option<PathBuf>) -> Result<Self, String> {
        // A root plugin runs under rootful podman and its fixed root store.
        // `podman info` run by the user names the store of the user.
        let image_store = match access.image_store && !access.root && tool == Tool::Podman {
            true => Some(image_store()?.root),
            false => None,
        };
        let wayland = std::env::var_os("XDG_RUNTIME_DIR")
            .zip(std::env::var_os("WAYLAND_DISPLAY"))
            .map(|(dir, display)| (PathBuf::from(dir), display.to_string_lossy().into_owned()));
        let ports = access
            .ports
            .iter()
            .map(|port| free_port().map(|free| (*port, free)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            image_store,
            desktop: wayland.is_some() || std::env::var_os("DISPLAY").is_some(),
            wayland,
            secrets,
            ports,
        })
    }
}

/// The listener closes before the container tool binds the port. Another program can take the port in that interval.
fn free_port() -> Result<u16, String> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|err| format!("cannot find a free port on 127.0.0.1: {err}"))
}

pub(crate) struct ImageStore {
    pub(crate) driver: String,
    pub(crate) root: PathBuf,
}

pub(crate) fn image_store() -> Result<ImageStore, String> {
    let out = Command::new("podman")
        .args([
            "info",
            "--format",
            // The driver comes first because a driver name holds no space and the root path can.
            "{{.Store.GraphDriverName}} {{.Store.GraphRoot}}",
        ])
        .output()
        .map_err(|err| format!("cannot run `podman info`: {err}"))?;
    let store = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match store.split_once(' ') {
        Some((driver, root)) if out.status.success() => Ok(ImageStore {
            driver: driver.to_string(),
            root: PathBuf::from(root),
        }),
        _ => Err(format!(
            "`podman info` named no image store: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

pub(crate) const PULL_STARTS: &str = "buildc-plugin-image-pull ";
pub(crate) const PULL_ENDS: &str = "buildc-plugin-image-pulled";

pub(crate) fn run_of(plugin: &Plugin) -> Result<&Run, String> {
    plugin.run.as_ref().ok_or_else(|| {
        format!(
            "plugin `{}` has no image to run because its `run` node is absent or the load refused it",
            plugin.name
        )
    })
}

fn init_name(plugin: &Plugin) -> String {
    format!(
        "buildc-plugin-{}-{}",
        plugin.name.replace('/', "-"),
        std::process::id()
    )
}

pub fn run_argv(tool: Tool, launch: &Launch, host: &Host) -> Result<Vec<String>, String> {
    let plugin = launch.plugin;
    let access = &plugin.access;
    let run = run_of(plugin)?;
    if tool == Tool::Docker {
        // Only podman was measured to grant these entries.
        let podman_only = [
            (run.init, "init"),
            (access.root, "root"),
            (access.image_store, "image-store"),
            (access.privileged, "privileged"),
            (launch.image.is_some(), "{target-image}"),
        ];
        if let Some((_, entry)) = podman_only.iter().find(|(declared, _)| *declared) {
            return Err(format!(
                "plugin `{}` declares `{entry}` and buildc grants `{entry}` through podman alone. Set `BUILDC_CONTAINER=podman`.",
                plugin.name
            ));
        }
    }

    let mut argv: Vec<String> = vec![tool.program().into(), "run".into()];
    let mut add = |words: &[&str]| argv.extend(words.iter().map(|word| word.to_string()));
    match run.init {
        true => add(&["-d", "--name", &init_name(plugin), "--systemd=always"]),
        false => add(&["--rm"]),
    }
    if launch.stdin && !run.init {
        add(&["-i"]);
    }
    if launch.terminal && !run.init {
        add(&["-t"]);
    }
    // systemd as the first process keeps a system bus only with a writable root and the default capabilities.
    // `bootc install` cannot label its own process as `install_t` under a read-only root.
    if !run.init && !access.privileged {
        add(&["--read-only"]);
        // The container's own podman needs the default capabilities of its user namespace.
        if !access.image_store {
            add(&["--cap-drop=all"]);
            // Root in the container cannot write into the folders of the user without DAC_OVERRIDE.
            if access.root && !access.writes.is_empty() {
                add(&["--cap-add=DAC_OVERRIDE"]);
            }
        }
    }
    let asks = plugin.asks();
    let entries: Vec<&str> = asks.iter().map(|(_, entry, _)| entry.as_str()).collect();
    // A security option has no effect on a host without its module.
    // One argument list then serves every host.
    let separated = !launch.unconfined && separated(plugin);
    if !separated {
        add(&["--security-opt", "label=disable"]);
    }
    if crate::plugin::apparmor_refuses(&entries) {
        add(&["--security-opt", "apparmor=unconfined"]);
        // On Ubuntu the container's podman cannot re-execute itself when it is the first process.
        // Podman refuses `--init` beside `--pid=host`.
        if !run.init && !access.privileged {
            add(&["--init"]);
        }
    }

    // The container tool publishes no port of a container on --network=none.
    if !access.network && host.ports.is_empty() {
        add(&["--network=none"]);
    }
    for (inside, outside) in &host.ports {
        add(&["-p", &format!("127.0.0.1:{outside}:{inside}")]);
        add(&["-e", &format!("PORT_{inside}={outside}")]);
    }
    let volumes = volumes(launch)?;
    for volume in &volumes {
        add(&["-v", volume]);
    }
    if !volumes.is_empty() {
        add(&["-w", REPO]);
    }
    if let Some(plan) = launch.plan {
        // The container tool reads a source path that is not absolute as the name of a volume.
        let plan = plan
            .canonicalize()
            .map_err(|err| format!("{}: {err}", plan.display()))?;
        // The `z` option relabels the plan file for good. A container without label separation reads the file without a relabel.
        let mode = match separated {
            true => "ro,z",
            false => "ro",
        };
        add(&["-v", &format!("{}:{PLAN}:{mode}", plan.display())]);
    }
    let repo = launch
        .repo
        .canonicalize()
        .map_err(|err| format!("{}: {err}", launch.repo.display()))?;
    for (file, inside) in launch.files {
        // The z mount option changes the SELinux label of the file on the host.
        let mode = match (separated, file.starts_with(&repo)) {
            (true, true) => "ro,z",
            (true, false) => {
                return Err(format!(
                    "`{}` sits outside the repository and the container keeps SELinux separation",
                    file.display()
                ))
            }
            (false, _) => "ro",
        };
        add(&["-v", &format!("{}:{inside}:{mode}", file.display())]);
    }
    if access.image_store {
        let store = match &host.image_store {
            Some(store) => store.display().to_string(),
            None => ROOT_STORE.to_string(),
        };
        // libpod records the host path of the store in its database.
        // The store mounts at that same path inside the container.
        add(&["--device", "/dev/fuse", "-v", &format!("{store}:{store}")]);
        add(&["-e", &format!("BUILDC_IMAGE_STORE={store}")]);
    }
    if access.kvm {
        add(&["--device", "/dev/kvm"]);
        // Debian and Ubuntu grant `/dev/kvm` to the `kvm` group alone.
        // A rootless container drops the supplementary groups of the user.
        // `keep-groups` is an option of podman alone.
        if tool == Tool::Podman {
            add(&["--group-add", "keep-groups"]);
        }
    }
    if access.display {
        let (dir, display) = host.wayland.as_ref().ok_or_else(|| {
            format!(
                "plugin `{}` opens a window but this session has no Wayland display",
                plugin.name
            )
        })?;
        add(&[
            "-v",
            &format!("{}:{WAYLAND_DIR}/{display}", dir.join(display).display()),
            "-e",
            &format!("XDG_RUNTIME_DIR={WAYLAND_DIR}"),
            "-e",
            &format!("WAYLAND_DISPLAY={display}"),
            "-e",
            "GDK_BACKEND=wayland",
        ]);
    }
    if access.privileged {
        // `bootc install to-disk` refuses to run without `--pid=host`.
        add(&["--privileged", "--pid=host", "-v", "/dev:/dev"]);
    }
    if let Some(file) = &host.secrets {
        add(&["--env-file", &file.display().to_string()]);
    }
    for (name, value) in launch.env {
        add(&["-e", &format!("{name}={value}")]);
    }

    let image = match (launch.image.clone(), run.pinned()) {
        (Some(image), _) | (None, Some(image)) => image,
        (None, None) => {
            return Err(format!(
                "plugin `{}` names `{}` by its tag and buildc.lock.kdl records no digest for it; `buildc generate` records it",
                launch.plugin.name, run.image
            ))
        }
    };
    let image = image.as_str();
    match run.init {
        true => add(&[image, "/sbin/init"]),
        false => {
            if let Some(exec) = launch.exec.as_ref().or(run.exec.as_ref()) {
                add(&["--entrypoint", exec]);
            }
            argv.push(image.to_string());
            argv.extend(launch.args.iter().cloned());
        }
    }
    Ok(argv)
}

fn volumes(launch: &Launch) -> Result<Vec<String>, String> {
    let access = &launch.plugin.access;
    let mut out = Vec::new();
    for (path, mode) in access
        .reads
        .iter()
        .map(|path| (path, "ro"))
        .chain(access.writes.iter().map(|path| (path, "rw")))
    {
        let mode = match launch.writable {
            true => mode,
            false => "ro",
        };
        if let Some(source) = mounted(launch.repo, path, mode == "rw")? {
            out.push(format!(
                "{}:{REPO}/{}:{mode}",
                source.display(),
                path.trim_end_matches('/')
            ));
        }
    }
    Ok(out)
}

pub(super) fn mounted(repo: &Path, path: &str, writes: bool) -> Result<Option<PathBuf>, String> {
    let at = repo.join(path);
    let home = repo
        .canonicalize()
        .map_err(|err| format!("{}: {err}", repo.display()))?;
    let outside = |real: &Path| {
        format!(
            "buildc does not mount `{path}` because it leads to {} outside the repository",
            real.display()
        )
    };
    if !at.exists() {
        if !writes {
            return Ok(None);
        }
        let existing = at.ancestors().find(|dir| dir.exists()).unwrap_or(repo);
        let real = existing
            .canonicalize()
            .map_err(|err| format!("{}: {err}", existing.display()))?;
        if !real.starts_with(&home) {
            return Err(outside(&real));
        }
        std::fs::create_dir_all(&at).map_err(|err| format!("{}: {err}", at.display()))?;
    }
    let real = at
        .canonicalize()
        .map_err(|err| format!("{}: {err}", at.display()))?;
    let Ok(inside) = real.strip_prefix(&home) else {
        return Err(outside(&real));
    };
    match inside.components().next() {
        None => Err(format!(
            "`{path}` leads to the repository root and a plugin mounts only the paths inside the root"
        )),
        Some(_) if inside.components().any(|part| part.as_os_str() == ".git") => Err(format!(
            "`{path}` leads into `.git` and no plugin mounts a path in `.git`"
        )),
        Some(_) if !writes => Ok(Some(real)),
        Some(_) => {
            if holds_git(&real)? {
                return Err(format!(
                    "`{path}` holds a `.git` entry and a plugin that writes the entry can redirect a git directory"
                ));
            }
            if let Some(module) = submodules(&home)?
                .into_iter()
                .find(|module| module.starts_with(&real) || real.starts_with(module))
            {
                return Err(format!(
                    "`{path}` overlaps the submodule at {} and a plugin that writes there can give the submodule a git directory",
                    module.display()
                ));
            }
            Ok(Some(real))
        }
    }
}

/// A submodule that is not checked out has no `.git` entry on disk and only the index records its path.
fn submodules(home: &Path) -> Result<Vec<PathBuf>, String> {
    let out = match Command::new("git")
        .arg("-C")
        .arg(home)
        .args(["ls-files", "--stage", "-z"])
        // The match for `not a git repository` below needs the message of git in English.
        .env("LC_ALL", "C")
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(format!(
                "cannot run `git ls-files` in {}: {err}",
                home.display()
            ))
        }
    };
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return match said.contains("not a git repository") {
            true => Ok(Vec::new()),
            false => Err(format!(
                "buildc cannot tell where the submodules of {} are because `git ls-files` failed: {}",
                home.display(),
                said.trim()
            )),
        };
    }
    Ok(out
        .stdout
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let entry = std::str::from_utf8(entry).ok()?;
            let (meta, path) = entry.split_once('\t')?;
            meta.starts_with(GITLINK_MODE).then(|| home.join(path))
        })
        .collect())
}

fn holds_git(dir: &Path) -> Result<bool, String> {
    let entries = std::fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("{}: {err}", dir.display()))?;
        if entry.file_name() == ".git" {
            return Ok(true);
        }
        let kind = entry
            .file_type()
            .map_err(|err| format!("{}: {err}", entry.path().display()))?;
        if kind.is_dir() && holds_git(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn user_auth_file(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    // The search order follows the order in which podman finds the registry logins of the user.
    [
        env("REGISTRY_AUTH_FILE").map(PathBuf::from),
        env("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("containers/auth.json")),
        env("HOME").map(|home| PathBuf::from(home).join(".config/containers/auth.json")),
        env("HOME").map(|home| PathBuf::from(home).join(".docker/config.json")),
    ]
    .into_iter()
    .flatten()
    .find(|file| file.is_file())
}

fn pull_argv(program: &str, image: &str, root: bool, quiet: bool) -> Vec<String> {
    let mut pull = vec![program.to_string(), "pull".into()];
    if quiet {
        pull.push("-q".into());
    }
    if root {
        if let Some(auth) = user_auth_file(|name| std::env::var_os(name)) {
            pull.extend(["--authfile".into(), auth.display().to_string()]);
        }
    }
    pull.push(image.to_string());
    pull
}

pub fn script(tool: Tool, launch: &Launch, host: &Host) -> Result<String, String> {
    let plugin = launch.plugin;
    let run = run_of(plugin)?;
    let line = |argv: &[String]| {
        argv.iter()
            .map(|word| quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let program = tool.program().to_string();
    let mut lines = vec!["status=0".to_string()];
    let mut restore = None;
    // An `exit` in this script skips the restore line at its end.
    // Each used image is therefore pulled before a root call borrows the published tag.
    for used in &run.uses {
        let pinned = used.locked(&plugin.name)?;
        let pull = pull_argv(&program, &pinned, plugin.access.root, true);
        let held = [program.clone(), "image".into(), "inspect".into(), pinned];
        // The image inspect fails quietly if the image store does not hold the digest. The pull then fetches it.
        lines.push(format!(
            "{} > /dev/null 2>&1 || {} > /dev/null || exit $?",
            line(&held),
            line(&pull)
        ));
    }
    // The plugin image pull runs before the target image borrows a published tag because an exit after the borrow skips the tag's restore.
    if let (None, Some(image)) = (&launch.image, run.pinned()) {
        let pull = pull_argv(&program, &image, plugin.access.root, false);
        let held = [
            program.clone(),
            "image".into(),
            "inspect".into(),
            image.clone(),
        ];
        // The pull markers need buildc's stderr relay. A plugin that holds the terminal writes its stderr to the terminal directly.
        let (starts, ends) = match plugin.access.terminal {
            true => (copy::pulling_plugin_image(&plugin.name), String::new()),
            false => (format!("{PULL_STARTS}{image}"), PULL_ENDS.to_string()),
        };
        let said = |text: &str| match text.is_empty() {
            true => String::new(),
            false => format!("printf '%s\\n' {} >&2; ", quote(text)),
        };
        lines.push(format!(
            "{} < /dev/null > /dev/null 2>&1 || {{ {}{} < /dev/null >&2 || exit $?; {}}}",
            line(&held),
            said(&starts),
            line(&pull),
            said(&ends)
        ));
    }
    // The target image sits in the store of the user. Rootful podman reads only the root store.
    if let (true, Some(handoff)) = (plugin.access.root, &launch.handoff) {
        let (fetch, image, tag) = match handoff {
            Handoff::Load {
                archive,
                image,
                tag,
            } => (
                vec![
                    program.clone(),
                    "load".into(),
                    "-q".into(),
                    "-i".into(),
                    archive.display().to_string(),
                ],
                *image,
                *tag,
            ),
            Handoff::Pull { reference, tag } => {
                (pull_argv(&program, reference, true, true), *reference, *tag)
            }
        };
        lines.push(format!("{} > /dev/null || exit $?", line(&fetch)));
        if let Some(tag) = tag {
            // The root store may already hold an image under the published reference. The run borrows the reference and gives it back afterwards.
            lines.push(format!(
                "prior=\"$({} image inspect --format '{{{{.Id}}}}' {} 2> /dev/null || true)\"",
                quote(&program),
                quote(tag)
            ));
            let named = [
                program.clone(),
                "tag".into(),
                image.to_string(),
                tag.to_string(),
            ];
            lines.push(format!("{} > /dev/null || exit $?", line(&named)));
            restore = Some(format!(
                "if [ -n \"$prior\" ]; then {program} tag \"$prior\" {tag} > /dev/null; else {program} untag {image} {tag} > /dev/null; fi",
                program = quote(&program),
                tag = quote(tag),
                image = quote(image),
            ));
        }
    }
    match run.init {
        false => lines.push(format!(
            "{} || status=$?",
            line(&run_argv(tool, launch, host)?)
        )),
        true => {
            let name = init_name(plugin);
            let started = run_argv(tool, launch, host)?;
            // A failed start gives the borrowed published tag back before the script exits.
            let failed = match &restore {
                Some(restore) => format!("{{ status=$?; {restore}; exit $status; }}"),
                None => "exit $?".to_string(),
            };
            lines.push(format!("{} > /dev/null || {failed}", line(&started)));
            let stop = [program.clone(), "rm".into(), "-f".into(), name.clone()];
            lines.push(format!(
                "trap {} EXIT",
                quote(&format!("{} > /dev/null", line(&stop)))
            ));
            let wait = [
                program.clone(),
                "exec".into(),
                name.clone(),
                "systemctl".into(),
                "is-system-running".into(),
                "--wait".into(),
            ];
            // systemctl is-system-running --wait prints nothing while the system bus of the container does not answer.
            // It exits with a failure on a degraded system. The loop therefore tests its output and not its status.
            lines.push(format!(
                "tries=0; until [ -n \"$({} 2> /dev/null)\" ] || [ \"$tries\" -ge 100 ]; do tries=$((tries + 1)); sleep 0.2; done",
                line(&wait)
            ));
            let mut exec = vec![program, "exec".into()];
            if launch.stdin {
                exec.push("-i".into());
            }
            if launch.terminal {
                exec.push("-t".into());
            }
            if !volumes(launch)?.is_empty() {
                exec.push("-w".into());
                exec.push(REPO.into());
            }
            exec.push(name);
            exec.extend(launch.exec.as_ref().or(run.exec.as_ref()).cloned());
            exec.extend(launch.args.iter().cloned());
            lines.push(format!("{} || status=$?", line(&exec)));
        }
    }
    if launch.writable && plugin.access.root && !plugin.access.writes.is_empty() {
        let meta = launch
            .repo
            .metadata()
            .map_err(|err| format!("{}: {err}", launch.repo.display()))?;
        // `-h` changes a link and never its target because the plugin chose where the link points.
        let mut chown = vec![
            "chown".to_string(),
            "-R".into(),
            "-h".into(),
            format!("{}:{}", meta.uid(), meta.gid()),
        ];
        for path in &plugin.access.writes {
            if let Some(real) = mounted(launch.repo, path, true)? {
                chown.push(real.display().to_string());
            }
        }
        lines.push(line(&chown));
    }
    lines.extend(restore);
    lines.push("exit $status".into());
    Ok(lines.join("\n"))
}

fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// An env file keeps each secret value out of the argument list that other users of the host can read.
fn secrets(plugin: &Plugin, typed_secrets: &[(String, String)]) -> Result<Option<Scratch>, String> {
    if plugin.access.secrets.is_empty() {
        return Ok(None);
    }
    let mut lines = String::new();
    for secret in &plugin.access.secrets {
        let name = &secret.name;
        let typed = typed_secrets
            .iter()
            .find(|(held, _)| held == name)
            .map(|(_, value)| value.clone());
        let value = match typed.ok_or(()).or_else(|()| std::env::var(name)) {
            Ok(value) => value,
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err(format!("secret `{name}` is not valid UTF-8, and an env file holds text"))
            }
            Err(std::env::VarError::NotPresent) if secret.optional => continue,
            Err(std::env::VarError::NotPresent) => {
                return Err(format!(
                    "plugin `{}` reads the secret `{name}`; set it in the environment of buildc or type it in the command form",
                    plugin.name
                ))
            }
        };
        if value.contains('\n') {
            return Err(format!(
                "secret `{name}` holds a line break and an env file holds one line for each variable"
            ));
        }
        lines.push_str(&format!("{name}={value}\n"));
    }
    private_file("buildc-secrets", "env", lines.as_bytes()).map(Some)
}

/// Another user of the host can create this predictable path first.
/// `DirBuilder::create` refuses a folder that exists.
pub(crate) fn private_dir(prefix: &str) -> Result<Scratch, String> {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|err| format!("{}: {err}", dir.display()))?;
    Ok(Scratch(dir))
}

pub(crate) fn private_file(prefix: &str, name: &str, bytes: &[u8]) -> Result<Scratch, String> {
    let held = private_dir(prefix)?;
    let file = held.0.join(name);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut out| out.write_all(bytes))
        .map_err(|err| format!("{}: {err}", file.display()))?;
    Ok(held)
}

pub fn call(
    launch: &Launch,
    input: Option<&[u8]>,
) -> Result<(std::process::ExitStatus, Vec<u8>), String> {
    let (mut command, secrets_file) = launcher(launch, false)?;
    command.stdin(match input {
        Some(_) => Stdio::piped(),
        None => Stdio::inherit(),
    });
    if input.is_some() {
        command.stdout(Stdio::piped());
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("cannot start plugin `{}`: {err}", launch.plugin.name))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin
            .write_all(input)
            .map_err(|err| format!("cannot write to plugin `{}`: {err}", launch.plugin.name))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|err| format!("plugin `{}` did not finish: {err}", launch.plugin.name))?;
    drop(secrets_file);
    Ok((out.status, out.stdout))
}

pub(crate) fn talk(
    launch: &Launch,
    prompt: &Prompt,
    hook: Option<buildc_plugin::message::HookInput>,
    options: buildc_plugin::message::Map<String, buildc_plugin::message::Value>,
) -> Result<crate::plugin::protocol::Ended, String> {
    let (mut command, secrets_file) = launcher(launch, true)?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The launcher leaves the terminal's foreground process group. Only buildc then receives the user's Ctrl-C and turns it into a cancel message.
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|err| format!("cannot start plugin `{}`: {err}", launch.plugin.name))?;
    let ended =
        crate::plugin::protocol::serve(&mut child, &launch.plugin.name, prompt, hook, options);
    drop(secrets_file);
    ended
}

fn launcher(launch: &Launch, background: bool) -> Result<(Command, Option<Scratch>), String> {
    let tool = tool()?;
    let secrets_file = secrets(launch.plugin, launch.typed_secrets)?;
    let host = Host::of(
        tool,
        &launch.plugin.access,
        secrets_file.as_ref().map(|dir| dir.0.join("env")),
    )?;
    let script = script(tool, launch, &host)?;
    let elevated = launch
        .plugin
        .access
        .root
        .then(|| elevation(host.desktop, background));
    if elevated == Some(Elevation::CachedSudo) {
        cache_sudo(&launch.plugin.name)?;
    }
    let mut command = match elevated {
        None => Command::new("sh"),
        Some(Elevation::Pkexec) => {
            let mut command = Command::new("pkexec");
            // A background process that reads the terminal stops on SIGTTIN.
            // If no polkit agent runs, then this flag makes pkexec fail at once instead of stopping on its text prompt.
            if background {
                command.arg("--disable-internal-agent");
            }
            command
        }
        Some(Elevation::Sudo) => Command::new("sudo"),
        Some(Elevation::CachedSudo) => {
            let mut command = Command::new("sudo");
            command.arg("-n");
            command
        }
    };
    if elevated.is_some() {
        command.arg("sh");
    }
    command.args(["-c", &script]);
    Ok((command, secrets_file))
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Elevation {
    Pkexec,
    Sudo,
    /// sudo cannot ask for a password from a background process group. buildc runs "sudo -v" in the foreground first and then "sudo -n".
    CachedSudo,
}

/// pkexec asks through a desktop dialog because a TUI or an agent holds the terminal that sudo asks in.
fn elevation(desktop: bool, background: bool) -> Elevation {
    match (desktop, background) {
        (true, _) => Elevation::Pkexec,
        (false, false) => Elevation::Sudo,
        (false, true) => Elevation::CachedSudo,
    }
}

fn cache_sudo(plugin: &str) -> Result<(), String> {
    let status = Command::new("sudo")
        .arg("-v")
        .status()
        .map_err(|err| format!("cannot start sudo for plugin `{plugin}`: {err}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("sudo did not grant root to plugin `{plugin}`")),
    }
}

pub(crate) fn separated(plugin: &Plugin) -> bool {
    let asks = plugin.asks();
    let entries: Vec<&str> = asks.iter().map(|(_, entry, _)| entry.as_str()).collect();
    crate::plugin::selinux_refuses(&entries).is_empty()
}

pub fn fill(args: &[String], values: &[(String, String)]) -> Result<Vec<String>, String> {
    args.iter()
        .map(|arg| {
            let mut unknown = None;
            let out = crate::resolve::options::interpolate(arg, |name| {
                match values.iter().find(|(held, _)| held == name) {
                    Some((_, value)) => value.clone(),
                    None => {
                        unknown.get_or_insert_with(|| name.to_string());
                        String::new()
                    }
                }
            });
            match unknown {
                Some(name) => Err(format!(
                    "`{arg}` names the placeholder `{{{name}}}` and this call has no value for it"
                )),
                None => Ok(out),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        elevation, fill, image_store, run_argv, script, secrets, submodules, tool, user_auth_file,
        Elevation, Handoff, Host, Launch, Tool, REPO,
    };
    use crate::plugin::{probe as plugin, stand_in, Access, Plugin, Secret};
    use std::path::{Path, PathBuf};

    fn host() -> Host {
        Host {
            image_store: None,
            wayland: None,
            desktop: false,
            secrets: None,
            ports: Vec::new(),
        }
    }

    fn launch<'a>(plugin: &'a Plugin, repo: &'a Path, args: &[&str]) -> Launch<'a> {
        Launch {
            plugin,
            env: &[],
            repo,
            args: args.iter().map(|arg| arg.to_string()).collect(),
            plan: None,
            image: None,
            exec: None,
            handoff: None,
            writable: true,
            stdin: true,
            terminal: false,
            files: &[],
            unconfined: false,
            typed_secrets: &[],
        }
    }

    fn repo(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("buildc-container-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("src/main.sh"), "true\n").unwrap();
        crate::init::put(&root.join("secret/key"), "hidden\n").unwrap();
        root
    }

    fn mounts(argv: &[String]) -> Vec<&str> {
        argv.windows(2)
            .filter(|pair| pair[0] == "-v")
            .map(|pair| pair[1].as_str())
            .collect()
    }

    #[test]
    fn a_background_launcher_without_a_desktop_asks_sudo_first() {
        assert_eq!(elevation(true, true), Elevation::Pkexec);
        assert_eq!(elevation(true, false), Elevation::Pkexec);
        assert_eq!(elevation(false, false), Elevation::Sudo);
        assert_eq!(elevation(false, true), Elevation::CachedSudo);
    }

    #[test]
    fn a_container_mounts_only_the_paths_that_access_names() {
        let root = repo("mounts");
        let access = Access {
            reads: vec!["src/".into()],
            writes: vec!["out/".into()],
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let argv = run_argv(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap();
        let real = root.canonicalize().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            mounts(&argv),
            [
                format!("{}:/repo/src:ro", real.join("src").display()),
                format!("{}:/repo/out:rw", real.join("out").display()),
            ]
        );
        for flag in ["--read-only", "--cap-drop=all", "--network=none"] {
            assert!(argv.iter().any(|word| word == flag), "{flag} in {argv:?}");
        }
        assert!(argv.windows(2).any(|pair| pair == ["-w", REPO]), "{argv:?}");
        assert!(
            !argv.iter().any(|word| word == "--cap-add=DAC_OVERRIDE"),
            "{argv:?}"
        );
    }

    #[test]
    fn a_port_is_published_on_localhost_and_keeps_label_separation() {
        let access = Access {
            ports: vec![2222],
            ..Access::default()
        };
        let chosen = Host::of(Tool::Podman, &access, None).unwrap().ports;
        assert!(
            matches!(chosen[..], [(2222, free)] if free != 0),
            "{chosen:?}"
        );
        let plugin = plugin(access, false);
        let host = Host {
            ports: vec![(2222, 40213)],
            ..host()
        };
        let argv = run_argv(Tool::Podman, &launch(&plugin, Path::new("/"), &[]), &host).unwrap();
        assert!(
            argv.windows(2)
                .any(|pair| pair == ["-p", "127.0.0.1:40213:2222"]),
            "{argv:?}"
        );
        assert!(
            argv.windows(2)
                .any(|pair| pair == ["-e", "PORT_2222=40213"]),
            "{argv:?}"
        );
        assert!(
            !argv
                .iter()
                .any(|word| word == "--network=none" || word == "label=disable"),
            "{argv:?}"
        );
    }

    #[test]
    fn a_privileged_plugin_gets_a_writable_root_the_host_pids_and_dev() {
        let plugin = plugin(
            Access {
                privileged: true,
                root: true,
                image_store: true,
                ..Access::default()
            },
            false,
        );
        let argv = run_argv(Tool::Podman, &launch(&plugin, Path::new("/"), &[]), &host()).unwrap();
        for flag in ["--privileged", "--pid=host"] {
            assert!(argv.iter().any(|word| word == flag), "{flag} in {argv:?}");
        }
        assert!(
            argv.windows(2).any(|pair| pair == ["-v", "/dev:/dev"]),
            "{argv:?}"
        );
        for flag in ["--read-only", "--cap-drop=all", "--init"] {
            assert!(!argv.iter().any(|word| word == flag), "{flag} in {argv:?}");
        }
    }

    #[test]
    fn a_file_argument_mounts_read_only_and_relabels_only_under_separation() {
        let root = repo("file-argument");
        crate::init::put(&root.join("out/web/disk.qcow2"), "").unwrap();
        let real = root.join("out/web/disk.qcow2").canonicalize().unwrap();
        let files = [(real.clone(), "/files/image/disk.qcow2".to_string())];
        let plugin = plugin(Access::default(), false);
        let mut call = launch(&plugin, &root, &[]);
        call.files = &files;
        let argv = run_argv(Tool::Podman, &call, &host()).unwrap();
        let mounted = format!("{}:/files/image/disk.qcow2:ro,z", real.display());
        assert!(argv.contains(&mounted), "{argv:?}");
        call.unconfined = true;
        let argv = run_argv(Tool::Podman, &call, &host()).unwrap();
        let outside = [(
            std::env::temp_dir().canonicalize().unwrap(),
            "/files/image/tmp".to_string(),
        )];
        let mut confined = launch(&plugin, &root, &[]);
        confined.files = &outside;
        let refused = run_argv(Tool::Podman, &confined, &host()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(refused.contains("outside the repository"), "{refused}");
        let mounted = format!("{}:/files/image/disk.qcow2:ro", real.display());
        assert!(argv.contains(&mounted), "{argv:?}");
        assert!(
            argv.windows(2)
                .any(|pair| pair == ["--security-opt", "label=disable"]),
            "{argv:?}"
        );
    }

    #[test]
    fn a_link_out_of_the_repository_is_not_mounted() {
        let root = repo("link");
        std::os::unix::fs::symlink("/etc", root.join("src/etc")).unwrap();
        let access = Access {
            reads: vec!["src/etc".into()],
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let said = run_argv(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("outside the repository"), "{said}");
    }

    #[test]
    fn docker_is_never_asked_for_an_image_store_that_the_runner_refuses() {
        std::env::set_var("PATH", "/nonexistent");
        let access = Access {
            image_store: true,
            ..Access::default()
        };
        let asked = Host::of(Tool::Docker, &access, None).map(|host| host.image_store.is_none());
        let plugin = plugin(access, false);
        let said =
            run_argv(Tool::Docker, &launch(&plugin, Path::new("/"), &[]), &host()).unwrap_err();
        assert_eq!(asked, Ok(true));
        assert!(said.contains("BUILDC_CONTAINER=podman"), "{said}");
    }

    #[test]
    fn a_write_path_through_a_link_out_of_the_repository_creates_nothing() {
        let root = repo("link-write");
        let outside = root.with_extension("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("src/out")).unwrap();
        let said = super::mounted(&root, "src/out/new", true).unwrap_err();
        let created = outside.join("new").exists();
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
        assert!(said.contains("outside the repository"), "{said}");
        assert!(!created);
    }

    #[test]
    fn a_network_of_named_hosts_grants_the_whole_network() {
        let access = Access {
            network: true,
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let argv = run_argv(Tool::Podman, &launch(&plugin, Path::new("/"), &[]), &host()).unwrap();
        assert!(
            argv.iter().all(|word| !word.starts_with("--network")),
            "{argv:?}"
        );
        assert!(!argv.iter().any(|word| word == "-w"), "{argv:?}");
    }

    #[test]
    fn a_host_without_git_has_no_submodules_and_a_git_that_cannot_run_is_refused() {
        let dir = std::env::temp_dir().join(format!("buildc-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        // The git stand-in has no execute bit. Starting it fails with an error other than not found.
        std::fs::write(blocked.join("git"), "#!/bin/sh\n").unwrap();
        std::env::set_var("PATH", dir.join("missing"));
        let missing = submodules(&dir);
        std::env::set_var("PATH", &blocked);
        let refused = submodules(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(missing, Ok(Vec::new()));
        let refused = refused.unwrap_err();
        assert!(refused.contains("cannot run `git ls-files`"), "{refused}");
    }

    #[test]
    fn an_init_plugin_runs_its_command_inside_the_started_container() {
        let root = repo("init");
        let plugin = plugin(Access::default(), true);
        let said = script(
            Tool::Podman,
            &launch(&plugin, &root, &["-c", "true"]),
            &host(),
        )
        .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let name = format!("'buildc-plugin-probe-{}'", std::process::id());
        assert!(said.contains("'--systemd=always'"), "{said}");
        assert!(
            said.contains(&format!(
                "'podman' 'exec' '-i' {name} '/bin/sh' '-c' 'true'"
            )),
            "{said}"
        );
        assert!(
            said.contains(&format!(
                "trap ''\\''podman'\\'' '\\''rm'\\'' '\\''-f'\\'' '\\''{}'\\'' > /dev/null' EXIT",
                &name[1..name.len() - 1]
            )),
            "{said}"
        );
    }

    #[test]
    fn an_init_command_starts_in_the_repository_only_when_a_path_is_mounted() {
        let exec = |reads: &str| {
            let root = repo("init-workdir");
            let access = Access {
                reads: vec![reads.into()],
                ..Access::default()
            };
            let plugin = plugin(access, true);
            let said = script(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            said.lines()
                .find(|line| line.contains("'exec'") && !line.contains("'systemctl'"))
                .unwrap()
                .to_string()
        };
        assert!(exec("src/").contains("'-w' '/repo'"));
        assert!(!exec("missing/").contains("'-w'"));
    }

    #[test]
    fn a_root_plugin_hands_its_writes_back_to_the_repository_owner() {
        let root = repo("root");
        let access = Access {
            root: true,
            writes: vec!["out/".into()],
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let said = script(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap();
        let real = root.canonicalize().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("'--cap-add=DAC_OVERRIDE'"), "{said}");
        let last = said.lines().rev().nth(1).unwrap();
        assert!(last.starts_with("'chown' '-R' '-h' "), "{said}");
        assert!(
            last.ends_with(&format!("'{}'", real.join("out").display())),
            "{said}"
        );
    }

    #[test]
    fn a_used_image_is_pulled_into_the_store_before_the_container_starts_and_an_unpinned_one_is_refused(
    ) {
        let root = repo("uses");
        let access = Access {
            image_store: true,
            ..Access::default()
        };
        let mut plugin = plugin(access, false);
        let digest = format!("sha256:{}", "1".repeat(64));
        plugin.run.as_mut().unwrap().uses = vec![crate::plugin::UsedImage {
            image: "ghcr.io/example/live:1".into(),
            digest: Some(digest.clone()),
            span: crate::diag::Span::default(),
        }];
        let said = script(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap();
        plugin.run.as_mut().unwrap().uses[0].digest = None;
        let refused = script(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        let pinned = format!("ghcr.io/example/live@{digest}");
        let pull = said
            .lines()
            .position(|line| line.contains(&format!("'pull' '-q' '{pinned}'")))
            .unwrap_or_else(|| panic!("{said}"));
        let run = said
            .lines()
            .position(|line| line.contains("'run'"))
            .unwrap_or_else(|| panic!("{said}"));
        assert!(pull < run, "{said}");
        assert!(
            said.contains(&format!("'image' 'inspect' '{pinned}' > /dev/null 2>&1 ||")),
            "{said}"
        );
        assert!(refused.contains("uses `ghcr.io/example/live:1` by its tag and buildc.lock.kdl records no digest for it"), "{refused}");
    }

    #[test]
    fn a_root_call_pulls_its_used_images_before_it_borrows_the_published_tag() {
        let root = repo("uses-root");
        let access = Access {
            root: true,
            image_store: true,
            ..Access::default()
        };
        let mut plugin = plugin(access, false);
        plugin.run.as_mut().unwrap().uses = vec![crate::plugin::UsedImage {
            image: "ghcr.io/example/live:1".into(),
            digest: Some(format!("sha256:{}", "1".repeat(64))),
            span: crate::diag::Span::default(),
        }];
        let mut call = launch(&plugin, &root, &[]);
        call.handoff = Some(Handoff::Pull {
            reference: "ghcr.io/me/web@sha256:abc",
            tag: Some("ghcr.io/me/web:latest"),
        });
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let at = |needle: &str| {
            said.lines()
                .position(|line| line.contains(needle))
                .unwrap_or_else(|| panic!("{needle}: {said}"))
        };
        assert!(
            at("'ghcr.io/example/live@sha256:") < at("'podman' 'tag'"),
            "{said}"
        );
    }

    #[test]
    fn a_root_call_loads_the_target_image_before_it_runs() {
        let root = repo("load");
        let access = Access {
            root: true,
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let archive = std::path::PathBuf::from("/tmp/buildc-image-1/target.tar");
        let mut call = launch(&plugin, &root, &[]);
        call.handoff = Some(Handoff::Load {
            archive: &archive,
            image: "localhost/one:latest",
            tag: None,
        });
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let lines: Vec<&str> = said.lines().collect();
        assert!(lines[1].contains("'image' 'inspect'"), "{said}");
        assert_eq!(
            lines[2],
            "'podman' 'load' '-q' '-i' '/tmp/buildc-image-1/target.tar' > /dev/null || exit $?"
        );
        assert!(lines[3].starts_with("'podman' 'run'"), "{said}");
    }

    #[test]
    fn a_missing_plugin_image_is_pulled_between_the_markers_before_the_run() {
        let root = repo("plugin-pull");
        let plugin = plugin(Access::default(), false);
        let call = launch(&plugin, &root, &[]);
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let checked = said
            .lines()
            .position(|line| line.contains("'image' 'inspect'"))
            .expect("the script checks the plugin image");
        let check = said.lines().nth(checked).unwrap();
        assert!(check.contains(super::PULL_STARTS), "{check}");
        assert!(check.contains(super::PULL_ENDS), "{check}");
        assert!(check.contains("'pull'"), "{check}");
        let run = said
            .lines()
            .position(|line| line.starts_with("'podman' 'run'"))
            .expect("the script runs the plugin");
        assert!(checked < run, "{said}");
    }

    #[test]
    fn a_terminal_plugin_script_says_the_pull_message_itself() {
        let root = repo("terminal-pull");
        let plugin = plugin(
            Access {
                terminal: true,
                ..Access::default()
            },
            false,
        );
        let call = launch(&plugin, &root, &[]);
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("Plugin image `probe` is missing."), "{said}");
        assert!(!said.contains(super::PULL_STARTS), "{said}");
    }

    #[test]
    fn a_root_call_pulls_a_pinned_reference_in_place_of_a_load() {
        let root = repo("pull");
        let access = Access {
            root: true,
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let mut call = launch(&plugin, &root, &[]);
        call.handoff = Some(Handoff::Pull {
            reference: "quay.io/fedora/fedora-bootc@sha256:abc",
            tag: Some("quay.io/fedora/fedora-bootc:44"),
        });
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let lines: Vec<&str> = said.lines().collect();
        assert!(lines[2].starts_with("'podman' 'pull' '-q' "), "{said}");
        assert!(
            lines[2].ends_with("'quay.io/fedora/fedora-bootc@sha256:abc' > /dev/null || exit $?"),
            "{said}"
        );
        assert!(
            said.contains("'podman' 'tag' 'quay.io/fedora/fedora-bootc@sha256:abc' 'quay.io/fedora/fedora-bootc:44' > /dev/null || exit $?"),
            "{said}"
        );
        assert!(!said.contains("'load'"), "{said}");
    }

    #[test]
    fn label_separation_turns_off_only_for_an_entry_that_selinux_refuses() {
        let root = repo("label");
        let plan = root.join("plan.json");
        std::fs::write(&plan, "{}").unwrap();
        let wayland = Host {
            wayland: Some((root.clone(), "wayland-1".into())),
            ..host()
        };
        let cases = [
            ("nothing", Access::default(), false, false),
            (
                "network, kvm and a secret",
                Access {
                    network: true,
                    kvm: true,
                    secrets: vec![Secret {
                        name: "TOKEN".into(),
                        optional: false,
                    }],
                    ..Access::default()
                },
                false,
                false,
            ),
            ("init", Access::default(), true, false),
            (
                "reads",
                Access {
                    reads: vec!["src/".into()],
                    ..Access::default()
                },
                false,
                true,
            ),
            (
                "writes",
                Access {
                    writes: vec!["out/".into()],
                    ..Access::default()
                },
                false,
                true,
            ),
            (
                "display",
                Access {
                    display: true,
                    ..Access::default()
                },
                false,
                true,
            ),
            (
                "image-store",
                Access {
                    image_store: true,
                    ..Access::default()
                },
                false,
                true,
            ),
        ];
        let mut said = Vec::new();
        for (name, access, init, off) in cases {
            let plugin = plugin(access, init);
            let mut call = launch(&plugin, &root, &[]);
            call.plan = Some(&plan);
            let argv = run_argv(Tool::Podman, &call, &wayland).unwrap();
            let plan_mode = mounts(&argv)
                .into_iter()
                .find(|mount| mount.contains(super::PLAN))
                .and_then(|mount| mount.rsplit_once(':').map(|(_, mode)| mode.to_string()));
            said.push((
                name,
                off,
                argv.iter().any(|word| word == "label=disable"),
                plan_mode,
            ));
        }
        std::fs::remove_dir_all(&root).unwrap();
        for (name, off, disabled, plan_mode) in said {
            let mode = match off {
                true => "ro",
                false => "ro,z",
            };
            assert_eq!(
                (disabled, plan_mode.as_deref()),
                (off, Some(mode)),
                "{name}"
            );
        }
    }

    #[test]
    fn kvm_holds_the_groups_of_the_user_under_podman_alone() {
        let access = Access {
            kvm: true,
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let call = launch(&plugin, Path::new("/"), &[]);
        let keeps = |tool| {
            run_argv(tool, &call, &host())
                .unwrap()
                .windows(2)
                .any(|pair| pair == ["--group-add", "keep-groups"])
        };
        assert!(keeps(Tool::Podman));
        assert!(!keeps(Tool::Docker));
    }

    #[test]
    fn root_with_the_image_store_runs_without_apparmor_behind_an_init_process() {
        let flags = |access: Access, init: bool| {
            let plugin = plugin(access, init);
            let argv =
                run_argv(Tool::Podman, &launch(&plugin, Path::new("/"), &[]), &host()).unwrap();
            (
                argv.iter().any(|word| word == "apparmor=unconfined"),
                argv.iter().any(|word| word == "--init"),
            )
        };
        let store = || Access {
            image_store: true,
            ..Access::default()
        };
        let rooted = || Access {
            root: true,
            ..store()
        };
        assert_eq!(flags(rooted(), false), (true, true));
        assert_eq!(flags(rooted(), true), (true, false));
        assert_eq!(flags(store(), false), (false, false));
    }

    #[test]
    fn docker_refuses_an_entry_that_only_podman_was_measured_to_grant() {
        let entries = [
            Access {
                image_store: true,
                ..Access::default()
            },
            Access {
                privileged: true,
                ..Access::default()
            },
        ];
        for access in entries {
            let plugin = plugin(access, false);
            let said =
                run_argv(Tool::Docker, &launch(&plugin, Path::new("/"), &[]), &host()).unwrap_err();
            assert!(said.contains("BUILDC_CONTAINER=podman"), "{said}");
        }
        let plugin = plugin(Access::default(), false);
        let mut target = launch(&plugin, Path::new("/"), &[]);
        target.image = Some("localhost/one:latest".into());
        let said = run_argv(Tool::Docker, &target, &host()).unwrap_err();
        assert!(said.contains("`{target-image}`"), "{said}");
    }

    #[test]
    fn a_written_path_that_holds_a_submodule_is_not_mounted() {
        let root = repo("submodule");
        crate::init::put(
            &root.join("out/vendor/tool/.git"),
            "gitdir: ../../../.git/modules/tool\n",
        )
        .unwrap();
        let access = Access {
            writes: vec!["out/".into()],
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let said = run_argv(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("holds a `.git` entry"), "{said}");
    }

    #[test]
    fn a_written_path_over_a_submodule_that_is_not_checked_out_is_not_mounted() {
        let root = repo("gitlink");
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "{}",
                String::from_utf8_lossy(&done.stderr)
            );
        };
        git(&["init", "-q"]);
        // The index records the submodule and no `.git` entry exists on disk for `holds_git` to find.
        git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            "160000,0123456789012345678901234567890123456789,out/vendor/tool",
        ]);
        let access = Access {
            writes: vec!["out/".into()],
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let said = run_argv(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("overlaps the submodule"), "{said}");
    }

    #[test]
    fn a_link_into_git_is_not_mounted() {
        let root = repo("git");
        std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
        std::os::unix::fs::symlink("../.git", root.join("src/meta")).unwrap();
        let access = Access {
            writes: vec!["src/meta".into()],
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let said = run_argv(Tool::Podman, &launch(&plugin, &root, &[]), &host()).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("leads into `.git`"), "{said}");
    }

    #[test]
    fn a_temporary_folder_that_another_user_made_first_is_refused() {
        let taken = std::env::temp_dir().join(format!("buildc-taken-{}", std::process::id()));
        std::fs::create_dir_all(&taken).unwrap();
        let said = super::private_file("buildc-taken", "plan.json", b"{}").map(|_| ());
        let written = taken.join("plan.json").exists();
        std::fs::remove_dir_all(&taken).unwrap();
        assert!(said.is_err(), "the existing folder was reused");
        assert!(!written);
    }

    #[test]
    fn a_placeholder_is_filled_and_an_unknown_one_is_refused() {
        let values = [("type".to_string(), "qcow2".to_string())];
        let args = ["--type={type}".to_string(), "x".to_string()];
        assert_eq!(fill(&args, &values).unwrap(), ["--type=qcow2", "x"]);
        assert_eq!(
            fill(&["{{literal}} {type".to_string()], &values).unwrap(),
            ["{literal} {type"]
        );
        let said = fill(&["{rootfs}".to_string()], &values).unwrap_err();
        assert!(said.contains("`{rootfs}`"), "{said}");
    }

    #[test]
    fn config_names_the_container_tool_and_refuses_another() {
        let dir = std::env::temp_dir().join(format!("buildc-config-{}", std::process::id()));
        crate::init::put(&dir.join("good.kdl"), "container \"docker\"\n").unwrap();
        crate::init::put(&dir.join("bad.kdl"), "container \"lxc\"\n").unwrap();
        let good = crate::parse::config::container(&dir.join("good.kdl"));
        let bad = crate::parse::config::container(&dir.join("bad.kdl"));
        let absent = crate::parse::config::container(&dir.join("absent.kdl"));
        std::fs::create_dir_all(dir.join("folder.kdl")).unwrap();
        let unreadable = crate::parse::config::container(&dir.join("folder.kdl"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(unreadable.unwrap_err().contains("cannot read"));
        assert_eq!(good, Ok(Some(Tool::Docker)));
        assert!(bad.unwrap_err().contains("not a container tool"));
        assert_eq!(absent, Ok(None));
    }

    #[test]
    fn a_tag_without_its_locked_digest_is_refused() {
        let mut plugin = plugin(Access::default(), false);
        plugin.run.as_mut().unwrap().digest = None;
        let refused =
            run_argv(Tool::Podman, &launch(&plugin, Path::new("/"), &[]), &host()).unwrap_err();
        assert!(refused.contains("records no digest"), "{refused}");
    }

    #[test]
    #[ignore = "runs a rootless podman container; run it with `cargo nextest run --run-ignored all container`"]
    fn an_init_command_starts_after_the_system_bus_answers() {
        let root = repo("live-init");
        let mut plugin = plugin(Access::default(), true);
        // The probe image holds no systemd to start.
        plugin.run.as_mut().unwrap().image = "quay.io/fedora/fedora-bootc:44".into();
        assert_eq!(crate::plugin::resolve(&mut plugin), Vec::<String>::new());
        let (_, out) = super::call(
            &launch(&plugin, &root, &["-c", "systemctl is-system-running"]),
            Some(b""),
        )
        .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(["running\n", "degraded\n"].contains(&out.as_ref()), "{out}");
    }

    #[test]
    #[ignore = "runs a rootless podman container; run it with `cargo nextest run --run-ignored all container`"]
    fn a_running_plugin_reads_no_path_outside_its_access() {
        let root = repo("live");
        let access = Access {
            reads: vec!["src/".into()],
            writes: vec!["out/".into()],
            ..Access::default()
        };
        let mut plugin = plugin(access, false);
        assert_eq!(crate::plugin::resolve(&mut plugin), Vec::<String>::new());
        let check =
            "ls /repo; test ! -e /repo/secret && cat /repo/src/main.sh && touch /repo/out/written";
        let (status, out) =
            super::call(&launch(&plugin, &root, &["-c", check]), Some(b"")).unwrap();
        let written = root.join("out/written").is_file();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(status.success(), "{}", String::from_utf8_lossy(&out));
        assert_eq!(String::from_utf8_lossy(&out), "out\nsrc\ntrue\n");
        assert!(written);
    }

    #[test]
    #[ignore = "runs a rootless podman container; run it with `cargo nextest run --run-ignored all container`"]
    fn a_chosen_file_is_the_only_repository_path_the_container_sees() {
        let root = repo("live-file");
        crate::init::put(&root.join("out/web/disk.qcow2"), "disk\n").unwrap();
        let mut plugin = plugin(Access::default(), false);
        assert_eq!(crate::plugin::resolve(&mut plugin), Vec::<String>::new());
        let files = [(
            root.join("out/web/disk.qcow2").canonicalize().unwrap(),
            "/files/image/disk.qcow2".to_string(),
        )];
        let mut call = launch(
            &plugin,
            &root,
            &[
                "-c",
                "test ! -e /repo && cat /files/image/disk.qcow2 /proc/self/attr/current",
            ],
        );
        call.files = &files;
        let (status, out) = super::call(&call, Some(b"")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(status.success(), "{out}");
        assert!(out.starts_with("disk\n"), "{out}");
        if crate::plugin::Confinement::of_host().selinux {
            assert!(out.contains(":container_t:"), "{out}");
        }
    }

    #[test]
    #[ignore = "runs a rootless podman container; run it with `cargo nextest run --run-ignored all container`"]
    fn a_plugin_without_mounts_keeps_label_separation_and_reads_the_plan() {
        let root = repo("live-label");
        crate::init::put(&root.join("generated/plan.json"), "{\"plan\": 1}\n").unwrap();
        let mut plugin = plugin(Access::default(), false);
        assert_eq!(crate::plugin::resolve(&mut plugin), Vec::<String>::new());
        let plan = root.join("generated/plan.json");
        let mut call = launch(
            &plugin,
            &root,
            &["-c", "cat /plan/plan.json /proc/self/attr/current"],
        );
        call.plan = Some(&plan);
        let (status, out) = super::call(&call, Some(b"")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(status.success(), "{out}");
        assert!(out.starts_with("{\"plan\": 1}\n"), "{out}");
        if crate::plugin::Confinement::of_host().selinux {
            assert!(out.contains(":container_t:"), "{out}");
        }
    }

    #[test]
    fn the_container_tool_comes_from_the_variable_then_the_file_then_path() {
        let dir = repo("tool");
        std::env::set_var("BUILDC_CONTAINER", "podman");
        assert_eq!(tool(), Ok(Tool::Podman));
        std::env::set_var("BUILDC_CONTAINER", "docker");
        assert_eq!(tool(), Ok(Tool::Docker));
        std::env::remove_var("BUILDC_CONTAINER");
        crate::init::put(&dir.join("xdg/buildc/config.kdl"), "container \"docker\"\n").unwrap();
        std::env::set_var("XDG_CONFIG_HOME", dir.join("xdg"));
        assert_eq!(tool(), Ok(Tool::Docker));
        crate::init::put(
            &dir.join("home/.config/buildc/config.kdl"),
            "container \"podman\"\n",
        )
        .unwrap();
        std::env::set_var("XDG_CONFIG_HOME", "");
        std::env::set_var("HOME", dir.join("home"));
        assert_eq!(tool(), Ok(Tool::Podman));
        std::env::set_var("HOME", dir.join("nowhere"));
        stand_in(&dir.join("bin"), "docker", "true");
        std::env::set_var("PATH", dir.join("bin"));
        assert_eq!(tool(), Ok(Tool::Docker));
        std::env::set_var("PATH", dir.join("src"));
        let refused = tool();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(refused.is_err(), "{refused:?}");
    }

    #[test]
    fn the_host_names_the_image_store_and_the_desktop_that_a_plugin_needs() {
        let dir = repo("host");
        stand_in(&dir.join("bin"), "podman", "printf 'vfs /fake/store'");
        stand_in(&dir.join("silent"), "podman", "true");
        // The failing podman prints a valid store so that only its exit status can refuse the printed store.
        stand_in(
            &dir.join("failing"),
            "podman",
            "printf 'vfs /fake/store'; exit 1",
        );
        std::env::set_var("PATH", dir.join("bin"));
        assert_eq!(image_store().unwrap().driver, "vfs");
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("DISPLAY", ":0");
        let store = Access {
            image_store: true,
            ..Access::default()
        };
        let user = Host::of(Tool::Podman, &store, None).unwrap();
        assert_eq!(user.image_store, Some(PathBuf::from("/fake/store")));
        assert!(user.desktop);
        let rooted = Access {
            root: true,
            ..store
        };
        assert_eq!(
            Host::of(Tool::Podman, &rooted, None).unwrap().image_store,
            None
        );
        std::env::remove_var("DISPLAY");
        assert!(
            !Host::of(Tool::Podman, &Access::default(), None)
                .unwrap()
                .desktop
        );
        std::env::set_var("PATH", dir.join("silent"));
        let refused = Host::of(
            Tool::Podman,
            &Access {
                image_store: true,
                ..Access::default()
            },
            None,
        );
        std::env::set_var("PATH", dir.join("failing"));
        let failed = image_store();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(refused.is_err());
        assert!(failed.is_err());
    }

    #[test]
    fn only_a_container_without_init_takes_the_terminal_flags() {
        let root = repo("terminal");
        let plain = plugin(Access::default(), false);
        let mut call = launch(&plain, &root, &[]);
        call.terminal = true;
        let argv = run_argv(Tool::Podman, &call, &host()).unwrap();
        assert!(argv.iter().any(|word| word == "-i"), "{argv:?}");
        assert!(argv.iter().any(|word| word == "-t"), "{argv:?}");
        call.stdin = false;
        call.terminal = false;
        let argv = run_argv(Tool::Podman, &call, &host()).unwrap();
        assert!(
            !argv.iter().any(|word| word == "-i" || word == "-t"),
            "{argv:?}"
        );
        let booted = plugin(Access::default(), true);
        let mut call = launch(&booted, &root, &[]);
        call.terminal = true;
        let argv = run_argv(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            !argv.iter().any(|word| word == "-i" || word == "-t"),
            "{argv:?}"
        );
    }

    #[test]
    fn a_read_mount_may_hold_a_git_folder_and_a_write_mount_may_hold_files() {
        let root = repo("held");
        std::fs::create_dir_all(root.join("vendor/nested/.git")).unwrap();
        crate::init::put(&root.join("out/keep"), "kept\n").unwrap();
        // PATH holds no git. The submodule check then finds no submodule.
        std::env::set_var("PATH", root.join("src"));
        let access = Access {
            reads: vec!["vendor/".into()],
            writes: vec!["out/".into()],
            ..Access::default()
        };
        let reader = plugin(access, false);
        let argv = run_argv(Tool::Podman, &launch(&reader, &root, &[]), &host());
        let access = Access {
            writes: vec!["vendor/".into()],
            ..Access::default()
        };
        let writer = plugin(access, false);
        let refused = run_argv(Tool::Podman, &launch(&writer, &root, &[]), &host());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(mounts(&argv.unwrap()).len(), 2);
        assert!(refused.unwrap_err().contains("holds a `.git` entry"));
    }

    #[test]
    fn only_a_writable_root_call_with_writes_hands_them_back() {
        let root = repo("handback");
        let bare = plugin(
            Access {
                root: true,
                ..Access::default()
            },
            false,
        );
        let said = script(Tool::Podman, &launch(&bare, &root, &[]), &host()).unwrap();
        assert!(!said.contains("'chown'"), "{said}");
        let writer = plugin(
            Access {
                root: true,
                writes: vec!["out/".into()],
                ..Access::default()
            },
            false,
        );
        let mut hook = launch(&writer, &root, &[]);
        hook.writable = false;
        let said = script(Tool::Podman, &hook, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!said.contains("'chown'"), "{said}");
    }

    #[test]
    fn each_secret_goes_to_a_private_env_file() {
        std::env::set_var("BUILDC_TEST_TOKEN", "abc");
        let reader = plugin(
            Access {
                secrets: vec![Secret {
                    name: "BUILDC_TEST_TOKEN".into(),
                    optional: false,
                }],
                ..Access::default()
            },
            false,
        );
        let held = secrets(&reader, &[])
            .unwrap()
            .expect("a secret is declared");
        let text = std::fs::read_to_string(held.0.join("env")).unwrap();
        assert_eq!(text, "BUILDC_TEST_TOKEN=abc\n");
        assert!(secrets(&plugin(Access::default(), false), &[])
            .unwrap()
            .is_none());
    }

    #[test]
    fn a_secret_typed_in_the_form_wins_over_the_environment() {
        std::env::set_var("BUILDC_TEST_TYPED", "from-the-environment");
        let reader = plugin(
            Access {
                secrets: vec![Secret {
                    name: "BUILDC_TEST_TYPED".into(),
                    optional: true,
                }],
                ..Access::default()
            },
            false,
        );
        let given = [("BUILDC_TEST_TYPED".to_string(), "typed".to_string())];
        let held = secrets(&reader, &given)
            .unwrap()
            .expect("a secret is declared");
        let text = std::fs::read_to_string(held.0.join("env")).unwrap();
        assert_eq!(text, "BUILDC_TEST_TYPED=typed\n");
    }

    #[test]
    fn an_unset_secret_refuses_the_run_unless_it_is_optional() {
        std::env::remove_var("BUILDC_TEST_UNSET");
        let access = |optional| Access {
            secrets: vec![Secret {
                name: "BUILDC_TEST_UNSET".into(),
                optional,
            }],
            ..Access::default()
        };
        let Err(refused) = secrets(&plugin(access(false), false), &[]) else {
            panic!("an unset required secret refuses the run");
        };
        assert!(refused.contains("type it in the command form"), "{refused}");
        let held = secrets(&plugin(access(true), false), &[])
            .unwrap()
            .expect("an optional secret still writes the env file");
        assert_eq!(std::fs::read_to_string(held.0.join("env")).unwrap(), "");
    }

    #[test]
    fn the_plan_mounts_by_its_absolute_path() {
        let root = repo("plan-path");
        crate::init::put(&root.join("generated/plan.json"), "{}\n").unwrap();
        let plain = plugin(Access::default(), false);
        let relative = Path::new("generated/plan.json");
        let mut call = launch(&plain, &root, &[]);
        call.plan = Some(relative);
        let here = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        let argv = run_argv(Tool::Podman, &call, &host());
        std::env::set_current_dir(here).unwrap();
        let real = root.canonicalize().unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(mounts(&argv.unwrap()).contains(
            &format!(
                "{}:/plan/plan.json:ro,z",
                real.join("generated/plan.json").display()
            )
            .as_str()
        ));
    }

    #[test]
    fn the_root_pull_reads_the_first_login_file_that_exists() {
        let root = repo("auth");
        let home = root.join("home");
        std::fs::create_dir_all(home.join(".docker")).unwrap();
        std::fs::write(home.join(".docker/config.json"), "{}").unwrap();
        let named = root.join("named.json");
        let env = |set: bool| {
            let named = named.clone();
            let home = home.clone();
            move |name: &str| match name {
                "REGISTRY_AUTH_FILE" if set => Some(named.clone().into_os_string()),
                "HOME" => Some(home.clone().into_os_string()),
                _ => None,
            }
        };
        let docker = user_auth_file(env(true));
        std::fs::write(&named, "{}").unwrap();
        let chosen = user_auth_file(env(true));
        let unset = user_auth_file(env(false));
        let nothing = user_auth_file(|_| None);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(docker, Some(home.join(".docker/config.json")));
        assert_eq!(chosen, Some(named));
        assert_eq!(unset, Some(home.join(".docker/config.json")));
        assert_eq!(nothing, None);
    }

    #[test]
    fn a_borrowed_published_name_goes_back_to_its_prior_image_after_the_run() {
        let root = repo("borrow");
        let access = Access {
            root: true,
            ..Access::default()
        };
        let plugin = plugin(access, false);
        let archive = std::path::PathBuf::from("/tmp/buildc-image-1/target.tar");
        let mut call = launch(&plugin, &root, &[]);
        call.handoff = Some(Handoff::Load {
            archive: &archive,
            image: "localhost/web:latest",
            tag: Some("ghcr.io/me/web:latest"),
        });
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(
            lines[3],
            "prior=\"$('podman' image inspect --format '{{.Id}}' 'ghcr.io/me/web:latest' 2> /dev/null || true)\""
        );
        assert_eq!(
            lines[4],
            "'podman' 'tag' 'localhost/web:latest' 'ghcr.io/me/web:latest' > /dev/null || exit $?"
        );
        let restore = lines.len() - 2;
        assert_eq!(
            lines[restore],
            "if [ -n \"$prior\" ]; then 'podman' tag \"$prior\" 'ghcr.io/me/web:latest' > /dev/null; else 'podman' untag 'localhost/web:latest' 'ghcr.io/me/web:latest' > /dev/null; fi"
        );
        assert_eq!(lines[lines.len() - 1], "exit $status");
    }

    #[test]
    fn a_root_init_call_that_fails_to_start_gives_the_borrowed_tag_back() {
        let root = repo("borrow-init");
        let access = Access {
            root: true,
            ..Access::default()
        };
        let plugin = plugin(access, true);
        let mut call = launch(&plugin, &root, &[]);
        call.handoff = Some(Handoff::Pull {
            reference: "ghcr.io/me/web@sha256:abc",
            tag: Some("ghcr.io/me/web:latest"),
        });
        let said = script(Tool::Podman, &call, &host()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let started = said
            .lines()
            .find(|line| line.starts_with("'podman' 'run'"))
            .unwrap_or_else(|| panic!("{said}"));
        assert!(
            started.ends_with("> /dev/null || { status=$?; if [ -n \"$prior\" ]; then 'podman' tag \"$prior\" 'ghcr.io/me/web:latest' > /dev/null; else 'podman' untag 'ghcr.io/me/web@sha256:abc' 'ghcr.io/me/web:latest' > /dev/null; fi; exit $status; }"),
            "{started}"
        );
    }
}
