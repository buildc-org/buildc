use std::path::{Path, PathBuf};

pub const COMPONENTS: &str = "components";
pub const PLUGINS: &str = "plugins";
pub const PIPELINES: &str = "pipelines";
pub const PLUGIN_FILE: &str = "plugin.kdl";
pub const PIPELINE_FILE: &str = "pipeline.kdl";

#[derive(Debug, PartialEq, Eq)]
pub enum LibraryFolder {
    Root,
    /// The node names a folder relative to the repository root.
    Folder(String),
}

pub const ROOT_LIBRARY: &str = "local-library";
pub const GENERATED: &str = "generated";
pub const OUT: &str = "out";
pub const KEYS: &str = "keys";
const PUBLIC_KEYS: &str = "public";
const PRIVATE_KEYS: &str = "private";

pub const SCRIPT: &str = "component.sh";
pub const REPO_SCRIPT: &str = "repo.sh";
pub const PACKAGES_SCRIPT: &str = "packages.sh";
pub const FINALIZE_SCRIPT: &str = "finalize.sh";
pub const FRAGMENT: &str = "Containerfile.inc";

pub const OVERLAY: &str = "files";
pub const VARIANTS: &str = "variants";

pub struct Policy {
    pub dir: &'static str,
    pub ext: Option<&'static str>,
    pub capability: &'static str,
}

pub const SELINUX: Policy = Policy {
    dir: "selinux",
    ext: Some("te"),
    capability: "selinux-policy",
};

pub const APPARMOR: Policy = Policy {
    dir: "apparmor",
    ext: None,
    capability: "apparmor-policy",
};

impl Policy {
    pub fn files(&self, component_dir: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(component_dir.join(self.dir)) else {
            return Vec::new();
        };
        let mut out: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|ty| ty.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| match self.ext {
                Some(ext) => name.ends_with(&format!(".{ext}")),
                None => true,
            })
            .collect();
        out.sort();
        out
    }
}

pub fn component_owned(name: &str) -> bool {
    name == OVERLAY || name == VARIANTS || name == SELINUX.dir || name == APPARMOR.dir
}

pub fn component_dirs(
    tree: &Path,
    marks: impl Fn(&Path) -> bool,
    skip: impl Fn(&str) -> bool,
) -> Vec<PathBuf> {
    walk_components(tree, false, marks, skip)
}

fn walk_components(
    tree: &Path,
    in_component: bool,
    marks: impl Fn(&Path) -> bool,
    skip: impl Fn(&str) -> bool,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![(tree.to_path_buf(), in_component)];
    while let Some((dir, in_component)) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if let Some(stem) = standalone(&name).filter(|stem| !skip(stem)) {
                let named = dir.join(stem);
                // If a folder of the stem exists, then the walk lists the component when it reaches that folder.
                if !named.is_dir() && marks(&named) {
                    out.push(named);
                }
                continue;
            }
            if !path.is_dir()
                || skip(&name)
                || (in_component
                    && (component_owned(&name)
                        || crate::parse::component::declares_in(&dir, &name)))
            {
                continue;
            }
            let component = marks(&path);
            if component {
                out.push(path.clone());
            }
            // A link cycle cannot repeat the walk because the walk never enters a linked folder.
            if !entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                dirs.push((path, component));
            }
        }
    }
    out.sort();
    out
}

fn standalone(name: &str) -> Option<&str> {
    name.strip_suffix(".kdl").filter(|_| {
        name != MANIFEST_FILE && name != ORIGINS_FILE && name != REPO_FILE && name != LOCK_FILE
    })
}

pub fn sibling(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(".kdl");
    dir.with_file_name(name)
}

fn sibling_manifest(dir: &Path) -> bool {
    sibling(dir).is_file()
}

pub enum Escape {
    Outside {
        at: PathBuf,
        real: PathBuf,
    },
    /// A second path to the same files would let one component change another.
    Aliased {
        at: PathBuf,
        real: PathBuf,
    },
    Leaves {
        at: PathBuf,
        real: PathBuf,
    },
    Loop(PathBuf),
}

pub fn leaves(dir: &Path, path: &Path) -> Option<Escape> {
    let home = dir.canonicalize().ok()?;
    let real = path.canonicalize().ok()?;
    let inside =
        real.starts_with(&home) && !real.ancestors().take_while(|at| *at != home).any(is_member);
    (!inside).then(|| Escape::Leaves {
        at: path.to_path_buf(),
        real,
    })
}

