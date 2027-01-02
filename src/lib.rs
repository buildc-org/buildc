pub mod add;
pub mod add_component;
pub mod attribute;
pub mod bases;
pub mod build;
pub mod collection;
pub mod command;
pub mod conformance;
pub mod copy;
pub mod copy_component;
pub mod create;
pub mod diag;
pub mod dispatch;
pub mod emit;
pub mod error;
pub mod forge;
#[cfg(feature = "fuzzing")]
pub mod fuzzing;
pub mod init;
pub mod key;
pub mod layout;
pub mod model;
pub mod parse;
pub mod pipeline;
pub(crate) mod planned;
pub mod plugin;
pub mod provenance;
pub mod provider;
pub mod publish;
pub mod registry;
pub mod report;
pub mod resolve;
pub mod run;
pub mod runtime;
pub mod scap;
pub mod set;
pub mod setup;
pub mod sys;
pub mod update;
pub mod upgrade;

#[cfg(test)]
mod screen_tests;
#[cfg(test)]
mod testing;

pub use command::{Arg, Command};
use common::json::Json;
use diag::Issue;
use diag::Issues;
use diag::Source;
use model::component::Component;
use model::image::{Entry, Image, List};
pub use parse::repo::compatible;
use resolve::Resolved;
pub(crate) use run::run_loaded;
pub use run::{run, Run};
use std::path::{Path, PathBuf};

pub fn find_root(from: &Path) -> Option<PathBuf> {
    from.ancestors()
        .find(|dir| dir.join(layout::REPO_FILE).is_file())
        .map(Path::to_path_buf)
}

pub fn declarations(root: &Path) -> (List, Issues, String) {
    let (list, issues) = List::load(root);
    let context = context(&list, root);
    (list, issues, context)
}

fn context(list: &List, root: &Path) -> String {
    match list.files.is_empty() {
        true => root.display().to_string(),
        false => list.files.join(", "),
    }
}

pub(crate) fn skeleton(root: &Path, issues: &mut Issues) -> Option<String> {
    use emit::containerfile::{
        BEGIN, END, RECORD_BEGIN, RECORD_END, SKELETON, TAIL_BEGIN, TAIL_END, VALIDATE_BEGIN,
        VALIDATE_END,
    };

    let text = match std::fs::read_to_string(root.join(SKELETON)) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => init::SKELETON.to_string(),
        Err(err) => {
            issues.push(Issue::new(
                format!("`{SKELETON}` cannot be read: {err}"),
                &Source::new(SKELETON, String::new()),
            ));
            return None;
        }
    };
    let src = Source::new(SKELETON, text.clone());
    let stale = stale_generated_steps(&text);
    if !stale.is_empty() {
        let ranges: Vec<String> = stale
            .iter()
            .map(|(first, last)| match first == last {
                true => format!("{first}"),
                false => format!("{first} to {last}"),
            })
            .collect();
        issues.push(
            Issue::new(
                format!("`{SKELETON}` still carries the generated record or validate steps"),
                &src,
            )
            .help(format!(
                "the old steps are at lines {}; delete `{SKELETON}` and run `buildc generate` \
                 to use this release's skeleton",
                ranges.join(" and ")
            )),
        );
        return None;
    }

    let expected = [
        BEGIN,
        END,
        RECORD_BEGIN,
        RECORD_END,
        TAIL_BEGIN,
        TAIL_END,
        VALIDATE_BEGIN,
        VALIDATE_END,
    ];
    let mut found = true;
    for marker in expected {
        if !text.lines().any(|line| line == marker) {
            issues.push(
                Issue::new(format!("`{SKELETON}` has no `{marker}` line"), &src)
                    .help("the generated regions go between their marker pairs"),
            );
            found = false;
        }
    }
    let at: Option<Vec<usize>> = expected
        .iter()
        .map(|marker| text.lines().position(|line| line == *marker))
        .collect();
    if let Some(at) = at {
        if !at.windows(2).all(|pair| pair[0] < pair[1]) {
            issues.push(
                Issue::new(
                    format!("`{SKELETON}` puts its marker pairs out of order"),
                    &src,
                )
                .help(
                    "order the regions: component layers, build record, tail fragments, validate",
                ),
            );
            found = false;
        }
    }
    found.then_some(text)
}

