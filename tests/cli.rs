use std::process::Command;

fn refused(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_buildc"))
        .args(args)
        .output()
        .expect("the binary runs");
    (
        out.status.code().unwrap_or_default(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn an_unknown_flag_is_an_invocation_error() {
    let (code, stderr) = refused(&["--definitely-not-a-flag"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("Error: "), "{stderr}");
    assert!(stderr.contains("--definitely-not-a-flag"), "{stderr}");
}

#[test]
fn an_unknown_command_is_an_invocation_error() {
    let (code, stderr) = refused(&["frobnicate"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("Error: "), "{stderr}");
}

#[test]
fn generate_leaves_the_image_file_byte_identical() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-generate");
    let _ = std::fs::remove_dir_all(&root);
    let files = [
        (
            "buildc.kdl",
            "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        ),
        (
            "components/checked.kdl",
            "schema-version 1\n\nbase-image {\n    example\n}\nconsumer\n",
        ),
        (
            "components/consumer/component.kdl",
            "schema-version 1\nrequires \"tool\"\none\n",
        ),
        (
            "components/base-image/example/component.kdl",
            "schema-version 1\nbase \"example\"\nprovides \"rpm\" \"fedora\"\n",
        ),
        (
            "components/one/component.kdl",
            "schema-version 1\nprovides \"tool\"\n",
        ),
        (
            "components/two/component.kdl",
            "schema-version 1\nprovides \"tool\"\n",
        ),
    ];
    for (path, text) in files {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().expect("every path has a parent"))
            .expect("the test repository is writable");
        std::fs::write(at, text).expect("the test repository is writable");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_buildc"))
        .arg("generate")
        .current_dir(&root)
        .env(
            "BUILDC_ASSETS",
            concat!(env!("CARGO_MANIFEST_DIR"), "/assets"),
        )
        .output()
        .expect("the binary runs");
    let image = std::fs::read_to_string(root.join("components/checked.kdl")).unwrap_or_default();
    let imported = std::fs::read_to_string(root.join("generated/plan.json"))
        .unwrap_or_default()
        .contains("\"path\": \"one\"");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(image, files[1].1);
    assert!(imported);
}

#[test]
fn create_image_refuses_a_base_path_no_component_names() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-base-typo");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("components")).expect("the test repository is writable");
    std::fs::write(root.join("buildc.kdl"), "schema-version 1\n")
        .expect("the test repository is writable");
    let (code, stderr) = refused(&[
        "create",
        "image",
        "typo",
        "--base",
        "base-image/fedora-botc",
        "--root",
        root.to_str().expect("the temporary path is UTF-8"),
        "--no-tui",
    ]);
    let wrote = root.join("components/typo.kdl").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert_ne!(code, 0, "{stderr}");
    assert!(
        stderr.contains("`base-image/fedora-botc` names no base component"),
        "{stderr}"
    );
    assert!(!wrote, "the refused image was written");
}

#[test]
fn the_image_check_reads_a_version_from_whichever_package_database_holds_it() {
    use std::os::unix::fs::PermissionsExt;
    let stubs = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("version-stubs");
    let _ = std::fs::remove_dir_all(&stubs);
    std::fs::create_dir_all(&stubs).expect("the test directory is writable");
    // Each stub answers for its own package alone. A query for any other package fails the way rpm and dpkg-query fail for a package they do not hold.
    for (tool, package, version) in [
        ("rpm", "rpm-pkg", "1.2.3"),
        ("dpkg-query", "deb-pkg", "1:4.5.6-2ubuntu1"),
    ] {
        let at = stubs.join(tool);
        std::fs::write(
            &at,
            format!(
                "#!/bin/sh\nfor last; do :; done\n[ \"$last\" = {package} ] && printf '{version}' && exit 0\nexit 1\n"
            ),
        )
        .expect("the test directory is writable");
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755))
            .expect("the stub is executable");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_buildc"))
        .arg("validate-image")
        .env("PATH", &stubs)
        .env("BOOTC", "false")
        .env(
            "VERSIONED",
            "one|one-cap|rpm-pkg two|two-cap|deb-pkg three|three-cap|missing-pkg",
        )
        .output()
        .expect("the binary runs");
    let _ = std::fs::remove_dir_all(&stubs);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("    one one-cap 1.2.3\n"), "{stdout}");
    assert!(stdout.contains("    two two-cap 4.5.6\n"), "{stdout}");
    assert!(
        stderr.contains("`three` provides `three-cap` from `missing-pkg`. The package database has no such package."),
        "{stderr}"
    );
}

/// `BUILDC_CONTAINER` names no container tool.
/// A command that starts its plugin therefore leaves buildc's refusal of that value on stderr.
fn plugin_command_with_pin(name: &str, pin: &str) -> (i32, String) {
    let root = std::env::temp_dir().join(format!("buildc-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let digest = "0".repeat(64);
    for (path, text) in [
        (
            "buildc.kdl".to_string(),
            format!("schema-version 1\nname \"Root\"\nbuilds {{\n    one \"./one\"\n}}\nplugins {{\n    disk version=\"{pin}\"\n}}\n"),
        ),
        (
            "one.kdl".to_string(),
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n".to_string(),
        ),
        (
            "plugins/disk/plugin.kdl".to_string(),
            format!("schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\nrun {{\n    image \"example.invalid/disk@sha256:{digest}\"\n}}\ncommands {{\n    command \"boot\" {{\n        description \"B\"\n    }}\n}}\n"),
        ),
    ] {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().expect("every path has a parent"))
            .expect("the test repository is writable");
        std::fs::write(at, text).expect("the test repository is writable");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_buildc"))
        .args(["--no-tui", "boot"])
        .current_dir(&root)
        .env("BUILDC_CONTAINER", "none")
        .output()
        .expect("the binary runs");
    let _ = std::fs::remove_dir_all(&root);
    (
        out.status.code().unwrap_or_default(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_plugin_whose_pin_differs_runs_no_command() {
    let (_, started) = plugin_command_with_pin("pin-same", "0.1.0");
    assert!(
        started.contains("BUILDC_CONTAINER names `none`"),
        "{started}"
    );
    let (code, refused) = plugin_command_with_pin("pin-moved", "0.2.0");
    assert_eq!(code, 1, "{refused}");
    assert!(
        refused.contains("runs no plugin while buildc.kdl"),
        "{refused}"
    );
    assert!(!refused.contains("BUILDC_CONTAINER"), "{refused}");
}