fn misplaced(tree: &Path, real_tree: &Path, at: &Path) -> Option<Escape> {
    let real = at.canonicalize().ok()?;
    if !real.starts_with(real_tree) {
        return Some(Escape::Outside {
            at: at.to_path_buf(),
            real,
        });
    }
    let placed = at.strip_prefix(tree).map(|rel| real_tree.join(rel));
    placed
        .is_ok_and(|placed| placed != real)
        .then(|| Escape::Aliased {
            at: at.to_path_buf(),
            real,
        })
}

fn holds_overlay(dir: &Path, at: &Path) -> bool {
    at == dir || is_component(at)
}

pub fn in_overlay(dir: &Path, rel: &Path) -> bool {
    rel.ancestors().skip(1).any(|above| {
        (above.file_name().is_some_and(|name| name == OVERLAY)
            && holds_overlay(dir, &dir.join(above.parent().unwrap_or(Path::new("")))))
            || in_declared_tree(dir, above)
    })
}

fn in_declared_tree(dir: &Path, above: &Path) -> bool {
    above.ancestors().skip(1).any(|owner| {
        (owner.as_os_str().is_empty() || is_member(&dir.join(owner)))
            && above.strip_prefix(owner).is_ok_and(|tree| {
                declared_tree(
                    &crate::parse::component::declared_trees(&dir.join(owner)),
                    tree,
                )
            })
    })
}

fn declared_tree(trees: &[PathBuf], rel: &Path) -> bool {
    // A variant ships its own copy of a declared tree under `variants/<name>/`.
    let rel = match rel.strip_prefix(VARIANTS) {
        Ok(inner) => inner.components().skip(1).collect(),
        Err(_) => rel.to_path_buf(),
    };
    trees.contains(&rel)
}

pub fn escape(tree: &Path, dir: &Path) -> Option<Escape> {
    let real_tree = tree.canonicalize().ok()?;
    if let Some(found) =
        misplaced(tree, &real_tree, dir).or_else(|| misplaced(tree, &real_tree, &sibling(dir)))
    {
        return Some(found);
    }
    let mut dirs: Vec<(PathBuf, PathBuf, Vec<PathBuf>)> =
        vec![(dir.to_path_buf(), dir.to_path_buf(), Vec::new())];
    while let Some((here, owner, followed)) = dirs.pop() {
        let trees = crate::parse::component::declared_trees(&owner);
        for entry in std::fs::read_dir(&here).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let overlay = (entry.file_name() == OVERLAY && holds_overlay(&owner, &here))
                || path
                    .strip_prefix(&owner)
                    .is_ok_and(|rel| declared_tree(&trees, rel));
            if kind.is_symlink() {
                if let Some(found) = leaves(&owner, &path) {
                    return Some(found);
                }
                let Ok(real) = path.canonicalize() else {
                    continue;
                };
                if overlay || !real.is_dir() {
                    continue;
                }
                let real_here = here.canonicalize().ok();
                if real_here
                    .iter()
                    .chain(&followed)
                    .any(|at| at.starts_with(&real))
                {
                    return Some(Escape::Loop(path));
                }
                let mut next = followed.clone();
                next.push(real);
                dirs.push((path, owner.clone(), next));
            } else if kind.is_dir() && !overlay {
                let owner = match is_member(&path) {
                    true => path.clone(),
                    false => owner.clone(),
                };
                dirs.push((path, owner, followed.clone()));
            }
        }
    }
    None
}

pub fn contained(tree: &Path, dir: &Path, owner: &str, name: &str) -> Result<(), String> {
    match escape(tree, dir) {
        None => Ok(()),
        Some(escape) => {
            let (at, title) = escaped(&escape, &format!("`{name}` in library `{owner}`"));
            Err(format!("{}: {title}", at.display()))
        }
    }
}

pub fn escaped<'a>(escape: &'a Escape, held: &str) -> (&'a Path, String) {
    match escape {
        Escape::Outside { at, real } => (
            at,
            format!("{held} resolves to {} outside its library", real.display()),
        ),
        Escape::Aliased { at, real } => (
            at,
            format!(
                "{held} resolves through a link to {}, the path of another component",
                real.display()
            ),
        ),
        Escape::Leaves { at, real } => (
            at,
            format!(
                "{held} holds a link to {} outside the component",
                real.display()
            ),
        ),
        Escape::Loop(at) => (
            at,
            format!("{held} holds a link that leads back into itself"),
        ),
    }
}

