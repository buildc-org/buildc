use crate::build::Stopped;
use crate::model::image::Backend;
use crate::planned::{Planned, Target};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Options {
    pub target: Option<String>,
    pub tags: Vec<String>,
    pub stage: bool,
}

const STAGED: &str = "unverified";

pub fn push(root: &Path, opts: &Options) -> Result<Stopped, String> {
    let Some(plan) = Planned::checked(root)? else {
        return Ok(Stopped::Repository);
    };
    let target = plan.target(opts.target.as_deref())?;
    let (reference, tags) = destination(&target, &opts.tags)?;
    let source = local(target.backend()?, &tags[0]);
    if opts.stage {
        let record = staged(root, &target.name);
        if let Some(dir) = record.parent() {
            std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        }
        copy(
            &source,
            &format!("docker://{reference}:{STAGED}"),
            Some(&record),
        )?;
        eprintln!("buildc: staged {reference}@{}", read_digest(&record)?);
        return Ok(Stopped::Built);
    }
    for tag in &tags {
        copy(
            &source,
            &format!("docker://{reference}:{}", tag_of(tag)),
            None,
        )?;
    }
    Ok(Stopped::Built)
}

pub fn promote(root: &Path, opts: &Options) -> Result<Stopped, String> {
    let Some(plan) = Planned::checked(root)? else {
        return Ok(Stopped::Repository);
    };
    let target = plan.target(opts.target.as_deref())?;
    let (reference, tags) = destination(&target, &opts.tags)?;
    let record = staged(root, &target.name);
    if !record.is_file() {
        return Err(format!(
            "`{}` has no staged digest at {}; run `buildc push {} --stage` first",
            target.name,
            record.display(),
            target.name
        ));
    }
    let digest = read_digest(&record)?;
    for tag in &tags {
        copy(
            &format!("docker://{reference}@{digest}"),
            &format!("docker://{reference}:{}", tag_of(tag)),
            None,
        )?;
    }
    Ok(Stopped::Built)
}

fn destination(target: &Target<'_>, given: &[String]) -> Result<(String, Vec<String>), String> {
    let reference = target.reference().ok_or_else(|| {
        format!(
            "`{}` publishes nowhere: buildc.kdl names no `registry` and `IMAGE_REGISTRY` is not set",
            target.name
        )
    })?;
    Ok((reference, crate::build::tags(given, &target.published())))
}

fn staged(root: &Path, target: &str) -> PathBuf {
    crate::layout::out(root)
        .join("staged")
        .join(format!("{target}.digest"))
}

fn read_digest(record: &Path) -> Result<String, String> {
    let text =
        std::fs::read_to_string(record).map_err(|err| format!("{}: {err}", record.display()))?;
    let digest = text.trim();
    match digest.starts_with("sha256:") {
        true => Ok(digest.to_string()),
        false => Err(format!("{} holds no sha256 digest", record.display())),
    }
}

pub(crate) fn built_image(target: &Target<'_>) -> Result<String, String> {
    let tag = crate::build::tags(&[], &target.published()).remove(0);
    match target.backend()? {
        Backend::Buildah => Ok(stored(&tag)),
        Backend::Buildx => Err(format!(
            "`{}` builds with buildx into the docker store but a plugin reads the podman store",
            target.name
        )),
    }
}

/// Buildah stores an image name without a registry domain under `localhost/`.
fn stored(tag: &str) -> String {
    match has_domain(tag) {
        true => tag.to_string(),
        false => format!("localhost/{tag}"),
    }
}

fn local(backend: Backend, tag: &str) -> String {
    match backend {
        Backend::Buildah => format!("containers-storage:{}", stored(tag)),
        Backend::Buildx => format!("docker-daemon:{tag}"),
    }
}

/// Container tools read the first path segment as a registry domain only if it holds a dot or a port or is `localhost`.
pub(crate) fn has_domain(name: &str) -> bool {
    name.split_once('/').is_some_and(|(first, _)| {
        first.contains('.') || first.contains(':') || first == "localhost"
    })
}

fn tag_of(name: &str) -> &str {
    let last = name.rsplit('/').next().unwrap_or(name);
    last.rsplit_once(':').map_or("latest", |(_, tag)| tag)
}