fn stale_generated_steps(text: &str) -> Vec<(usize, usize)> {
    use emit::containerfile::{
        BEGIN, END, RECORD_BEGIN, RECORD_END, TAIL_BEGIN, TAIL_END, VALIDATE_BEGIN, VALIDATE_END,
    };

    let begins = [BEGIN, RECORD_BEGIN, TAIL_BEGIN, VALIDATE_BEGIN];
    let ends = [END, RECORD_END, TAIL_END, VALIDATE_END];
    let mut inside = false;
    let mut stretches: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<usize> = None;
    for (index, line) in text.lines().enumerate() {
        if begins.contains(&line) || ends.contains(&line) {
            if let Some(first) = open.take() {
                stretches.push((first, index));
            }
            inside = begins.contains(&line);
        } else if inside {
            if let Some(first) = open.take() {
                stretches.push((first, index));
            }
        } else if open.is_none() {
            open = Some(index);
        }
    }
    if let Some(first) = open {
        stretches.push((first, text.lines().count()));
    }

    let keys = [
        "/generated/plan.json",
        "/ctx/buildc build-record",
        "bootc container lint",
        "/ctx/buildc validate-image",
    ];
    stretches
        .into_iter()
        .filter(|(first, last)| {
            text.lines()
                .skip(*first)
                .take(last - first)
                .any(|line| keys.iter().any(|key| line.contains(key)))
        })
        .filter_map(|(first, last)| {
            let mut from = first;
            let mut to = last.saturating_sub(1);
            while from <= to && text.lines().nth(from).is_some_and(|l| l.trim().is_empty()) {
                from += 1;
            }
            while to >= from && text.lines().nth(to).is_some_and(|l| l.trim().is_empty()) {
                to = to.saturating_sub(1);
            }
            (from <= to).then_some((from + 1, to + 1))
        })
        .collect()
}

pub(crate) struct Loaded {
    pub(crate) list: List,
    pub(crate) resolved: Vec<Resolved>,
    pub(crate) workflows: Vec<resolve::workflow::Declared>,
    pub(crate) facts: Vec<&'static str>,
    pub(crate) index: provider::Index,
    pub(crate) issues: Issues,
    pub(crate) context: String,
    pub(crate) ungoverned: Vec<String>,
}

pub(crate) fn load(root: &Path) -> Loaded {
    load_following(root, resolve::library::Follow::Nothing)
}