pub fn member_dirs(tree: &Path) -> Vec<PathBuf> {
    walk_components(tree, false, is_member, is_dot)
}

pub fn held_components(dir: &Path) -> Vec<PathBuf> {
    walk_components(dir, true, is_member, is_dot)
        .into_iter()
        .filter_map(|path| path.strip_prefix(dir).ok().map(Path::to_path_buf))
        .collect()
}

fn is_member(path: &Path) -> bool {
    path.join(MANIFEST_FILE).is_file() || sibling_manifest(path)
}

pub(crate) fn is_dot(name: &str) -> bool {
    name.starts_with('.')
}

pub const SCRIPTS: &str = "scripts";

pub fn script(root: &Path, name: &str) -> String {
    match root.join(SCRIPTS).join(name).is_file() {
        true => format!("{SCRIPTS}/{name}"),
        false => format!("{GENERATED}/{SCRIPTS}/{name}"),
    }
}

pub fn is_component(dir: &Path) -> bool {
    dir.join(MANIFEST_FILE).is_file() || sibling_manifest(dir) || has_content(dir)
}

pub fn has_content(dir: &Path) -> bool {
    [
        SCRIPT,
        REPO_SCRIPT,
        PACKAGES_SCRIPT,
        FINALIZE_SCRIPT,
        FRAGMENT,
    ]
    .iter()
    .any(|file| dir.join(file).is_file())
        || dir.join(OVERLAY).is_dir()
}

pub const WORKFLOW_DIR: &str = ".github/workflows";

pub const REPO_FILE: &str = "buildc.kdl";
pub const MANIFEST_FILE: &str = "component.kdl";
pub const ORIGINS_FILE: &str = crate::provenance::origins::FILE;
pub const LOCK_FILE: &str = crate::provenance::repo_lock::FILE;

pub const MOUNTED: &str = "out/buildc";
pub const SOURCES_CACHE: &str = ".cache/sources";

pub fn components(root: &Path) -> PathBuf {
    library_folder(root, COMPONENTS)
}

pub fn plugins(root: &Path) -> PathBuf {
    library_folder(root, PLUGINS)
}

pub fn pipelines(root: &Path) -> PathBuf {
    library_folder(root, PIPELINES)
}

pub fn named_repositories(tree: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(tree.join(REPO_FILE)) else {
        return Vec::new();
    };
    [COMPONENTS, PLUGINS, PIPELINES]
        .iter()
        .filter_map(|kind| crate::parse::repo::library_repository(&text, kind))
        .collect()
}

pub fn named_repository(tree: &Path, kind: &str) -> Option<String> {
    let text = std::fs::read_to_string(tree.join(REPO_FILE)).ok()?;
    crate::parse::repo::library_repository(&text, kind)
}

/// A separate repository without a buildc.kdl of its own holds its items at its root.
pub fn named_folder(tree: &Path, kind: &str) -> PathBuf {
    match tree.join(REPO_FILE).is_file() {
        true => library_folder(tree, kind),
        false => tree.to_path_buf(),
    }
}

fn library_folder(root: &Path, kind: &str) -> PathBuf {
    let folder = std::fs::read_to_string(root.join(REPO_FILE))
        .ok()
        .and_then(|text| crate::parse::repo::library_folder(&text, kind));
    match folder {
        Some(LibraryFolder::Root) => root.to_path_buf(),
        Some(LibraryFolder::Folder(folder)) => root.join(folder),
        None => root.join(kind),
    }
}

pub fn library_components(tree: &Path) -> PathBuf {
    match tree.join(REPO_FILE).is_file() {
        true => components(tree),
        false => tree.to_path_buf(),
    }
}

pub fn origins(root: &Path) -> PathBuf {
    components(root).join(ORIGINS_FILE)
}

pub fn component(root: &Path, dir: impl AsRef<Path>) -> PathBuf {
    components(root).join(dir)
}

pub fn variant_dir(home: &Path, name: &str) -> PathBuf {
    home.join(VARIANTS).join(name)
}

