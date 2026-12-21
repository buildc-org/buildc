use crate::error::Error;
use crate::model::options::Opt;
use crate::parse::plugin::INSTALL_ANSWERS;
use common::json::{self, Json};
use std::path::Path;
use std::process::{Command, Stdio};

pub(super) struct Resolved {
    pub target_image: String,
    pub argument: String,
    pub pulled: bool,
    pub answers: Vec<(String, String)>,
    pub published: Option<String>,
    /// A disk build tells the user the reason that a target has no published reference.
    pub unpublished: Option<String>,
    pub unbuilt: bool,
    /// `None` if the target is an image reference whose image records no capability set.
    pub capabilities: Option<Vec<String>>,
}

enum Record {
    Unbuilt,
    /// The store holds the image. The record is `None` if the image carries no build record that parses.
    Held(Option<Json>),
}

pub(super) fn is_reference(value: &str) -> bool {
    value.contains('/')
}

pub(super) fn resolve(
    root: &Path,
    given: &str,
    reference: bool,
    takes_answers: bool,
) -> Result<Resolved, Error> {
    if reference && is_reference(given) {
        let pinned = pulled(given)?;
        eprintln!("buildc: pinned `{given}` to `{pinned}`");
        let record = match record_of(&pinned)? {
            Record::Held(record) => record,
            Record::Unbuilt => None,
        };
        return Ok(Resolved {
            target_image: pinned,
            argument: name_of(given).to_string(),
            pulled: true,
            answers: record.as_ref().map_or_else(Vec::new, answers),
            published: resolve_published(given, record.as_ref()),
            capabilities: record.as_ref().and_then(recorded_capabilities),
            unpublished: Some(format!(
                "a system installed from `{given}` fetches no updates because the reference names a digest"
            )),
            unbuilt: false,
        });
    }
    let plan = crate::planned::Planned::checked(root)?.ok_or_else(|| {
        Error::Operation("generated/plan.json is not there; run `buildc generate`".to_string())
    })?;
    let target = plan.target(Some(given))?;
    let target_image = crate::publish::built_image(&target)?;
    let (record, unbuilt) = match record_of(&target_image)? {
        Record::Held(record) => (record, false),
        Record::Unbuilt => (None, true),
    };
    let note = stale(
        given,
        record.as_ref(),
        crate::emit::snapshot::recorded(root).as_deref(),
    );
    if let (true, Some(note)) = (takes_answers, note) {
        eprintln!("buildc: {note}");
    }
    let reference = target.reference();
    // A component tail runs after the record layer and can rewrite the record. The record must therefore name the plan's own reference.
    let published = record
        .as_ref()
        .and_then(published)
        .filter(|recorded| reference.as_deref() == Some(repository(recorded)));
    let unpublished = match (&reference, unbuilt) {
        (_, true) => None,
        (None, false) => Some(format!(
            "a system installed from the disk of `{given}` fetches no updates because `{given}` publishes nowhere; declare `registry` in buildc.kdl"
        )),
        (Some(_), false) => Some(format!(
            "a system installed from the image of `{given}` fetches no updates because the image records no published reference; run `buildc build {given}` to record one"
        )),
    };
    Ok(Resolved {
        answers: record.as_ref().map_or_else(Vec::new, answers),
        published,
        unpublished,
        target_image,
        argument: given.to_string(),
        pulled: false,
        unbuilt,
        capabilities: Some(target.capabilities()),
    })
}

fn recorded_capabilities(record: &Json) -> Option<Vec<String>> {
    json::field(record, "capabilities").map(|_| json::strings(record, "capabilities"))
}

fn repository(reference: &str) -> &str {
    let base = reference.split('@').next().unwrap_or(reference);
    // A colon after the last slash starts a tag. A colon before it belongs to a registry port.
    match (base.rfind(':'), base.rfind('/')) {
        (Some(colon), Some(slash)) if colon > slash => &base[..colon],
        _ => base,
    }
}

fn name_of(reference: &str) -> &str {
    let repository = repository(reference);
    repository.rsplit('/').next().unwrap_or(repository)
}

