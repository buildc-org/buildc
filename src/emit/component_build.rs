use crate::layout;
use crate::model::component::{Component, PackageGroup, Phase, Position};
use crate::model::image::{Entry, Image};
use crate::model::options::{env_name, OptType};
use crate::resolve::collect::Collection;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const HEADER: &str = "\
#!/usr/bin/env bash
# GENERATED FILE, do not edit.
set -euxo pipefail
";

pub fn dir(image: &Image) -> PathBuf {
    layout::generated_image(&image.id).join(layout::COMPONENTS)
}

pub fn path(image: &Image, entry: &Entry) -> PathBuf {
    dir(image).join(file_name(entry))
}

pub fn packages_path(image: &Image, entry: &Entry) -> PathBuf {
    layout::generated_image(&image.id)
        .join("packages")
        .join(file_name(entry))
}

fn file_name(entry: &Entry) -> String {
    format!("{}.sh", entry.path)
}

/// The selected variant's directory comes first so its file wins over the component's file of the same name.
fn content_dirs(entry: &Entry, root: &Path) -> Vec<PathBuf> {
    let home = entry.dir(root);
    let variant = entry
        .component
        .as_ref()
        .and_then(|component| component.variant.as_deref());
    let mut out = Vec::new();
    if let Some(at) = layout::variant_home(&home, variant) {
        out.push(at);
    }
    out.push(home);
    out
}

fn shipped_in(entry: &Entry, root: &Path, phase: Phase) -> Vec<(PathBuf, String)> {
    let Some(component) = &entry.component else {
        return Vec::new();
    };
    let dirs = content_dirs(entry, root);
    component
        .paths(phase)
        .filter_map(|at| {
            let ships = |dir: &&PathBuf| match phase {
                Phase::Files => dir.join(at).is_dir(),
                Phase::Repo | Phase::Packages | Phase::Script | Phase::Finalize => {
                    dir.join(at).is_file()
                }
            };
            dirs.iter()
                .find(ships)
                .map(|dir| (dir.clone(), at.to_string()))
        })
        .collect()
}

pub(crate) fn shipped_paths(entry: &Entry, root: &Path, phase: Phase) -> Vec<String> {
    shipped_in(entry, root, phase)
        .into_iter()
        .map(|(_, at)| at)
        .collect()
}

fn files_of(entry: &Entry, root: &Path, files: impl Fn(&Path) -> Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dir in content_dirs(entry, root) {
        for file in files(&dir) {
            if !out.contains(&file) {
                out.push(file);
            }
        }
    }
    out
}

pub fn installs_packages(image: &Image, entry: &Entry, component: &Component, root: &Path) -> bool {
    !split_packages(entry, component, image, root).is_empty()
}

fn split_packages(entry: &Entry, component: &Component, image: &Image, root: &Path) -> String {
    let mut out = package_step(entry, component, root);
    let policies = files_of(entry, root, |dir| layout::SELINUX.files(dir));
    if image.answers(layout::SELINUX.capability) && !policies.is_empty() {
        out.push_str("\nsource /ctx/lib/selinux.helper.sh\nensure_checkpolicy\n");
    }
    out
}

const PACKAGE_HELPER_IF_SHIPPED: &str =
    "\nif [ -f /ctx/lib/packages.helper.sh ]; then\n    source /ctx/lib/packages.helper.sh\nfi\n";

pub fn splits(image: &Image, entry: &Entry, component: &Component, root: &Path) -> bool {
    component.access.packages != component.access.scripts
        && installs_packages(image, entry, component, root)
}

pub fn scripts(image: &Image, collection: &Collection, root: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for entry in &image.entries {
        let Some(component) = entry.component.as_ref() else {
            continue;
        };
        let prelude = prelude(entry, component);
        let has_witness_step = witness_step(root, entry, component, collection, image);
        if has_witness_step {
            let own_witnesses = match super::finalize::runs_hook(root, entry) {
                true => String::new(),
                false => witnesses(image, component),
            };
            let block = witness_block(&recheck(image, entry, root), &own_witnesses);
            out.push((witness_path(image, entry), format!("{prelude}{block}")));
        }
        if !component.standard_layer {
            continue;
        }
        let rest = rest(entry, component, collection, image, root);
        let own_witnesses = match overlay_trees(root, entry).is_empty() {
            true => witnesses_in_layer(root, entry, component, image),
            false => String::new(),
        };
        let tail = tail(entry, component, collection, image, root);
        let script_recheck = match has_witness_step || tail.is_some() {
            true => String::new(),
            false => recheck(image, entry, root),
        };
        let script_witnesses = witness_block(&script_recheck, &own_witnesses);
        match splits(image, entry, component, root) {
            true => {
                let packages = split_packages(entry, component, image, root);
                out.push((packages_path(image, entry), format!("{prelude}{packages}")));
                out.push((
                    path(image, entry),
                    format!("{prelude}{PACKAGE_HELPER_IF_SHIPPED}{rest}{script_witnesses}"),
                ));
            }
            false => {
                let packages = package_step(entry, component, root);
                if runs(entry, component, collection, image, root) {
                    out.push((
                        path(image, entry),
                        format!("{prelude}{packages}{rest}{script_witnesses}"),
                    ));
                }
            }
        }
        if let Some(tail) = tail {
            out.push((tail_path(image, entry), format!("{prelude}{tail}")));
        }
    }
    out
}

