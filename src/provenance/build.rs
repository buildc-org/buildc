use common::json::Json;
use std::path::Path;
use std::process::Command;

pub const RECORD: &str = "/usr/share/buildc/build.json";

pub const MANIFEST: &str = "/usr/share/buildc/manifest.json";

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    stdout(Command::new(program).args(args))
}

fn stdout(command: &mut Command) -> Option<String> {
    let out = command.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn base(reference: &str) -> Option<String> {
    if reference.contains('@') {
        return Some(reference.to_string());
    }
    let digest = output(
        "skopeo",
        &[
            "inspect",
            "--format",
            "{{.Digest}}",
            &format!("docker://{reference}"),
        ],
    )?;
    resolved_base(reference, &digest)
}

fn resolved_base(reference: &str, digest: &str) -> Option<String> {
    digest
        .starts_with("sha256:")
        .then(|| format!("{reference}@{digest}"))
}

pub struct Cloned {
    pub component: String,
    pub resolved: Result<String, String>,
}

pub fn clones(components: &[&crate::model::component::Component]) -> Vec<Cloned> {
    let mut out = Vec::new();
    for (component, asset) in crate::emit::plan::pinned(components) {
        let Some(url) = asset.pin.url.as_deref().filter(|_| asset.pin.cloned()) else {
            continue;
        };
        let named = format!("`{}` asset `{}`", component.path, asset.name);
        let resolved = match asset.pin.version.as_deref() {
            None => Err(format!("{named} names no `version` to resolve")),
            Some(version) => match clone_commit(url, version) {
                Some(commit) => Ok(format!(
                    "{}|{}|{version}|{commit}",
                    component.path, asset.name
                )),
                None => Err(format!(
                    "{named} did not resolve {version} to a commit at {url}"
                )),
            },
        };
        out.push(Cloned {
            component: component.path.clone(),
            resolved,
        });
    }
    out
}

pub fn clone_commit(url: &str, version: &str) -> Option<String> {
    if version.len() == 40 && version.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(version.to_lowercase());
    }
    // A manifest supplies this URL, so it never reaches git as an option or through a transport that runs a command.
    let listed = stdout(
        Command::new("git")
            .args([
                "-c",
                "protocol.ext.allow=never",
                "ls-remote",
                "--",
                url,
                version,
            ])
            .env_remove("GIT_ALLOW_PROTOCOL"),
    )?;
    listed_commit(&listed)
}

fn listed_commit(listed: &str) -> Option<String> {
    let sha = listed.split_whitespace().next()?;
    (sha.len() == 40).then(|| sha.to_lowercase())
}

pub fn source_commit(root: &Path) -> Option<String> {
    output(
        "git",
        &["-C", &root.display().to_string(), "rev-parse", "HEAD"],
    )
}

pub fn source_clean(root: &Path) -> Option<bool> {
    let out = Command::new("git")
        .args(["-C", &root.display().to_string(), "status", "--porcelain"])
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout.is_empty())
}

fn pairs(raw: &str) -> Vec<Vec<&str>> {
    raw.split_whitespace()
        .map(|field| field.split('|').collect())
        .collect()
}

pub fn build() -> Json {
    record(&env)
}

pub const SCHEMA_VERSION: u32 = 1;

fn versions(raw: &str) -> Vec<Json> {
    raw.split_whitespace()
        .filter_map(|field| {
            let fields: Vec<&str> = field.split('|').collect();
            let [provider, name, package, version] = fields[..] else {
                return None;
            };
            Some(Json::object([
                ("provider", Json::string(provider)),
                ("name", Json::string(name)),
                ("package", Json::string(package)),
                ("version", Json::string(version)),
            ]))
        })
        .collect()
}