pub(crate) fn load_following(root: &Path, follow: resolve::library::Follow) -> Loaded {
    let (mut list, mut issues) = List::load_following(root, follow);
    let mut ungoverned: Vec<String> = Vec::new();
    let context = context(&list, root);

    let libraries = &list.resolver;
    let disk = parse::disk::Disk::scan_at(
        &crate::layout::components(root),
        &libraries.collector_names(),
    );
    let mut index = provider::Index::scan(root, &list.libraries, &disk, false);
    index.add_plugins(
        &libraries.plugin_manifests(list.schema_version, &list.repo_src),
        list.root_library.as_deref(),
    );
    let own: Vec<PathBuf> = libraries
        .plugins()
        .into_iter()
        .filter(|(library, _)| library.is_none() || *library == list.root_library)
        .map(|(_, dir)| dir)
        .collect();
    parse::plugin::reserved_names(&own, &mut issues);
    plugin::requirements(&list.plugins, &index, &mut issues);
    plugin::defined_images(&list, &mut issues);
    provenance::origins::check(root, &list.libraries, &mut issues);
    provenance::repo_lock::check(root, &mut issues);

    let network = list.network;
    let schema_version = list.schema_version;
    let repo_src = list.repo_src.clone();
    let mut resolved: Vec<Resolved> = Vec::new();
    for image in &mut list.images {
        let load = |entry: &Entry, image: &Image, issues: &mut Issues| {
            let mut component =
                Component::load(entry, image, root, &disk, schema_version, &repo_src, issues)?;
            component.access = network.access(&component);
            Some(component)
        };
        issues.extend(resolve::imports::expand(image, libraries, load));
        resolve::imports::inherit(image);
        for component in image.components() {
            if component.path != image.component {
                component.refuse_image_facts(image, &mut issues);
            }
        }

        if list.backend == model::image::Backend::Buildx && image.seals_uki() {
            issues.push(
                diag::Issue::new(
                    format!(
                        "`backend \"buildx\"` cannot build `{}`, which seals a UKI",
                        image.id
                    ),
                    &image.src,
                )
                .help(
                    "a sealed UKI carries the composefs digest, which `buildc build` reads \
                 from the local buildah store: declare `backend \"buildah\"`",
                ),
            );
        }

        let order = resolve::order::sort(image, &mut issues);
        resolve::order::apply(image, &order);
        // Skipping reads presence in build order and needs the entries already sorted.
        resolve::graph::skip(image);
        resolve::graph::check_graph(image, &index, &mut issues);
        image.check_bootc(&mut issues);
        image.check_layout(&mut issues);
        provenance::check_network(image, network.scripts, root, &mut issues);
        ungoverned.extend(provenance::ungoverned(image, network.scripts));
        let shipped = resolve::overlay::index(image);
        resolve::overlay::check(image, &shipped, &mut issues);
        let collected =
            resolve::collect::resolve_collects(image, &libraries.collectors, &mut issues);

        resolved.push(Resolved {
            shipped,
            collected,
            hashes: std::collections::BTreeMap::new(),
            scap: None,
            clones: Vec::new(),
        });
    }

    parse::component::check_unlisted(&list, root, &disk, &mut issues);

    ungoverned.sort();
    ungoverned.dedup();

    let basis = resolve::workflow::Basis::of(&list);
    let workflows = resolve::workflow::resolve(&list, &basis, &mut issues);
    let facts = resolve::workflow::facts(&basis, list.backend);
    let issues = list.or_unfetched(issues);

    Loaded {
        list,
        resolved,
        workflows,
        facts,
        index,
        issues,
        context,
        ungoverned,
    }
}

pub(crate) fn verify(
    root: &Path,
    files: &[(PathBuf, String)],
    copies: &[crate::emit::resolved::CopyFile],
    issues: &mut Issues,
) {
    const HELP: &str = "run `buildc generate` and commit what it writes";

    let mut absent: Vec<String> = Vec::new();
    for (path, generated) in files {
        let name = path.display().to_string();
        let Ok(found) = std::fs::read_to_string(root.join(path)) else {
            absent.push(name);
            continue;
        };
        if found == *generated {
            continue;
        }
        let (span, line) = difference(&found, generated);
        issues.push(
            Issue::new(
                format!("`{name}` is not what this repository generates"),
                &Source::new(&name, found),
            )
            .at(span, line)
            .help(HELP),
        );
    }
    for copied in copies {
        let name = copied.path.display().to_string();
        let at = root.join(&copied.path);
        let shown = match &copied.link {
            Some(target) => {
                let found = std::fs::read_link(&at).ok();
                if found.as_deref() == Some(target.as_path()) {
                    continue;
                }
                found.map_or_else(String::new, |path| path.display().to_string())
            }
            None => {
                let Ok(found) = std::fs::read(&at) else {
                    absent.push(name);
                    continue;
                };
                let mode = std::fs::metadata(&at)
                    .map(|meta| std::os::unix::fs::PermissionsExt::mode(&meta.permissions()))
                    .unwrap_or_default();
                if found == copied.bytes && mode & 0o7777 == copied.mode & 0o7777 {
                    continue;
                }
                String::from_utf8_lossy(&found).into_owned()
            }
        };
        issues.push(
            Issue::new(
                format!("`{name}` is not what this repository generates"),
                &Source::new(&name, shown),
            )
            .help(HELP),
        );
    }

    match absent.as_slice() {
        [] => {}
        [name] => issues
            .push(Issue::new(format!("`{name}` is not there"), &Source::new(name, "")).help(HELP)),
        many => issues.push(
            Issue::new(
                format!("{} generated files are not there", many.len()),
                &Source::new(layout::GENERATED, ""),
            )
            .help(format!("{HELP}; it writes all {} of them", many.len())),
        ),
    }

    let stale = tracked(&layout::generated(root))
        .into_iter()
        .filter_map(|path| path.strip_prefix(root).map(Path::to_path_buf).ok())
        .filter(|path| !files.iter().any(|(emitted, _)| emitted == path))
        .filter(|path| !copies.iter().any(|copied| copied.path == *path))
        .chain(resolve::workflow::orphans(root, files))
        .chain(crate::plugin::hook::orphans(root, files));
    for path in stale {
        let name = path.display().to_string();
        issues.push(
            Issue::new(
                format!("nothing generates `{name}`"),
                &Source::new(&name, ""),
            )
            .help("delete it, or declare what it belongs to"),
        );
    }
}