pub fn variant_home(home: &Path, variant: Option<&str>) -> Option<PathBuf> {
    let at = variant_dir(home, variant?);
    at.is_dir().then_some(at)
}

pub fn public_key(root: &Path, path: &str) -> PathBuf {
    root.join(KEYS)
        .join(PUBLIC_KEYS)
        .join(path.trim_start_matches('/'))
}

pub fn private_key(root: &Path, name: &str) -> PathBuf {
    root.join(KEYS).join(PRIVATE_KEYS).join(name)
}

pub fn nonempty(path: &Path) -> bool {
    path.metadata().is_ok_and(|meta| meta.len() > 0)
}

pub fn manifest(root: &Path, dir: impl AsRef<Path>) -> PathBuf {
    manifest_at(&component(root, dir))
}

pub fn manifest_at(dir: &Path) -> PathBuf {
    match sibling_manifest(dir) {
        true => sibling(dir),
        false => dir.join(MANIFEST_FILE),
    }
}

pub fn manifest_in_dir(root: &Path, dir: impl AsRef<Path>) -> PathBuf {
    component(root, dir).join(MANIFEST_FILE)
}

pub fn manifest_file(root: &Path, dir: impl AsRef<Path>) -> PathBuf {
    sibling(&component(root, dir))
}

pub fn manifests(root: &Path, dir: impl AsRef<Path>) -> Vec<PathBuf> {
    manifests_at(&component(root, dir))
}

pub fn manifests_at(dir: &Path) -> Vec<PathBuf> {
    [sibling(dir), dir.join(MANIFEST_FILE)]
        .into_iter()
        .filter(|file| file.is_file())
        .collect()
}

pub fn generated(root: &Path) -> PathBuf {
    root.join(GENERATED)
}

pub fn generated_image(id: &str) -> PathBuf {
    PathBuf::from(GENERATED).join(id)
}

pub const CONTAINERFILE: &str = "Containerfile";

pub const LIB: &str = "lib";

pub fn out(root: &Path) -> PathBuf {
    root.join(OUT)
}

pub struct Place {
    pub path: &'static [&'static str],
    pub writer: &'static str,
    pub tracked: bool,
    pub what: &'static str,
}

pub struct Tree {
    pub root: &'static str,
    pub intro: &'static str,
    pub places: &'static [Place],
    pub lists: &'static [(&'static str, &'static [&'static str])],
    pub notes: &'static [&'static str],
}