pub fn tail_path(image: &Image, entry: &Entry) -> PathBuf {
    dir(image).join(format!("{}.tail.sh", file_name(entry)))
}

pub fn tail(
    entry: &Entry,
    component: &Component,
    collection: &Collection,
    image: &Image,
    root: &Path,
) -> Option<String> {
    if overlay_trees(root, entry).is_empty() {
        return None;
    }
    let body = after_overlays(entry, component, collection, root);
    let own_witnesses = witnesses_in_layer(root, entry, component, image);
    if body.is_empty() && own_witnesses.is_empty() {
        return None;
    }
    let recheck = match component.fragment_position {
        Position::After => String::new(),
        Position::Before | Position::Tail => recheck(image, entry, root),
    };
    Some(format!("{body}{}", witness_block(&recheck, &own_witnesses)))
}

pub fn witness_path(image: &Image, entry: &Entry) -> PathBuf {
    dir(image).join(format!("{}.witness.sh", file_name(entry)))
}

fn witnesses(image: &Image, component: &Component) -> String {
    witness_calls(component, |name| match withdrawn(image, name) {
        true => "check_witness",
        false => "keep_witness",
    })
}

pub(super) fn hook_witnesses(component: &Component) -> String {
    witness_calls(component, |_| "check_witness")
}

fn witness_calls(component: &Component, call: impl Fn(&str) -> &'static str) -> String {
    let mut out = String::new();
    for file in component.files.iter().filter(|file| !file.build_only) {
        let _ = writeln!(
            out,
            "{} {} {} {}",
            call(&file.name),
            shell(&component.path),
            shell(&file.name),
            shell(&file.file)
        );
    }
    out
}

fn withdrawn(image: &Image, name: &str) -> bool {
    image
        .entries
        .iter()
        .filter_map(|entry| entry.component.as_ref())
        .any(|component| component.withdraws(name))
}

fn lists_witness(image: &Image, entry: &Entry, root: &Path) -> bool {
    let Some(component) = entry.component.as_ref() else {
        return false;
    };
    !super::finalize::runs_hook(root, entry)
        && component
            .files
            .iter()
            .any(|file| !file.build_only && !withdrawn(image, &file.name))
}

pub(super) fn any_listed(image: &Image, root: &Path) -> bool {
    image
        .entries
        .iter()
        .any(|entry| lists_witness(image, entry, root))
}

fn listed_before(image: &Image, entry: &Entry, root: &Path) -> bool {
    image
        .entries
        .iter()
        .take_while(|earlier| earlier.path != entry.path)
        .any(|earlier| lists_witness(image, earlier, root))
}

pub(super) const WITNESS_HELPER: &str = "\nsource /ctx/lib/witness.helper.sh\n";

/// Use this in the component's last step only because a component can restore a file in a later step of its own.
/// Adding a component changes no other layer's script because each layer's script reads the promised paths from the image.
fn recheck(image: &Image, entry: &Entry, root: &Path) -> String {
    match listed_before(image, entry, root) {
        true => format!("recheck_witnesses {}\n", shell(&entry.path)),
        false => String::new(),
    }
}

fn witness_block(recheck: &str, own: &str) -> String {
    match recheck.is_empty() && own.is_empty() {
        true => String::new(),
        false => format!("{WITNESS_HELPER}{recheck}{own}"),
    }
}

pub fn witness_step(
    root: &Path,
    entry: &Entry,
    component: &Component,
    collection: &Collection,
    image: &Image,
) -> bool {
    let own = !witnesses(image, component).is_empty()
        && !super::finalize::runs_hook(root, entry)
        && own_checks_in_witness_step(component);
    own || (ends_in_fragment(root, entry, component, collection, image)
        && listed_before(image, entry, root))
}

fn own_checks_in_witness_step(component: &Component) -> bool {
    !component.standard_layer || component.fragment_position == Position::After
}