fn copy(from: &str, to: &str, digest: Option<&Path>) -> Result<(), String> {
    let mut args = vec![
        "copy".to_string(),
        "--retry-times".to_string(),
        "3".to_string(),
    ];
    if let Some(file) = digest {
        args.extend(["--digestfile".to_string(), file.display().to_string()]);
    }
    args.extend([from.to_string(), to.to_string()]);
    eprintln!("buildc: skopeo copy {from} {to}");
    let status = Command::new("skopeo").args(&args).status().map_err(|err| {
        format!("skopeo: {err}; buildc copies images to the registry with skopeo")
    })?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("skopeo could not copy {from} to {to}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{built_image, has_domain, local, promote, push, tag_of, Options};
    use crate::model::image::Backend;

    #[test]
    fn a_short_build_tag_reads_the_local_store_under_localhost() {
        assert_eq!(
            local(Backend::Buildah, "box:latest"),
            "containers-storage:localhost/box:latest"
        );
        assert_eq!(
            local(Backend::Buildah, "ghcr.io/o/box:20261207"),
            "containers-storage:ghcr.io/o/box:20261207"
        );
        assert_eq!(
            local(Backend::Buildx, "box:latest"),
            "docker-daemon:box:latest"
        );
    }

    #[test]
    fn a_registry_port_is_not_read_as_a_tag() {
        assert!(has_domain("localhost:5000/box:1"));
        assert!(!has_domain("owner/box"));
        assert_eq!(tag_of("localhost:5000/box"), "latest");
        assert_eq!(tag_of("localhost:5000/box:1"), "1");
        assert_eq!(tag_of("box:pr-12"), "pr-12");
    }

    fn skopeo(dir: &std::path::Path, log: &std::path::Path, exit: u8) {
        crate::plugin::stand_in(
            dir,
            "skopeo",
            &format!(
                "echo \"$@\" >> '{}'\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --digestfile ]; then printf 'sha256:%064d' 0 > \"$2\"; fi\n  shift\ndone\nexit {exit}",
                log.display()
            ),
        );
    }

    #[test]
    fn push_stages_a_digest_that_promote_copies_to_the_public_tags() {
        let root = crate::build::generated_fixture("publish");
        let tools = root.with_extension("tools");
        let log = tools.join("skopeo.log");
        skopeo(&tools.join("bin"), &log, 0);
        skopeo(&tools.join("failing"), &log, 1);
        let system = std::env::var("PATH").unwrap_or_default();
        let first = |dir: &str| format!("{}:{system}", tools.join(dir).display());
        std::env::set_var("PATH", first("bin"));
        let opts = |stage| Options {
            target: Some("workstation".into()),
            tags: Vec::new(),
            stage,
        };
        let unstaged = promote(&root, &opts(false)).err().unwrap_or_default();
        push(&root, &opts(true)).unwrap();
        let record = root.join("out/staged/workstation.digest");
        let staged = std::fs::read_to_string(&record).unwrap();
        promote(&root, &opts(false)).unwrap();
        push(&root, &opts(false)).unwrap();
        std::env::set_var("PATH", first("failing"));
        let refused = push(&root, &opts(false)).err().unwrap_or_default();
        let dispatched = crate::dispatch::dispatch(
            crate::command::Verb::Push,
            "workstation",
            &[],
            crate::dispatch::Flags::default(),
            &common::prompt::Prompt::silent(),
            &crate::command::Context::Repo(root.clone()),
        );
        let promoted = crate::dispatch::dispatch(
            crate::command::Verb::Promote,
            "workstation",
            &[],
            crate::dispatch::Flags::default(),
            &common::prompt::Prompt::silent(),
            &crate::command::Context::Repo(root.clone()),
        );
        let calls = std::fs::read_to_string(&log).unwrap();
        let plan = crate::planned::Planned::checked(&root).unwrap().unwrap();
        let built = built_image(&plan.target(Some("workstation")).unwrap());
        std::env::set_var("IMAGE_NAME", "ghcr.io/example/desk");
        let named = built_image(&plan.target(Some("workstation")).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&tools).unwrap();
        let digest = format!("sha256:{}", "0".repeat(64));
        assert!(unstaged.contains("has no staged digest"), "{unstaged}");
        assert_eq!(staged, digest);
        let calls: Vec<&str> = calls.lines().collect();
        assert_eq!(
            calls[0],
            format!(
                "copy --retry-times 3 --digestfile {} containers-storage:localhost/workstation:latest docker://ghcr.io/example/workstation:unverified",
                record.display()
            )
        );
        assert_eq!(
            calls[1],
            format!("copy --retry-times 3 docker://ghcr.io/example/workstation@{digest} docker://ghcr.io/example/workstation:latest")
        );
        assert_eq!(
            calls[2],
            "copy --retry-times 3 containers-storage:localhost/workstation:latest docker://ghcr.io/example/workstation:latest"
        );
        assert!(refused.contains("skopeo could not copy"), "{refused}");
        assert_eq!(built.as_deref(), Ok("localhost/workstation:latest"));
        assert_eq!(named.as_deref(), Ok("ghcr.io/example/desk:latest"));
        assert!(dispatched.is_err());
        assert!(promoted.is_err());
    }
}
