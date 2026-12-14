use crate::copy;
use crate::error::Error;
use common::prompt::Prompt;
use common::ui::Choice;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

const SCRIPT: &str = "vm.sh";

const TYPES: [(&str, &str); 2] = [("qcow2", copy::DISK_QCOW2), ("raw", copy::DISK_RAW)];

pub struct Options {
    pub target: Option<String>,
    pub image: Option<String>,
    pub tag: Option<String>,
    pub ram: Option<String>,
    pub rebuild: bool,
}

#[derive(Default)]
struct Access {
    login: bool,
    ssh_key: Option<String>,
}

pub fn run(
    root: &Path,
    noun: &str,
    name: &str,
    given: Option<&str>,
    opts: &Options,
    prompt: &Prompt,
) -> Result<(), Error> {
    let Some(kind) = kind(noun, name, given, prompt)? else {
        return Ok(());
    };
    let installer = installer(root, noun, kind, opts);
    let access = access(root, opts);
    let script = root.join(crate::layout::script(root, SCRIPT));
    if !script.is_file() {
        return Err(Error::Operation(format!(
            "{} is not there; `buildc generate` writes it",
            script.display()
        )));
    }
    Err(Error::Operation(format!(
        "{}: {}",
        script.display(),
        Command::new(&script)
            .args(argv(noun, kind, opts, installer, &access))
            .exec()
    )))
}

fn converts(root: &Path, noun: &str, kind: &str, opts: &Options) -> bool {
    if noun == "build" || opts.rebuild {
        return true;
    }
    !root.join(format!("out/{kind}/disk.{kind}")).is_file()
}

fn provides_rpm(root: &Path, opts: &Options) -> Option<bool> {
    if opts.image.is_some() {
        return None;
    }
    let list = crate::model::image::List::load(root).0;
    let target = target(&list, opts)?;
    let image = list.images.iter().find(|image| image.id == target.image)?;
    Some(image.provides("rpm"))
}

pub(crate) fn target(
    list: &crate::model::image::List,
    opts: &Options,
) -> Option<crate::model::image::Target> {
    match &opts.target {
        Some(named) => list.find_target(named).ok(),
        None => list.default_target(),
    }
}

fn access(root: &Path, opts: &Options) -> Access {
    if opts.image.is_some() {
        return Access::default();
    }
    let list = crate::load(root).list;
    let Some(target) = target(&list, opts) else {
        return Access::default();
    };
    let Some((_, entries)) = crate::emit::plan::of_target(&list, &target.to_string()) else {
        return Access::default();
    };
    let components: Vec<_> = entries
        .iter()
        .filter_map(|entry| entry.component.as_ref())
        .collect();
    let existing: Vec<_> = components
        .iter()
        .flat_map(|component| &component.keys)
        .filter(|key| key.kind == "ssh")
        .map(|key| crate::layout::public_key(root, &key.public))
        .filter(|path| crate::layout::nonempty(path))
        .collect();
    Access {
        login: components
            .iter()
            .any(|component| imports_passwords(&component.home)),
        ssh_key: match existing.as_slice() {
            [path] => Some(path.display().to_string()),
            _ => None,
        },
    }
}

fn imports_passwords(home: &Path) -> bool {
    let mut dirs = vec![home.join(crate::layout::OVERLAY)];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if std::fs::read_to_string(path).is_ok_and(|text| {
                text.lines()
                    .any(|line| line.trim() == "ImportCredential=passwd.hashed-password.*")
            }) {
                return true;
            }
        }
    }
    false
}

fn installer(root: &Path, noun: &str, kind: &str, opts: &Options) -> Option<&'static str> {
    if !converts(root, noun, kind, opts) {
        return None;
    }
    match provides_rpm(root, opts) {
        Some(false) => Some(BOOTC),
        Some(true) | None => None,
    }
}

const BOOTC: &str = "bootc";

fn argv(
    noun: &str,
    kind: &str,
    opts: &Options,
    installer: Option<&str>,
    access: &Access,
) -> Vec<String> {
    let mut args = vec![noun.to_string(), kind.to_string()];
    if let Some(installer) = installer {
        args.extend(["--installer".to_string(), installer.to_string()]);
    }
    for (flag, value) in [
        ("--target", &opts.target),
        ("--image", &opts.image),
        ("--tag", &opts.tag),
        ("--ram", &opts.ram),
    ] {
        if let Some(value) = value {
            args.extend([flag.to_string(), value.clone()]);
        }
    }
    if opts.rebuild {
        args.push("--rebuild".to_string());
    }
    if access.login {
        args.push("--login".to_string());
    }
    if let Some(key) = &access.ssh_key {
        args.extend(["--ssh-key".to_string(), key.clone()]);
    }
    args
}