fn record(env: &dyn Fn(&str) -> Option<String>) -> Json {
    let declared = env("BASE_DECLARED");
    let resolved = env("BASE");
    let signed = env("BASE_SIGNED").as_deref() == Some("true");
    let attestation = match env("BASE_ATTESTATION_SHA256") {
        Some(sha256) => Json::object([
            (
                "predicate",
                Json::optional(env("BASE_ATTESTATION_PREDICATE")),
            ),
            ("subject", Json::optional(env("BASE_ATTESTATION_SUBJECT"))),
            ("sha256", Json::string(sha256)),
            (
                "payload_sha256",
                Json::optional(env("BASE_ATTESTATION_PAYLOAD_SHA256")),
            ),
        ]),
        None => Json::Null,
    };
    let sbom = env("BASE_SBOM_PACKAGES")
        .and_then(|packages| packages.parse::<u32>().ok())
        .map(|packages| Json::object([("packages", Json::number(packages))]))
        .unwrap_or(Json::Null);
    let mut base = vec![
        ("declared", Json::optional(declared)),
        ("resolved", Json::optional(resolved)),
        ("signed", Json::Bool(signed)),
        ("attestation", attestation),
        ("sbom", sbom),
    ];
    let measured = env("VERSIONS")
        .or_else(|| env("VERSIONS_FILE").and_then(|path| std::fs::read_to_string(path).ok()))
        .map(|raw| versions(&raw))
        .unwrap_or_default();
    // An unversioned image writes no `versions` key. A consumer sees the key only when the build measured one.
    if !measured.is_empty() {
        base.push(("versions", Json::array(measured)));
    }
    let signature = env("BASE_VERIFIED_SIGNATURE").as_deref() == Some("true");
    let attestation_checked = env("BASE_VERIFIED_ATTESTATION").as_deref() == Some("true");
    Json::object([
        ("schema_version", Json::number(SCHEMA_VERSION)),
        ("target", Json::optional(env("TARGET"))),
        ("image", Json::optional(env("IMAGE_ID"))),
        ("version", Json::optional(env("IMAGE_VERSION"))),
        ("buildc", Json::string(env!("CARGO_PKG_VERSION"))),
        ("backend", Json::optional(env("BUILD_BACKEND"))),
        ("source_commit", Json::optional(env("SOURCE_COMMIT"))),
        (
            "source_clean",
            match env("SOURCE_CLEAN").as_deref() {
                Some("true") => Json::Bool(true),
                Some("false") => Json::Bool(false),
                _ => Json::Null,
            },
        ),
        ("generated", Json::optional(env("GENERATED_ROOT"))),
        ("published", Json::optional(env("PUBLISHED"))),
        (
            "install",
            match env("INSTALL_FILESYSTEM") {
                Some(filesystem) => Json::object([
                    ("filesystem", Json::string(filesystem)),
                    (
                        "bootloader",
                        Json::string(env("INSTALL_BOOTLOADER").unwrap_or_default()),
                    ),
                    (
                        "composefs",
                        Json::Bool(env("INSTALL_COMPOSEFS").as_deref() == Some("true")),
                    ),
                    (
                        "generic_image",
                        Json::Bool(env("INSTALL_GENERIC_IMAGE").as_deref() == Some("true")),
                    ),
                    (
                        "admin_group",
                        Json::string(env("INSTALL_ADMIN_GROUP").unwrap_or_default()),
                    ),
                    (
                        "luks_initramfs",
                        Json::Bool(env("INSTALL_LUKS_INITRAMFS").as_deref() == Some("true")),
                    ),
                ]),
                None => Json::Null,
            },
        ),
        (
            "capabilities",
            Json::strings(env("CAPABILITIES").unwrap_or_default().split_whitespace()),
        ),
        ("base", Json::object(base)),
        (
            "components",
            Json::array(
                pairs(&env("COMPONENT_HASHES").unwrap_or_default())
                    .iter()
                    .filter(|f| f.len() == 2)
                    .map(|f| {
                        Json::object([
                            ("path", Json::string(f[0])),
                            ("content", Json::string(f[1])),
                        ])
                    }),
            ),
        ),
        (
            "assets",
            Json::array(
                pairs(&env("ASSET_RESOLUTIONS").unwrap_or_default())
                    .iter()
                    .filter(|f| f.len() == 4)
                    .map(|f| {
                        Json::object([
                            ("component", Json::string(f[0])),
                            ("name", Json::string(f[1])),
                            ("selector", Json::string(f[2])),
                            ("resolved", Json::string(f[3])),
                        ])
                    }),
            ),
        ),
        (
            "audit",
            Json::object([(
                "enforce",
                Json::Bool(env("AUDIT_ENFORCE").as_deref() == Some("true")),
            )]),
        ),
        (
            "verified",
            Json::object([
                ("base_signature", Json::Bool(signature)),
                ("base_attestation", Json::Bool(attestation_checked)),
            ]),
        ),
    ])
}