fn ends_in_fragment(
    root: &Path,
    entry: &Entry,
    component: &Component,
    collection: &Collection,
    image: &Image,
) -> bool {
    if component.fragment.is_none() {
        return false;
    }
    match component.fragment_position {
        Position::After => true,
        Position::Before => {
            !component.standard_layer
                || !(runs(entry, component, collection, image, root)
                    || splits(image, entry, component, root)
                    || tail(entry, component, collection, image, root).is_some())
        }
        // A `tail` fragment runs after the finalize layer and no witness check follows it.
        Position::Tail => false,
    }
}

fn witnesses_in_layer(root: &Path, entry: &Entry, component: &Component, image: &Image) -> String {
    match own_checks_in_witness_step(component) || super::finalize::runs_hook(root, entry) {
        true => String::new(),
        false => witnesses(image, component),
    }
}

pub fn overlay_trees(root: &Path, entry: &Entry) -> Vec<String> {
    shipped_paths(entry, root, Phase::Files)
}

pub fn package_reads_dir(root: &Path, entry: &Entry) -> bool {
    !shipped_in(entry, root, Phase::Repo).is_empty()
        || !shipped_paths(entry, root, Phase::Packages).is_empty()
}

pub fn script_reads_dir(
    root: &Path,
    entry: &Entry,
    component: &Component,
    image: &Image,
    collection: &Collection,
) -> bool {
    let packages_here = !splits(image, entry, component, root) && package_reads_dir(root, entry);
    let has_overlay = !overlay_trees(root, entry).is_empty();
    let collected_here = collection.by_component.contains_key(&entry.path) && !has_overlay;
    !shipped_paths(entry, root, Phase::Script).is_empty()
        || (image.answers(layout::SELINUX.capability)
            && !files_of(entry, root, |dir| layout::SELINUX.files(dir)).is_empty())
        || (image.answers(layout::APPARMOR.capability)
            && !files_of(entry, root, |dir| layout::APPARMOR.files(dir)).is_empty())
        || collected_here
        || packages_here
}

pub fn tail_reads_dir(root: &Path, entry: &Entry, collection: &Collection) -> bool {
    !overlay_trees(root, entry).is_empty() && collection.by_component.contains_key(&entry.path)
}

fn prelude(entry: &Entry, component: &Component) -> String {
    let dir = format!("/ctx/components/{}", entry.path);
    let mut out = String::from(HEADER);
    let _ = write!(out, "\nCOMPONENT_DIR={dir}\nexport COMPONENT_DIR\n");

    if !component.resolved.is_empty() || !component.assets.is_empty() {
        out.push('\n');
    }
    out.push_str(&options(component));
    for asset in &component.assets {
        for (name, value) in asset.env() {
            let _ = writeln!(out, "export {name}=\"{value}\"");
        }
    }
    out
}

pub(super) fn options(component: &Component) -> String {
    let lists: Vec<String> = component
        .options
        .iter()
        .filter(|o| o.ty == OptType::List)
        .map(|o| env_name(&o.name))
        .collect();
    let mut out = String::new();
    for (name, value) in &component.resolved {
        if lists.contains(name) {
            let _ = writeln!(out, "{name}=({value})");
        } else {
            let _ = writeln!(out, "export {name}=\"{value}\"");
        }
    }
    out
}

fn package_helper(component: &Component, scripts: bool) -> &'static str {
    match scripts || installs(component) {
        true => "\nsource /ctx/lib/packages.helper.sh\n",
        false => "",
    }
}

fn installs(component: &Component) -> bool {
    !component.packages.is_empty() || !component.groups.is_empty()
}

pub fn runs(
    entry: &Entry,
    component: &Component,
    collection: &Collection,
    image: &Image,
    root: &Path,
) -> bool {
    !package_step(entry, component, root).is_empty()
        || !rest(entry, component, collection, image, root).is_empty()
        || (overlay_trees(root, entry).is_empty()
            && !witnesses_in_layer(root, entry, component, image).is_empty())
}

fn package_step(entry: &Entry, component: &Component, root: &Path) -> String {
    let dir = format!("/ctx/components/{}", entry.path);
    let mut out = String::new();

    for (home, at) in shipped_in(entry, root, Phase::Repo) {
        match repo_id(&home.join(&at)) {
            Some(id) => {
                let _ = write!(
                    out,
                    "\nif [ -f /etc/yum.repos.d/{id}.repo ]; then\n\
                     \x20   echo \"repo {id} is already configured\"\n\
                     else\n\
                     \x20   source {dir}/{at}\n\
                     fi\n"
                );
            }
            None => {
                let _ = write!(out, "\nsource {dir}/{at}\n");
            }
        }
    }

    let scripts = shipped_paths(entry, root, Phase::Packages);
    out.push_str(package_helper(component, !scripts.is_empty()));
    for (kind, declared) in [
        (Kind::Packages, &component.packages),
        (Kind::Groups, &component.groups),
    ] {
        for batch in declared {
            let _ = write!(out, "\n{}", install(batch, kind));
        }
    }
    for script in scripts {
        let _ = write!(out, "\nsource {dir}/{script}\n");
    }
    out
}