fn kind(
    noun: &str,
    name: &str,
    given: Option<&str>,
    prompt: &Prompt,
) -> Result<Option<&'static str>, Error> {
    let names = || match TYPES
        .iter()
        .map(|(name, _)| format!("`{name}`"))
        .collect::<Vec<_>>()
        .split_last()
    {
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    };
    if let Some(named) = given {
        if named == "iso" {
            return Err(Error::Operation(
                "an installer iso is `buildc media build`, not a vm disk".to_string(),
            ));
        }
        return match TYPES.iter().find(|(name, _)| *name == named) {
            Some((name, _)) => Ok(Some(name)),
            None => Err(Error::Operation(format!(
                "`{}` takes {}, not `{named}`",
                name,
                names()
            ))),
        };
    }
    if !prompt.draws() {
        return Err(Error::Operation(format!("`{name}` takes {}", names())));
    }
    Ok(prompt
        .choose(copy::WHICH_DISK, &rows(noun))?
        .map(|at| TYPES[at].0))
}

fn rows(_noun: &str) -> Vec<Choice> {
    TYPES
        .iter()
        .map(|(name, about)| Choice::new(*name, *about))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_it_execs_is_one_the_repository_generates() {
        assert!(crate::emit::SCRIPTS
            .iter()
            .any(|script| script.name == SCRIPT));
    }

    #[test]
    fn the_noun_is_the_scripts_command_and_the_flags_are_its_own() {
        let opts = Options {
            target: Some("desktop/dx".into()),
            image: None,
            tag: Some("42".into()),
            ram: None,
            rebuild: true,
        };
        assert_eq!(
            argv("run", "qcow2", &opts, None, &Access::default()),
            [
                "run",
                "qcow2",
                "--target",
                "desktop/dx",
                "--tag",
                "42",
                "--rebuild"
            ]
        );
        assert_eq!(
            argv("build", "raw", &opts, Some(BOOTC), &Access::default())[..4],
            ["build", "raw", "--installer", "bootc"]
        );
    }

    #[test]
    fn the_rows_are_the_two_disk_types_and_every_one_is_available() {
        let rows = rows("spawn");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.available));
    }

    #[test]
    fn the_package_manager_names_the_converter_before_anything_is_pulled() {
        let root = std::env::temp_dir().join(format!("buildc-vm-family.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\nname \"Deb\"\n").unwrap();
        crate::testing::images(&root, &[("deb", "base-image {\n    debian\n}\n\nlogin\n")]);
        for (path, image, provides) in [
            ("debian", "docker.io/library/debian:forky", "deb"),
            ("fedora", "quay.io/fedora/fedora-bootc:44", "rpm"),
        ] {
            crate::init::put(
                &root.join(format!("components/base-image/{path}/component.kdl")),
                &format!(
                    "schema-version 1\n\nprovides \"{provides}\" \"{path}\"\nbase \"{image}\"\n"
                ),
            )
            .unwrap();
        }
        crate::init::put(
            &root.join("components/login/component.kdl"),
            "schema-version 1\n\ndescription \"login\"\ntargets \"debian\"\nkey \"ssh\" {\n    generator \"ssh-keygen\"\n    public \"/usr/lib/buildc/authorized_keys\"\n    private \"id_ed25519\"\n}\n",
        )
        .unwrap();
        let opts = |image: Option<&str>| Options {
            target: None,
            image: image.map(str::to_string),
            tag: None,
            ram: None,
            rebuild: false,
        };
        assert_eq!(provides_rpm(&root, &opts(None)), Some(false));
        let declared = access(&root, &opts(None));
        assert!(!declared.login);
        assert!(declared.ssh_key.is_none());
        crate::init::put(
            &root.join(
                "components/login/files/usr/lib/systemd/system/systemd-sysusers.service.d/login.conf",
            ),
            "[Service]\nImportCredential=passwd.hashed-password.*\n",
        )
        .unwrap();
        assert!(access(&root, &opts(None)).login);
        crate::init::put(
            &crate::layout::public_key(&root, "/usr/lib/buildc/authorized_keys"),
            "ssh-ed25519 AAAA test\n",
        )
        .unwrap();
        let recorded = access(&root, &opts(None));
        assert!(recorded.login);
        assert!(recorded.ssh_key.is_some());
        let args = argv("run", "raw", &opts(None), Some(BOOTC), &recorded);
        assert!(args.contains(&"--login".to_string()));
        assert!(args.contains(&"--ssh-key".to_string()));
        assert!(!access(&root, &opts(Some("localhost/other"))).login);
        let refuse = |kind, opts: &Options| {
            run(&root, "run", "vm run", Some(kind), opts, &Prompt::silent()).unwrap_err()
        };

        let build = "build";
        for kind in ["qcow2", "raw"] {
            assert_eq!(installer(&root, build, kind, &opts(None)), Some(BOOTC));
        }
        crate::init::put(
            &root.join("components/base-image/debian/component.kdl"),
            "schema-version 1\n\nprovides \"distro/arch\"\nbase \"docker.io/library/archlinux:latest\"\n",
        )
        .unwrap();
        assert_eq!(installer(&root, build, "raw", &opts(None)), Some(BOOTC));
        let installed = refuse("qcow2", &opts(None));
        assert!(
            installed.message().contains("vm.sh is not there"),
            "{installed}"
        );

        let unasked =
            run(&root, "run", "vm run", None, &opts(None), &Prompt::silent()).unwrap_err();
        assert!(
            unasked.message().contains("takes `qcow2` or `raw`"),
            "{unasked}"
        );

        crate::init::put(&root.join("out/raw/disk.raw"), "").unwrap();
        assert!(!converts(&root, "spawn", "raw", &opts(None)));
        assert!(!converts(&root, "run", "raw", &opts(None)));
        assert_eq!(installer(&root, "run", "raw", &opts(None)), None);
        let booted = refuse("raw", &opts(None));
        assert!(booted.message().contains("vm.sh is not there"), "{booted}");

        assert!(converts(&root, "build", "raw", &opts(None)));
        assert!(converts(&root, "run", "qcow2", &opts(None)));
        let rebuilding = Options {
            rebuild: true,
            ..opts(None)
        };
        assert!(converts(&root, "spawn", "raw", &rebuilding));

        assert_eq!(provides_rpm(&root, &opts(Some("localhost/other"))), None);

        crate::init::put(
            &crate::testing::image_file(&root, "fed"),
            "schema-version 1\n\nbase-image {\n        fedora\n    }\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nname \"Deb\"\nbuilds default=\"fed\" {\n    deb\n    fed\n}\n",
        )
        .unwrap();
        assert_eq!(provides_rpm(&root, &opts(None)), Some(true));
        let fedora = refuse("qcow2", &opts(None));
        assert!(fedora.message().contains("vm.sh is not there"), "{fedora}");
        for kind in ["qcow2", "raw"] {
            assert_eq!(installer(&root, build, kind, &opts(None)), None);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_login_components_key_and_password_overlay_reach_access_from_its_library() {
        let root =
            std::env::temp_dir().join(format!("buildc-vm-held-login.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "buildc.kdl",
                "schema-version 1\n\nlibraries default=\"me\" {\n    local {\n        me { source \".\" }\n        shelf { source \"shelf\" }\n    }\n}\n\nbuilds {\n    ws\n}\n",
            ),
            (
                "components/ws.kdl",
                "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\nlogin\n",
            ),
            (
                "shelf/login/component.kdl",
                "schema-version 1\n\nkey \"ssh\" {\n    generator \"ssh-keygen\"\n    public \"/usr/lib/buildc/authorized_keys\"\n    private \"id_ed25519\"\n}\n",
            ),
        ];
        for (path, text) in files {
            crate::init::put(&root.join(path), text).unwrap();
        }
        let opts = Options {
            target: None,
            image: None,
            tag: None,
            ram: None,
            rebuild: false,
        };
        let declared = access(&root, &opts);
        assert!(!declared.login, "no password overlay is shipped yet");
        assert!(declared.ssh_key.is_none(), "no key is written yet");
        crate::init::put(
            &root.join(
                "shelf/login/files/usr/lib/systemd/system/systemd-sysusers.service.d/login.conf",
            ),
            "[Service]\nImportCredential=passwd.hashed-password.*\n",
        )
        .unwrap();
        crate::init::put(
            &crate::layout::public_key(&root, "/usr/lib/buildc/authorized_keys"),
            "ssh-ed25519 AAAA test\n",
        )
        .unwrap();
        let held = access(&root, &opts);
        assert!(
            held.login,
            "the login component's password overlay lives in the shelf library \
             and access must read it there"
        );
        assert!(
            held.ssh_key.is_some(),
            "the login component's ssh key lives in the shelf library \
             and access must read it there"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_type_that_is_not_a_disk_is_refused_by_name() {
        let silent = Prompt::silent();
        assert!(kind("build", "vm build", Some("vmdk"), &silent).is_err());
        assert_eq!(
            kind("build", "vm build", Some("raw"), &silent).unwrap(),
            Some("raw")
        );
        assert!(kind("build", "vm build", None, &silent).is_err());
    }

    #[test]
    fn an_iso_points_at_the_media_command() {
        let refused = kind("build", "vm build", Some("iso"), &Prompt::silent()).unwrap_err();
        assert!(
            refused.message().contains("buildc media build"),
            "{refused}"
        );
    }
}