#[rustfmt::skip]
pub const REPOSITORY: Tree = Tree {
    root: "<repository>/",
    intro: "A repository is a git repository with `buildc.kdl` at its root, which is how `buildc` \
        finds the root. `buildc create repo` scaffolds the layout below. Every path that `buildc` \
        reads or writes has a fixed place, so every repository looks alike.",
    places: &[
        Place { path: &[REPO_FILE], writer: "`buildc create repo`, then the user", tracked: true,
            what: "The settings of the whole repository. See [`buildc.kdl`](buildc.md)." },
        Place { path: &[crate::provenance::repo_lock::FILE], writer: "`buildc generate`", tracked: true,
            what: "The commit and content hash of each remote component that each build reads. See \
                [`buildc.lock.kdl`](buildc-lock.md)." },
        Place { path: &[COMPONENTS, "/"], writer: "the user, `buildc create component` or `buildc copy component`", tracked: true,
            what: "The components of the repository. A component is a directory, a `<name>.kdl` file \
                beside where its directory would be, or an inline definition in another component. \
                See [Components](components.md)." },
        Place { path: &[PLUGINS, "/"], writer: "the user", tracked: true,
            what: "The plugins of the repository. A plugin is a directory that holds `plugin.kdl`. \
                See [`plugin.kdl`](plugin.md)." },
        Place { path: &[PIPELINES, "/"], writer: "the user", tracked: true,
            what: "The pipelines of the repository. A pipeline is a directory that holds \
                `pipeline.kdl`. See [`pipeline.kdl`](pipeline.md)." },
        Place { path: &["<name>.kdl"], writer: "`buildc create image`, then the user", tracked: true,
            what: "A `.kdl` file at the repository root is an image or a component. `builds` in \
                `buildc.kdl` names an image as `./<name>`. Another root file reaches a component \
                as `\"./<name>\"`. A bare child of a root file reads from the library \
                root. The `pipelines` block names a root pipeline file as `\"./<name>\"`. The \
                name of a root file ends at the first dot of its file name. `builds` names \
                `image-name.image.kdl` as `./image-name.image` and the component is \
                `image-name`." },
        Place { path: &[COMPONENTS, "/", ORIGINS_FILE], writer: "`buildc copy component`", tracked: true,
            what: "Where each copied component came from, and what its content hashed to. See \
                [`origins.kdl`](origins.md)." },
        Place { path: &[KEYS, "/", PUBLIC_KEYS, "/"], writer: "`buildc create key` or `buildc set key`", tracked: true,
            what: "The public half of each key, at the path it has in the image." },
        Place { path: &[KEYS, "/", PRIVATE_KEYS, "/"], writer: "`buildc create key`", tracked: false,
            what: "The private half of each key. The build never copies it into the image." },
        Place { path: &[GENERATED, "/"], writer: "`buildc generate`", tracked: true,
            what: "Everything that `buildc generate` writes. `buildc verify` compares it byte for \
                byte, so the user does not edit it." },
        Place { path: &[SCRIPTS, "/"], writer: "`buildc create scripts`, then the user", tracked: true,
            what: "The scripts that the repository keeps in place of the ones `buildc generate` \
                writes into `generated/scripts/`." },
        Place { path: &[WORKFLOW_DIR, "/"], writer: "`buildc generate`", tracked: true,
            what: "The CI workflows that the `github` block in `buildc.kdl` names." },
        Place { path: &[OUT, "/"], writer: "`buildc`", tracked: false,
            what: "Local exports, caches and scratch. `buildc` reads nothing here as a declaration." },
        Place { path: &[SOURCES_CACHE, "/"], writer: "`buildc`", tracked: false,
            what: "The remote libraries, one tree for each commit. A build reads a remote component \
                from here at the commit that `buildc.lock.kdl` records." },
        Place { path: &["disk_config/"], writer: "`buildc create repo`, then the user", tracked: true,
            what: "The settings that bootc-image-builder reads when it builds a Fedora or RHEL disk \
                image. `disk.toml` sets the smallest size of `/`." },
        Place { path: &[".github/renovate.json5"], writer: "`buildc generate`", tracked: true,
            what: "The Renovate settings, written from the `renovate` block in `buildc.kdl`. Its custom \
                managers keep the `buildc` release, the base images, each pin that declares \
                `renovate` and each image entry's tracked `version` current." },
        Place { path: &[".gitignore"], writer: "`buildc create repo`", tracked: true,
            what: "Keeps `keys/private/`, `out/` and `.cache/` out of git." },
    ],
    lists: &[],
    notes: &[],
};