#[cfg(feature = "fuzzing")]
pub fn fuzz_arguments(raw: &str) {
    let env = |name: &str| match name {
        "COMPONENT_HASHES" | "ASSET_RESOLUTIONS" => Some(raw.to_string()),
        _ => None,
    };
    let _ = record(&env).render();
    let _ = resolved_base("example.invalid/fuzz:1", raw);
    let _ = listed_commit(raw);
}

pub fn write() -> Result<(), String> {
    let path = Path::new(RECORD);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    std::fs::write(path, format!("{}\n", build().render()))
        .map_err(|err| format!("{RECORD}: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("buildc-{name}.{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir
    }

    const ASSET_URL: &str = "BUILDC_TEST_ASSET_URL";

    #[test]
    fn an_ext_asset_url_runs_no_command_where_git_allows_the_transport() {
        let dir = scratch("ext-transport");
        let config = dir.join("gitconfig");
        std::fs::write(&config, "[protocol \"ext\"]\n\tallow = always\n").expect("a git config");
        let marker = dir.join("ran");
        let child = Command::new(std::env::current_exe().expect("the test binary"))
            .args([
                "provenance::build::tests::clone_commit_in_the_calling_environment",
                "--exact",
                "--ignored",
            ])
            .env(ASSET_URL, format!("ext::touch {}", marker.display()))
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("GIT_ALLOW_PROTOCOL", "ext")
            .output()
            .expect("the test binary runs");
        let report = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && report.contains("1 passed"),
            "{report}"
        );
        assert!(!marker.exists(), "git ran the ext:: command");
        std::fs::remove_dir_all(&dir).expect("the scratch directory is removed");
    }

    #[test]
    #[ignore = "an_ext_asset_url_runs_no_command_where_git_allows_the_transport runs it"]
    fn clone_commit_in_the_calling_environment() {
        let Ok(url) = std::env::var(ASSET_URL) else {
            return;
        };
        assert_eq!(clone_commit(&url, "main"), None);
    }

    #[test]
    fn an_asset_url_shaped_like_an_option_runs_no_command() {
        let dir = scratch("dash-url");
        let marker = dir.join("ran");
        let url = format!("--upload-pack=touch {}", marker.display());
        let selector = dir.join("selector").display().to_string();
        assert_eq!(clone_commit(&url, &selector), None);
        assert!(!marker.exists(), "git ran the --upload-pack command");
        std::fs::remove_dir_all(&dir).expect("the scratch directory is removed");
    }

    #[test]
    fn the_record_names_the_digest_and_says_whether_anything_was_enforced() {
        let given = |name: &str| {
            Some(str::to_string(match name {
                "BASE" => "quay.io/fedora/fedora-bootc:44@sha256:abc",
                "BASE_DECLARED" => "quay.io/fedora/fedora-bootc:44",
                "BASE_SIGNED" => "false",
                "BASE_VERIFIED_SIGNATURE" => "false",
                "BASE_VERIFIED_ATTESTATION" => "false",
                "TARGET" => "example-desktop",
                "IMAGE_ID" => "example",
                "SOURCE_COMMIT" => "deadbeef",
                "SOURCE_CLEAN" => "false",
                "GENERATED_ROOT" => "0807c2",
                "INSTALL_FILESYSTEM" => "xfs",
                "INSTALL_BOOTLOADER" => "grub2",
                "INSTALL_COMPOSEFS" => "true",
                "CAPABILITIES" => "bootc lineage/fedora rpm",
                "INSTALL_GENERIC_IMAGE" => "false",
                "INSTALL_ADMIN_GROUP" => "wheel",
                "INSTALL_LUKS_INITRAMFS" => "true",
                "BUILD_BACKEND" => "buildah",
                "COMPONENT_HASHES" => "core/hello|aaa apps/browser|bbb",
                "ASSET_RESOLUTIONS" => "mods/xone|xone|B7|3484f60",
                "VERSIONS" => "base|libostree|libostree-1-1|2025.2 core/bootc-base|dnf5|dnf5|5.4.7",
                _ => return None,
            }))
        };
        let out = record(&given).render();

        assert!(out.contains("\"resolved\": \"quay.io/fedora/fedora-bootc:44@sha256:abc\""));
        assert!(out.contains("\"declared\": \"quay.io/fedora/fedora-bootc:44\""));
        assert!(out.contains("\"signed\": false"));
        assert!(out.contains("\"attestation\": null"));
        assert!(out.contains("\"sbom\": null"));
        assert!(out.contains("\"target\": \"example-desktop\""));
        assert!(out.contains("\"backend\": \"buildah\""));
        assert!(out.contains("\"source_clean\": false"));
        assert!(out.contains("\"generated\": \"0807c2\""));
        assert!(out.contains("\"filesystem\": \"xfs\""));
        assert!(out.contains("\"bootloader\": \"grub2\""));
        assert!(out.contains("\"composefs\": true"));
        assert!(out.contains("\"generic_image\": false"));
        assert!(out.contains("\"admin_group\": \"wheel\""));
        assert!(out.contains("\"luks_initramfs\": true"));
        assert!(
            out.contains(
                "\"capabilities\": [\n    \"bootc\",\n    \"lineage/fedora\",\n    \"rpm\"\n  ]"
            ),
            "{out}"
        );
        assert!(out.contains("\"path\": \"apps/browser\""));
        assert!(out.contains("\"selector\": \"B7\""));
        assert!(out.contains("\"provider\": \"base\""));
        assert!(out.contains("\"version\": \"2025.2\""));
        assert!(out.contains("\"enforce\": false"));
        assert!(out.contains("\"base_signature\": false"));
        assert!(out.contains("\"base_attestation\": false"));
    }

    #[test]
    fn the_record_names_the_base_attestation_and_its_sbom_count() {
        let given = |name: &str| {
            Some(str::to_string(match name {
                "BASE" => "example@sha256:abc",
                "BASE_SIGNED" => "true",
                "BASE_ATTESTATION_PREDICATE" => "https://spdx.dev/Document",
                "BASE_ATTESTATION_SUBJECT" => "sha256:abc",
                "BASE_ATTESTATION_SHA256" => "sha256:def",
                "BASE_ATTESTATION_PAYLOAD_SHA256" => "sha256:ghi",
                "BASE_SBOM_PACKAGES" => "545",
                "BASE_VERIFIED_SIGNATURE" => "true",
                "BASE_VERIFIED_ATTESTATION" => "true",
                _ => return None,
            }))
        };
        let out = record(&given).render();
        for wanted in [
            "\"predicate\": \"https://spdx.dev/Document\"",
            "\"subject\": \"sha256:abc\"",
            "\"sha256\": \"sha256:def\"",
            "\"payload_sha256\": \"sha256:ghi\"",
            "\"packages\": 545",
            "\"signed\": true",
            "\"base_signature\": true",
            "\"base_attestation\": true",
        ] {
            assert!(out.contains(wanted), "{wanted}: {out}");
        }
    }

    #[test]
    fn the_emitted_script_writes_the_record_the_tool_writes() {
        let script = include_str!("../../assets/lib/build-record.sh");
        let dir = scratch("record-script");
        let file = dir.join("build.json");
        let given = |name: &str| {
            Some(str::to_string(match name {
                "BASE" => "quay.io/fedora/fedora-bootc:44@sha256:abc",
                "BASE_DECLARED" => "quay.io/fedora/fedora-bootc:44",
                "BASE_SIGNED" => "true",
                "BASE_ATTESTATION_PREDICATE" => "https://spdx.dev/Document",
                "BASE_ATTESTATION_SUBJECT" => "sha256:abc",
                "BASE_ATTESTATION_SHA256" => "sha256:def",
                "BASE_ATTESTATION_PAYLOAD_SHA256" => "sha256:ghi",
                "BASE_SBOM_PACKAGES" => "545",
                "BASE_VERIFIED_SIGNATURE" => "true",
                "BASE_VERIFIED_ATTESTATION" => "true",
                "TARGET" => "example-desktop",
                "IMAGE_ID" => "example",
                "SOURCE_COMMIT" => "deadbeef",
                "SOURCE_CLEAN" => "true",
                "GENERATED_ROOT" => "0807c2",
                "PUBLISHED" => "ghcr.io/example/desktop:latest",
                "INSTALL_FILESYSTEM" => "btrfs",
                "INSTALL_BOOTLOADER" => "systemd",
                "INSTALL_COMPOSEFS" => "true",
                "CAPABILITIES" => "bootc lineage/fedora rpm",
                "BUILD_BACKEND" => "buildah",
                "COMPONENT_HASHES" => "core/hello|aaa apps/browser|bbb",
                "ASSET_RESOLUTIONS" => "mods/xone|xone|B7|3484f60",
                "VERSIONS" => "base|libostree|libostree-1-1|2025.2 core/bootc-base|dnf5|dnf5|5.4.7",
                "AUDIT_ENFORCE" => "true",
                "BUILDC_VERSION" => env!("CARGO_PKG_VERSION"),
                _ => return None,
            }))
        };
        let mut command = Command::new("bash");
        command
            .arg("-c")
            .arg(script)
            .arg("build-record")
            .arg(&file)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default());
        for name in [
            "BASE",
            "BASE_DECLARED",
            "BASE_SIGNED",
            "BASE_ATTESTATION_PREDICATE",
            "BASE_ATTESTATION_SUBJECT",
            "BASE_ATTESTATION_SHA256",
            "BASE_ATTESTATION_PAYLOAD_SHA256",
            "BASE_SBOM_PACKAGES",
            "BASE_VERIFIED_SIGNATURE",
            "BASE_VERIFIED_ATTESTATION",
            "TARGET",
            "IMAGE_ID",
            "SOURCE_COMMIT",
            "SOURCE_CLEAN",
            "GENERATED_ROOT",
            "PUBLISHED",
            "CAPABILITIES",
            "INSTALL_FILESYSTEM",
            "INSTALL_BOOTLOADER",
            "INSTALL_COMPOSEFS",
            "INSTALL_GENERIC_IMAGE",
            "INSTALL_ADMIN_GROUP",
            "INSTALL_LUKS_INITRAMFS",
            "BUILD_BACKEND",
            "COMPONENT_HASHES",
            "ASSET_RESOLUTIONS",
            "VERSIONS",
            "AUDIT_ENFORCE",
            "BUILDC_VERSION",
        ] {
            if let Some(value) = given(name) {
                command.env(name, value);
            }
        }
        let out = command.output().expect("bash runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = std::fs::read_to_string(&file).expect("the script writes its output");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            Json::parse(&text).expect("the script writes JSON").render(),
            record(&given).render()
        );
    }

    #[test]
    fn the_emitted_script_reads_versions_from_the_file_it_is_given() {
        let script = include_str!("../../assets/lib/build-record.sh");
        let dir = scratch("record-versions-file");
        let versions = dir.join("versions");
        std::fs::write(&versions, "base|libostree|libostree-1-1|2025.2\n")
            .expect("a versions file");
        let record = |named: bool| -> String {
            let file = dir.join(if named { "named.json" } else { "unnamed.json" });
            let mut command = Command::new("bash");
            command
                .arg("-c")
                .arg(script)
                .arg("build-record")
                .arg(&file)
                .env_clear()
                .env("PATH", std::env::var("PATH").unwrap_or_default())
                .env("BUILDC_VERSION", env!("CARGO_PKG_VERSION"));
            if named {
                command.env("VERSIONS_FILE", &versions);
            }
            let out = command.output().expect("bash runs");
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            std::fs::read_to_string(&file).expect("the script writes its output")
        };
        let named = record(true);
        let unnamed = record(false);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(named.contains("\"version\": \"2025.2\""), "{named}");
        assert!(!unnamed.contains("\"version\": \"2025.2\""), "{unnamed}");
    }

    #[test]
    fn a_reference_that_already_carries_a_digest_resolves_to_itself() {
        let pinned = "quay.io/fedora/fedora-bootc:44@sha256:abc";
        assert_eq!(base(pinned).as_deref(), Some(pinned));
        assert_eq!(
            clone_commit("", "3484f603484782dd7551c64e5a33fc602b127051").as_deref(),
            Some("3484f603484782dd7551c64e5a33fc602b127051")
        );
    }

    #[test]
    fn a_source_is_clean_only_in_a_repository_without_changes() {
        let dir = scratch("source-clean");
        let outside = source_clean(&dir.join("absent"));
        let git = |args: &[&str]| {
            assert!(Command::new("git")
                .args(["-C", &dir.display().to_string()])
                .args(args)
                .output()
                .is_ok_and(|out| out.status.success()));
        };
        git(&["init", "-q"]);
        let clean = source_clean(&dir);
        std::fs::write(dir.join("new"), "x").unwrap();
        let changed = source_clean(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(outside, None);
        assert_eq!(clean, Some(true));
        assert_eq!(changed, Some(false));
    }
}