pub(crate) fn verify_snapshot(root: &Path, issues: &mut Issues) -> usize {
    const HELP: &str = "run `buildc generate` and commit what it writes";
    let generated = layout::generated(root);
    let files = tracked(&generated);
    let count = files.len();
    let manifest = root.join(emit::snapshot::path());
    let name = manifest.display().to_string();
    let Ok(text) = std::fs::read_to_string(&manifest) else {
        issues
            .push(Issue::new(format!("`{name}` is not there"), &Source::new(&name, "")).help(HELP));
        return count;
    };
    let expected = Json::parse(&text)
        .ok()
        .as_ref()
        .and_then(|json| common::json::text(json, "root"));
    let Some(expected) = expected else {
        issues.push(
            Issue::new(
                format!("`{name}` names no snapshot root"),
                &Source::new(&name, text),
            )
            .help(HELP),
        );
        return count;
    };
    let found = emit::snapshot::root_on_disk(root, &files);
    if found.as_deref() != Some(expected.as_str()) {
        issues.push(
            Issue::new(
                "the generated tree is not the snapshot the repository holds",
                &Source::new(&name, text),
            )
            .help(HELP),
        );
    }
    count
}

pub fn write_generated(
    root: &Path,
    files: &[(PathBuf, String)],
    copies: &[crate::emit::resolved::CopyFile],
) -> Result<(), String> {
    // The record of plugin files sits in the generated folder. The orphans are read from the record before that folder is removed.
    let unwritten = crate::plugin::hook::orphans(root, files);
    let dir = layout::generated(root);
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    for path in resolve::workflow::orphans(root, files)
        .into_iter()
        .chain(unwritten)
    {
        let path = root.join(path);
        std::fs::remove_file(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    }
    for (path, text) in files {
        let path = root.join(path);
        let dir = path.parent().unwrap_or(&path);
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        std::fs::write(&path, text).map_err(|err| format!("{}: {err}", path.display()))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .map_err(|err| format!("{}: {err}", path.display()))?;
    }
    use std::os::unix::fs::PermissionsExt;
    for copied in copies {
        let path = root.join(&copied.path);
        let dir = path.parent().unwrap_or(&path);
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        if let Some(target) = &copied.link {
            let _ = std::fs::remove_file(&path);
            std::os::unix::fs::symlink(target, &path)
                .map_err(|err| format!("{}: {err}", path.display()))?;
            continue;
        }
        std::fs::write(&path, &copied.bytes).map_err(|err| format!("{}: {err}", path.display()))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(copied.mode & 0o7777))
            .map_err(|err| format!("{}: {err}", path.display()))?;
    }
    let scripts = layout::generated(root).join(layout::SCRIPTS);
    for script in emit::SCRIPTS {
        let path = scripts.join(script.name);
        if !path.is_file() {
            continue;
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("{}: {err}", path.display()))?;
    }
    Ok(())
}

fn difference(found: &str, generated: &str) -> (diag::Span, String) {
    let mut offset = 0;
    let mut theirs = found.lines();
    let mut ours = generated.lines();
    loop {
        match (theirs.next(), ours.next()) {
            (Some(a), Some(b)) if a == b => offset += a.len() + 1,
            (a, b) => {
                let span = diag::Span {
                    offset,
                    len: a.map_or(0, str::len),
                };
                let label = match b {
                    Some(line) => format!("generated: {line}"),
                    None => "generated: nothing, the file ends above".to_string(),
                };
                return (span, label);
            }
        }
    }
}