#[rustfmt::skip]
pub const COMPONENT_DIR: Tree = Tree {
    root: "components/<component-name>/",
    intro: "A directory component is a directory under `components/`, at whatever depth groups it, \
        and its path names the component. A component can also be a `<name>.kdl` file or an inline \
        definition in another component, as [the component schema](component.md) describes. The build \
        reads the files below by convention, so a component can be as small as one `component.sh`. Any \
        one of `component.kdl`, `component.sh`, `repo.sh`, `packages.sh`, `finalize.sh`, \
        `Containerfile.inc` and `files/` marks a directory as a component. A component can also hold \
        other components. A tree that lists a nested component under its bare parent segments, as \
        `hardware { nvidia }`, also lists each parent segment that is a component. A tree that lists \
        the outer component gets none of the components inside it. The walk that finds components \
        passes over the directories that the build of a component reads.",
    places: &[
        Place { path: &[MANIFEST_FILE], writer: "", tracked: true,
            what: "What the component declares about itself. A component with only a script and \
                `files/` can leave it out. A component fetched from another repository needs one. \
                See [`component.kdl`](component.md)." },
        Place { path: &[SCRIPT], writer: "", tracked: true,
            what: "The install logic. The build sources it in the layer of the component, after the \
                keys and before the policies and `files/`." },
        Place { path: &[PACKAGES_SCRIPT], writer: "", tracked: true,
            what: "Package work that the declarations cannot express. The package step sources it \
                after the declared packages, with the network that `packages` in `buildc.kdl` \
                allows. It can call the build environment's `install_packages`." },
        Place { path: &[FINALIZE_SCRIPT], writer: "", tracked: true,
            what: "The finalize phase sources it, in resolved order." },
        Place { path: &[OVERLAY, "/"], writer: "", tracked: true,
            what: "An overlay that the build copies over `/`." },
        Place { path: &[REPO_SCRIPT], writer: "", tracked: true,
            what: "A package repository file. The build sources it first. If `repo.sh` sets \
                `REPO_ID` and `/etc/yum.repos.d/<REPO_ID>.repo` already exists, then the build \
                skips it." },
        Place { path: &[FRAGMENT], writer: "", tracked: true,
            what: "Containerfile lines that the build adds verbatim, for a need that the \
                fields cannot express. `fragment` in `component.kdl` places them." },
        Place { path: &[SELINUX.dir, "/*.te"], writer: "", tracked: true,
            what: "SELinux policy. If the image provides `selinux-policy`, then the build \
                compiles and installs it." },
        Place { path: &[APPARMOR.dir, "/"], writer: "", tracked: true,
            what: "AppArmor profiles. If the image provides `apparmor-policy`, then the build \
                validates them and places them in `/etc/apparmor.d`." },
        Place { path: &["<declared path>"], writer: "", tracked: true,
            what: "A script or file tree that the manifest declares by its path. It joins the \
                phase that the declaration names." },
        Place { path: &["<collected file>"], writer: "", tracked: true,
            what: "A part of a file that another component collects. The build stages it for that \
                component." },
    ],
    lists: &[
        ("A policy directory follows these rules:", &[
            "A component that ships `selinux/` or `apparmor/` builds after the component that provides \
             that MAC, as if it declared `after`.",
            "A component can ship both policy directories. The build takes each directory only where \
             the image has that MAC. An image with no MAC installs no policy and needs no provider.",
            "A policy directory declares no requirement. A component that needs a MAC declares \
             `requires \"selinux-policy\"` or `requires \"apparmor-policy\"`, and `buildc` refuses \
             it on an image without that MAC.",
        ]),
        ("A declared path joins one phase of the component's layer:", &[
            "`repo-script`, `packages-script`, `script`, `files` and `finalize-script` each name a \
             path relative to the component directory.",
            "The root `repo.sh`, `packages.sh`, `component.sh`, `files/` and `finalize.sh` come first. \
             The declarations of the same phase follow in the order that the manifest writes them.",
            "A declaration inside an `on` gate applies only where the gate applies.",
            "A selected variant's copy of a declared path replaces the component's copy.",
            "If a script named like a root script sits outside the root and no declaration names it, \
             then `buildc check` reports it.",
        ]),
    ],
    notes: &[
        "buildc reserves `files/`, `variants/`, `selinux/` and `apparmor/` in a component. A \
         directory with its own `component.kdl` or a `<name>.kdl` beside it is a nested component. \
         Every other directory that \
         the manifest does not declare is content that only a script reads.",
    ],
};

pub fn named_after_root(root: &Path) -> Option<String> {
    std::fs::canonicalize(root)
        .ok()
        .as_deref()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
}