fn pulled(reference: &str) -> Result<String, Error> {
    // Podman resolves a name without a registry through the search registries of the host and could pull from an unexpected registry.
    if !crate::publish::has_domain(reference) {
        return Err(Error::Invocation(format!(
            "`{reference}` names no registry; write the registry first, as in `quay.io/fedora/fedora-bootc:44`"
        )));
    }
    let status = Command::new("podman")
        .args(["pull", "-q", reference])
        .stdout(Stdio::null())
        .status()
        .map_err(|err| Error::Operation(format!("cannot run `podman pull`: {err}")))?;
    if !status.success() {
        return Err(Error::Operation(format!(
            "`podman pull {reference}` failed"
        )));
    }
    let out = Command::new("podman")
        .args(["image", "inspect", "--format", "{{.Digest}}", reference])
        .output()
        .map_err(|err| Error::Operation(format!("cannot run `podman image inspect`: {err}")))?;
    let digest = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.success() && digest.starts_with("sha256:") {
        true => Ok(format!("{}@{digest}", repository(reference))),
        false => Err(Error::Operation(format!(
            "`podman image inspect {reference}` names no digest"
        ))),
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static UNBUILT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static RECORD: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn record_of(_image: &str) -> Result<Record, Error> {
    Ok(match UNBUILT.get() {
        true => Record::Unbuilt,
        false => Record::Held(RECORD.get().and_then(|text| Json::parse(text).ok())),
    })
}

#[cfg(not(test))]
fn record_of(image: &str) -> Result<Record, Error> {
    // The publisher of a referenced image is not trusted. A created container never starts and runs no code of the image.
    // `podman create` refuses an image that declares no command. The `true` argument satisfies `podman create` and never runs.
    let created = Command::new("podman")
        .args(["create", "-q", "--pull=never", image, "true"])
        .stderr(Stdio::null())
        .output()
        .map_err(|err| Error::Operation(format!("cannot run `podman create`: {err}")))?;
    let id = String::from_utf8_lossy(&created.stdout).trim().to_string();
    if !created.status.success() || id.is_empty() {
        return Ok(Record::Unbuilt);
    }
    let held = crate::plugin::container::private_dir("buildc-record");
    let text = held.as_ref().ok().and_then(|held| {
        let file = held.0.join("build.json");
        let copied = Command::new("podman")
            .arg("cp")
            .arg(format!("{id}:{}", crate::provenance::build::RECORD))
            .arg(&file)
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        copied
            .then(|| std::fs::read_to_string(&file).ok())
            .flatten()
    });
    let removed = Command::new("podman")
        .args(["rm", "-f", &id])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !removed {
        eprintln!("buildc: `podman rm -f {id}` failed; remove the container by hand");
    }
    held.map_err(Error::Operation)?;
    Ok(Record::Held(text.and_then(|text| Json::parse(&text).ok())))
}

/// The publisher of the image writes the build record. An answer counts only if the schema itself accepts the value.
fn accepted_answer(name: &str, value: &str) -> bool {
    let accepted: &[&str] = match name {
        "filesystem" => crate::parse::image::FILESYSTEMS,
        "bootloader" => crate::parse::image::BOOTLOADERS,
        "composefs" => &["true", "false"],
        _ => &[],
    };
    accepted.contains(&value)
}

fn answers(record: &Json) -> Vec<(String, String)> {
    let Some(install) = json::field(record, "install") else {
        return Vec::new();
    };
    INSTALL_ANSWERS
        .iter()
        .filter_map(|name| {
            let value = match json::field(install, name)? {
                Json::String(text) => text.clone(),
                Json::Bool(flag) => flag.to_string(),
                _ => return None,
            };
            accepted_answer(name, &value).then(|| ((*name).to_string(), value))
        })
        .collect()
}

/// The publisher of the image writes the build record. A published reference must name its registry and hold no digest, space or shell character.
fn published(record: &Json) -> Option<String> {
    json::text(record, "published").filter(|reference| {
        reference.len() <= 255
            && crate::publish::has_domain(reference)
            && reference
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-/:".contains(c))
    })
}

/// The root store gets a tag of the published reference. A third-party record may only move that tag within the repository that the user named. A digest cannot be a tag.
fn resolve_published(given: &str, record: Option<&Json>) -> Option<String> {
    record
        .and_then(published)
        .filter(|recorded| repository(recorded) == repository(given))
        .or_else(|| (!given.contains('@')).then(|| given.to_string()))
}

pub(super) fn take_answers(
    from_install: &[&Opt],
    answers: Vec<(String, String)>,
    options: &mut Vec<(String, String)>,
    values: &mut Vec<(String, String)>,
) {
    for (name, value) in answers {
        let declared = from_install.iter().find(|option| option.name == name);
        if declared
            .is_some_and(|option| !option.choices.is_empty() && !option.choices.contains(&value))
            || values.iter().any(|(held, _)| *held == name)
        {
            continue;
        }
        if declared.is_some() {
            options.push((name.clone(), value.clone()));
        }
        values.push((name, value));
    }
}

fn stale(target: &str, record: Option<&Json>, current: Option<&str>) -> Option<String> {
    let record = record?;
    let rebuild = format!("run `buildc build {target}`");
    // A record without the `install` key predates install answers. A null `install` belongs to a build without install answers and needs no rebuild.
    if json::declared(record, "install").is_none() {
        return Some(format!(
            "the image of `{target}` records no install answers; {rebuild} to record them"
        ));
    }
    let built = json::text(record, "generated")?;
    match current.is_some_and(|current| current != built) {
        true => Some(format!(
            "the image of `{target}` was built from other generated files than the repository holds and keeps its own install answers; {rebuild} to bring it up to date"
        )),
        false => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        accepted_answer, answers, is_reference, name_of, published, pulled, recorded_capabilities,
        repository, stale, take_answers,
    };
    use crate::model::options::{Opt, OptType, Value};
    use common::json::Json;

    fn record(text: &str) -> Json {
        Json::parse(text).expect("the fixture is JSON")
    }

    #[test]
    fn a_reference_names_its_repository_and_its_last_path_part() {
        assert!(is_reference("quay.io/fedora/fedora-bootc:44"));
        assert!(!is_reference("fedora"));
        assert_eq!(
            repository("quay.io/fedora/fedora-bootc:44"),
            "quay.io/fedora/fedora-bootc"
        );
        assert_eq!(repository("localhost:5000/me/web"), "localhost:5000/me/web");
        assert_eq!(repository("ghcr.io/me/web@sha256:abc"), "ghcr.io/me/web");
        assert_eq!(repository("ghcr.io/me/web:1@sha256:abc"), "ghcr.io/me/web");
        assert_eq!(name_of("quay.io/fedora/fedora-bootc:44"), "fedora-bootc");
        assert_eq!(name_of("localhost:5000/web"), "web");
    }

    #[test]
    fn the_record_gives_each_install_answer_that_the_schema_accepts() {
        let given = record(
            r#"{"install": {"filesystem": "xfs", "bootloader": "grub2 --evil", "composefs": true}}"#,
        );
        assert_eq!(
            answers(&given),
            vec![
                ("filesystem".to_string(), "xfs".to_string()),
                ("composefs".to_string(), "true".to_string()),
            ]
        );
        assert!(answers(&record(r#"{"install": null}"#)).is_empty());
        assert!(answers(&record("{}")).is_empty());
    }

    #[test]
    fn a_build_image_from_other_generated_files_or_without_answers_is_noted() {
        let current = record(r#"{"install": {"filesystem": "xfs"}, "generated": "aaa"}"#);
        assert_eq!(stale("fedora", Some(&current), Some("aaa")), None);
        let older = stale("fedora", Some(&current), Some("bbb")).expect("a note");
        assert!(older.contains("other generated files"), "{older}");
        let unrecorded = stale(
            "fedora",
            Some(&record(r#"{"generated": "aaa"}"#)),
            Some("aaa"),
        )
        .expect("a note");
        assert!(
            unrecorded.contains("records no install answers"),
            "{unrecorded}"
        );
        assert_eq!(
            stale("fedora", Some(&record(r#"{"install": null}"#)), Some("aaa")),
            None
        );
        assert_eq!(stale("fedora", None, Some("aaa")), None);
    }

    fn install(name: &str, choices: &[&str]) -> Opt {
        Opt {
            name: name.into(),
            ty: OptType::String,
            description: String::new(),
            default: vec![Value::Null],
            choices: choices.iter().map(ToString::to_string).collect(),
            span: crate::diag::Span::default(),
            renovate: None,
            needs: None,
            group: None,
        }
    }

    #[test]
    fn a_flag_wins_over_a_recorded_answer_and_an_answer_outside_the_choices_is_missing() {
        let filesystem = install("filesystem", &[]);
        let composefs = install("composefs", &["true", "false"]);
        let bootloader = install("bootloader", &[]);
        let mut options = vec![("filesystem".to_string(), "ext4".to_string())];
        let mut values = options.clone();
        let recorded = vec![
            ("filesystem".to_string(), "xfs".to_string()),
            ("bootloader".to_string(), "grub2".to_string()),
            ("composefs".to_string(), "yes".to_string()),
        ];
        take_answers(
            &[&filesystem, &composefs, &bootloader],
            recorded,
            &mut options,
            &mut values,
        );
        assert_eq!(
            options,
            [
                ("filesystem".to_string(), "ext4".to_string()),
                ("bootloader".to_string(), "grub2".to_string())
            ]
        );
        let first = |name: &str| {
            values
                .iter()
                .find(|(held, _)| held == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(first("filesystem"), Some("ext4"));
        assert_eq!(
            values
                .iter()
                .filter(|(held, _)| held == "filesystem")
                .count(),
            1
        );
        assert_eq!(first("bootloader"), Some("grub2"));
        assert_eq!(first("composefs"), None);
    }

    #[test]
    fn a_recorded_answer_counts_only_where_the_schema_accepts_its_value() {
        assert!(accepted_answer("filesystem", "btrfs") && accepted_answer("bootloader", "systemd"));
        assert!(accepted_answer("composefs", "false"));
        assert!(!accepted_answer("filesystem", "--disable-selinux"));
        assert!(!accepted_answer("bootloader", "grub2-efi"));
        assert!(!accepted_answer("composefs", "yes"));
        assert!(!accepted_answer("size", "4G"));
    }

    #[test]
    fn a_reference_without_a_registry_is_refused_before_any_pull() {
        let refused = pulled("fedora/fedora-bootc:44")
            .err()
            .map(|err| err.message().to_string());
        let refused = refused.expect("a short name is refused");
        assert!(refused.contains("names no registry"), "{refused}");
    }

    #[test]
    fn a_recorded_published_reference_names_its_registry_and_holds_no_shell_character() {
        let of =
            |reference: &str| published(&record(&format!(r#"{{"published": "{reference}"}}"#)));
        assert_eq!(
            of("ghcr.io/me/web:latest").as_deref(),
            Some("ghcr.io/me/web:latest")
        );
        assert_eq!(of("me/web:latest"), None);
        assert_eq!(of("ghcr.io/me/web;reboot"), None);
        assert_eq!(of("ghcr.io/me/web@sha256:abc"), None);
        assert_eq!(published(&record("{}")), None);
    }

    #[test]
    fn a_referenced_record_moves_the_published_tag_only_within_the_named_repository() {
        let foreign = super::resolve_published(
            "quay.io/fedora/fedora-bootc:44",
            Some(&record(
                r#"{"published": "docker.io/library/nginx:latest"}"#,
            )),
        );
        let same = super::resolve_published(
            "ghcr.io/me/web:20261220",
            Some(&record(r#"{"published": "ghcr.io/me/web:latest"}"#)),
        );
        let none = super::resolve_published("ghcr.io/me/web:1", None);
        let digest = super::resolve_published("ghcr.io/me/web@sha256:abc", None);
        assert_eq!(foreign.as_deref(), Some("quay.io/fedora/fedora-bootc:44"));
        assert_eq!(same.as_deref(), Some("ghcr.io/me/web:latest"));
        assert_eq!(none.as_deref(), Some("ghcr.io/me/web:1"));
        assert_eq!(digest, None);
    }

    #[test]
    fn a_record_gives_its_capabilities_and_a_record_without_them_is_not_checked() {
        assert_eq!(
            recorded_capabilities(&record(r#"{"capabilities": ["deb", "debian"]}"#)),
            Some(vec!["deb".to_string(), "debian".to_string()])
        );
        assert_eq!(recorded_capabilities(&record(r#"{"image": "web"}"#)), None);
    }
}