pub(crate) fn said(items: &[String]) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

pub(crate) fn tracked(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        if path.is_dir() {
            out.extend(tracked(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_refuses_an_edited_and_an_extra_file() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("buildc-snapshot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = PathBuf::from("generated/one/Containerfile");
        let mut files = vec![(file.clone(), String::from("FROM scratch\n"))];
        let manifest = emit::snapshot::file(&files, &[], &[]);
        files.push(manifest);
        for (path, body) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }

        let mut issues = Issues::default();
        assert_eq!(verify_snapshot(&root, &mut issues), 2);
        assert!(issues.findings().is_empty(), "{}", issues.plain());

        std::fs::write(root.join(&file), "FROM other\n").unwrap();
        let mut issues = Issues::default();
        verify_snapshot(&root, &mut issues);
        assert!(
            issues.plain().contains("not the snapshot"),
            "{}",
            issues.plain()
        );

        std::fs::write(root.join(&file), "FROM scratch\n").unwrap();
        std::fs::write(root.join("generated/one/extra"), "x\n").unwrap();
        let mut issues = Issues::default();
        verify_snapshot(&root, &mut issues);
        assert!(
            issues.plain().contains("not the snapshot"),
            "{}",
            issues.plain()
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_generated_copy_whose_mode_moved_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("buildc-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let at = root.join("generated/one/component.sh");
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, "true\n").unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o644)).unwrap();
        let copy = crate::emit::resolved::CopyFile {
            path: PathBuf::from("generated/one/component.sh"),
            bytes: b"true\n".to_vec(),
            mode: 0o755,
            link: None,
        };
        let mut issues = Issues::default();
        verify(&root, &[], std::slice::from_ref(&copy), &mut issues);
        assert!(
            issues
                .plain()
                .contains("not what this repository generates"),
            "{}",
            issues.plain()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_skeleton_that_still_carries_the_old_steps_is_refused() {
        let root = std::env::temp_dir().join(format!("buildc-skeleton-{}", std::process::id()));
        let path = root.join(emit::containerfile::SKELETON);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, init::SKELETON).unwrap();

        let mut issues = Issues::default();
        assert!(skeleton(&root, &mut issues).is_some());
        assert!(issues.findings().is_empty());

        let stale = "\
ARG BASE
FROM scratch AS ctx

# ---- BEGIN GENERATED (component layers) ----
# ---- END GENERATED ----

COPY --from=ctx /generated/plan.json /usr/share/buildc/manifest.json

ARG BASE
RUN /ctx/buildc build-record

RUN --network=none bootc container lint

# ---- BEGIN GENERATED (tail fragments) ----
# ---- END GENERATED (tail fragments) ----

ARG FAMILY
ARG CONTRACTS
RUN /ctx/buildc validate-image
";
        std::fs::write(&path, stale).unwrap();
        let mut issues = Issues::default();
        assert!(skeleton(&root, &mut issues).is_none());
        let plain = issues.plain();
        assert!(
            plain.contains("still carries the generated"),
            "no refusal in {plain}"
        );
        assert!(plain.contains("at lines 7 to 12"), "{plain}");
        assert!(plain.contains("and 17 to 19"), "{plain}");

        let unordered = "\
# ---- BEGIN GENERATED (validate) ----
# ---- END GENERATED (validate) ----

# ---- BEGIN GENERATED (component layers) ----
# ---- END GENERATED ----

# ---- BEGIN GENERATED (build record) ----
# ---- END GENERATED (build record) ----

# ---- BEGIN GENERATED (tail fragments) ----
# ---- END GENERATED (tail fragments) ----
";
        std::fs::write(&path, unordered).unwrap();
        let mut issues = Issues::default();
        assert!(skeleton(&root, &mut issues).is_none());
        assert!(
            issues.plain().contains("out of order"),
            "{}",
            issues.plain()
        );

        std::fs::remove_dir_all(root).unwrap();
    }
}