fn install(batch: &PackageGroup, kind: Kind) -> String {
    let names = batch
        .packages
        .iter()
        .map(|name| shell(name))
        .collect::<Vec<_>>()
        .join(" ");
    let helper = match kind {
        Kind::Packages => "install_packages",
        Kind::Groups => "install_groups",
    };
    match &batch.enablerepo {
        Some(repo) => format!("BUILDC_ENABLE_REPO={} {helper} {names}\n", shell(repo)),
        None => format!("{helper} {names}\n"),
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Packages,
    Groups,
}

fn rest(
    entry: &Entry,
    component: &Component,
    collection: &Collection,
    image: &Image,
    root: &Path,
) -> String {
    let dir = format!("/ctx/components/{}", entry.path);
    let mut out = String::new();

    for key in &component.keys {
        let from = shell(&format!("/ctx/keys{}", key.public));
        let to = shell(&key.public);
        let _ = writeln!(out, "\ninstall -D -m 0644 -- {from} {to}",);
    }

    for script in shipped_paths(entry, root, Phase::Script) {
        let _ = write!(out, "\nsource {dir}/{script}\n");
    }

    let policy = match image.answers(layout::SELINUX.capability) {
        true => files_of(entry, root, |dir| layout::SELINUX.files(dir)),
        false => Vec::new(),
    };
    if !policy.is_empty() {
        let _ = write!(out, "\nsource /ctx/lib/selinux.helper.sh\n");
        for file in policy {
            let _ = write!(
                out,
                "cp {dir}/selinux/{file} /tmp/{file}\n\
                 install_selinux_module /tmp/{file}\n"
            );
        }
    }

    let profiles = match image.answers(layout::APPARMOR.capability) {
        true => files_of(entry, root, |dir| layout::APPARMOR.files(dir)),
        false => Vec::new(),
    };
    if !profiles.is_empty() {
        let _ = write!(out, "\nsource /ctx/lib/apparmor.helper.sh\n");
        for file in profiles {
            let _ = writeln!(out, "install_apparmor_profile {dir}/apparmor/{file}");
        }
    }

    if overlay_trees(root, entry).is_empty() {
        out.push_str(&collected(entry, collection, &dir));
    }

    out
}

fn after_overlays(
    entry: &Entry,
    component: &Component,
    collection: &Collection,
    root: &Path,
) -> String {
    let dir = format!("/ctx/components/{}", entry.path);
    let mut out = String::new();

    let trees = shipped_in(entry, root, Phase::Files);
    let shipped = |path: &str| {
        trees
            .iter()
            .any(|(dir, at)| crate::parse::component::regular_overlay_file(&dir.join(at), path))
    };
    if !trees.is_empty() {
        // A mode can name a file that only a gated tree ships. If that gate does not apply here, then the image holds no such file to chmod.
        for declared in component
            .modes
            .iter()
            .filter(|declared| shipped(&declared.path))
        {
            let _ = writeln!(
                out,
                "chmod '{}' -- {}",
                format_args!("{:04o}", declared.mode),
                shell(&declared.path)
            );
        }
    }

    out.push_str(&collected(entry, collection, &dir));
    out
}

fn collected(entry: &Entry, collection: &Collection, dir: &str) -> String {
    let mut out = String::new();
    if let Some(parts) = collection.by_component.get(&entry.path) {
        for one in parts {
            let staged = Path::new(&one.staged);
            let _ = write!(
                out,
                "\nmkdir -p {}\ncat {dir}/{} > {}\n",
                staged.parent().unwrap_or(staged).display(),
                one.file,
                one.staged
            );
        }
    }
    out
}

fn shell(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn repo_id(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    repo_id_in(&text)
}

fn repo_id_in(text: &str) -> Option<String> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix("REPO_ID=").map(str::trim))
        .map(|value| value.trim_matches('"').to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(feature = "fuzzing")]
pub fn fuzz_repo_id(text: &str) {
    let _ = repo_id_in(text);
}

#[cfg(test)]
mod tests {
    #[test]
    fn shell_paths_survive_a_single_quote() {
        assert_eq!(super::shell("a'b"), "'a'\"'\"'b'");
    }
}