pub(crate) fn under(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_keeps_its_components_where_its_repo_file_says() {
        let root = std::env::temp_dir().join(format!("buildc-library-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let folder = library_components(&root);
        std::fs::write(root.join(REPO_FILE), "schema-version 1\n").unwrap();
        let inferred = library_components(&root);
        std::fs::write(
            root.join(REPO_FILE),
            "schema-version 1\nlibrary { components \"./src/parts/\" }\n",
        )
        .unwrap();
        let declared = library_components(&root);
        let own = components(&root);
        std::fs::write(
            root.join(REPO_FILE),
            "schema-version 1\nlibrary { components }\n",
        )
        .unwrap();
        let bare = library_components(&root);
        let own_bare = components(&root);
        std::fs::write(
            root.join(REPO_FILE),
            "schema-version 1\nlibrary { components \".\" }\n",
        )
        .unwrap();
        let dotted = library_components(&root);
        let own_dotted = components(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(folder, root);
        assert_eq!(inferred, root.join(COMPONENTS));
        assert_eq!(declared, root.join("src/parts"));
        assert_eq!(own, root.join("src/parts"));
        assert_eq!(bare, root);
        assert_eq!(own_bare, root);
        assert_eq!(dotted, root);
        assert_eq!(own_dotted, root);
    }

    #[test]
    fn a_held_component_is_what_the_library_lists_inside_the_component() {
        let root = std::env::temp_dir().join(format!("buildc-held-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["a", "a/b", "a/files/c", "a/group/files/d", "a/.x/e"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(MANIFEST_FILE), "").unwrap();
        }
        let listed = member_dirs(&root);
        let held = held_components(&root.join("a"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            listed,
            ["a", "a/b", "a/group/files/d"].map(|dir| root.join(dir))
        );
        assert_eq!(held, [PathBuf::from("b"), PathBuf::from("group/files/d")]);
    }

    #[test]
    fn the_walk_lists_a_standalone_file_once_and_passes_over_a_skipped_one() {
        let root = std::env::temp_dir().join(format!("buildc-standalone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b/files")).unwrap();
        std::fs::create_dir_all(root.join("c")).unwrap();
        // The `b.kdl` file and the `b` folder name one component.
        for file in [
            "a.kdl",
            "b.kdl",
            "c/component.kdl",
            "_template.kdl",
            ORIGINS_FILE,
            REPO_FILE,
            LOCK_FILE,
        ] {
            std::fs::write(root.join(file), "").unwrap();
        }
        let found = component_dirs(&root, is_component, |name| name == "_template");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, ["a", "b", "c"].map(|dir| root.join(dir)));
    }

    #[test]
    fn a_declared_folder_inside_a_component_is_not_a_component() {
        let root = std::env::temp_dir().join(format!("buildc-declared-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a/rpm")).unwrap();
        std::fs::create_dir_all(root.join("a/held")).unwrap();
        std::fs::write(
            root.join("a").join(MANIFEST_FILE),
            "requires \"held\"\non \"distro/fedora\" { script \"rpm/component.sh\" }\n",
        )
        .unwrap();
        std::fs::write(root.join("a/rpm/component.sh"), "").unwrap();
        std::fs::write(root.join("a/held/component.sh"), "").unwrap();
        let found = component_dirs(&root, is_component, is_dot);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [root.join("a"), root.join("a/held")]);
    }

    #[test]
    fn an_overlay_is_a_files_folder_of_a_component_or_a_declared_tree() {
        let root = std::env::temp_dir().join(format!("buildc-in-overlay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("held")).unwrap();
        std::fs::create_dir_all(root.join("extra")).unwrap();
        std::fs::write(
            root.join(MANIFEST_FILE),
            "on \"distro/debian\" { files \"deb/tree\" }\n",
        )
        .unwrap();
        std::fs::write(root.join("held").join(MANIFEST_FILE), "files \"own\"\n").unwrap();
        let top = in_overlay(&root, Path::new("files/etc/x"));
        let held = in_overlay(&root, Path::new("held/files/etc/x"));
        let declared = in_overlay(&root, Path::new("deb/tree/etc/x"));
        let variant = in_overlay(&root, Path::new("variants/v/deb/tree/etc/x"));
        let held_declared = in_overlay(&root, Path::new("held/own/etc/x"));
        let extra = in_overlay(&root, Path::new("extra/files/etc/x"));
        let beside = in_overlay(&root, Path::new("deb/other/etc/x"));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(top && held);
        assert!(declared && variant && held_declared);
        assert!(!extra && !beside);
    }

    #[test]
    fn the_walk_finds_nested_components_and_passes_over_component_content() {
        let root =
            std::env::temp_dir().join(format!("buildc-component-dirs-{}", std::process::id()));
        if root.exists() {
            std::fs::remove_dir_all(&root).unwrap();
        }
        for dir in [
            "a/b",
            "a/files/c",
            "a/variants/v/g",
            "a/selinux/h",
            "a/fedora/d",
            ".git/e",
            "group/f",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(MANIFEST_FILE), "").unwrap();
        }
        std::fs::write(root.join("a").join(MANIFEST_FILE), "").unwrap();
        std::os::unix::fs::symlink(&root, root.join("a/b/loop")).unwrap();
        std::os::unix::fs::symlink(root.join("group/f"), root.join("linked")).unwrap();

        let found: Vec<String> = component_dirs(
            &root,
            |path| path.join(MANIFEST_FILE).is_file(),
            |name| name.starts_with('.'),
        )
        .iter()
        .map(|path| path.strip_prefix(&root).unwrap().display().to_string())
        .collect();
        assert_eq!(found, ["a", "a/b", "a/fedora/d", "group/f", "linked"]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
