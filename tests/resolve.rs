use buildc::Command;
use std::path::PathBuf;

fn unprovided(dir: &str, line: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(dir);
    let _ = std::fs::remove_dir_all(&root);
    for component in ["signed", "plain"] {
        std::fs::create_dir_all(root.join("components").join(component))
            .expect("the test target directory is writable");
    }
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"After\"\nbuilds { ordered }\n",
    )
    .expect("the test target directory is writable");
    write_base(&root, "fedora", "");
    std::fs::write(
        root.join("components/ordered.kdl"),
        rooted(
            r#"schema-version 1

base-image {
    example
}
signed
plain
"#,
        ),
    )
    .expect("the test target directory is writable");
    std::fs::write(
        root.join("components/signed/component.kdl"),
        format!(
            "schema-version 1\n\ndescription \"Signs when a key exists\"\ntargets \"fedora\"\n{line} \"secureboot-key\"\n"
        ),
    )
    .expect("the test target directory is writable");
    std::fs::write(
        root.join("components/plain/component.kdl"),
        "schema-version 1\n\ndescription \"Orders nothing\"\ntargets \"fedora\"\n",
    )
    .expect("the test target directory is writable");
    root
}

fn capability_row(root: &std::path::Path, name: &str) -> (Vec<String>, bool) {
    buildc::run(Command::Graph, None, root)
        .report
        .parts
        .into_iter()
        .find_map(|part| match part {
            buildc::emit::Part::Table(table) if table.title == "Capabilities" => {
                table.rows.into_iter().find(|(cells, _)| cells[0] == name)
            }
            _ => None,
        })
        .expect("the capability table holds the row")
}

fn key_row_is_a_defect(root: &std::path::Path) -> bool {
    capability_row(root, "secureboot-key").1
}

#[test]
fn after_with_no_provider_orders_nothing() {
    let root = unprovided("after-no-provider", "after");
    assert_eq!(
        buildc::run(Command::Check, None, &root)
            .problems
            .issues
            .plain(),
        ""
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("signed") < at("plain"), "{plan}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn graph_does_not_flag_an_after_with_no_provider() {
    let root = unprovided("after-no-provider-graph", "after");
    assert!(!key_row_is_a_defect(&root));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn graph_flags_a_requires_with_no_provider() {
    let root = unprovided("requires-no-provider-graph", "requires");
    assert!(key_row_is_a_defect(&root));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn shipped_policy_orders_a_component_after_the_mac_that_installs_it() {
    std::env::set_var(
        "BUILDC_ASSETS",
        concat!(env!("CARGO_MANIFEST_DIR"), "/assets"),
    );
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("policy-ordering");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("components/apparmor")).unwrap();
    std::fs::create_dir_all(root.join("components/yubikey/apparmor")).unwrap();
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Mac\"\nbuilds { mac }\n",
    )
    .unwrap();
    write_base(&root, "debian", "");
    std::fs::write(
        root.join("components/mac.kdl"),
        rooted(
            r#"schema-version 1

base-image {
    example
}
yubikey
apparmor
"#,
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("components/apparmor/component.kdl"),
        "schema-version 1\n\ndescription \"The MAC\"\ntargets \"debian\"\nprovides \"apparmor-policy\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("components/yubikey/component.kdl"),
        "schema-version 1\n\ndescription \"Ships a profile and requires nothing\"\ntargets \"debian\"\n",
    )
    .unwrap();
    std::fs::write(root.join("components/yubikey/apparmor/usr.sbin.pcscd"), "").unwrap();

    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("apparmor") < at("yubikey"), "{plan}");
    assert_eq!(
        buildc::run(Command::Check, None, &root)
            .problems
            .issues
            .plain(),
        ""
    );

    std::fs::write(
        root.join("components/mac.kdl"),
        std::fs::read_to_string(root.join("components/mac.kdl"))
            .unwrap()
            .replace("apparmor\n", ""),
    )
    .unwrap();
    assert_eq!(
        buildc::run(Command::Check, None, &root)
            .problems
            .issues
            .plain(),
        ""
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_capability_conflicts_only_where_a_provider_declares_it_exclusive() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("exclusive-provider");
    let _ = std::fs::remove_dir_all(&root);
    for component in ["one", "two"] {
        std::fs::create_dir_all(root.join("components").join(component)).unwrap();
    }
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Two\"\nbuilds { image }\n",
    )
    .unwrap();
    write_base(&root, "fedora", "");
    write_image(
        &root,
        "image",
        "schema-version 1\n\nbase-image {\n    example\n}\none\ntwo\n",
    );
    let provider = |name: &str, provides: &str| {
        std::fs::write(
            root.join("components").join(name).join("component.kdl"),
            format!(
                "schema-version 1\n\ndescription \"Provides\"\ntargets \"fedora\"\n{provides}\n"
            ),
        )
        .unwrap();
    };
    provider("one", "provides \"tool\" witness=\"/usr/share/tool\"");
    provider("two", "provides \"tool\" witness=\"/usr/share/tool\"");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    assert!(
        !issues.contains("more than one enabled component"),
        "{issues}"
    );

    provider(
        "two",
        "provides \"tool\" witness=\"/usr/share/tool\" role=\"exclusive\"",
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    assert!(
        issues.contains("`tool` is provided by more than one enabled component"),
        "{issues}"
    );
    assert!(issues.contains("`two` declares it `exclusive`"), "{issues}");
    let _ = std::fs::remove_dir_all(root);
}

const CHECKED_REPO: &str = "schema-version 1\nname \"Checked\"\nbuilds { checked }\n";

fn rooted(manifest: &str) -> String {
    manifest.to_string()
}

fn write_image(root: &std::path::Path, id: &str, text: &str) {
    std::fs::create_dir_all(root.join("components")).expect("the test repository is writable");
    std::fs::write(root.join(format!("components/{id}.kdl")), rooted(text))
        .expect("the test repository is writable");
}

fn written(name: &str, components: &str, manifests: &[(&str, &str)]) -> PathBuf {
    written_on(name, "", components, manifests)
}

fn written_on(name: &str, base: &str, components: &str, manifests: &[(&str, &str)]) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the test repository is writable");
    std::fs::write(root.join("buildc.kdl"), CHECKED_REPO).expect("the test repository is writable");
    write_image(
        &root,
        "checked",
        &format!("schema-version 1\n\nbase-image {{ example }}\n{components}\n"),
    );
    write_base(&root, "fedora", &base.replace("; ", "\n"));
    for (component, manifest) in manifests {
        std::fs::create_dir_all(root.join("components").join(component))
            .expect("the test repository is writable");
        std::fs::write(
            root.join("components")
                .join(component)
                .join("component.kdl"),
            rooted(&format!(
                "schema-version 1\n\ndescription \"Checked\"\ntargets \"fedora\"\n{manifest}\n"
            )),
        )
        .expect("the test repository is writable");
    }
    root
}

fn checked(name: &str, components: &str, manifests: &[(&str, &str)]) -> String {
    let root = written(name, components, manifests);
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    issues
}

fn checked_on(name: &str, base: &str, components: &str, manifests: &[(&str, &str)]) -> String {
    let root = written_on(name, base, components, manifests);
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    issues
}

#[test]
fn a_moving_base_defers_its_version_floor_to_the_build() {
    let issues = checked_on(
        "moving-version",
        "provides \"libostree\" version=\"2025.2\" package=\"libostree-1-1\"",
        "        needs",
        &[("needs", "requires \"libostree\" min=\"2025.3\"")],
    );
    assert!(
        !issues.contains("requires `libostree` at or above"),
        "{issues}"
    );
}

#[test]
fn a_component_builds_after_every_provider_of_what_it_requires() {
    let provider = "provides \"tool\" witness=\"/usr/share/tool\"";
    let root = written(
        "order-every-provider",
        "        consumer\n        one\n        two",
        &[
            ("consumer", "requires \"tool\""),
            ("one", provider),
            ("two", provider),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("one") < at("consumer"), "{plan}");
    assert!(at("two") < at("consumer"), "{plan}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_lone_provider_that_declares_exclusive_is_no_conflict() {
    let issues = checked(
        "exclusive-alone",
        "        solo",
        &[(
            "solo",
            "provides \"tool\" witness=\"/usr/share/tool\" role=\"exclusive\"",
        )],
    );
    assert!(
        !issues.contains("more than one enabled component"),
        "{issues}"
    );
}

#[test]
fn two_keys_of_one_kind_conflict_unless_they_are_the_same_key() {
    let key = |bits: u32| {
        format!(
            "key \"secureboot\" {{\n    generator \"openssl\" profile=\"module-signing\" bits={bits}\n    public \"/usr/share/secureboot/sb_cert.der\" format=\"der\"\n    private \"MOK.priv\"\n}}"
        )
    };
    let components = "        one\n        two";
    let same = checked(
        "same-key",
        components,
        &[("one", &key(4096)), ("two", &key(4096))],
    );
    assert!(!same.contains("more than one enabled component"), "{same}");
    let differ = checked(
        "different-key",
        components,
        &[("one", &key(4096)), ("two", &key(2048))],
    );
    assert!(
        differ.contains("`secureboot-key` is provided by more than one enabled component"),
        "{differ}"
    );
}

#[test]
fn a_requirement_is_met_by_any_provider_that_reaches_it() {
    let provider = "provides \"tool\" witness=\"/usr/share/tool\"";
    let met = checked(
        "requires-any",
        "        consumer\n        one\n        two",
        &[
            ("consumer", "requires \"tool\""),
            ("one", provider),
            ("two", provider),
        ],
    );
    assert!(!met.contains("requires `tool`"), "{met}");
}

fn planned(name: &str, base: &str, components: &str, manifests: &[(&str, &str)]) -> String {
    let root = written_on(name, base, components, manifests);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    plan
}

#[test]
fn an_imported_component_builds_and_records_its_importer() {
    let root = written(
        "imports-builds",
        "        consumer",
        &[
            ("consumer", "requires \"tool\"\nprovider"),
            ("provider", "provides \"tool\" witness=\"/usr/share/tool\""),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("provider") < at("consumer"), "{plan}");
    let flat = squashed(&plan);
    assert!(
        flat.contains(
            r#""met_by":{"tool":{"how":"imported","provider":"provider","by":"consumer"}}"#
        ),
        "{plan}"
    );
    assert!(
        flat.contains(r#""origin":{"how":"imported","by":"consumer"}"#),
        "{plan}"
    );
    assert!(issues.is_empty(), "{issues}");
}

#[test]
fn an_unmet_requirement_fails_while_its_provider_sits_unlisted() {
    let root = written(
        "imports-unlisted",
        "        consumer",
        &[
            ("consumer", "requires \"tool\""),
            ("provider", "provides \"tool\" witness=\"/usr/share/tool\""),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(!plan.contains("\"path\": \"provider\""), "{plan}");
    assert!(
        issues.contains("`consumer` requires `tool` and nothing enabled provides"),
        "{issues}"
    );
    assert!(
        issues.contains("`provider` would satisfy it; add it to this image"),
        "{issues}"
    );
}

#[test]
fn a_fact_the_base_provides_meets_a_requirement() {
    let issues = checked_on(
        "imports-base-fact",
        "; provides \"tool\"",
        "        consumer",
        &[("consumer", "requires \"tool\"")],
    );
    assert!(!issues.contains("requires `tool`"), "{issues}");
}

#[test]
fn a_base_with_no_family_imports_a_component_that_names_one() {
    let root = written_on(
        "imports-no-family",
        "; provider",
        "        consumer",
        &[
            ("consumer", "requires \"tool\""),
            ("provider", "provides \"tool\" witness=\"/usr/share/tool\""),
        ],
    );
    let base = root.join("components/base-image/example/component.kdl");
    let text = std::fs::read_to_string(&base).expect("the test repository is readable");
    assert!(text.contains("\nprovides \"rpm\" \"fedora\""), "{text}");
    std::fs::write(&base, text.replace("\nprovides \"rpm\" \"fedora\"", ""))
        .expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"path\": \"provider\""), "{plan}");
    assert!(!issues.contains("requires `tool`"), "{issues}");
}

fn skipped(root: &std::path::Path) -> Vec<String> {
    let plan = common::json::Json::parse(&buildc::run(Command::Plan, None, root).report.stdout)
        .expect("the plan is a document");
    let image = &common::json::items(&plan, "images")[0];
    let target = &common::json::items(image, "targets")[0];
    common::json::items(target, "skipped")
        .iter()
        .filter_map(|skipped| common::json::text(skipped, "path"))
        .collect()
}

#[test]
fn a_component_that_marks_nothing_builds_over_the_base() {
    let root = written_on(
        "skip-unmarked",
        "; provides \"flatpak\"",
        "        helper",
        &[("helper", "provides \"flatpak\"")],
    );
    let skipped = skipped(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(skipped.is_empty(), "{skipped:?}");
}

#[test]
fn a_component_skips_only_when_every_capability_it_yields_is_present() {
    let root = written_on(
        "skip-partial",
        "; provides \"flatpak\"",
        "        whole\n        partial",
        &[
            ("whole", "provides \"flatpak\" role=\"fallback\""),
            (
                "partial",
                "provides \"flatpak\" role=\"fallback\"\nprovides \"remotes\" role=\"fallback\"",
            ),
        ],
    );
    let skipped = skipped(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(skipped, ["whole"]);
}

#[test]
fn a_removed_capability_is_absent_from_its_remover_onward() {
    let plan = planned(
        "gate-removed",
        "; provides \"flatpak\"",
        "        strip\n        reader",
        &[
            ("strip", "removes \"flatpak\""),
            (
                "reader",
                "on absent=\"flatpak\" { packages \"gated-tool\" }",
            ),
        ],
    );
    assert!(squashed(&plan).contains("gated-tool"), "{plan}");
}

#[test]
fn the_plan_lists_an_image_capability_without_the_removed_names() {
    let plan = planned(
        "plan-capabilities",
        "; provides \"selinux-policy\" \"flatpak\"",
        "        strip",
        &[("strip", "removes \"selinux-policy\"")],
    );
    let squashed = squashed(&plan);
    assert!(
        squashed.contains(r#""capabilities":["base-image","fedora","flatpak","rpm"]"#),
        "{plan}"
    );
}

#[test]
fn a_fallback_steps_aside_for_a_provider_that_is_listed_before_or_after_it() {
    let root = written(
        "skip-order",
        "        early\n        later\n        repeat",
        &[
            ("early", "provides \"tool\" role=\"fallback\""),
            ("later", "provides \"tool\""),
            ("repeat", "provides \"tool\" role=\"fallback\""),
        ],
    );
    let skipped = skipped(&root);
    let graphed: Vec<String> = buildc::run(Command::Graph, None, &root)
        .report
        .parts
        .into_iter()
        .filter_map(|part| match part {
            buildc::emit::Part::Table(table) if table.title == "Skipped" => Some(table.rows),
            _ => None,
        })
        .flatten()
        .map(|(cells, _)| cells[0].clone())
        .collect();
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(skipped, ["early", "repeat"]);
    assert_eq!(graphed, ["early", "repeat"]);
}

#[test]
fn the_first_of_two_fallbacks_builds() {
    let root = written(
        "fallback-two",
        "        one\n        two",
        &[
            ("one", "provides \"tool\" role=\"fallback\""),
            ("two", "provides \"tool\" role=\"fallback\""),
        ],
    );
    let skipped = skipped(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(skipped, ["two"]);
}

#[test]
fn a_fallback_steps_aside_before_the_exclusive_check() {
    let one = [
        ("default", "provides \"source\" role=\"fallback\""),
        ("first", "provides \"source\" role=\"exclusive\""),
        ("second", "provides \"source\" role=\"exclusive\""),
    ];
    let alone = checked(
        "fallback-exclusive",
        "        default\n        first",
        &one[..2],
    );
    assert!(alone.is_empty(), "{alone}");
    let clash = checked(
        "fallback-exclusives",
        "        default\n        first\n        second",
        &one,
    );
    assert!(
        clash.contains("`source` is provided by more than one enabled component")
            && !clash.contains("default"),
        "{clash}"
    );
}

#[test]
fn a_provider_that_the_fallback_lists_itself_does_not_count() {
    let root = written(
        "fallback-own",
        "        default",
        &[
            (
                "default",
                "provides \"tool\" role=\"fallback\"\n\"/part\"\nrequires \"part\"",
            ),
            ("part", "provides \"tool\""),
        ],
    );
    let skipped = skipped(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(skipped.is_empty(), "{skipped:?}");
}

#[test]
fn a_fallback_with_two_capabilities_stays_for_the_one_without_another_provider() {
    let manifests = [
        (
            "default",
            "provides \"tool\" role=\"fallback\"\nprovides \"extra\" role=\"fallback\"",
        ),
        ("tool", "provides \"tool\""),
        ("extra", "provides \"extra\""),
    ];
    for (name, components, expected) in [
        ("fallback-half", "        default\n        tool", &[][..]),
        (
            "fallback-whole",
            "        default\n        tool\n        extra",
            &["default"][..],
        ),
    ] {
        let root = written(name, components, &manifests);
        let skipped = skipped(&root);
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(skipped, expected, "{name}");
    }
}

#[test]
fn a_listed_source_takes_the_place_of_the_default_that_its_parent_lists() {
    for (name, listed) in [
        ("codecs-block", "tools\nmedia {\n    fast\n}"),
        ("codecs-dotted", "tools\nmedia.fast"),
    ] {
        let root = written(
            name,
            listed,
            &[
                ("tools", "provides \"build-environment\""),
                (
                    "media",
                    "free\nrequires \"media-source\"\npackages \"ffmpeg\"",
                ),
                (
                    "media/free",
                    "provides \"media-source\" role=\"fallback\"\npackages \"free-repo\"",
                ),
                (
                    "media/fast",
                    "provides \"media-source\" role=\"exclusive\"\npackages \"fast-repo\"",
                ),
            ],
        );
        let issues = buildc::run(Command::Check, None, &root)
            .problems
            .issues
            .plain();
        let plan = buildc::run(Command::Plan, None, &root).report.stdout;
        let why = buildc::run(Command::Why, Some("media/free"), &root)
            .report
            .stdout;
        let skipped = skipped(&root);
        let _ = std::fs::remove_dir_all(root);
        assert!(issues.is_empty(), "{issues}");
        assert_eq!(skipped, ["media/free"], "{name}");
        let source = plan.find("fast-repo").expect("the source builds");
        let parent = plan.find("ffmpeg").expect("the parent builds");
        assert!(source < parent, "{plan}");
        assert!(
            why.replace('\n', " ")
                .contains("because `media/fast` provides `media-source`"),
            "{why}"
        );
    }
}

#[test]
fn a_requirement_that_a_skipped_fallback_would_meet_names_it() {
    let issues = checked(
        "fallback-required",
        "        default\n        fast",
        &[
            (
                "default",
                "provides \"source\" role=\"fallback\"\nprovides \"repo\"",
            ),
            ("fast", "provides \"source\"\nrequires \"repo\""),
        ],
    );
    let issues = issues.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        issues.contains("`fast` requires `repo` and nothing enabled provides it")
            && issues.contains("`default` would satisfy it. That component is a fallback and does not build because `fast` provides `source`"),
        "{issues}"
    );
}

#[test]
fn a_gate_that_lists_a_provider_in_the_place_of_its_own_fallback_is_refused() {
    let issues = checked(
        "fallback-gate",
        "        default\n        reader",
        &[
            ("default", "provides \"tool\" role=\"fallback\""),
            ("reader", "on \"tool\" { \"/other\" }"),
            ("other", "provides \"tool\""),
        ],
    );
    assert!(
        issues.contains("the gates of `checked` do not settle")
            && issues.contains("a gate reads a capability of the fallback `default`"),
        "{issues}"
    );
}

#[test]
fn a_role_takes_two_values_and_no_other_property_names_it() {
    let issues = checked(
        "role-values",
        "        one\n        two",
        &[
            ("one", "provides \"tool\" role=\"default\""),
            ("two", "provides \"other\" replace=#false"),
        ],
    );
    assert!(
        issues.contains("`default` is not a role")
            && issues.contains("unknown `provides` property `replace`"),
        "{issues}"
    );
}

#[test]
fn a_gate_reads_a_provider_that_another_listed_component_imports() {
    let plan = planned(
        "gate-nested-provider",
        "",
        "        group\n        reader",
        &[
            ("group", "\"/kde\""),
            ("kde", "provides \"graphical-session\""),
            (
                "reader",
                "on \"graphical-session\" { packages \"gated-tool\" }",
            ),
        ],
    );
    assert!(squashed(&plan).contains("gated-tool"), "{plan}");
}

#[test]
fn the_base_is_present_for_the_component_that_lists_it() {
    let root = written(
        "gate-derived-base",
        "",
        &[(
            "ws",
            "\"/base-image/example\"\non \"fedora\" { packages \"gated-tool\" }",
        )],
    );
    write_image(&root, "checked", "schema-version 1\n\nws\n");
    let plan = squashed(&buildc::run(Command::Plan, None, &root).report.stdout);
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("gated-tool"), "{plan}");
    assert!(
        !unwrapped(&issues).contains("builds before the component that provides"),
        "{issues}"
    );
}

#[test]
fn a_component_that_the_base_imports_is_present_for_the_component_that_lists_the_base() {
    let root = written_on(
        "gate-base-import",
        "; \"/stack\"",
        "",
        &[
            ("stack", "provides \"selinux-policy\""),
            (
                "ws",
                "\"/base-image/example\"\non \"selinux-policy\" { packages \"gated-tool\" }",
            ),
        ],
    );
    write_image(&root, "checked", "schema-version 1\n\nws\n");
    let plan = squashed(&buildc::run(Command::Plan, None, &root).report.stdout);
    let why = buildc::run(Command::Why, Some("ws"), &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("gated-tool"), "{plan}");
    assert!(
        why.contains("| `checked` | `on \"selinux-policy\"` | yes | `stack` |"),
        "{why}"
    );
}

#[test]
fn a_gate_in_the_base_reads_the_base_capabilities() {
    let plan = planned(
        "gate-in-base",
        "; on \"fedora\" { \"/tool\" }",
        "",
        &[("tool", "provides \"tool\"")],
    );
    assert!(squashed(&plan).contains(r#""path":"tool""#), "{plan}");
}

#[test]
fn a_removed_name_settles_no_gate() {
    let root = written(
        "gate-why-removed",
        "        early\n        strip\n        later",
        &[
            ("early", "provides \"docker\""),
            ("strip", "removes \"docker\""),
            (
                "later",
                "on \"docker\" { after \"one\"; }\non absent=\"docker\" { after \"two\"; }",
            ),
        ],
    );
    let why = buildc::run(Command::Why, Some("later"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    for row in [
        "| `checked` | `on \"docker\"` | no | nothing provides it |",
        "| `checked` | `on absent=\"docker\"` | yes | nothing provides it |",
    ] {
        assert!(why.contains(row), "{row}\n{why}");
    }
}

#[test]
fn a_gate_never_reads_a_provider_that_its_imports_add_however_deep() {
    let root = written(
        "gate-nested-import",
        "        later",
        &[
            ("later", "on absent=\"docker\" { \"/mid\" }"),
            ("mid", "\"/early\""),
            ("early", "provides \"docker\""),
        ],
    );
    let why = buildc::run(Command::Why, Some("later"), &root)
        .report
        .stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        why.contains("| `checked` | `on absent=\"docker\"` | yes | nothing provides it |"),
        "{why}"
    );
    assert!(!issues.contains("do not settle"), "{issues}");
}

fn builds_helper(name: &str, components: &str, gated: &str) -> bool {
    let plan = planned(
        name,
        "",
        components,
        &[
            ("early", "provides \"docker\""),
            ("later", gated),
            ("helper", ""),
        ],
    );
    squashed(&plan).contains(r#""path":"helper""#)
}

#[test]
fn a_gate_applies_from_the_provider_of_its_capability_onward() {
    let gated = "on \"docker\" { \"/helper\" }";
    assert!(builds_helper(
        "gate-after",
        "        early\n        later",
        gated
    ));
    assert!(!builds_helper(
        "gate-before",
        "        later\n        early",
        gated
    ));
}

#[test]
fn an_absent_gate_applies_until_the_provider_of_its_capability() {
    let gated = "on absent=\"docker\" { \"/helper\" }";
    assert!(!builds_helper(
        "absent-after",
        "        early\n        later",
        gated
    ));
    assert!(builds_helper(
        "absent-before",
        "        later\n        early",
        gated
    ));
}

#[test]
fn why_names_the_component_that_settled_each_gate() {
    let root = written(
        "gate-why",
        "        early\n        later",
        &[
            ("early", "provides \"docker\""),
            (
                "later",
                "on \"docker\" { after \"one\"; }\non absent=\"docker\" { after \"two\"; }\non \"flatpak\" { after \"three\"; }",
            ),
        ],
    );
    let why = buildc::run(Command::Why, Some("later"), &root)
        .report
        .stdout;
    let why_json = buildc::run(Command::WhyJson, Some("later"), &root)
        .report
        .stdout;
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    for row in [
        "| `checked` | `on \"docker\"` | yes | `early` |",
        "| `checked` | `on absent=\"docker\"` | no | `early` |",
        "| `checked` | `on \"flatpak\"` | no | nothing provides it |",
    ] {
        assert!(why.contains(row), "{row}\n{why}");
    }
    assert!(
        squashed(&why_json).contains(
            r#"{"image":"checked","names":["docker"],"absent":false,"included":true,"provider":"early"}"#
        ),
        "{why_json}"
    );
    assert!(
        squashed(&plan)
            .contains(r#"{"names":["docker"],"absent":true,"included":false,"provider":"early"}"#),
        "{plan}"
    );
}

#[test]
fn a_gate_never_reads_a_provider_that_it_adds() {
    // `after "docker"` places `early` before `later`. Without the import rule, the docker that `early` provides would then close the gate that imports `early`.
    let root = written(
        "gate-adds",
        "        later",
        &[
            (
                "later",
                "after \"docker\"\non absent=\"docker\" { \"/early\" }",
            ),
            ("early", "provides \"docker\""),
        ],
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(!issues.contains("do not settle"), "{issues}");
    assert!(squashed(&plan).contains(r#""path":"early""#), "{plan}");
    assert!(
        squashed(&plan)
            .contains(r#"{"names":["docker"],"absent":true,"included":true,"provider":null}"#),
        "{plan}"
    );
}

#[test]
fn a_requirement_never_keeps_a_skipped_component() {
    let root = written_on(
        "skip-by-path",
        "; provides \"flatpak\"",
        "        consumer\n        helper",
        &[
            ("consumer", "requires \"helper\""),
            ("helper", "provides \"flatpak\" role=\"fallback\""),
        ],
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        issues.contains("`consumer` requires `helper` and nothing enabled provides"),
        "{issues}"
    );
    assert!(
        squashed(&plan).contains(
            r#""skipped":[{"path":"helper","by":[{"capability":"flatpak","provider":"base-image/example"}]}]"#
        ),
        "{plan}"
    );
}

#[test]
fn a_component_meets_a_requirement_for_its_own_path() {
    let components = "        consumer\n        helper";
    let manifests = [("consumer", "requires \"helper\""), ("helper", "")];
    let issues = checked("closure-self-checked", components, &manifests);
    assert!(!issues.contains("requires `helper`"), "{issues}");
    let plan = planned("closure-self", "", components, &manifests);
    assert!(
        squashed(&plan).contains(r#""met_by":{"helper":{"how":"listed","provider":"helper"}}"#),
        "{plan}"
    );
}

#[test]
fn a_declared_name_meets_its_ancestor_and_a_component_path_does_not() {
    // The test base provides `rpm`. The hierarchy uses `pkg` because no other component provides it.
    let declared = checked(
        "hierarchy-declared",
        "        consumer\n        manager",
        &[
            ("consumer", "requires \"pkg\""),
            ("manager", "provides \"pkg/dnf5\""),
        ],
    );
    assert!(!declared.contains("requires `pkg`"), "{declared}");

    let pathed = checked(
        "hierarchy-path",
        "        consumer\n        pkg {\n            dnf5\n        }",
        &[("consumer", "requires \"pkg\""), ("pkg/dnf5", "")],
    );
    assert!(
        pathed.contains("`consumer` requires `pkg` and nothing enabled provides"),
        "{pathed}"
    );
}

#[test]
fn two_unlisted_candidates_fail_naming_both() {
    let provider = "provides \"tool\" witness=\"/usr/share/tool\"";
    let root = written(
        "closure-ambiguous",
        "        consumer",
        &[
            ("consumer", "requires \"tool\""),
            ("one", provider),
            ("two", provider),
        ],
    );
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(root);
    let issues = run.problems.issues.plain();
    assert!(
        issues.contains("`consumer` requires `tool` and nothing enabled provides"),
        "{issues}"
    );
    assert!(
        issues.contains("`one` and `two` each provide it"),
        "{issues}"
    );
}

#[test]
fn a_base_import_builds_in_the_image() {
    let plan = planned(
        "imports-base",
        "; provider",
        "        consumer",
        &[
            ("consumer", "requires \"tool\""),
            ("provider", "provides \"tool\" witness=\"/usr/share/tool\""),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""origin":{"how":"imported","by":"base-image/example"}"#),
        "{plan}"
    );
}

fn merged(name: &str, components: &str, manifests: &[(&str, &str)]) -> String {
    let root = written(name, components, manifests);
    let run = buildc::run(Command::Plan, None, &root);
    let _ = std::fs::remove_dir_all(root);
    let issues = run.problems.issues.plain();
    assert!(issues.is_empty(), "{issues}");
    run.report.stdout
}

#[test]
fn the_image_value_replaces_the_value_of_a_component_it_lists() {
    let plan = merged(
        "merge-image-nearest",
        "        one\n        runtime { driver \"btrfs\"; }",
        &[("one", "runtime { driver \"vfs\"; }"), ("runtime", RUNTIME)],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_DRIVER":"btrfs"}"#),
        "{plan}"
    );
}

#[test]
fn a_nearer_value_wins_whichever_importer_is_read_first() {
    let plan = merged(
        "merge-read-order",
        "        inner\n        outer",
        &[
            ("inner", "runtime { driver \"vfs\"; }"),
            ("outer", "inner\nruntime { driver \"btrfs\"; }"),
            ("runtime", RUNTIME),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_DRIVER":"btrfs"}"#),
        "{plan}"
    );
}

#[test]
fn an_option_at_null_reaches_the_layer_as_no_variable() {
    let flag = "option \"flag\" type=\"string\" optional=#true";
    let unset = merged("null-unset", "        tool", &[("tool", flag)]);
    let set = merged(
        "null-set",
        "        tool { flag \"x\"; }",
        &[("tool", flag)],
    );
    assert!(squashed(&unset).contains(r#""options":{}"#), "{unset}");
    assert!(
        squashed(&set).contains(r#""options":{"OPT_FLAG":"x"}"#),
        "{set}"
    );
}

#[test]
fn a_list_at_null_takes_its_first_value_and_null_clears_a_list() {
    let taken = merged(
        "null-list-append",
        "        flatpak { apps \"b\"; }",
        &[("flatpak", "option \"apps\" type=\"list\" optional=#true")],
    );
    let cleared = merged(
        "null-list-clear",
        "        flatpak { apps #null; }",
        &[("flatpak", APPS)],
    );
    assert!(
        squashed(&taken).contains(r#""options":{"OPT_APPS":"b"}"#),
        "{taken}"
    );
    assert!(squashed(&cleared).contains(r#""options":{}"#), "{cleared}");
}

#[test]
fn a_bool_option_refuses_null() {
    let root = written(
        "null-bool",
        "        tool { lit #null; }",
        &[("tool", "option \"lit\" type=\"bool\" { default #false; }")],
    );
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("takes #true or #false and never #null"),
        "{said}"
    );
}

#[test]
fn an_option_declaration_refuses_each_form_of_a_missing_value_but_optional() {
    for (option, said_part) in [
        (
            "option \"on\" type=\"bool\" optional=#true",
            "is never optional because it is a bool",
        ),
        (
            "option \"v\" type=\"string\" optional=#true { default \"1\"; }",
            "declares a `default`",
        ),
        (
            "option \"v\" type=\"string\" { default #null; }",
            "the `default` of option `v` is #null",
        ),
        (
            "option \"v\" type=\"string\"",
            "option `v` declares no `default`",
        ),
    ] {
        let name = format!("optional-{}", said_part.replace(['`', ' ', ','], "-"));
        let root = written(&name, "        tool", &[("tool", option)]);
        let said = problems(&root);
        let _ = std::fs::remove_dir_all(root);
        assert!(said.contains(said_part), "{said_part}: {said}");
    }
}

#[test]
fn an_empty_list_default_is_a_declared_default() {
    let root = written(
        "optional-empty-list",
        "        tool",
        &[("tool", "option \"apps\" type=\"list\" { default; }")],
    );
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(!said.contains("declares no `default`"), "{said}");
}

#[test]
fn a_package_that_reads_an_option_at_null_is_refused() {
    let root = written(
        "null-package",
        "        tool",
        &[(
            "tool",
            "option \"version\" type=\"string\" optional=#true\npackages \"firefox={version}\"",
        )],
    );
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(said.contains("`version` holds no value"), "{said}");
}

const APPS: &str = "option \"apps\" type=\"list\" { default \"a\"; }";

#[test]
fn a_list_appends_to_its_default_and_a_remove_takes_a_value_out() {
    let plan = merged(
        "merge-list",
        "        one\n        flatpak { apps \"c\" { remove \"a\"; }; }",
        &[("one", "flatpak { apps \"b\"; }"), ("flatpak", APPS)],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_APPS":"bc"}"#),
        "{plan}"
    );
}

#[test]
fn a_block_of_removes_alone_sets_a_list() {
    let plan = merged(
        "merge-remove-only",
        "        flatpak { apps { remove \"a\"; }; }",
        &[("flatpak", APPS)],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_APPS":""}"#),
        "{plan}"
    );
}

#[test]
fn a_remove_of_a_value_the_list_does_not_hold_is_refused() {
    let issues = checked(
        "merge-remove-absent",
        "        flatpak { apps { remove \"z\"; }; }",
        &[("flatpak", APPS)],
    );
    assert!(
        issues.contains("`checked` removes \"z\" from `apps` on `flatpak`, which does not hold it"),
        "{issues}"
    );
}

#[test]
fn a_remove_of_a_string_value_is_refused() {
    let issues = checked(
        "merge-remove-string",
        "        runtime { driver { remove \"overlay\"; }; }",
        &[("runtime", RUNTIME)],
    );
    assert!(issues.contains("which is no list"), "{issues}");
}

#[test]
fn a_value_that_lists_both_siblings_settles_their_clash() {
    let plan = merged(
        "merge-settled-clash",
        "        one\n        two\n        runtime { driver \"zfs\"; }",
        &[
            ("one", "runtime { driver \"vfs\"; }"),
            ("two", "runtime { driver \"btrfs\"; }"),
            ("runtime", RUNTIME),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_DRIVER":"zfs"}"#),
        "{plan}"
    );
}

#[test]
fn two_siblings_appending_different_values_fail_naming_both() {
    let issues = checked(
        "merge-list-siblings",
        "        one\n        two\n        flatpak { apps \"d\"; }",
        &[
            ("one", "flatpak { apps \"b\"; }"),
            ("two", "flatpak { apps \"c\"; }"),
            ("flatpak", APPS),
        ],
    );
    assert!(
        issues.contains("`one` and `two` set different values for option `apps` of `flatpak`"),
        "{issues}"
    );
}

#[test]
fn two_siblings_appending_one_value_append_it_once() {
    let plan = merged(
        "merge-list-agree",
        "        one\n        two",
        &[
            ("one", "flatpak { apps \"b\"; }"),
            ("two", "flatpak { apps \"b\"; }"),
            ("flatpak", APPS),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_APPS":"ab"}"#),
        "{plan}"
    );
}

#[test]
fn two_siblings_setting_different_options_both_apply() {
    let plan = merged(
        "merge-two-options",
        "        one\n        two",
        &[
            ("one", "runtime { driver \"vfs\"; }"),
            ("two", "runtime { privilege \"rootless\"; }"),
            (
                "runtime",
                &format!(
                    "{RUNTIME}\noption \"privilege\" type=\"string\" {{ default \"rootful\"; }}"
                ),
            ),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_DRIVER":"vfs","OPT_PRIVILEGE":"rootless"}"#),
        "{plan}"
    );
}

#[test]
fn the_image_variant_replaces_the_variant_of_a_component_it_lists() {
    let plan = merged(
        "merge-variant",
        "        one\n        runtime variant=\"large\"",
        &[
            ("one", "runtime variant=\"small\""),
            (
                "runtime",
                &format!(
                    "{RUNTIME}\nvariant \"small\" {{ set \"driver\" \"vfs\"; }}\nvariant \"large\" {{ set \"driver\" \"btrfs\"; }}\ndefault-variant \"small\""
                ),
            ),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_DRIVER":"btrfs"}"#),
        "{plan}"
    );
}

#[test]
fn the_default_variant_sets_its_options_when_the_entry_selects_none() {
    let plan = planned(
        "variant-default",
        "",
        "        runtime",
        &[(
            "runtime",
            "option \"driver\" type=\"string\" { default \"overlay\"; }\nvariant \"small\" { set \"driver\" \"vfs\"; }\nvariant \"large\" { set \"driver\" \"btrfs\"; }\ndefault-variant \"small\"",
        )],
    );
    let plan = squashed(&plan);
    assert!(plan.contains(r#""variant":"small""#), "{plan}");
    assert!(plan.contains(r#""variant-default":true"#), "{plan}");
    assert!(plan.contains(r#""OPT_DRIVER":"vfs""#), "{plan}");
}

#[test]
fn a_nearer_variant_beats_a_farther_explicit_value() {
    let plan = planned(
        "variant-near",
        "",
        "        one\n        runtime variant=\"near\"",
        &[
            ("one", "runtime { driver \"far\"; }"),
            (
                "runtime",
                "option \"driver\" type=\"string\" { default \"overlay\"; }\nvariant \"near\" { set \"driver\" \"near\"; }\nvariant \"far\" { set \"driver\" \"far\"; }\ndefault-variant \"far\"",
            ),
        ],
    );
    let plan = squashed(&plan);
    assert!(plan.contains(r#""OPT_DRIVER":"near""#), "{plan}");
}

#[test]
fn a_same_entry_value_beats_the_variant_it_selects() {
    let plan = planned(
        "variant-same",
        "",
        "        runtime variant=\"near\" { driver \"explicit\"; }",
        &[(
            "runtime",
            "option \"driver\" type=\"string\" { default \"overlay\"; }\nvariant \"near\" { set \"driver\" \"near\"; }\ndefault-variant \"near\"",
        )],
    );
    let plan = squashed(&plan);
    assert!(plan.contains(r#""OPT_DRIVER":"explicit""#), "{plan}");
}

#[test]
fn a_component_with_variants_needs_a_default() {
    let issues = checked(
        "variant-no-default",
        "        runtime",
        &[("runtime", "variant \"lean\" { }")],
    );
    assert!(
        issues.contains("declares variants but no `default-variant`"),
        "{issues}"
    );
}

#[test]
fn a_default_variant_names_a_declared_variant() {
    let issues = checked(
        "variant-bad-default",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"other\"")],
    );
    assert!(
        issues.contains("names `other` as its default variant, which it does not declare"),
        "{issues}"
    );
}

#[test]
fn an_option_segment_with_no_segment_above_it_is_refused() {
    let issues = checked(
        "option-child-refused",
        "        consumer",
        &[(
            "consumer",
            "option \"repo\" type=\"string\" { default \"fast\"; }\n\"{repo}\"",
        )],
    );
    assert!(issues.contains("is not a component path"), "{issues}");
    assert!(!issues.contains("quoted `{option}`"), "{issues}");
}

#[test]
fn a_variant_directory_that_no_variant_declares_is_refused() {
    let root = written(
        "variant-orphan",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    std::fs::create_dir_all(root.join("components/runtime/variants/ghost"))
        .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        issues.contains("holds `variants/ghost`, which is not a declared variant"),
        "{issues}"
    );
}

#[test]
fn a_non_directory_under_variants_is_ignored() {
    let root = written(
        "variant-gitkeep",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let at = root.join("components/runtime/variants");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join(".gitkeep"), "").expect("the test repository is writable");
    let issues = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(!issues.contains(".gitkeep"), "{issues}");
}

#[test]
fn a_variant_that_holds_a_manifest_is_refused() {
    let root = written(
        "variant-manifest",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let dir = root.join("components/runtime/variants/lean");
    std::fs::create_dir_all(&dir).expect("the test repository is writable");
    std::fs::write(dir.join("component.kdl"), "schema-version 1\n")
        .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.contains("holds a manifest"), "{issues}");
}

#[test]
fn an_unselected_variant_still_must_hold_content_only() {
    let root = written(
        "variant-unselected-manifest",
        "        runtime",
        &[(
            "runtime",
            "variant \"lean\" { }\nvariant \"fat\" { }\ndefault-variant \"lean\"",
        )],
    );
    let dir = root.join("components/runtime/variants/fat");
    std::fs::create_dir_all(&dir).expect("the test repository is writable");
    std::fs::write(dir.join("component.kdl"), "schema-version 1\n")
        .expect("the test repository is writable");
    let issues = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        issues.contains("variant `fat`") && issues.contains("holds a manifest"),
        "{issues}"
    );
}

#[test]
fn a_variant_directory_replaces_the_component_file_it_names() {
    let root = written(
        "variant-content",
        "        runtime variant=\"lean\"",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    for (dir, text) in [
        ("components/runtime/files/etc", "component"),
        ("components/runtime/variants/lean/files/etc", "variant"),
    ] {
        let at = root.join(dir);
        std::fs::create_dir_all(&at).expect("the test repository is writable");
        std::fs::write(at.join("example.conf"), text).expect("the test repository is writable");
    }
    let run = buildc::run(Command::Plan, None, &root);
    let copy = run
        .copies
        .iter()
        .find(|copy| {
            copy.path
                .ends_with("components/runtime/files/etc/example.conf")
        })
        .expect("the component's overlay is copied");
    let written = String::from_utf8(copy.bytes.clone()).expect("the overlay is text");
    let plan = run.report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(written, "variant");
    assert!(plan.contains("\"overlay_overridden\": []"), "{plan}");
}

#[test]
fn a_variant_overlay_is_indexed_and_may_override_an_earlier_component() {
    let root = written(
        "variant-overlay-index",
        "        earlier\n        runtime",
        &[
            ("earlier", ""),
            (
                "runtime",
                "overrides \"/etc/example.conf\"\nvariant \"lean\" { }\ndefault-variant \"lean\"",
            ),
        ],
    );
    for (dir, text) in [
        ("components/earlier/files/etc", "earlier"),
        ("components/runtime/variants/lean/files/etc", "variant"),
    ] {
        let at = root.join(dir);
        std::fs::create_dir_all(&at).expect("the test repository is writable");
        std::fs::write(at.join("example.conf"), text).expect("the test repository is writable");
    }
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        !issues.contains("overrides `/etc/example.conf`, which no earlier component ships"),
        "{issues}"
    );
    assert!(
        plan.contains("\"/etc/example.conf\": \"runtime\""),
        "{plan}"
    );
}

#[test]
fn a_variant_that_adds_files_reaches_the_image() {
    let root = written(
        "variant-adds-files",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let at = root.join("components/runtime/variants/lean/files/etc");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("example.conf"), "variant").expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let containerfile = files_named(&run, "Containerfile");
    let copy = run
        .copies
        .iter()
        .find(|copy| {
            copy.path
                .ends_with("components/runtime/files/etc/example.conf")
        })
        .expect("the variant's file is copied");
    let written = String::from_utf8(copy.bytes.clone()).expect("the overlay is text");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        containerfile.contains("COPY --from=ctx /generated/checked/components/runtime/files/ /"),
        "{containerfile}"
    );
    assert_eq!(written, "variant");
}

#[test]
fn a_variant_ships_a_declared_path_in_place_of_the_component() {
    let root = written(
        "variant-declared",
        "        runtime",
        &[(
            "runtime",
            "script \"rpm/component.sh\"\nfiles \"rpm/files\"\nvariant \"lean\" { }\ndefault-variant \"lean\"",
        )],
    );
    for (dir, file, text) in [
        (
            "components/runtime/rpm/files/etc",
            "example.conf",
            "component",
        ),
        ("components/runtime/rpm", "component.sh", "echo component\n"),
        (
            "components/runtime/variants/lean/rpm/files/etc",
            "example.conf",
            "variant",
        ),
        (
            "components/runtime/variants/lean/rpm",
            "component.sh",
            "echo variant\n",
        ),
    ] {
        let at = root.join(dir);
        std::fs::create_dir_all(&at).expect("the test repository is writable");
        std::fs::write(at.join(file), text).expect("the test repository is writable");
    }
    let run = buildc::run(Command::Generate, None, &root);
    let script = files_named(&run, "components/runtime.sh");
    let containerfile = files_named(&run, "Containerfile");
    let copied = |ending: &str| {
        run.copies
            .iter()
            .find(|copy| copy.path.ends_with(ending))
            .map(|copy| String::from_utf8_lossy(&copy.bytes).into_owned())
            .unwrap_or_else(|| panic!("{ending} is not copied"))
    };
    let (conf, sourced) = (
        copied("components/runtime/rpm/files/etc/example.conf"),
        copied("components/runtime/rpm/component.sh"),
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(
        script.contains("source /ctx/components/runtime/rpm/component.sh"),
        "{script}"
    );
    assert!(
        containerfile
            .contains("COPY --from=ctx /generated/checked/components/runtime/rpm/files/ /"),
        "{containerfile}"
    );
    assert_eq!(
        (conf.as_str(), sourced.as_str()),
        ("variant", "echo variant\n")
    );
}

#[test]
fn a_variant_that_adds_a_component_script_runs_it() {
    let root = written(
        "variant-adds-script",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let at = root.join("components/runtime/variants/lean");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("component.sh"), "echo variant\n")
        .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let script = files_named(&run, "components/runtime.sh");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        script.contains("source /ctx/components/runtime/component.sh"),
        "{script}"
    );
}

#[test]
fn a_variant_that_adds_a_package_script_runs_it() {
    let root = written(
        "variant-adds-packages",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let at = root.join("components/runtime/variants/lean");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("packages.sh"), "echo variant\n")
        .expect("the test repository is writable");
    std::fs::write(at.join("repo.sh"), "echo repo\n").expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let script = files_named(&run, "components/runtime.sh");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        script.contains("source /ctx/components/runtime/packages.sh"),
        "{script}"
    );
    assert!(
        script.contains("source /ctx/components/runtime/repo.sh"),
        "{script}"
    );
}

#[test]
fn a_variant_that_adds_a_policy_file_installs_it() {
    let root = written(
        "variant-adds-policy",
        "        runtime",
        &[(
            "runtime",
            "provides \"selinux-policy\"\nvariant \"lean\" { }\ndefault-variant \"lean\"",
        )],
    );
    let at = root.join("components/runtime/variants/lean/selinux");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("policy.te"), "policy\n").expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let script = files_named(&run, "components/runtime.sh");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        script.contains("cp /ctx/components/runtime/selinux/policy.te"),
        "{script}"
    );
}

#[test]
fn a_variant_that_adds_a_collected_file_collects_it() {
    let root = written(
        "variant-adds-collected",
        "        runtime",
        &[(
            "runtime",
            "collects \"justfile.inc\" into=\"/usr/share/justfile\" priority=500\nvariant \"lean\" { }\ndefault-variant \"lean\"",
        )],
    );
    let at = root.join("components/runtime/variants/lean");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("justfile.inc"), "variant\n").expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let run = buildc::run(Command::Generate, None, &root);
    let copy = run
        .copies
        .iter()
        .find(|copy| copy.path.ends_with("components/runtime/justfile.inc"))
        .is_some();
    let finalize = files_named(&run, "finalize.sh");
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"file\": \"justfile.inc\""), "{plan}");
    assert!(copy, "the variant's collected file is copied");
    assert!(finalize.contains("/usr/share/justfile"), "{finalize}");
}

#[test]
fn a_variant_ships_a_collected_file_at_its_root() {
    let root = written(
        "variant-collected",
        "        runtime",
        &[(
            "runtime",
            "collects \"justfile.inc\" into=\"/usr/share/justfile\" priority=500\nvariant \"lean\" { }\ndefault-variant \"lean\"",
        )],
    );
    let at = root.join("components/runtime/variants/lean");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("justfile.inc"), "variant").expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"file\": \"justfile.inc\""), "{plan}");
}

#[test]
fn a_variant_that_adds_a_finalize_script_runs_it() {
    let root = written(
        "variant-adds-finalize",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let at = root.join("components/runtime/variants/lean");
    std::fs::create_dir_all(&at).expect("the test repository is writable");
    std::fs::write(at.join("finalize.sh"), "echo variant\n")
        .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let finalize = files_named(&run, "finalize.sh");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        finalize.contains("source /ctx/components/runtime/finalize.sh"),
        "{finalize}"
    );
}

#[test]
fn why_reports_the_variant_and_whether_it_is_the_default() {
    let root = written(
        "variant-why",
        "        runtime",
        &[("runtime", "variant \"lean\" { }\ndefault-variant \"lean\"")],
    );
    let why = buildc::run(Command::Why, Some("runtime"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(why.contains("builds variant `lean`, the default."), "{why}");
}

#[test]
fn a_requirement_preference_names_a_held_provider() {
    let plan = planned(
        "prefer-good",
        "",
        "        consumer\n        one\n        two",
        &[
            ("consumer", "requires \"tool\" prefer=\"one\""),
            ("one", "provides \"tool\" witness=\"/usr/share/tool\""),
            ("two", "provides \"tool\" witness=\"/usr/share/tool\""),
        ],
    );
    let plan = squashed(&plan);
    assert!(plan.contains(r#""prefers":{"tool":"one"}"#), "{plan}");
    assert!(
        plan.contains(r#""met_by":{"tool":{"how":"listed","provider":"one"}}"#),
        "{plan}"
    );
}

#[test]
fn a_preference_names_a_component_in_a_declared_local_library() {
    let root = with_libraries(
        "prefer-library",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries default=\"checked-library\" {\n    local {\n        checked-library { source \".\" }\n        tools { source \"components/tools\" }\n    }\n}\n",
        "    base-image { example }\n    tools {\n        apps { store }\n        flat { b }\n    }\n",
        &[
            ("tools/apps/store", "requires \"flatpak\" prefer=\"flat/b\""),
            (
                "tools/flat/b",
                "provides \"flatpak\" witness=\"/usr/share/flatpak\"",
            ),
        ],
    );
    let issues = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
}

#[test]
fn a_preference_that_no_library_holds_is_refused() {
    let issues = checked(
        "prefer-missing",
        "        consumer",
        &[("consumer", "requires \"tool\" prefer=\"absent\"")],
    );
    assert!(
        issues.contains("prefers `absent` for `tool`, which no declared library"),
        "{issues}"
    );
}

#[test]
fn a_preference_that_does_not_provide_the_capability_is_refused() {
    let issues = checked(
        "prefer-other",
        "        consumer\n        one\n        two",
        &[
            ("consumer", "requires \"tool\" prefer=\"two\""),
            ("one", "provides \"tool\" witness=\"/usr/share/tool\""),
            ("two", "provides \"other\""),
        ],
    );
    assert!(
        issues.contains("prefers `two` for `tool`, and `two` does not provide it"),
        "{issues}"
    );
}

#[test]
fn a_preference_path_that_is_not_a_component_path_is_refused() {
    let issues = checked(
        "prefer-path",
        "        consumer",
        &[("consumer", "requires \"tool\" prefer=\"Not/A/Path\"")],
    );
    assert!(
        issues.contains("is not a component path for `prefer`"),
        "{issues}"
    );
}

#[test]
fn a_segment_that_declares_no_signature_wins_over_the_base_node() {
    let root = with_libraries(
        "signed-segment-wins",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "base-image { example signed=#false }\n",
        &[],
    );
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        "schema-version 1\nbase \"example.invalid/base:1\" signed=#true key=\"keys/base.pub\"\nprovides \"rpm\" \"fedora\"\n",
    )
    .expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"signed\": false"), "{plan}");
    assert!(plan.contains("\"verify\": null"), "{plan}");
}

#[test]
fn a_base_segment_records_a_key_hash() {
    let root = with_libraries(
        "base-segment-key-hash",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "    base-image {\n        example signed=#true key=\"keys/base.pub\" key-sha256=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n    }\n",
        &[],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(
        plan.contains(
            "\"key_sha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\""
        ),
        "{plan}"
    );
}

#[test]
fn a_source_composed_base_records_the_trust_root_on_its_base_node() {
    let root = with_libraries(
        "base-node-trust",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "base-image { example }\n",
        &[],
    );
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        "schema-version 1\nbase \"example.invalid/base:1\" signed=#true key=\"keys/base.pub\"\nprovides \"rpm\" \"fedora\"\n",
    )
    .expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"signed\": true"), "{plan}");
    assert!(plan.contains("\"key\": \"keys/base.pub\""), "{plan}");
}

#[test]
fn a_base_reached_through_a_pinned_intermediate_reads_the_pinned_revision() {
    let low = "a".repeat(40);
    let high = "b".repeat(40);
    let repo = format!(
        "schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n"
    );
    let root = with_libraries(
        "base-pinned-intermediate",
        &repo,
        &format!("    minimal library=\"stable\" pin=\"{high}\"\n"),
        &[],
    );
    let publish = |selector: &str, commit: &str, _base: &str, image: &str| {
        let tree = buildc::collection::seed(&root, REMOTE, selector, commit)
            .expect("the test cache is writable");
        std::fs::write(
            tree.join("buildc.kdl"),
            "schema-version 1\nname \"Upstream\"\n",
        )
        .expect("the test cache is writable");
        let dir = tree.join("components/minimal");
        std::fs::create_dir_all(&dir).expect("the test cache is writable");
        std::fs::write(
            dir.join("component.kdl"),
            format!(
                "schema-version 1\nbase \"example.invalid/{image}:1\"\nprovides \"rpm\" \"fedora\"\n"
            ),
        )
        .expect("the test cache is writable");
    };
    publish("v1", &low, "old", "old");
    publish(&high, &high, "new", "new");
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("example.invalid/new:1"), "{plan}");
    assert!(!plan.contains("example.invalid/old:1"), "{plan}");
}

#[test]
fn a_base_derived_component_records_its_trust_root() {
    let root = with_libraries(
        "base-derived-trust",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "base \"example.invalid/base:1\" signed=#true key=\"keys/base.pub\" key-sha256=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\nprovides \"rpm\" \"fedora\"\noci-labels { keywords \"owned\" }\n",
        &[],
    );
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"path\": \"checked\""), "{plan}");
    assert!(plan.contains("\"signed\": true"), "{plan}");
    assert!(plan.contains("\"key\": \"keys/base.pub\""), "{plan}");
    assert!(
        plan.contains(
            "\"key_sha256\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\""
        ),
        "{plan}"
    );
    assert!(
        plan.contains("\"field\": \"keywords\"") && plan.contains("\"component\": \"checked\""),
        "{plan}"
    );
}

#[test]
fn a_component_that_lists_an_image_component_reaches_its_base() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("source-composed");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("components")).expect("the test repository is writable");
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds { dev }\n",
    )
    .expect("the test repository is writable");
    write_base(&root, "fedora", "");
    std::fs::write(
        root.join("components/dev.kdl"),
        rooted("schema-version 1\n\nminimal\n"),
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/minimal.kdl"),
        rooted("schema-version 1\n\ndescription \"Main image\"\noci-labels { keywords \"one\" \"two\"; logo-url \"https://example.org/logo.svg\"; }\nbase-image { example }\nhello\n"),
    )
    .expect("the test repository is writable");
    std::fs::create_dir_all(root.join("components/hello"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/hello/component.kdl"),
        "schema-version 1\n",
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let why = buildc::run(Command::Why, Some("dev"), &root).report.stdout;
    let why_json = buildc::run(Command::WhyJson, Some("dev"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"path\": \"base-image/example\""), "{plan}");
    assert!(plan.contains("\"path\": \"minimal\""), "{plan}");
    assert!(plan.contains("\"path\": \"hello\""), "{plan}");
    assert!(plan.contains("\"description\": \"Main image\""), "{plan}");
    assert!(
        plan.contains("\"keywords\": [\n        \"one\",\n        \"two\""),
        "{plan}"
    );
    assert!(
        plan.contains("\"field\": \"description\"") && plan.contains("\"component\": \"minimal\""),
        "{plan}"
    );
    assert!(why.contains("## The image it builds"), "{why}");
    assert!(
        why.contains("| `description` | `minimal` | Main image |"),
        "{why}"
    );
    assert!(
        why.contains("| `oci-labels { keywords }` | `minimal` | one, two |"),
        "{why}"
    );
    assert!(
        why_json.contains("\"component\": \"minimal\""),
        "{why_json}"
    );
}

#[test]
fn a_winning_conforms_lends_its_allowances() {
    let root = with_libraries(
        "allows-winning-conforms",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "mid\n",
        &[
            (
                "mid",
                "conforms \"stig\" { allow-remediation \"x\" because=\"y\" }\nminimal",
            ),
            ("minimal", "base-image { example }"),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"conforms\": \"stig\""), "{plan}");
    assert!(plan.contains("\"rule\": \"x\""), "{plan}");
}

#[test]
fn a_losing_conforms_does_not_lend_its_allowances() {
    let root = with_libraries(
        "allows-losing-conforms",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "conforms \"standard\"\nmid\n",
        &[
            (
                "mid",
                "conforms \"stig\" { allow-remediation \"x\" because=\"y\" }\nminimal",
            ),
            ("minimal", "base-image { example }"),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"conforms\": \"standard\""), "{plan}");
    assert!(!plan.contains("\"rule\": \"x\""), "{plan}");
}

#[test]
fn an_image_field_on_an_intermediate_component_reaches_the_image() {
    let root = with_libraries(
        "image-fields-intermediate",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        "    mid\n",
        &[
            ("mid", "oci-labels { keywords \"near\" }\nminimal"),
            ("minimal", "base-image { example }"),
        ],
    );
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let why = why_of(&root, "checked");
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(
        plan.contains("\"field\": \"keywords\"") && plan.contains("\"component\": \"mid\""),
        "{plan}"
    );
    assert!(
        why.contains("| `oci-labels { keywords }` | `mid` | near |"),
        "{why}"
    );
}

#[test]
fn a_component_block_brings_the_component_it_names_and_its_children() {
    let root = written(
        "component-block",
        "        \"/hardware\" {\n            nvidia\n        }",
        &[
            ("hardware", "provides \"gpu\""),
            ("hardware/nvidia", "provides \"cuda\""),
        ],
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"path\": \"hardware\""), "{plan}");
    assert!(plan.contains("\"path\": \"hardware/nvidia\""), "{plan}");
}

#[test]
fn a_component_with_its_own_base_builds_in_it() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("base-derived");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("components/derived"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds { derived }\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/derived/component.kdl"),
        rooted("schema-version 1\n\nbase \"example\"\nprovides \"rpm\" \"fedora\"\nhello\n"),
    )
    .expect("the test repository is writable");
    std::fs::create_dir_all(root.join("components/hello"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/hello/component.kdl"),
        "schema-version 1\n",
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"path\": \"derived\""), "{plan}");
    assert!(plan.contains("\"path\": \"hello\""), "{plan}");
}

#[test]
fn why_reports_a_requirement_preference() {
    let root = written(
        "prefer-why",
        "        consumer\n        one\n        two",
        &[
            ("consumer", "requires \"tool\" prefer=\"two\""),
            ("one", "provides \"tool\" witness=\"/usr/share/tool\""),
            ("two", "provides \"tool\" witness=\"/usr/share/tool\""),
        ],
    );
    let why = buildc::run(Command::Why, Some("consumer"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(why.contains("What it prefers"), "{why}");
    assert!(why.contains("| `tool` | `two` |"), "{why}");
}

#[test]
fn why_reports_each_value_a_setter_applies() {
    let root = written(
        "merge-why",
        "        one\n        flatpak { apps \"c\" { remove \"a\"; }; }",
        &[("one", "flatpak { apps \"b\"; }"), ("flatpak", APPS)],
    );
    let why = buildc::run(Command::Why, Some("flatpak"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    for row in [
        "| `checked` | `apps` | `one` | appends \"b\" |",
        "| `checked` | `apps` | `checked` | removes \"a\" |",
        "| `checked` | `apps` | `checked` | appends \"c\" |",
    ] {
        assert!(why.contains(row), "{row}\n{why}");
    }
}

#[test]
fn why_reports_a_nearer_value_that_restates_a_farther_one() {
    let root = written(
        "merge-why-restated",
        "        one\n        runtime { driver \"vfs\"; }",
        &[("one", "runtime { driver \"vfs\"; }"), ("runtime", RUNTIME)],
    );
    let why = buildc::run(Command::Why, Some("runtime"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    for row in [
        "| `checked` | `driver` | `one` | sets \"vfs\" |",
        "| `checked` | `driver` | `checked` | replaces \"vfs\" |",
    ] {
        assert!(why.contains(row), "{row}\n{why}");
    }
}

#[test]
fn a_merged_value_selects_the_part_that_builds() {
    let root = written(
        "merge-part",
        "        one\n        nvidia variant=\"proprietary\"",
        &[
            ("one", "nvidia { modules \"open\"; }"),
            (
                "nvidia",
                "option \"modules\" type=\"string\" { default \"open\"; }\nvariant \"open\" { set \"modules\" \"open\"; }\nvariant \"proprietary\" { set \"modules\" \"proprietary\"; }\ndefault-variant \"open\"",
            ),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        squashed(&plan).contains(r#""OPT_MODULES":"proprietary""#),
        "{plan}"
    );
}

#[test]
fn an_imported_path_no_library_holds_fails_naming_the_importer() {
    let issues = checked(
        "imports-missing",
        "        consumer",
        &[("consumer", "absent")],
    );
    assert!(
        issues.contains("`consumer` lists `absent`, which no library holds"),
        "{issues}"
    );
}

#[test]
fn an_import_cycle_is_refused() {
    let issues = checked(
        "imports-cycle",
        "        one",
        &[("one", "two"), ("two", "one")],
    );
    assert!(
        issues.contains("`one` and `two` import each other in a cycle"),
        "{issues}"
    );
    assert!(!issues.contains("is listed in the image"), "{issues}");
}

#[test]
fn a_self_import_is_named_as_one() {
    let issues = checked("imports-self", "        one", &[("one", "one")]);
    assert!(issues.contains("`one` imports itself"), "{issues}");
}

#[test]
fn an_import_builds_before_the_component_that_imports_it() {
    let plan = planned(
        "imports-order-entry",
        "",
        "        consumer",
        &[("consumer", "provider"), ("provider", "")],
    );
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("provider") < at("consumer"), "{plan}");
}

#[test]
fn an_import_cycle_reached_through_a_second_importer_is_refused() {
    let issues = checked(
        "imports-cycle-second",
        "        a\n        b",
        &[("a", "c"), ("b", "d"), ("c", "d"), ("d", "c")],
    );
    assert!(issues.contains("import each other in a cycle"), "{issues}");
}

#[test]
fn a_setting_from_a_component_that_the_import_reaches_is_dropped() {
    let issues = checked(
        "imports-cycle-reaches",
        "        a\n        b",
        &[
            ("a", "c"),
            ("b", "d"),
            (
                "c",
                "option \"driver\" type=\"string\" { default \"overlay\"; }\nd\n\"{driver}\"",
            ),
            ("d", "c { driver \"vfs\"; }"),
            // overlay exists and vfs does not. If the setting from d applied, then c would list vfs and check would report that no library holds it.
            ("overlay", ""),
        ],
    );
    assert!(issues.contains("import each other in a cycle"), "{issues}");
    assert!(
        !issues.contains("which no library holds"),
        "a setting from an importer that the entry reaches applies: {issues}"
    );
}

#[test]
fn an_import_cycle_names_every_member() {
    let issues = checked(
        "imports-cycle-three",
        "        one",
        &[("one", "two"), ("two", "three"), ("three", "one")],
    );
    assert!(
        issues.contains("`one`, `two` and `three` import each other in a cycle"),
        "{issues}"
    );
}

#[test]
fn a_base_import_builds_before_the_listed_components() {
    let plan = planned(
        "imports-order",
        "; provider",
        "        consumer",
        &[("consumer", ""), ("provider", "")],
    );
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("provider") < at("consumer"), "{plan}");
}

#[test]
fn the_graph_draws_every_importer_and_met_by_names_one() {
    let root = written(
        "imports-graph",
        "        one\n        two",
        &[
            ("one", "requires \"driver\"\nruntime"),
            ("two", "runtime"),
            ("runtime", "provides \"driver\""),
        ],
    );
    let graph = squashed(&buildc::run(Command::GraphJson, None, &root).report.stdout);
    let plan = squashed(&buildc::run(Command::Plan, None, &root).report.stdout);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        graph.contains(r#"{"component":"runtime","by":"one","how":"imports"}"#)
            && graph.contains(r#"{"component":"runtime","by":"two","how":"imports"}"#)
            && graph.contains(r#"{"component":"one","by":"checked","how":"lists"}"#),
        "{graph}"
    );
    assert!(
        plan.contains(r#""met_by":{"driver":{"how":"imported","provider":"runtime","by":"one"}}"#),
        "{plan}"
    );
}

#[test]
fn a_listed_provider_clashes_with_an_exclusive_one_the_base_imports() {
    let exclusive = "provides \"build-environment\" role=\"exclusive\"";
    let issues = checked_on(
        "imports-exclusive",
        "; fedora-env",
        "        deb-env",
        &[("fedora-env", exclusive), ("deb-env", exclusive)],
    );
    assert!(
        issues.contains("more than one enabled component"),
        "{issues}"
    );
}

const RUNTIME: &str = "option \"driver\" type=\"string\" { default \"overlay\"; }";

#[test]
fn an_option_an_importer_passes_reaches_the_imported_component() {
    let plan = planned(
        "imports-passes",
        "",
        "        consumer",
        &[
            ("consumer", "runtime { driver \"vfs\"; }"),
            ("runtime", RUNTIME),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""options":{"OPT_DRIVER":"vfs"}"#),
        "{plan}"
    );
}

#[test]
fn two_importers_passing_one_value_agree() {
    let issues = checked(
        "imports-agree",
        "        one\n        two",
        &[
            ("one", "runtime { driver \"vfs\"; }"),
            ("two", "runtime { driver \"vfs\"; }"),
            ("runtime", RUNTIME),
        ],
    );
    assert!(!issues.contains("set different values"), "{issues}");
}

#[test]
fn a_component_path_reads_an_option_segment() {
    let parts = "option \"module\" type=\"string\" { default \"alpha\"; }\n\"/parts/{module}\"";
    let plan = |name: &str, components: &str| {
        let root = with_parts(name, components, parts);
        let plan = buildc::run(Command::Plan, None, &root).report.stdout;
        let _ = std::fs::remove_dir_all(root);
        plan
    };
    let default = plan("part-default", "parts");
    let chosen = plan("part-chosen", "parts { module \"beta\"; }");
    assert!(
        default.contains("\"path\": \"parts/alpha\"") && !default.contains("parts/beta"),
        "{default}"
    );
    assert!(
        chosen.contains("\"path\": \"parts/beta\"") && !chosen.contains("parts/alpha"),
        "{chosen}"
    );
}

#[test]
fn a_component_path_whose_option_leaves_a_segment_empty_is_refused() {
    let issues = checked(
        "part-empty",
        "        parts",
        &[
            ("parts/alpha", ""),
            ("parts/beta", ""),
            (
                "parts",
                "option \"module\" type=\"string\" { default \"\"; }\n\"/parts/{module}\"",
            ),
        ],
    );
    assert!(
        issues.contains("leaves with an empty segment") && issues.contains("parts/"),
        "{issues}"
    );
}

#[test]
fn a_bool_option_in_a_component_path_is_refused() {
    let issues = checked(
        "part-bool",
        "        parts",
        &[
            ("parts/alpha", ""),
            ("parts/beta", ""),
            (
                "parts",
                "option \"module\" type=\"bool\" { default #true; }\n\"/parts/{module}\"",
            ),
        ],
    );
    assert!(
        issues.contains("`{module}` reads a bool option"),
        "{issues}"
    );
}

#[test]
fn a_component_path_option_in_a_root_file_is_refused() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("root-option-path");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("components/alpha"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Root\"\nbuilds { root \"./root\" }\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("root.kdl"),
        "schema-version 1\noption \"module\" type=\"string\" { default \"alpha\"; }\n\"/{module}\"\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/alpha/component.kdl"),
        "schema-version 1\n",
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        issues.contains("reads an option in a file outside every library"),
        "{issues}"
    );
}

#[test]
fn a_build_value_in_a_component_path_is_refused() {
    let issues = checked(
        "path-build-value",
        "        parts",
        &[("parts/alpha", ""), ("parts", "\"/parts/{image-id}\"")],
    );
    assert!(issues.contains("which is no option"), "{issues}");
}

#[test]
fn a_declared_build_value_name_in_a_component_path_resolves() {
    let root = with_parts(
        "path-declared-image-id",
        "parts",
        "option \"image-id\" type=\"string\" { default \"alpha\"; }\n\"/parts/{image-id}\"",
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"path\": \"parts/alpha\""), "{plan}");
    assert!(
        squashed(&plan).contains(r#""OPT_IMAGE_ID":"alpha""#),
        "{plan}"
    );
}

#[test]
fn two_option_segments_in_one_component_path_are_refused() {
    let issues = checked(
        "path-two-options",
        "        parts",
        &[
            ("parts/alpha", ""),
            ("parts/beta", ""),
            (
                "parts",
                "option \"first\" type=\"string\" { default \"alpha\"; }\noption \"second\" type=\"string\" { default \"beta\"; }\n\"/parts/{first}/{second}\"",
            ),
        ],
    );
    assert!(
        issues.contains("reads more than one `{option}` segment"),
        "{issues}"
    );
}

#[test]
fn a_partial_brace_segment_is_not_a_component_path() {
    let issues = checked(
        "path-partial-brace",
        "        parts",
        &[("parts/alpha", ""), ("parts", "\"/parts/{module}x\"")],
    );
    assert!(issues.contains("is not a component path"), "{issues}");
}

#[test]
fn an_option_value_that_climbs_is_not_a_component_path() {
    let issues = checked(
        "path-climb",
        "        parts",
        &[
            ("parts/alpha", ""),
            (
                "parts",
                "option \"module\" type=\"string\" { default \"..\"; }\n\"/parts/{module}\"",
            ),
        ],
    );
    assert!(issues.contains("no library holds"), "{issues}");
}

#[test]
fn a_missing_option_in_a_component_path_is_refused() {
    let issues = checked(
        "path-missing-option",
        "        parts",
        &[("parts/alpha", ""), ("parts", "\"/parts/{missing}\"")],
    );
    assert!(
        issues.contains("`{missing}` names no option of this component"),
        "{issues}"
    );
}

#[test]
fn a_list_option_in_a_component_path_is_refused() {
    let issues = checked(
        "path-list-option",
        "        parts",
        &[
            ("parts/alpha", ""),
            (
                "parts",
                "option \"modules\" type=\"list\" { default \"alpha\"; }\n\"/parts/{modules}\"",
            ),
        ],
    );
    assert!(issues.contains("reads a list option"), "{issues}");
}

#[test]
fn a_nested_block_under_an_option_path_sets_an_option() {
    let root = written(
        "path-nested-option",
        "        parts",
        &[
            ("parts/alpha", "option \"size\" type=\"string\" { default \"small\"; }"),
            ("parts/beta", ""),
            (
                "parts",
                "option \"module\" type=\"string\" { default \"alpha\"; }\n\"/parts/{module}\" { size \"large\"; }",
            ),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"path\": \"parts/alpha\""), "{plan}");
    assert!(squashed(&plan).contains(r#""OPT_SIZE":"large""#), "{plan}");
}

fn with_parts(name: &str, components: &str, parts: &str) -> PathBuf {
    let root = written(name, components, &[("parts/alpha", ""), ("parts/beta", "")]);
    std::fs::create_dir_all(root.join("components/parts"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/parts/component.kdl"),
        format!("schema-version 1\n\ntargets \"fedora\"\n{parts}\n"),
    )
    .expect("the test repository is writable");
    root
}

#[test]
fn a_part_is_no_cycle_with_the_component_that_lists_it() {
    let root = with_parts("part-order", "        parts", "alpha");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
}

#[test]
fn a_standalone_file_is_a_component_and_a_second_manifest_is_refused() {
    let root = written("standalone-file", "        tools", &[]);
    std::fs::write(
        root.join("components/tools.kdl"),
        "schema-version 1\n\ntargets \"fedora\"\npackages \"htop\"\n",
    )
    .expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    std::fs::create_dir_all(root.join("components/tools"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/tools/component.kdl"),
        "schema-version 1\n",
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"path\": \"tools\""), "{plan}");
    assert!(plan.contains("htop"), "{plan}");
    assert!(issues.contains("`tools` has two manifests"), "{issues}");
}

#[test]
fn an_image_field_below_a_dependency_is_refused() {
    let issues = checked(
        "field-below-build",
        "        tools",
        &[("tools", "conforms \"standard\"")],
    );
    assert!(
        issues
            .contains("`tools` sets `conforms`. Only the image or its base chain takes that field"),
        "{issues}"
    );
}

#[test]
fn the_component_nearest_the_build_sets_each_image_field() {
    let root = with_libraries(
        "field-nearest",
        &tools_repo(),
        "    mid\n",
        &[
            (
                "mid",
                "description \"Nearer\"\n    minimal\n",
            ),
            (
                "minimal",
                "description \"Farther\"\noci-labels { logo-url \"https://example.org/farther.svg\"; }\n    base-image { example }\n",
            ),
        ],
    );
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let why = why_of(&root, "checked");
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"description\": \"Nearer\""), "{plan}");
    assert!(
        plan.contains("\"logo_url\": \"https://example.org/farther.svg\""),
        "{plan}"
    );
    assert!(
        plan.contains("\"field\": \"description\"") && plan.contains("\"component\": \"mid\""),
        "{plan}"
    );
    assert!(
        plan.contains("\"field\": \"logo-url\"") && plan.contains("\"component\": \"minimal\""),
        "{plan}"
    );
    assert!(why.contains("| `description` | `mid` | Nearer |"), "{why}");
    assert!(
        why.contains("| `oci-labels { logo-url }` | `minimal` | https://example.org/farther.svg |"),
        "{why}"
    );
}

#[test]
fn a_component_directory_name_with_a_dot_is_refused() {
    let root = written("dotted-dir", "        one", &[("foo.bar", ""), ("one", "")]);
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("`foo.bar` is not a component path"),
        "{found}"
    );
    assert!(found.contains("may not contain one"), "{found}");
}

#[test]
fn a_dotted_name_is_the_short_form_of_nested_nodes() {
    let manifests = [
        ("holder", "provides \"holder\""),
        (
            "holder/inner",
            "requires \"holder\"\noption \"size\" type=\"string\" { default \"1\"; }",
        ),
        ("holder/inner/deep", ""),
        ("folder/inner", ""),
        ("tools/apps", ""),
        (
            "tools/apps/editor",
            "option \"size\" type=\"string\" { default \"1\"; }",
        ),
    ];
    let planned = |image: &str| {
        let root = with_libraries(
            "dotted-short-form",
            &tools_repo(),
            &format!("{BASE}{image}"),
            &manifests,
        );
        let issues = problems(&root);
        let plan = buildc::run(Command::Plan, None, &root).report.stdout;
        let _ = std::fs::remove_dir_all(root);
        assert!(issues.is_empty(), "{image}: {issues}");
        plan
    };
    for (dotted, nested, listed) in [
        (
            "holder.inner\n",
            "holder { inner }\n",
            &["holder", "holder/inner"][..],
        ),
        ("folder.inner\n", "folder { inner }\n", &["folder/inner"]),
        (
            "holder.inner { size \"2\"; }\n",
            "holder { inner { size \"2\"; }; }\n",
            &["holder", "holder/inner"],
        ),
        (
            "holder.inner { deep; }\n",
            "holder { inner { deep; }; }\n",
            &["holder", "holder/inner", "holder/inner/deep"],
        ),
        (
            "holder.inner.deep\n",
            "holder { inner { deep; }; }\n",
            &["holder", "holder/inner", "holder/inner/deep"],
        ),
        (
            "apps.editor library=\"tools\" { size \"2\"; }\n",
            "apps library=\"tools\" { editor { size \"2\"; }; }\n",
            &["apps", "apps/editor"],
        ),
        (
            "holder.local { requires \"holder\"; }\n",
            "holder { local { requires \"holder\"; }; }\n",
            &["holder", "holder/local"],
        ),
        (
            "\"/holder\" { inner.deep; }\n",
            "\"/holder\" { inner { deep; }; }\n",
            &["holder", "holder/inner", "holder/inner/deep"],
        ),
    ] {
        let plan = planned(dotted);
        assert_eq!(plan, planned(nested), "{dotted}");
        for path in listed {
            assert!(
                plan.contains(&format!("\"path\": \"{path}\"")),
                "{path} in {dotted}: {plan}"
            );
        }
    }
}

#[test]
fn two_dotted_names_with_one_parent_list_it_once() {
    let root = written(
        "dotted-siblings",
        "holder.one\nholder.two",
        &[("holder", ""), ("holder/one", ""), ("holder/two", "")],
    );
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(issues, "");
    assert_eq!(plan.matches("\"path\": \"holder\"").count(), 1, "{plan}");
}

#[test]
fn a_library_component_lists_the_same_paths_in_both_forms() {
    let listed = |name: &str, source: &str| -> Vec<String> {
        let media = format!("option \"repo\" type=\"string\" {{ default \"one\"; }}\n{source}");
        let root = written(
            name,
            "media",
            &[
                ("media", media.as_str()),
                ("media/sub", ""),
                ("media/sub/leaf", ""),
                ("sources/one", ""),
            ],
        );
        let issues = problems(&root);
        let plan = buildc::run(Command::Plan, None, &root).report.stdout;
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(issues, "", "{source}");
        plan.lines()
            .filter_map(|line| line.trim().strip_prefix("\"path\": "))
            .map(str::to_string)
            .collect()
    };
    for (case, dotted, nested, path) in [
        ("own", "sub.leaf", "sub { leaf; }", "media/sub/leaf"),
        ("root", "sources.one", "sources { one; }", "sources/one"),
        (
            "option",
            "\"sources.{repo}\"",
            "sources { \"{repo}\"; }",
            "sources/one",
        ),
    ] {
        let short = listed(&format!("library-form-dotted-{case}"), dotted);
        assert!(
            short
                .iter()
                .any(|line| line.contains(&format!("\"{path}\""))),
            "{path}: {short:?}"
        );
        assert_eq!(
            short,
            listed(&format!("library-form-nested-{case}"), nested),
            "{dotted}"
        );
    }
}

#[test]
fn a_bare_child_of_the_image_reads_from_the_library_root() {
    let root = written("image-relative", "", &[("extras", "")]);
    let image = root.join("components/checked.kdl");
    let text = std::fs::read_to_string(&image).expect("the image file is written");
    std::fs::write(&image, format!("{text}extras\n")).expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"path\": \"extras\""), "{plan}");
}

#[test]
fn the_image_files_own_content_builds_as_its_component() {
    let root = written(
        "image-content",
        "        adapter",
        &[("adapter", "provides \"build-environment\"")],
    );
    let image = root.join("components/checked.kdl");
    let text = std::fs::read_to_string(&image).expect("the image file is written");
    std::fs::write(&image, format!("{text}packages \"htop\"\n"))
        .expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"path\": \"checked\""), "{plan}");
    assert!(plan.contains("htop"), "{plan}");
}

#[test]
fn a_gated_child_builds_only_on_its_family() {
    let root = written(
        "gated-child",
        "        consumer",
        &[
            (
                "consumer",
                "on \"fedora\" { fedora-only; }\non \"debian\" { deb-only; }",
            ),
            ("fedora-only", ""),
            ("deb-only", ""),
        ],
    );
    for (component, targets) in [
        ("consumer", "\"fedora\" \"debian\""),
        ("deb-only", "\"debian\""),
    ] {
        let manifest = root.join(format!("components/{component}/component.kdl"));
        let text = std::fs::read_to_string(&manifest).expect("the test repository is readable");
        std::fs::write(
            &manifest,
            text.replace("targets \"fedora\"", &format!("targets {targets}")),
        )
        .expect("the test repository is writable");
    }
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        plan.contains("\"path\": \"fedora-only\"") && !plan.contains("deb-only"),
        "{plan}"
    );
}

#[test]
fn a_digest_off_the_base_is_refused() {
    let issues = checked(
        "digest-off-base",
        "        consumer digest=\"sha256:ab\"",
        &[("consumer", "")],
    );
    assert!(
        issues.contains("`consumer` is not the base, so it takes no `digest=`"),
        "{issues}"
    );
}

fn rewritten(root: &std::path::Path, component: &str, manifest: &str) {
    std::fs::write(
        root.join("components")
            .join(component)
            .join("component.kdl"),
        rooted(&format!(
            "schema-version 1\n\ndescription \"Checked\"\n{manifest}\n"
        )),
    )
    .expect("the test repository is writable");
}

fn issues_of(root: PathBuf) -> String {
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    unwrapped(&issues)
}

#[test]
fn a_package_feature_is_refused_where_the_build_environment_lacks_it() {
    let root = written(
        "dnf-only-on-deb",
        "        adapter\n        tools",
        &[("adapter", ""), ("tools", "")],
    );
    write_base(&root, "debian", "");
    rewritten(&root, "adapter", "provides \"build-environment\"");
    // The `on "rpm"` gate does not apply on a Debian base. Its `package-groups` must add no second refusal.
    rewritten(
        &root,
        "tools",
        "package-groups \"kde\"\npackages \"vim\" enablerepo=\"extra\"\non \"rpm\" { package-groups \"gnome\"; }",
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    for node in ["package-groups", "enablerepo"] {
        let refusal = format!("`tools` declares `{node}` and no enabled component provides");
        assert_eq!(issues.matches(&refusal).count(), 1, "{node}: {issues}");
    }

    rewritten(
        &root,
        "adapter",
        "provides \"build-environment\" \"build-environment/package-groups\" \"build-environment/enablerepo\"",
    );
    let issues = issues_of(root);
    assert!(!issues.contains("`tools` declares"), "{issues}");
}

#[test]
fn packages_are_refused_where_nothing_provides_a_build_environment() {
    let root = written("no-package-manager", "        tools", &[("tools", "")]);
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        rooted("schema-version 1\n\nbase \"example\"\nprovides \"arch\"\n"),
    )
    .expect("the test repository is writable");
    rewritten(&root, "tools", "packages \"vim\"");
    let issues = issues_of(root);
    assert!(
        issues.contains("installs packages, but no enabled component provides `build-environment`"),
        "{issues}"
    );
}

#[test]
fn a_component_that_builds_before_the_provider_of_its_target_is_refused() {
    let root = written(
        "target-later",
        "        early\n        late",
        &[("early", ""), ("late", "")],
    );
    rewritten(&root, "early", "targets \"desktop\"");
    rewritten(&root, "late", "provides \"desktop\"\nafter \"early\"");
    let issues = issues_of(root);
    assert!(
        issues.contains("`early` builds before the component that provides `desktop`"),
        "{issues}"
    );

    let root = written(
        "target-earlier",
        "        early\n        late",
        &[("early", ""), ("late", "")],
    );
    rewritten(&root, "early", "provides \"desktop\"");
    rewritten(&root, "late", "targets \"desktop\"\nafter \"early\"");
    let issues = issues_of(root);
    assert!(!issues.contains("`late` builds before"), "{issues}");
    assert!(!issues.contains("`late` targets nothing"), "{issues}");
}

#[test]
fn an_imported_component_off_the_family_names_its_importer() {
    let root = written(
        "imports-off-family",
        "        consumer",
        &[("consumer", "deb-only"), ("deb-only", "")],
    );
    let manifest = root.join("components/deb-only/component.kdl");
    let text = std::fs::read_to_string(&manifest).expect("the test repository is readable");
    std::fs::write(
        &manifest,
        text.replace("targets \"fedora\"", "targets \"debian\""),
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        issues.contains("`deb-only` targets nothing that is present before it"),
        "{issues}"
    );
    assert!(issues.contains("`consumer` imports it"), "{issues}");
}

#[test]
fn two_importers_listing_different_variants_fail_naming_both() {
    let issues = checked(
        "imports-variants",
        "        one\n        two",
        &[
            ("one", "runtime variant=\"small\""),
            ("two", "runtime variant=\"large\""),
            (
                "runtime",
                "variant \"small\"\nvariant \"large\"\ndefault-variant \"small\"",
            ),
        ],
    );
    assert!(
        issues.contains("`one` and `two` list different variants of `runtime`"),
        "{issues}"
    );
}

#[test]
fn two_importers_passing_different_values_fail_naming_both() {
    let issues = checked(
        "imports-disagree",
        "        one\n        two",
        &[
            ("one", "runtime { driver \"vfs\"; }"),
            ("two", "runtime { driver \"btrfs\"; }"),
            ("runtime", RUNTIME),
        ],
    );
    assert!(
        issues.contains("`one` and `two` set different values for option `driver` of `runtime`"),
        "{issues}"
    );
}

#[test]
fn the_graph_names_the_path_or_descendant_that_meets_a_requirement() {
    let root = written(
        "graph-meets",
        "        consumer\n        helper\n        manager",
        &[
            ("consumer", "requires \"helper\"\nrequires \"pkg\""),
            ("helper", ""),
            ("manager", "provides \"pkg/dnf5\""),
        ],
    );
    let helper = capability_row(&root, "helper").0;
    let pkg = capability_row(&root, "pkg").0;
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(helper[2], "helper");
    assert_eq!(pkg[2], "manager");
}

#[test]
fn a_requirement_cycle_is_refused() {
    let issues = checked(
        "requires-cycle",
        "        one\n        two",
        &[("one", "requires \"two\""), ("two", "requires \"one\"")],
    );
    assert!(
        issues.contains("the component graph has a cycle"),
        "{issues}"
    );
}

fn squashed(json: &str) -> String {
    json.split_whitespace().collect()
}

#[test]
fn a_reference_to_an_option_that_is_not_a_string_fails_at_its_node() {
    let issues = checked(
        "reference-not-string",
        "        consumer",
        &[(
            "consumer",
            "option \"fast\" type=\"bool\" { default #false; }\npackages \"tool={fast}\" \"other={absent}\"",
        )],
    );
    assert!(issues.contains("`{fast}` reads a bool option"), "{issues}");
    assert!(
        issues.contains("`{absent}` names no option of this component"),
        "{issues}"
    );
}

#[test]
fn an_image_entry_version_reaches_the_package_line() {
    let root = written(
        "version-reaches-packages",
        "        browser { version \"130.0\"; }\n        adapter",
        &[
            (
                "browser",
                "option \"version\" type=\"string\" { default \"1\"; }\npackages \"firefox={version}\"",
            ),
            ("adapter", "provides \"build-environment\""),
        ],
    );
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(root);
    let script = run
        .files
        .iter()
        .find(|(path, _)| path.ends_with("components/browser.sh"))
        .map(|(_, text)| text.as_str())
        .unwrap_or_else(|| panic!("{}", run.problems.issues.plain()));
    assert!(
        script.contains("install_packages 'firefox=130.0'"),
        "{script}"
    );
}

#[test]
fn an_option_value_that_spoils_a_package_name_fails_at_the_entry() {
    let issues = checked(
        "version-spoils-packages",
        "        browser { version \"1 2\"; }",
        &[(
            "browser",
            "option \"version\" type=\"string\" { default \"1\"; }\npackages \"firefox={version}\"",
        )],
    );
    assert!(
        issues.contains("`browser` installs `firefox={version}` as `firefox=1 2`"),
        "{issues}"
    );
}

const PROVIDER: (&str, &str) = ("provider", "provides \"tool\" witness=\"/usr/share/tool\"");
const REMOVER: (&str, &str) = ("remover", "removes \"tool\"");

#[test]
fn a_component_that_requires_a_removed_name_fails_naming_the_remover() {
    for (name, components) in [
        (
            "removes-before",
            "        remover\n        provider\n        consumer",
        ),
        (
            "removes-after",
            "        provider\n        consumer\n        remover",
        ),
    ] {
        let issues = checked(
            name,
            components,
            &[PROVIDER, REMOVER, ("consumer", "requires \"tool\"")],
        );
        assert!(
            issues.contains("`consumer` requires `tool`, which `remover` removes"),
            "{issues}"
        );
    }
}

#[test]
fn a_removes_that_nothing_provides_fails() {
    let issues = checked("removes-nothing", "        remover", &[REMOVER]);
    assert!(
        issues.contains("`remover` removes `tool`, which nothing in the image provides"),
        "{issues}"
    );
}

#[test]
fn a_remover_builds_after_the_provider_and_its_witness_must_be_absent() {
    let plan = planned(
        "removes-order",
        "",
        "        remover\n        provider",
        &[PROVIDER, REMOVER],
    );
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("provider") < at("remover"), "{plan}");
    assert!(
        squashed(&plan).contains(r#""contract_files":["!/usr/share/tool"]"#),
        "{plan}"
    );
}

#[test]
fn a_removed_base_name_is_no_longer_claimed() {
    let plan = planned(
        "removes-base",
        "; provides \"bootupctl\" witness=\"/usr/bin/bootupctl\"",
        "        remover",
        &[("remover", "removes \"bootupctl\"")],
    );
    let root = written_on(
        "removes-base-check",
        "; provides \"bootupctl\" witness=\"/usr/bin/bootupctl\"",
        "        remover",
        &[("remover", "removes \"bootupctl\"")],
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        !issues.contains("nothing in the image provides"),
        "{issues}"
    );
    assert!(
        squashed(&plan).contains(r#""contract_files":["!/usr/bin/bootupctl"]"#),
        "{plan}"
    );
}

fn write_base(root: &std::path::Path, family: &str, extra: &str) {
    let manager = match family {
        "debian" | "ubuntu" => "deb",
        _ => "rpm",
    };
    let dir = root.join("components/base-image/example");
    std::fs::create_dir_all(&dir).expect("the test repository is writable");
    std::fs::write(
        dir.join("component.kdl"),
        rooted(&format!(
            "schema-version 1\n\nbase \"example\"\nprovides \"{manager}\" \"{family}\"\n{extra}\n"
        )),
    )
    .expect("the test repository is writable");
}

fn bare_component(name: &str, files: &[&str]) -> PathBuf {
    let root = written(
        name,
        "        adapter\n        bare",
        &[("adapter", "provides \"build-environment\"")],
    );
    for file in files {
        let at = root.join("components/bare").join(file);
        let made = match file.strip_suffix('/') {
            Some(_) => std::fs::create_dir_all(at.join("etc")),
            None => at
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&at, "true\n")),
        };
        made.expect("the test repository is writable");
    }
    root
}

fn unwrapped(report: &str) -> String {
    let mut said = String::new();
    // The issue report wraps a long line inside its gutter and can break a name after a hyphen.
    for word in report.replace('|', " ").split_whitespace() {
        if !said.is_empty() && !(said.ends_with('-') && !said.ends_with(" -")) {
            said.push(' ');
        }
        said.push_str(word);
    }
    said
}

fn generated(root: &std::path::Path) -> String {
    let run = buildc::run(Command::Generate, None, root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    run.files.into_iter().map(|(_, text)| text).collect()
}

#[test]
fn the_generated_build_job_follows_the_declared_backend() {
    let root = written("backend-buildx", "", &[]);
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds default=\"checked\" { checked }\nbackend \"buildx\"\ngithub {\n    workflows {\n        image-build\n    }\n}\n",
    )
    .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let (_, workflow) = run
        .files
        .iter()
        .find(|(path, _)| path.ends_with("image-build.yml"))
        .expect("the build workflow is generated");
    assert!(workflow.contains("setup-buildx-action"), "{workflow}");
    assert!(!workflow.contains("sudo env \\"), "{workflow}");
}

#[test]
fn a_uki_seal_under_a_buildx_backend_is_refused() {
    let root = written("buildx-uki", "seal", &[("seal", "")]);
    std::fs::write(
        root.join("components/seal/Containerfile.inc"),
        // A stage from SPLIT_BASE marks the image as sealing a UKI.
        "FROM ${SPLIT_BASE} AS split\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds default=\"checked\" { checked }\nbackend \"buildx\"\n",
    )
    .expect("the test repository is writable");
    let run = buildc::run(Command::Check, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    let plain = run.problems.issues.plain();
    assert!(
        plain.contains("`backend \"buildx\"` cannot build `checked`, which seals a UKI"),
        "{plain}"
    );
}

#[test]
fn a_component_with_one_script_and_no_manifest_builds() {
    for (file, line) in [
        (
            "files/",
            "COPY --from=ctx /generated/checked/components/bare/files/ /",
        ),
        ("repo.sh", "source /ctx/components/bare/repo.sh"),
        (
            "packages.sh",
            "source /ctx/lib/packages.helper.sh\n\nsource /ctx/components/bare/packages.sh",
        ),
        ("component.sh", "source /ctx/components/bare/component.sh"),
        ("finalize.sh", "source /ctx/components/bare/finalize.sh"),
    ] {
        let root = bare_component(&format!("bare-{}", file.trim_end_matches('/')), &[file]);
        let out = generated(&root);
        let _ = std::fs::remove_dir_all(&root);
        assert!(out.contains(line), "{file}: {out}");
        if file == "packages.sh" {
            assert!(
                out.contains(
                    "source=/generated/checked/components/bare,target=/ctx/components/bare"
                ),
                "{out}"
            );
        }
    }
}

fn script_if_any(run: &buildc::run::Run, ending: &str) -> String {
    run.files
        .iter()
        .find(|(path, _)| path.to_string_lossy().ends_with(ending))
        .map(|(_, text)| text.clone())
        .unwrap_or_default()
}

fn files_named(run: &buildc::run::Run, ending: &str) -> String {
    run.files
        .iter()
        .find(|(path, _)| path.to_string_lossy().ends_with(ending))
        .map(|(_, text)| text.clone())
        .unwrap_or_else(|| panic!("no file ending {ending}: {}", run.problems.issues.plain()))
}

#[test]
fn a_component_witness_is_checked_in_its_own_layer() {
    let root = written(
        "witness-layer",
        "        checker",
        &[("checker", "provides \"tool\" witness=\"/usr/share/tool\"")],
    );
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = files_named(&run, "components/checker.sh");
    assert!(
        script.contains("keep_witness 'checker' 'tool' '/usr/share/tool'"),
        "{script}"
    );
}

fn generated_with(
    name: &str,
    components: &[(&str, &str)],
    files: &[(&str, &str)],
) -> buildc::run::Run {
    let listed: Vec<&str> = components.iter().map(|(name, _)| *name).collect();
    let root = written(name, &listed.join("\n"), components);
    for (path, text) in files {
        let at = root.join("components").join(path);
        let dir = at.parent().expect("a component file has a directory");
        std::fs::create_dir_all(dir).expect("the test repository is writable");
        std::fs::write(at, text).expect("the test repository is writable");
    }
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    run
}

#[test]
fn a_layer_rechecks_the_witnesses_of_the_layers_before_it() {
    let run = generated_with(
        "witness-recheck",
        &[("first", ""), PROVIDER, ("later", "")],
        &[
            ("first/component.sh", "true\n"),
            ("later/component.sh", "true\n"),
        ],
    );
    let first = files_named(&run, "components/first.sh");
    assert!(!first.contains("recheck_witnesses"), "{first}");
    let later = files_named(&run, "components/later.sh");
    let script = later.find("source /ctx/components/later/component.sh");
    let recheck = later.find("recheck_witnesses 'later'");
    assert!(script.is_some() && script < recheck, "{later}");
    let finalize = files_named(&run, "finalize.sh");
    assert!(
        finalize.contains("recheck_witnesses 'the finalize layer'\nrm -f \"$WITNESS_LIST\""),
        "{finalize}"
    );
}

#[test]
fn a_component_that_ends_in_a_fragment_rechecks_in_its_own_step() {
    for (name, position) in [("witness-before", "before"), ("witness-ends", "after")] {
        let fragment = format!("fragment position=\"{position}\"");
        let run = generated_with(
            name,
            &[PROVIDER, ("later", &fragment)],
            &[("later/Containerfile.inc", "RUN true\n")],
        );
        let step = files_named(&run, "components/later.sh.witness.sh");
        assert!(step.contains("recheck_witnesses 'later'"), "{step}");
        let containerfile = files_named(&run, "Containerfile");
        assert!(
            containerfile.contains("bash /generated/checked/components/later.sh.witness.sh"),
            "{containerfile}"
        );
    }
}

#[test]
fn a_fragment_gets_a_recheck_step_only_if_no_script_follows_it() {
    for (name, fragment, stepped) in [
        ("witness-whole", "fragment standard-layer=#false", true),
        ("witness-scripted", "fragment position=\"before\"", false),
    ] {
        let run = generated_with(
            name,
            &[PROVIDER, ("later", fragment)],
            &[
                ("later/Containerfile.inc", "RUN true\n"),
                ("later/component.sh", "true\n"),
            ],
        );
        let step = script_if_any(&run, "components/later.sh.witness.sh");
        assert_eq!(!step.is_empty(), stepped, "{name}: {step}");
    }
}

#[test]
fn a_witness_that_another_component_withdraws_is_not_kept() {
    let run = generated_with(
        "witness-withdrawn",
        &[PROVIDER, ("later", "removes \"tool\"")],
        &[("later/component.sh", "true\n")],
    );
    let provider = files_named(&run, "components/provider.sh");
    assert!(
        provider.contains("\ncheck_witness 'provider' 'tool'"),
        "{provider}"
    );
    let later = files_named(&run, "components/later.sh");
    assert!(!later.contains("recheck_witnesses"), "{later}");
}

#[test]
fn a_component_rechecks_only_in_its_last_step() {
    let run = generated_with(
        "witness-last-step",
        &[
            PROVIDER,
            ("overlaid", "provides \"over\" witness=\"/usr/share/over\""),
        ],
        &[
            ("overlaid/component.sh", "true\n"),
            ("overlaid/files/usr/share/over", "true\n"),
        ],
    );
    let before_copy = files_named(&run, "components/overlaid.sh");
    assert!(!before_copy.contains("recheck_witnesses"), "{before_copy}");
    let tail = files_named(&run, "components/overlaid.sh.tail.sh");
    assert!(tail.contains("recheck_witnesses 'overlaid'"), "{tail}");
}

#[test]
fn a_hook_or_build_only_witness_is_never_kept() {
    let run = generated_with(
        "witness-not-kept",
        &[
            ("hooked", "provides \"one\" witness=\"/usr/share/one\""),
            (
                "building",
                "provides \"two\" witness=\"/usr/share/two\" build-only=#true",
            ),
            ("later", ""),
        ],
        &[
            ("hooked/finalize.sh", "true\n"),
            ("building/component.sh", "true\n"),
            ("later/component.sh", "true\n"),
        ],
    );
    for (path, script) in &run.files {
        if path.ends_with("witness.helper.sh") {
            continue;
        }
        assert!(!script.contains("keep_witness"), "{script}");
        assert!(!script.contains("recheck_witnesses"), "{script}");
    }
}

fn witness_helper(name: &str, files: &[&str], body: &str) -> (bool, String) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the test directory is writable");
    for file in files {
        std::fs::write(dir.join(file), "").expect("the test directory is writable");
    }
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/lib/witness.helper.sh");
    let script = format!(
        "set -euxo pipefail\nsource '{helper}'\nWITNESS_LIST=list/witnesses\n{body}\necho done"
    );
    let out = std::process::Command::new("bash")
        .args(["-c", &script])
        .current_dir(&dir)
        .output()
        .expect("bash runs");
    let _ = std::fs::remove_dir_all(&dir);
    (
        out.status.success(),
        String::from_utf8(out.stderr).expect("bash prints UTF-8"),
    )
}

#[test]
fn the_witness_helper_refuses_a_witness_that_its_own_layer_lacks() {
    let (kept, said) = witness_helper("witness-own", &[], "keep_witness cuda nvcc nvcc");
    assert!(!kept);
    assert!(
        said.ends_with("component cuda provides nvcc, and its witness nvcc is missing\n"),
        "{said}"
    );
}

#[test]
fn the_witness_helper_names_the_layer_that_removed_each_file() {
    let (kept, said) = witness_helper(
        "witness-removed",
        &["nvcc", "a tool"],
        "keep_witness cuda nvcc nvcc; keep_witness other tool 'a tool'; rm nvcc 'a tool'; recheck_witnesses xone",
    );
    assert!(!kept);
    assert!(
        said.ends_with(
            "xone removed nvcc, which cuda provides\nxone removed a tool, which other provides\n"
        ),
        "{said}"
    );
}

#[test]
fn a_recheck_that_finds_every_file_keeps_the_build_log_short() {
    let (kept, said) = witness_helper(
        "witness-present",
        &["nvcc"],
        "keep_witness cuda nvcc nvcc; recheck_witnesses xone",
    );
    assert!(kept, "{said}");
    assert!(!said.contains("read -r"), "{said}");
    assert!(said.ends_with("+ echo done\n"), "{said}");
}

#[test]
fn a_recheck_without_a_list_passes() {
    let (kept, said) = witness_helper("witness-no-list", &[], "recheck_witnesses xone");
    assert!(kept, "{said}");
}

#[test]
fn an_overlay_witness_is_checked_after_the_copy() {
    let root = written(
        "witness-overlay",
        "        overlay-check",
        &[(
            "overlay-check",
            "provides \"tool\" witness=\"/usr/share/tool\"",
        )],
    );
    let at = root.join("components/overlay-check/files/usr/share/tool");
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, "true\n").unwrap();
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = script_if_any(&run, "components/overlay-check.sh");
    assert!(!script.contains("keep_witness"), "{script}");
    let tail = files_named(&run, "components/overlay-check.sh.tail.sh");
    assert!(
        tail.contains("keep_witness 'overlay-check' 'tool'"),
        "{tail}"
    );
}

#[test]
fn a_witness_created_by_an_after_fragment_is_checked_after_it() {
    let root = written(
        "witness-after",
        "        after-check",
        &[(
            "after-check",
            "provides \"tool\" witness=\"/usr/share/tool\"\nfragment position=\"after\"",
        )],
    );
    std::fs::write(
        root.join("components/after-check/Containerfile.inc"),
        "RUN true\n",
    )
    .unwrap();
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = script_if_any(&run, "components/after-check.sh");
    assert!(!script.contains("keep_witness"), "{script}");
    let containerfile = files_named(&run, "Containerfile");
    let after = containerfile
        .find("verbatim from components/after-check/Containerfile.inc")
        .expect("the after fragment is emitted");
    let witness = containerfile
        .find("components/after-check.sh.witness.sh")
        .expect("the witness step is emitted");
    assert!(after < witness, "{containerfile}");
}

#[test]
fn every_generated_path_the_containerfile_reads_is_written() {
    let fragments = [
        ("after-check", "\nfragment position=\"after\""),
        ("tail-check", "\nfragment position=\"tail\""),
        ("whole-check", "\nfragment standard-layer=#false"),
        ("plain-check", ""),
    ];
    let manifests: Vec<(&str, String)> = fragments
        .iter()
        .map(|(name, fragment)| {
            (
                *name,
                format!("provides \"{name}\" witness=\"/usr/share/{name}\"{fragment}"),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = manifests
        .iter()
        .map(|(name, manifest)| (*name, manifest.as_str()))
        .collect();
    let root = written(
        "mounts-written",
        "        after-check\n        tail-check\n        whole-check\n        plain-check",
        &borrowed,
    );
    for (name, _) in fragments
        .iter()
        .filter(|(_, fragment)| !fragment.is_empty())
    {
        std::fs::write(
            root.join("components").join(name).join("Containerfile.inc"),
            "RUN true\n",
        )
        .unwrap();
    }
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let containerfile = files_named(&run, "Containerfile");
    let written: Vec<String> = run
        .files
        .iter()
        .map(|(path, _)| path.display().to_string())
        .chain(
            run.copies
                .iter()
                .map(|copy| copy.path.display().to_string()),
        )
        .collect();
    let read: Vec<&str> = ["from=ctx,source=/", "COPY --from=ctx /"]
        .iter()
        .flat_map(|marker| containerfile.split(marker).skip(1))
        .filter_map(|rest| rest.split([',', ' ', '\n']).next())
        .filter(|path| path.starts_with("generated/"))
        .map(|path| path.trim_end_matches('/'))
        .collect();
    // The loop below passes on an empty parse. The count proves both witness steps are read.
    let witness_steps = read
        .iter()
        .filter(|path| path.ends_with(".witness.sh"))
        .count();
    assert_eq!(witness_steps, 2, "{containerfile}");
    for path in read {
        let inside = format!("{path}/");
        assert!(
            written
                .iter()
                .any(|file| file == path || file.starts_with(&inside)),
            "the Containerfile reads {path}, which generate does not write:\n{containerfile}"
        );
    }
}

#[test]
fn a_finalize_hook_witness_is_checked_after_the_hooks_and_before_the_tail() {
    let root = written(
        "witness-finalize",
        "        hook-check",
        &[(
            "hook-check",
            "provides \"tool\" witness=\"/usr/share/tool\"\nfragment position=\"after\"",
        )],
    );
    std::fs::write(
        root.join("components/hook-check/Containerfile.inc"),
        "RUN true\n",
    )
    .unwrap();
    std::fs::write(
        root.join("components/hook-check/finalize.sh"),
        "touch /usr/share/tool\n",
    )
    .unwrap();
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = script_if_any(&run, "components/hook-check.sh");
    assert!(!script.contains("keep_witness"), "{script}");
    let containerfile = files_named(&run, "Containerfile");
    assert!(!containerfile.contains(".sh.witness.sh"), "{containerfile}");
    let finalize = files_named(&run, "finalize.sh");
    let hook = finalize
        .find("source /ctx/components/hook-check/finalize.sh")
        .expect("the finalize layer runs the hook");
    let witness = finalize
        .find("check_witness 'hook-check' 'tool'")
        .expect("the finalize layer checks the witness");
    let tail = finalize
        .find("zz-opt-symlinks.conf")
        .expect("the finalize tail is emitted");
    assert!(hook < witness && witness < tail, "{finalize}");
}

#[test]
fn a_tail_fragment_witness_is_checked_in_its_own_layer() {
    let root = written(
        "witness-tail",
        "        tail-check",
        &[(
            "tail-check",
            "provides \"tool\" witness=\"/usr/share/tool\"\nfragment position=\"tail\"",
        )],
    );
    std::fs::write(
        root.join("components/tail-check/Containerfile.inc"),
        "FROM scratch AS other\n",
    )
    .unwrap();
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = files_named(&run, "components/tail-check.sh");
    assert!(
        script.contains("keep_witness 'tail-check' 'tool'"),
        "{script}"
    );
    let containerfile = files_named(&run, "Containerfile");
    assert!(!containerfile.contains("witness.sh"), "{containerfile}");
}

#[test]
fn a_fragment_component_carries_its_whole_directory() {
    let root = written(
        "fragment-family",
        "        inc",
        &[("inc", "fragment standard-layer=#false")],
    );
    std::fs::write(
        root.join("components/inc/component.kdl"),
        "schema-version 1\n\ntargets \"fedora\" \"debian\"\nfragment standard-layer=#false\n",
    )
    .unwrap();
    std::fs::write(root.join("components/inc/Containerfile.inc"), "RUN true\n").unwrap();
    for (path, body) in [
        ("components/inc/plain", "plain\n"),
        ("components/inc/fedora/own", "fedora\n"),
        ("components/inc/debian/other", "debian\n"),
    ] {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, body).unwrap();
    }
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let names: Vec<String> = run
        .copies
        .iter()
        .map(|copy| copy.path.display().to_string())
        .collect();
    assert!(
        names.iter().any(|path| path.ends_with("/inc/plain")),
        "{names:?}"
    );
    assert!(
        names.iter().any(|path| path.ends_with("/inc/fedora/own")),
        "{names:?}"
    );
    assert!(
        names.iter().any(|path| path.ends_with("/inc/debian/other")),
        "{names:?}"
    );
}

#[test]
fn an_overlay_symlink_is_kept_as_a_link() {
    let root = written("overlay-link", "        linker", &[("linker", "")]);
    let at = root.join("components/linker/files/usr/bin/linked");
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", &at).unwrap();
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let copy = run
        .copies
        .iter()
        .find(|copy| copy.path.ends_with("files/usr/bin/linked"))
        .expect("the link is resolved");
    assert_eq!(
        copy.link.as_deref(),
        Some(std::path::Path::new("/usr/bin/true"))
    );
    assert!(copy.bytes.is_empty());
}

#[test]
fn a_fragment_witness_gets_its_own_step() {
    let root = written(
        "witness-fragment",
        "        inc-check",
        &[(
            "inc-check",
            "provides \"tool\" witness=\"/usr/share/tool\"\nfragment standard-layer=#false",
        )],
    );
    std::fs::write(
        root.join("components/inc-check/Containerfile.inc"),
        "RUN true\n",
    )
    .unwrap();
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let containerfile = files_named(&run, "Containerfile");
    assert!(
        containerfile.contains("components/inc-check.sh.witness.sh"),
        "{containerfile}"
    );
    let script = files_named(&run, "components/inc-check.sh.witness.sh");
    assert!(
        script.contains("keep_witness 'inc-check' 'tool'"),
        "{script}"
    );
}

#[test]
fn declared_packages_scripts_run_after_the_root_one_in_manifest_order() {
    let root = bare_component(
        "packages-sh-order",
        &["packages.sh", "more/packages.sh", "extra/packages.sh"],
    );
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\npackages \"tool\"\npackages-script \"more/packages.sh\"\npackages-script \"extra/packages.sh\"\n",
    )
    .unwrap();
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    let at = |line: &str| out.find(line).unwrap_or_else(|| panic!("{line}: {out}"));
    assert!(at("install_packages 'tool'") < at("source /ctx/components/bare/packages.sh"));
    assert!(
        at("source /ctx/components/bare/packages.sh")
            < at("source /ctx/components/bare/more/packages.sh")
    );
    assert!(
        at("source /ctx/components/bare/more/packages.sh")
            < at("source /ctx/components/bare/extra/packages.sh")
    );
}

#[test]
fn a_script_that_two_declarations_name_runs_once() {
    let root = bare_component("declared-twice", &["component.sh", "shared/x.sh"]);
    // The test base provides both `fedora` and `rpm`. Both gates apply and both name `shared/x.sh`.
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nscript \"component.sh\"\non \"fedora\" { script \"shared/x.sh\" }\non \"rpm\" { script \"shared/x.sh\" }\n",
    )
    .unwrap();
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(
        out.matches("source /ctx/components/bare/component.sh")
            .count(),
        1,
        "{out}"
    );
    assert_eq!(
        out.matches("source /ctx/components/bare/shared/x.sh")
            .count(),
        1,
        "{out}"
    );
}

#[test]
fn a_declared_script_runs_only_where_its_gate_applies() {
    let root = bare_component(
        "gated-script",
        &["fedora/component.sh", "debian/component.sh"],
    );
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\non \"fedora\" { script \"fedora/component.sh\" }\non \"debian\" { script \"debian/component.sh\" }\n",
    )
    .unwrap();
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        out.contains("source /ctx/components/bare/fedora/component.sh"),
        "{out}"
    );
    assert!(!out.contains("debian/component.sh"), "{out}");
}

#[test]
fn a_declared_path_with_a_space_is_refused() {
    let root = bare_component("declared-space", &["component.sh", "my dir/component.sh"]);
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nscript \"my dir/component.sh\"\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("`my dir/component.sh` has a character that a declared path cannot hold"),
        "{issues}"
    );
}

#[test]
fn a_script_outside_the_root_that_nothing_declares_is_reported() {
    let root = bare_component("undeclared-script", &["component.sh", "rpm/component.sh"]);
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("`bare` ships `rpm/component.sh` and no declaration names it"),
        "{issues}"
    );
}

#[test]
fn a_declared_script_and_a_held_component_script_are_not_reported() {
    let root = bare_component(
        "declared-script",
        &["fedora/component.sh", "held/component.sh"],
    );
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\non \"fedora\" { script \"fedora/component.sh\" }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("components/bare/held/component.kdl"),
        "schema-version 1\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        !unwrapped(&issues).contains("and no declaration names it"),
        "{issues}"
    );
}

#[test]
fn a_declared_path_that_leaves_the_component_is_refused() {
    let root = bare_component("declared-parent", &["component.sh"]);
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nscript \"../component.sh\"\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("`../component.sh` is not a path inside this component"),
        "{issues}"
    );
    assert!(issues.contains("such as `rpm/component.sh`"), "{issues}");
}

#[test]
fn an_arg_secret_or_helper_name_outside_its_allowed_characters_is_refused() {
    let root = bare_component("containerfile-names", &["component.sh", "lib/a,b.sh"]);
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\narg \"A\\nRUN curl x\" \"1A\"\nsecret \"key,src=/etc/shadow\" \"..\"\nhelpers \"lib/a,b.sh\"\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("RUN curl x` is not a variable name"),
        "{issues}"
    );
    assert!(
        issues.contains("`key,src=/etc/shadow` is not a secret id"),
        "{issues}"
    );
    assert!(issues.contains("`1A` is not a variable name"), "{issues}");
    assert!(issues.contains("`..` is not a secret id"), "{issues}");
    assert!(
        issues.contains("`lib/a,b.sh` has a character that a helper path cannot hold"),
        "{issues}"
    );
}

#[test]
fn a_declared_path_that_the_component_does_not_ship_is_refused() {
    let root = bare_component("declared-missing", &["component.sh"]);
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nscript \"rpm/component.sh\"\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("`bare` declares `rpm/component.sh` but does not ship it"),
        "{issues}"
    );
}

#[test]
fn a_link_in_a_declared_tree_reaches_the_image_as_a_link() {
    let root = bare_component("declared-tree-link", &["extra/tree/etc/keep"]);
    std::os::unix::fs::symlink(
        "/dev/null",
        root.join("components/bare/extra/tree/etc/masked.service"),
    )
    .unwrap();
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nfiles \"extra/tree\"\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(issues.is_empty(), "{issues}");
}

#[test]
fn a_mode_on_a_tree_that_the_image_does_not_take_is_kept_out_of_the_layer() {
    let root = bare_component(
        "mode-gated-tree",
        &[
            "component.sh",
            "deb/files/etc/x.conf",
            "files/etc/kept.conf",
        ],
    );
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\non \"debian\" { files \"deb/files\" }\nmode \"/etc/x.conf\" \"0600\"\nmode \"/etc/kept.conf\" \"0600\"\n",
    )
    .unwrap();
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(out.contains("chmod '0600' -- '/etc/kept.conf'"), "{out}");
    assert!(!out.contains("/etc/x.conf"), "{out}");
}

#[test]
fn a_file_in_a_file_tree_named_like_a_script_is_not_reported() {
    let root = bare_component(
        "tree-script",
        &[
            "files/usr/libexec/tool/finalize.sh",
            "extra/tree/usr/libexec/tool/component.sh",
        ],
    );
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nfiles \"extra/tree\"\n",
    )
    .unwrap();
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        !unwrapped(&issues).contains("and no declaration names it"),
        "{issues}"
    );
}

#[test]
fn why_reads_the_urls_of_a_declared_repo_script() {
    let root = bare_component("declared-repo", &["deb/repo.sh"]);
    std::fs::write(
        root.join("components/bare/deb/repo.sh"),
        "curl -o /etc/apt/keyrings/x.asc https://example.org/key.asc\n",
    )
    .unwrap();
    std::fs::write(
        root.join("components/bare/component.kdl"),
        "schema-version 1\n\nrepo-script \"deb/repo.sh\"\n",
    )
    .unwrap();
    let out = buildc::run(Command::Why, Some("bare"), &root).report.stdout;
    let _ = std::fs::remove_dir_all(&root);
    assert!(out.contains("https://example.org/key.asc"), "{out}");
}

#[test]
fn a_listed_component_that_lists_the_base_is_refused() {
    let issues = checked(
        "lists-base",
        "        tools",
        &[("tools", "\"/base-image/example\"")],
    );
    assert!(
        issues.contains("`tools` lists the base `base-image/example`"),
        "{issues}"
    );
}

#[test]
fn why_names_the_component_that_imported_this_one() {
    let root = written(
        "why-imported",
        "        consumer",
        &[("consumer", "provider"), ("provider", "")],
    );
    let imported = buildc::run(Command::Why, Some("provider"), &root)
        .report
        .stdout;
    let listed = buildc::run(Command::Why, Some("consumer"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        imported.contains("`consumer` imports it into `checked`."),
        "{imported}"
    );
    assert!(!listed.contains("imports it into"), "{listed}");
}

#[test]
fn listing_a_child_includes_the_component_that_holds_it() {
    let root = written(
        "nesting",
        "        desktop { kde }\n        group {\n            tool\n        }",
        &[("desktop", ""), ("desktop/kde", ""), ("group/tool", "")],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    std::fs::write(
        root.join("components/checked.kdl"),
        rooted("schema-version 1\n\nbase-image {\n    example\n}\ndesktop\n"),
    )
    .expect("the test repository is writable");
    let parent = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(&root);
    assert!(issues.is_empty(), "{issues}");
    let at = |name: &str| plan.find(&format!("\"path\": \"{name}\"")).unwrap();
    assert!(at("desktop") < at("desktop/kde"), "{plan}");
    assert!(!plan.contains("\"path\": \"group\""), "{plan}");
    assert!(!parent.contains("\"path\": \"desktop/kde\""), "{parent}");
}

#[test]
fn a_base_component_resolves_its_reference_from_the_entry() {
    let root = written("base-component", "", &[]);
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        "schema-version 1\n\nprovides \"bootc\"\nbase \"quay.io/fedora/fedora-bootc:{version}\"\nprovides \"rpm\" \"fedora\"\noption \"version\" type=\"string\" { default \"44\"; }\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/checked.kdl"),
        rooted("schema-version 1\n\nbase-image {\n    example digest=\"sha256:abc\" signed=#true {\n        version \"45\"\n    }\n}\n"),
    )
    .expect("the test repository is writable");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(issues.is_empty(), "{issues}");
    let flat = squashed(&plan);
    assert!(
        flat.contains(r#""image":"quay.io/fedora/fedora-bootc:45@sha256:abc""#),
        "{plan}"
    );
    assert!(flat.contains(r#""signed":true"#), "{plan}");
}

#[test]
fn an_image_that_lists_no_component_declaring_base_fails() {
    let root = written("base-not-a-base", "", &[("plain", "")]);
    std::fs::write(
        root.join("components/checked.kdl"),
        rooted("schema-version 1\n\nplain\n"),
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(issues.contains("`checked` lists no base"), "{issues}");
}

#[test]
fn the_finalize_layer_carries_the_image_id_and_no_os_release_field() {
    let root = written("identity-env", "        later", &[("later", "")]);
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    let at = |line: &str| out.find(line).unwrap_or_else(|| panic!("{line}: {out}"));
    let finalize = at("# ---- finalize ----");
    assert!(at("ARG IMAGE_ID=\"checked\"") < finalize, "{out}");
    for name in ["IMAGE_ID", "IMAGE_VERSION"] {
        assert!(
            out[finalize..].contains(&format!("{name}=\"${{{name}}}\"")),
            "{name}: {out}"
        );
    }
    for gone in [
        "IMAGE_NAME",
        "IMAGE_PRETTY_NAME",
        "IMAGE_URL",
        "IMAGE_ISSUES_URL",
    ] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
    // The os-release component owns that file. The finalize layer must not write it.
    assert!(!out[finalize..].contains("os-release"), "{out}");
}

fn reference_repo(name: &str, repo: &str, entry: &str, manifest: &str) -> std::path::PathBuf {
    let root = written(name, entry, &[("stamp", manifest)]);
    std::fs::write(
        root.join("buildc.kdl"),
        format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\n{repo}"),
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/stamp/finalize.sh"),
        "echo \"${OPT_HOME}\"\n",
    )
    .expect("the test repository is writable");
    root
}

fn referenced(name: &str, repo: &str, entry: &str, manifest: &str) -> buildc::Run {
    let root = reference_repo(name, repo, entry, manifest);
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    run
}

fn finalize_of(run: &buildc::Run) -> &str {
    run.files
        .iter()
        .find(|(path, _)| path.ends_with("finalize.sh") && path.starts_with("generated/checked"))
        .map(|(_, text)| text.as_str())
        .unwrap_or_else(|| panic!("{}", run.problems.issues.plain()))
}

const STAMP: &str = "option \"home\" type=\"string\" {\n    default \"\"\n}";

#[test]
fn an_option_value_reads_the_repository_url_and_the_image_id() {
    let run = referenced(
        "references-set",
        "base-url \"https://example.org/checked\"\n",
        "        stamp {\n            home \"{base-url}/tree/{image-id}\"\n        }",
        STAMP,
    );
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = finalize_of(&run);
    assert!(
        script.contains("export OPT_HOME=\"https://example.org/checked/tree/checked\""),
        "{script}"
    );
}

#[test]
fn a_default_reads_the_image_id() {
    let run = referenced(
        "references-default",
        "",
        "        stamp",
        "option \"home\" type=\"string\" {\n    default \"{image-id}-host\"\n}",
    );
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    assert!(finalize_of(&run).contains("export OPT_HOME=\"checked-host\""));
}

#[test]
fn a_value_that_reads_an_undeclared_base_url_is_refused() {
    let run = referenced(
        "references-undeclared",
        "",
        "        stamp {\n            home \"{base-url}\"\n        }",
        STAMP,
    );
    let issues = run.problems.issues.plain();
    assert!(
        issues.contains("reads `{base-url}`, which nothing declares"),
        "{issues}"
    );
    assert!(issues.contains("declare `base-url"), "{issues}");
}

#[test]
fn a_default_that_reads_the_repository_url_is_refused() {
    let run = referenced(
        "references-default-url",
        "base-url \"https://example.org/checked\"\n",
        "        stamp",
        "option \"home\" type=\"string\" {\n    default \"{base-url}\"\n}",
    );
    let issues = run.problems.issues.plain();
    assert!(
        issues.contains("reads `{base-url}`, which a default cannot read"),
        "{issues}"
    );
}

#[test]
fn a_base_url_that_is_not_https_is_refused() {
    let run = referenced(
        "references-http",
        "base-url \"http://example.org\"\n",
        "        stamp",
        STAMP,
    );
    let issues = run.problems.issues.plain();
    assert!(issues.contains("is not a usable `base-url`"), "{issues}");
}

#[test]
fn a_variant_that_reads_the_repository_url_is_refused() {
    let root = reference_repo(
        "references-variant-url",
        "base-url \"https://example.org/checked\"\n",
        "        stamp variant=\"remote\"",
        "option \"home\" type=\"string\" {\n    default \"\"\n}\nvariant \"remote\" {\n    set \"home\" \"{base-url}\"\n}\ndefault-variant \"remote\"",
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("variant `remote` sets `home` to a value that reads `{base-url}`"),
        "{issues}"
    );
}

#[test]
fn a_base_entry_option_reads_the_repository_url() {
    let root = written("base-entry-reference", "", &[]);
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nbase-url \"https://example.org/checked\"\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        "schema-version 1\n\nbase \"example\"\nprovides \"rpm\" \"fedora\"\noption \"tag\" type=\"string\" {\n    default \"latest\"\n}\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/checked.kdl"),
        rooted("schema-version 1\n\nbase-image {\n    example {\n        tag \"{base-url}/tree/{image-id}\"\n    }\n}\n"),
    )
    .expect("the test repository is writable");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(issues.is_empty(), "{issues}");
}

#[test]
fn a_finalize_hook_reads_its_own_options_and_the_next_hook_does_not() {
    let root = written(
        "hook-options",
        "        stamp {\n            label \"Checked\"\n        }\n        later",
        &[
            (
                "stamp",
                "option \"label\" type=\"string\" {\n    default \"\"\n}",
            ),
            ("later", ""),
        ],
    );
    std::fs::write(
        root.join("components/stamp/finalize.sh"),
        "echo \"${OPT_LABEL}\"\n",
    )
    .expect("the test repository is writable");
    std::fs::write(root.join("components/later/finalize.sh"), "echo later\n")
        .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let (_, script) = run
        .files
        .iter()
        .find(|(path, _)| path.ends_with("finalize.sh") && path.starts_with("generated/checked"))
        .expect("the image has a finalize script");
    let stamp = script.find("# ---- stamp ----").expect("the stamp hook");
    let later = script.find("# ---- later ----").expect("the later hook");
    let hook = &script[stamp..later];
    let exported = hook
        .find("export OPT_LABEL=\"Checked\"")
        .expect("the option is exported");
    let sourced = hook
        .find("source /ctx/components/stamp/finalize.sh")
        .expect("the hook is sourced");
    let unset = hook.find("unset OPT_LABEL").expect("the option is unset");
    assert!(exported < sourced && sourced < unset, "{hook}");
}

#[test]
fn a_base_component_builds_its_layer_before_every_other_component() {
    let root = written(
        "base-layer-first",
        "        adapter\n        later",
        &[
            ("adapter", "provides \"build-environment\""),
            ("later", "requires \"build-environment\""),
        ],
    );
    for name in ["base-image/example", "later"] {
        std::fs::write(
            root.join("components").join(name).join("component.sh"),
            "true\n",
        )
        .expect("the test repository is writable");
    }
    let containerfile = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    let at = |name: &str| {
        containerfile
            .find(&format!("source /ctx/components/{name}/component.sh"))
            .unwrap_or_else(|| panic!("no layer runs {name}: {containerfile}"))
    };
    assert!(at("base-image/example") < at("later"), "{containerfile}");
}

#[test]
fn a_removes_of_a_name_only_the_remover_provides_fails() {
    let issues = checked(
        "removes-self",
        "        remover",
        &[("remover", "provides \"tool\"\nremoves \"tool\"")],
    );
    assert!(
        issues.contains("`remover` removes `tool`, which nothing in the image provides"),
        "{issues}"
    );
}

#[test]
fn a_base_witness_of_its_own_reaches_the_contract() {
    let plan = planned(
        "base-own-witness",
        "; provides \"bootc\"; provides \"tool\" witness=\"/opt/tool\"",
        "",
        &[],
    );
    assert!(
        squashed(&plan).contains(r#""contract_files":["/opt/tool"]"#),
        "{plan}"
    );
}

#[test]
fn a_reference_is_checked_in_a_gate_an_image_and_an_import() {
    let issues = checked(
        "reference-places",
        "        consumer",
        &[(
            "consumer",
            "on \"fedora\" { packages \"a={gated}\"; }\n\"{chosen}\"\ntool { driver \"{passed}\"; }",
        )],
    );
    assert!(issues.contains("`{gated}` names no option"), "{issues}");
    assert!(issues.contains("`{chosen}` names no option"), "{issues}");
    assert!(issues.contains("`{passed}` names no option"), "{issues}");
    let root = written("reference-image", "", &[]);
    write_base(&root, "fedora", "base \"x:{tag}\"");
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(issues.contains("`{tag}` names no option"), "{issues}");
}

#[test]
fn removing_the_only_lower_name_leaves_the_broader_requirement_unmet() {
    let root = written_on(
        "removes-hierarchy",
        "; provides \"pkg/dnf5\"",
        "        remover\n        consumer",
        &[
            ("remover", "removes \"pkg/dnf5\""),
            ("consumer", "requires \"pkg\""),
        ],
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        issues.contains("`consumer` requires `pkg` and nothing enabled provides"),
        "{issues}"
    );
}

#[test]
fn a_base_listed_twice_is_refused() {
    let issues = checked("base-listed", "    base-image { example }", &[]);
    assert!(
        issues.contains("`base-image/example` is listed twice"),
        "{issues}"
    );
}

#[test]
fn a_requirement_the_base_meets_is_recorded_as_the_base_s() {
    let plan = planned(
        "met-by-base",
        "; provides \"tool\"",
        "        consumer",
        &[("consumer", "requires \"tool\"")],
    );
    assert!(
        squashed(&plan).contains(r#""met_by":{"tool":{"how":"base"}}"#),
        "{plan}"
    );
}

#[test]
fn a_component_the_base_requires_leaves_no_base_witness() {
    for (case, requires) in [
        ("capability", "os-release"),
        ("path", "identity"),
        ("broader", "os"),
    ] {
        let plan = planned(
            &format!("base-requires-witness-{case}"),
            &format!("; requires \"{requires}\""),
            "        identity\n        tool",
            &[
                (
                    "identity",
                    "provides \"os/release\" witness=\"/usr/lib/os-release\"\nprovides \"os-release\"",
                ),
                ("tool", "provides \"tool\" witness=\"/usr/bin/tool\""),
            ],
        );
        let squashed = squashed(&plan);
        assert!(
            squashed.contains(r#""witnesses":{"tool":["/usr/bin/tool"]}"#),
            "{case}: {plan}"
        );
        assert!(
            squashed.contains(r#""/usr/lib/os-release""#),
            "{case}: {plan}"
        );
    }
}

#[test]
fn a_component_the_base_imports_leaves_no_base_witness() {
    let plan = planned(
        "base-imports-witness",
        "; identity",
        "        tool",
        &[
            (
                "identity",
                "provides \"os-release\" witness=\"/usr/lib/os-release\"\nhelper",
            ),
            ("helper", "provides \"helper\" witness=\"/usr/bin/helper\""),
            ("tool", "provides \"tool\" witness=\"/usr/bin/tool\""),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""witnesses":{"tool":["/usr/bin/tool"]}"#),
        "{plan}"
    );
}

#[test]
fn an_import_of_a_base_import_leaves_no_base_witness() {
    let plan = planned(
        "base-imports-witness",
        "; provides \"os-release\"; identity",
        "        tool",
        &[
            ("identity", "provides \"os-release\"\nhelper"),
            ("helper", "provides \"helper\" witness=\"/usr/bin/helper\""),
            ("tool", "provides \"tool\" witness=\"/usr/bin/tool\""),
        ],
    );
    assert!(
        squashed(&plan).contains(r#""witnesses":{"tool":["/usr/bin/tool"]}"#),
        "{plan}"
    );
}

#[test]
fn a_component_whose_lower_name_is_removed_no_longer_meets_the_broader_one() {
    let issues = checked(
        "component-lower-removed",
        "        consumer\n        manager\n        remover",
        &[
            ("consumer", "requires \"pm\""),
            ("manager", "provides \"pm/dnf5\""),
            ("remover", "removes \"pm/dnf5\""),
        ],
    );
    assert!(
        issues.contains("`consumer` requires `pm` and nothing enabled provides"),
        "{issues}"
    );
}

#[test]
fn a_base_component_installs_its_packages_and_files_in_its_own_layer() {
    let root = written(
        "base-ships",
        "        adapter",
        &[("adapter", "provides \"build-environment\"")],
    );
    write_base(&root, "fedora", "packages \"vim\"");
    std::fs::create_dir_all(root.join("components/base-image/example/files/etc"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/base-image/example/files/etc/base.conf"),
        "base",
    )
    .expect("the test repository is writable");
    let containerfile = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        containerfile.contains("install_packages 'vim'"),
        "{containerfile}"
    );
    assert!(
        containerfile.contains("/components/base-image/example/files/ /"),
        "{containerfile}"
    );
}

#[test]
fn a_base_version_tracker_of_its_own_reaches_renovate() {
    let root = written("base-own-tracker", "", &[]);
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        "schema-version 1\n\nbase \"example.invalid/base:{version}\"\nprovides \"rpm\" \"fedora\"\n\
         option \"arch\" type=\"string\" { default \"x\"; }\n\
         option \"version\" type=\"string\" { default \"1\"; renovate datasource=\"github-releases\" depName=\"owner/base\"; }\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nrenovate {\n    timezone \"UTC\"\n}\n",
    )
    .expect("the test repository is writable");
    let image = std::fs::read_to_string(root.join("components/checked.kdl"))
        .expect("the image file is written");
    std::fs::write(
        root.join("components/checked.kdl"),
        image.replace(
            "base-image { example }\n",
            "base-image { example { version \"1\"; } }\n",
        ),
    )
    .expect("the test repository is writable");
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(out.contains("owner/base"), "{out}");
    assert!(!out.contains("example.invalid/base\""), "{out}");
}

#[test]
fn an_inline_definition_records_the_image_file_as_its_origin() {
    let root = written(
        "inline-origin",
        "    tools {\n        packages \"vim\"\n    }\n    adapter",
        &[("adapter", "provides \"build-environment\"")],
    );
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        out.contains(r#""defined": "./components/checked.kdl""#),
        "{out}"
    );
}

#[test]
fn an_inline_definition_reads_its_own_option() {
    let root = written(
        "inline-option",
        "    tools {\n        option \"pkg\" type=\"string\" { default \"htop\"; }\n        packages \"{pkg}\"\n    }\n    adapter",
        &[("adapter", "provides \"build-environment\"")],
    );
    let found = problems(&root);
    let out = generated(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(found, "");
    assert!(out.contains("htop"), "{out}");
}

#[test]
fn a_component_that_installs_nothing_builds_no_layer() {
    let root = written("idle-layer", "        idle", &[("idle", "")]);
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let containerfile = files_named(&run, "Containerfile");
    assert!(
        !containerfile.contains("# ---- idle ----"),
        "{containerfile}"
    );
    assert!(
        !containerfile.contains("# ---- checked ----"),
        "{containerfile}"
    );
    assert!(script_if_any(&run, "components/idle.sh").is_empty());
}

fn based_as(name: &str, listing: &str) -> PathBuf {
    let root = written(name, "", &[]);
    let image = root.join("components/checked.kdl");
    let text = std::fs::read_to_string(&image).expect("the image file is written");
    std::fs::write(
        &image,
        text.replace(
            "base-image { example }",
            &format!("base-image {{ {listing} }}"),
        ),
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("components/base-image/example/component.kdl"),
        "schema-version 1\noption \"tag\" type=\"string\" { default \"a\"; }\nvariant \"x\" { set \"tag\" \"b\"; }\ndefault-variant \"x\"\nbase \"example:{tag}\"\nprovides \"rpm\" \"fedora\"\n",
    )
    .expect("the test repository is writable");
    root
}

#[test]
fn the_variant_the_build_lists_on_its_base_selects_the_base_values() {
    let root = based_as("base-variant", "example variant=\"x\"");
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("example:b"), "{plan}");
}

#[test]
fn a_pin_the_build_lists_on_a_local_base_is_refused() {
    let root = based_as("base-pin", "example pin=\"v1\"");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("which the user edits in place"), "{found}");
}

#[test]
fn a_component_that_lists_a_path_twice_is_refused() {
    let root = with_libraries(
        "listed-twice-in-component",
        &tools_repo(),
        &format!("{BASE}    desktop\n"),
        &[
            (
                "desktop",
                "description \"Desktop\"\ntargets \"fedora\"\ntools\ntools\n",
            ),
            (
                "desktop/tools",
                "description \"Tools\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("`desktop/tools` is listed twice"), "{found}");
}

#[test]
fn a_value_a_component_sets_reads_the_image_id() {
    let root = reference_repo("references-relay", "", "        relay", STAMP);
    std::fs::create_dir_all(root.join("components/relay"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/relay/component.kdl"),
        "schema-version 1\ndescription \"Relay\"\ntargets \"fedora\"\n    stamp {\n        home \"{image-id}-host\"\n    }\n",
    )
    .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let script = finalize_of(&run);
    assert!(
        script.contains("export OPT_HOME=\"checked-host\""),
        "{script}"
    );
}

#[test]
fn an_inline_definition_in_a_component_builds_and_records_its_manifest() {
    let root = with_libraries(
        "inline-in-component",
        &tools_repo(),
        &format!("{BASE}    desktop\n    adapter\n"),
        &[
            (
                "adapter",
                "targets \"fedora\"\nprovides \"build-environment\"\n",
            ),
            (
                "desktop",
                "description \"Desktop\"\ntargets \"fedora\"\ntools {\n    packages \"vim\"\n}\n",
            ),
        ],
    );
    let out = generated(&root);
    let why = why_of(&root, "desktop/tools");
    let _ = std::fs::remove_dir_all(root);
    assert!(out.contains("vim"), "{out}");
    assert!(
        out.contains(r#""defined": "./components/desktop/component.kdl""#),
        "{out}"
    );
    assert!(why.contains("`desktop` imports it"), "{why}");
}

#[test]
fn an_inline_definition_in_a_library_component_reads_from_that_library() {
    let root = with_libraries(
        "inline-in-library",
        &tools_repo(),
        &format!("{BASE}    podman library=\"tools\"\n    adapter\n"),
        &[
            ("adapter", "targets \"fedora\"\nprovides \"build-environment\"\n"),
            (
            "tools/podman",
            "description \"Podman\"\ntargets \"fedora\"\nextras {\n    packages \"podman-compose\"\n}\n",
            ),
        ],
    );
    let out = generated(&root);
    let why = why_of(&root, "podman/extras");
    let _ = std::fs::remove_dir_all(root);
    assert!(out.contains("podman-compose"), "{out}");
    assert!(why.contains("tools"), "{why}");
}

#[test]
fn a_pin_on_an_inline_definition_in_a_component_is_refused() {
    let root = with_libraries(
        "inline-pinned",
        &tools_repo(),
        &format!("{BASE}    desktop\n"),
        &[(
            "desktop",
            "description \"Desktop\"\ntargets \"fedora\"\ntools pin=\"v1\" {\n    packages \"vim\"\n}\n",
        )],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("`desktop` defines `desktop/tools` inline at `pin=\"v1\"`"),
        "{found}"
    );
}

#[test]
fn an_inline_provider_answers_only_its_own_image() {
    let root = written("inline-scope", "", &[("needs", "requires \"tool\"")]);
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nbuilds {\n    a\n    b\n}\n",
    )
    .expect("the test repository is writable");
    write_image(
        &root,
        "a",
        "schema-version 1\n\nbase-image { example }\ntools {\n    provides \"tool\"\n}\n",
    );
    write_image(
        &root,
        "b",
        "schema-version 1\n\nbase-image { example }\nneeds\n",
    );
    let issues = buildc::run(Command::Check, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        issues.contains("no component in the repository declares `provides \"tool\"`"),
        "{issues}"
    );
    assert_eq!(issues.matches("provides \"tool\"").count(), 1, "{issues}");
}

const PINNED_BASE: &str = "components/base-image/fedora-bootc-44/component.kdl";

fn conforming(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    if let Err(err) = std::fs::remove_dir_all(&root) {
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::NotFound,
            "{}: {err}",
            root.display()
        );
    }
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/repos/multi-image");
    let copied = std::process::Command::new("cp")
        .arg("-r")
        .arg(&fixture)
        .arg(&root)
        .status()
        .expect("cp runs");
    assert!(copied.success());
    root
}

fn edit(path: &std::path::Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(path).expect("the fixture file reads");
    assert!(text.contains(from), "{} holds no {from}", path.display());
    std::fs::write(path, text.replace(from, to)).expect("the fixture file writes");
}

fn zipped(root: &std::path::Path) {
    let archive = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/scap/datastream.zip");
    std::fs::copy(archive, root.join("scap.zip")).expect("the archive copies");
}

fn written_datastream(run: &buildc::Run) -> Option<&[u8]> {
    run.copies
        .iter()
        .find(|copy| copy.path.ends_with("workstation/scap/ssg-fedora-ds.xml"))
        .map(|copy| copy.bytes.as_slice())
}

#[test]
fn a_datastream_that_is_not_the_pinned_one_refuses_the_generate() {
    let root = conforming("scap-tampered");
    edit(
        &root.join(PINNED_BASE),
        "402fe92ace1c30bd5a9c0f2806f96b412fec6b781023459bd30c99c6c5163c7b",
        &"0".repeat(64),
    );
    let run = buildc::run(Command::Generate, None, &root);
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    let said = run.problems.issues.plain();
    assert!(said.contains("is not the datastream"), "{said}");
    assert!(said.contains("402fe92ace1c30bd5a9c0f2806f96b41"), "{said}");
    assert!(written_datastream(&run).is_none());
}

#[test]
fn a_committed_datastream_that_matches_its_pin_needs_no_fetch() {
    let root = conforming("scap-committed");
    let run = buildc::run(Command::Generate, None, &root);
    buildc::write_generated(&root, &run.files, &run.copies).unwrap();
    std::fs::remove_file(root.join("components/base-image/fedora-bootc-44/ssg-fedora-ds.xml"))
        .unwrap();
    let again = buildc::run(Command::Generate, None, &root);
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    assert_eq!(again.problems.issues.plain(), "");
    assert_eq!(written_datastream(&again), written_datastream(&run));
}

#[test]
fn a_zipped_datastream_is_read_from_its_member() {
    let root = conforming("scap-zipped");
    zipped(&root);
    edit(
        &root.join(PINNED_BASE),
        "url \"components/base-image/fedora-bootc-44/ssg-fedora-ds.xml\"",
        "url \"scap.zip\"",
    );
    let run = buildc::run(Command::Generate, None, &root);
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    assert_eq!(run.problems.issues.plain(), "");
    let expected =
        std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/scap/datastream.xml"))
            .unwrap();
    assert_eq!(written_datastream(&run), Some(expected.as_slice()));
}

#[test]
fn a_claim_the_pinned_datastream_does_not_reach_refuses_the_generate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/repos/enforced");
    let said = buildc::run(Command::Generate, None, &root)
        .problems
        .issues
        .plain();
    assert!(
        said.contains("9.9.9.9 reaches no rule in ssg-fedora-ds.xml"),
        "{said}"
    );
}

#[test]
fn a_zip_without_the_named_datastream_refuses_the_generate() {
    let root = conforming("scap-zip-missing");
    zipped(&root);
    let base = root.join(PINNED_BASE);
    edit(
        &base,
        "url \"components/base-image/fedora-bootc-44/ssg-fedora-ds.xml\"",
        "url \"scap.zip\"",
    );
    edit(
        &base,
        "scap-content \"ssg-fedora-ds.xml\"",
        "scap-content \"ssg-cs10-ds.xml\"",
    );
    let said = buildc::run(Command::Generate, None, &root)
        .problems
        .issues
        .plain();
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    let flat = unwrapped(&said);
    assert!(flat.contains("holds no ssg-cs10-ds.xml"), "{said}");
}

#[test]
fn a_scan_defaults_to_the_generated_datastream() {
    let root = conforming("scap-default");
    let (list, _, _) = buildc::declarations(&root);
    let measured = buildc::scap::datastream(&list, Some("workstation"));
    let unmeasured = buildc::scap::datastream(&list, Some("server"));
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    assert_eq!(
        measured.as_deref(),
        Ok("generated/workstation/scap/ssg-fedora-ds.xml")
    );
    assert_eq!(unmeasured.as_deref(), Ok(""));
}

#[test]
fn a_cloned_asset_resolves_into_the_plan_of_the_target_that_lists_it() {
    let root = conforming("clone-resolution");
    let commit = "0123456789abcdef0123456789abcdef01234567";
    edit(
        &root.join("components/server.kdl"),
        "    shared\n",
        "    shared\n    dev-tools\n",
    );
    let manifest = root.join("components/core/dev-tools/component.kdl");
    let text = std::fs::read_to_string(&manifest).expect("the fixture file reads");
    std::fs::write(
        &manifest,
        format!(
            "{text}\nasset \"src\" {{\n    pin {{\n        manual \"a test\"\n        version \"{commit}\"\n        url \"https://example.com/src.git\"\n    }}\n}}\n"
        ),
    )
    .expect("the fixture file writes");
    let run = buildc::run(Command::Plan, None, &root);
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    let plan = run.report.stdout;
    let resolved = format!("ASSET_RESOLUTIONS=core/dev-tools|src|{commit}|{commit}");
    assert_eq!(
        plan.matches(&resolved).count(),
        1,
        "{}",
        run.problems.issues.plain()
    );
}

#[test]
fn a_datastream_pin_that_is_neither_https_nor_a_repository_path_is_refused() {
    let root = conforming("scap-file-scheme");
    edit(
        &root.join(PINNED_BASE),
        "url \"components/base-image/fedora-bootc-44/ssg-fedora-ds.xml\"",
        "url \"file:///usr/share/xml/scap/ssg/content/ssg-fedora-ds.xml\"",
    );
    let said = buildc::run(Command::Generate, None, &root)
        .problems
        .issues
        .plain();
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    assert!(said.contains("datastream downloads over"), "{said}");
}

#[test]
fn a_changed_pin_url_does_not_reuse_the_committed_datastream() {
    let root = conforming("scap-moved-url");
    let run = buildc::run(Command::Generate, None, &root);
    buildc::write_generated(&root, &run.files, &run.copies).expect("generate writes");
    edit(
        &root.join(PINNED_BASE),
        "url \"components/base-image/fedora-bootc-44/ssg-fedora-ds.xml\"",
        "url \"moved/ssg-fedora-ds.xml\"",
    );
    let said = buildc::run(Command::Generate, None, &root)
        .problems
        .issues
        .plain();
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    assert!(said.contains("moved/ssg-fedora-ds.xml"), "{said}");
}

#[test]
fn an_enforced_audit_refuses_a_clone_that_names_no_commit_at_generate() {
    let root = conforming("clone-enforced");
    let repo = root.join("buildc.kdl");
    let text = std::fs::read_to_string(&repo).expect("buildc.kdl reads");
    std::fs::write(&repo, format!("{text}\naudit {{\n    enforce #true\n}}\n"))
        .expect("buildc.kdl writes");
    let manifest = root.join("components/core/shared/component.kdl");
    let text = std::fs::read_to_string(&manifest).expect("the fixture file reads");
    std::fs::write(
        &manifest,
        format!(
            "{text}\nasset \"src\" {{\n    pin {{\n        manual \"a test\"\n        url \"https://example.com/src.git\"\n    }}\n}}\n"
        ),
    )
    .expect("the fixture file writes");
    let said = buildc::run(Command::Generate, None, &root)
        .problems
        .issues
        .plain();
    std::fs::remove_dir_all(&root).expect("the scratch repository goes");
    assert!(said.contains("names no `version` to resolve"), "{said}");
    assert_eq!(
        said.matches("names no `version` to resolve").count(),
        1,
        "{said}"
    );
}

#[test]
fn a_named_image_or_target_must_be_declared() {
    let root = written("unknown-names", "", &[]);
    let issues = |command, arg| {
        buildc::run(command, Some(arg), &root)
            .problems
            .issues
            .plain()
    };
    let image = issues(Command::Section, "nosuch");
    let target = issues(Command::Summary, "nosuch");
    let known = issues(Command::Section, "checked");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        image.contains("`nosuch` is not a declared image"),
        "{image}"
    );
    assert!(
        target.contains("`nosuch` is not a build target"),
        "{target}"
    );
    assert!(!known.contains("is not a declared image"), "{known}");
}

fn with_libraries(name: &str, repo: &str, image: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("components")).expect("the test repository is writable");
    std::fs::write(root.join("buildc.kdl"), repo).expect("the test repository is writable");
    std::fs::write(
        root.join("components/checked.kdl"),
        format!("schema-version 1\n{image}"),
    )
    .expect("the test repository is writable");
    write_base(&root, "fedora", "");
    for (path, manifest) in files {
        let dir = root.join("components").join(path);
        std::fs::create_dir_all(&dir).expect("the test repository is writable");
        std::fs::write(
            dir.join("component.kdl"),
            format!("schema-version 1\n{manifest}"),
        )
        .expect("the test repository is writable");
    }
    root
}

fn problems(root: &std::path::Path) -> String {
    buildc::run(Command::Check, None, root)
        .problems
        .issues
        .plain()
}

fn why_of(root: &std::path::Path, component: &str) -> String {
    buildc::run(Command::Why, Some(component), root)
        .report
        .stdout
}

const BASE: &str = "    base-image { example }\n";

fn image_at_root(root: &std::path::Path) {
    std::fs::rename(
        root.join("components/checked.kdl"),
        root.join("checked.kdl"),
    )
    .expect("the test repository is writable");
    let repo = std::fs::read_to_string(root.join("buildc.kdl")).expect("the test repository reads");
    std::fs::write(
        root.join("buildc.kdl"),
        repo.replace("builds { checked }", "builds { checked \"./checked\" }"),
    )
    .expect("the test repository is writable");
    let image = root.join("checked.kdl");
    let text = std::fs::read_to_string(&image).expect("the test repository reads");
    let base = "base-image { example library=\"checked-library\" }";
    std::fs::write(&image, text.replace(BASE.trim(), base))
        .expect("the test repository is writable");
}

fn tools_repo() -> String {
    "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries default=\"checked-library\" {\n    local {\n        checked-library { source \".\" }\n        tools { source \"components/tools\" }\n    }\n}\n".to_string()
}

fn two_libraries(default: &str) -> String {
    format!(
        "schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries{default} {{\n    local {{\n        checked-library {{ source \".\" }}\n        tools {{ source \"components/tools\" }}\n        stable {{ source \"components/stable\" }}\n    }}\n}}\n",
        default = match default {
            "" => " default=\"checked-library\"",
            given => given,
        }
    )
}

#[test]
fn a_bare_name_that_only_another_library_holds_is_refused_with_the_library_to_add() {
    let root = with_libraries(
        "library-only-holder",
        &tools_repo(),
        &format!("{BASE}    podman\n"),
        &[(
            "tools/podman",
            "description \"Podman from tools\"\ntargets \"fedora\"\n",
        )],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    let found = unwrapped(&found);
    assert!(
        found.contains("lists `podman`. The path is in `tools` and not in this repository"),
        "{found}"
    );
    assert!(found.contains("add `library=\"tools\"`"), "{found}");
}

#[test]
fn a_build_reads_its_component_when_the_root_is_no_library() {
    let repo = "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    local {\n        tools { source \"components/tools\" }\n    }\n}\n";
    let tool = (
        "tools/fedora",
        "base \"quay.io/fedora/fedora-bootc:44\"\nprovides \"rpm\" \"fedora\"\n",
    );
    let root = with_libraries("library-no-root", repo, "fedora\n", &[tool]);
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");

    let root = with_libraries(
        "library-no-root-path",
        repo,
        "    fedora\n    podman\n",
        &[
            tool,
            ("podman", "description \"Podman\"\ntargets \"fedora\"\n"),
        ],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("reads `podman` from library `tools`, which does not hold it"),
        "{found}"
    );
}

#[test]
fn the_root_library_name_reads_this_repository() {
    let root = with_libraries(
        "library-root-name",
        &two_libraries(" default=\"tools\""),
        &format!("{BASE}    podman library=\"checked-library\"\n"),
        &[
            (
                "podman",
                "description \"Podman from here\"\ntargets \"fedora\"\n",
            ),
            (
                "tools/podman",
                "description \"Podman from tools\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("Podman from here"), "{why}");
    assert!(!why.contains("read from library"), "{why}");
}

#[test]
fn a_library_property_chooses_the_library_that_holds_the_path() {
    let root = with_libraries(
        "library-property",
        &two_libraries(""),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[
            (
                "tools/podman",
                "description \"Podman from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "stable/podman",
                "description \"Podman from stable\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("Podman from tools"), "{why}");
    assert!(!why.contains("Podman from stable"), "{why}");
}

#[test]
fn a_root_image_file_reads_the_default_library() {
    let root = with_libraries(
        "library-default",
        &two_libraries(" default=\"stable\""),
        &format!("{BASE}    podman\n"),
        &[
            (
                "tools/podman",
                "description \"Podman from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "stable/podman",
                "description \"Podman from stable\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    image_at_root(&root);
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("Podman from stable"), "{why}");
}

#[test]
fn the_default_library_settles_a_path_that_this_repository_also_holds() {
    let repo = "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries default=\"stable\" {\n    local {\n        checked-library { source \".\" }\n        stable { source \"components/stable\" }\n    }\n}\n";
    // stable is a folder of this repository's components and a library of its own. The same directory answers two paths.
    let files = [
        (
            "podman",
            "description \"Podman from here\"\ntargets \"fedora\"\n",
        ),
        (
            "stable/podman",
            "description \"Podman from stable\"\ntargets \"fedora\"\n",
        ),
    ];
    let root = with_libraries(
        "library-default-over-root",
        repo,
        &format!("{BASE}    podman\n"),
        &files,
    );
    image_at_root(&root);
    let found = problems(&root);
    let short = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    let root = with_libraries(
        "library-root-by-path",
        repo,
        &format!("{BASE}    stable {{\n        podman\n    }}\n"),
        &files,
    );
    let long = why_of(&root, "stable/podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(short.contains("read from library `stable`"), "{short}");
    assert!(!long.contains("read from library"), "{long}");
}

#[test]
fn a_bare_name_that_several_other_libraries_hold_names_each_of_them() {
    let root = with_libraries(
        "library-ambiguous",
        &two_libraries(""),
        &format!("{BASE}    podman\n"),
        &[
            (
                "tools/podman",
                "description \"Podman from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "stable/podman",
                "description \"Podman from stable\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("The path is in `tools` and `stable` and not in"),
        "{found}"
    );
    assert!(found.contains("`library=\"tools\"`"), "{found}");
}

fn two_kits() -> [(&'static str, &'static str); 4] {
    [
        (
            "tools/kit",
            "description \"Kit from tools\"\ntargets \"fedora\"\n",
        ),
        (
            "tools/kit/podman",
            "description \"Podman from tools\"\ntargets \"fedora\"\n",
        ),
        (
            "stable/kit",
            "description \"Kit from stable\"\ntargets \"fedora\"\n",
        ),
        (
            "stable/kit/podman",
            "description \"Podman from stable\"\ntargets \"fedora\"\n",
        ),
    ]
}

#[test]
fn a_child_library_leaves_a_parent_segment_of_another_library_refused() {
    let root = with_libraries(
        "library-ambiguous-parent",
        &two_libraries(""),
        &format!("{BASE}    kit {{\n        podman library=\"tools\"\n    }}\n"),
        &two_kits(),
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("lists `kit`. The path is in `tools` and `stable`"),
        "{found}"
    );
}

#[test]
fn an_undeclared_library_on_a_parent_segment_is_refused() {
    let root = with_libraries(
        "library-undeclared-parent",
        &two_libraries(" default=\"stable\""),
        &format!("{BASE}    kit library=\"typo\" {{\n        podman library=\"tools\"\n    }}\n"),
        &two_kits(),
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("reads `kit` from `typo` and `libraries` does not declare it"),
        "{found}"
    );
}

#[test]
fn the_default_library_settles_a_parent_segment_while_its_child_names_another() {
    let root = with_libraries(
        "library-default-parent",
        &two_libraries(" default=\"stable\""),
        &format!("{BASE}    kit {{\n        podman library=\"tools\"\n    }}\n"),
        &two_kits(),
    );
    image_at_root(&root);
    let found = problems(&root);
    let kit = why_of(&root, "kit");
    let podman = why_of(&root, "kit/podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(kit.contains("Kit from stable"), "{kit}");
    assert!(podman.contains("Podman from tools"), "{podman}");
}

#[test]
fn a_relative_path_stays_in_the_library_that_lists_it() {
    let root = with_libraries(
        "library-relative",
        &tools_repo(),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[
            (
                "tools/podman",
                "description \"Podman\"\ntargets \"fedora\"\n\"../cuda\"\n",
            ),
            // stable/cuda is a component of the default library. The refusal names tools and proves the climb stayed there.
            ("stable/cuda", "description \"CUDA\"\ntargets \"fedora\"\n"),
        ],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("reads `cuda` from library `tools`, which does not hold it"),
        "{found}"
    );
}

#[test]
fn a_library_component_names_the_library_of_a_component_outside_its_own() {
    let root = with_libraries(
        "library-rooted-import",
        &two_libraries(""),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[
            (
                "tools/podman",
                "description \"Podman\"\ntargets \"fedora\"\ncuda\n",
            ),
            ("stable/cuda", "description \"CUDA\"\ntargets \"fedora\"\n"),
        ],
    );
    let bare = problems(&root);
    std::fs::write(
        root.join("components/tools/podman/component.kdl"),
        "schema-version 1\ndescription \"Podman\"\ntargets \"fedora\"\ncuda library=\"stable\"\n",
    )
    .expect("the test repository is writable");
    let found = problems(&root);
    let why = why_of(&root, "cuda");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        bare.contains("lists `cuda`. The path is in `stable` and not in"),
        "{bare}"
    );
    assert_eq!(found, "");
    assert!(why.contains("CUDA"), "{why}");
    assert!(why.contains("`podman` imports it into `checked`."), "{why}");
}

#[test]
fn two_paths_to_one_component_directory_are_refused() {
    let root = with_libraries(
        "library-one-directory",
        &tools_repo(),
        &format!("{BASE}    tools {{ podman }}\n    podman library=\"tools\"\n"),
        &[(
            "tools/podman",
            "description \"Podman\"\ntargets \"fedora\"\n",
        )],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("are one component directory"), "{found}");
    assert!(found.contains("`tools/podman` and `podman`"), "{found}");
}

#[test]
fn an_undeclared_library_is_refused() {
    let root = with_libraries(
        "library-undeclared",
        &tools_repo(),
        &format!("{BASE}    podman library=\"nope\"\n"),
        &[(
            "tools/podman",
            "description \"Podman\"\ntargets \"fedora\"\n",
        )],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("from `nope` and `libraries` does not declare it"),
        "{found}"
    );
}

#[test]
fn a_remote_library_without_a_cache_cannot_hold_a_path() {
    let root = with_libraries(
        "library-no-cache",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    local {\n        local-library { source \".\" }\n    }\n    remote {\n        stable { source \"https://example.invalid/library\" }\n    }\n}\n",
        &format!("{BASE}    podman\n"),
        &[],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("which no library holds"), "{found}");
    assert!(
        found.contains("buildc cannot read the components folder of `stable`"),
        "{found}"
    );
}

#[test]
fn a_written_library_without_a_cache_is_named() {
    let root = with_libraries(
        "library-written-no-cache",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    local {\n        local-library { source \".\" }\n    }\n    remote {\n        stable { source \"https://example.invalid/library\" }\n    }\n}\n",
        &format!("{BASE}    podman library=\"stable\"\n"),
        &[],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("from library `stable`, which has no components"),
        "{found}"
    );
}

#[test]
fn a_base_component_loads_from_its_library() {
    let root = with_libraries(
        "library-base",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries default=\"buildc-org\" {\n    local {\n        buildc-org { source \".\" }\n        upstream { source \"components/upstream\" }\n    }\n}\n",
        "fedora library=\"upstream\"\n",
        &[(
            "upstream/fedora",
            "base \"quay.io/fedora/fedora-bootc:44\"\nprovides \"rpm\" \"fedora\"\n",
        )],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_library_on_a_parent_node_holds_for_every_path_below_it() {
    let root = with_libraries(
        "library-context",
        &two_libraries(""),
        &format!("{BASE}\n    kit library=\"tools\" {{\n        podman\n    }}\n"),
        &[
            (
                "tools/kit",
                "description \"Kit from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "tools/kit/podman",
                "description \"Podman from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "stable/kit/podman",
                "description \"Podman from stable\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let why = why_of(&root, "kit/podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("Podman from tools"), "{why}");
}

#[test]
fn a_library_component_ships_its_files_into_the_generated_output() {
    let root = with_libraries(
        "library-overlay",
        &tools_repo(),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[(
            "tools/podman",
            "description \"Podman\"\ntargets \"fedora\"\n",
        )],
    );
    let config = root.join("components/tools/podman/files/etc/podman.conf");
    std::fs::create_dir_all(config.parent().expect("the file has a parent"))
        .expect("the test repository is writable");
    std::fs::write(&config, "hello\n").expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let containerfile = run
        .files
        .iter()
        .find(|(path, _)| path.ends_with("Containerfile"))
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    let shipped = run
        .copies
        .iter()
        .find(|copy| {
            copy.path
                .ends_with("components/podman/files/etc/podman.conf")
        })
        .expect("the overlay reaches the generated output");
    let _ = std::fs::remove_dir_all(root);
    assert!(containerfile.contains("podman/files/ /"), "{containerfile}");
    assert_eq!(shipped.bytes, b"hello\n");
}

#[test]
fn a_written_library_that_lacks_the_path_is_refused() {
    let root = with_libraries(
        "library-written-lacks",
        &tools_repo(),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[
            (
                "podman",
                "description \"Local podman\"\ntargets \"fedora\"\n",
            ),
            ("tools/other", "description \"Other\"\ntargets \"fedora\"\n"),
        ],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("reads `podman` from library `tools`, which does not hold it"),
        "{found}"
    );
}

#[test]
fn the_outer_path_builds_a_parent_that_is_a_component() {
    let root = with_libraries(
        "library-outer-path",
        &tools_repo(),
        &format!("{BASE}    tools {{ podman }}\n"),
        &[
            ("tools", "description \"Tools\"\ntargets \"fedora\"\n"),
            (
                "tools/podman",
                "description \"Podman\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(plan.contains("\"path\": \"tools\""), "{plan}");
    assert!(plan.contains("\"path\": \"tools/podman\""), "{plan}");
}

#[test]
fn a_local_component_that_only_ships_a_library_collected_file_is_read() {
    let root = with_libraries(
        "library-collector",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries default=\"checked-library\" {\n    local {\n        checked-library { source \".\" }\n        collectors { source \"upstream\" }\n    }\n}\n",
        &format!(
            "{BASE}    menu library=\"collectors\"\n    noise\n"
        ),
        &[],
    );
    let menu = root.join("upstream/menu");
    std::fs::create_dir_all(&menu).expect("the test repository is writable");
    std::fs::write(
        menu.join("component.kdl"),
        "schema-version 1\ndescription \"Menu\"\ntargets \"fedora\"\ncollects \"justfile.inc\" into=\"/usr/share/menu/justfile.apps\" priority=500\n",
    )
    .expect("the test repository is writable");
    let noise = root.join("components/noise");
    std::fs::create_dir_all(&noise).expect("the test repository is writable");
    std::fs::write(noise.join("justfile.inc"), "x\n").expect("the test repository is writable");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_fragment_component_ships_its_own_files() {
    let root = written(
        "fragment-files",
        "        spliced",
        &[("spliced", "fragment position=\"after\"")],
    );
    std::fs::write(
        root.join("components/spliced/Containerfile.inc"),
        "RUN /ctx/components/spliced/setup.sh\n",
    )
    .expect("the test repository is writable");
    std::fs::write(root.join("components/spliced/setup.sh"), "true\n")
        .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let copied = run
        .copies
        .iter()
        .any(|copy| copy.path.ends_with("components/spliced/setup.sh"));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    assert!(copied, "the fragment's own file is copied with it");
}

#[test]
fn a_library_component_without_a_manifest_loads_bare() {
    let root = with_libraries(
        "library-bare",
        &tools_repo(),
        &format!("{BASE}    bare library=\"tools\"\n"),
        &[],
    );
    let bare = root.join("components/tools/bare");
    std::fs::create_dir_all(&bare).expect("the test repository is writable");
    std::fs::write(bare.join("component.sh"), "echo bare\n")
        .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let copied = run
        .copies
        .iter()
        .any(|copy| copy.path.ends_with("components/bare/component.sh"));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    assert!(copied, "the bare component's script is copied");
}

#[test]
fn two_references_to_one_path_from_two_libraries_are_refused() {
    let root = with_libraries(
        "library-two-references",
        &two_libraries(""),
        &format!("{BASE}    maker\n    consumer\n"),
        &[
            (
                "tools/podman",
                "description \"Podman from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "stable/podman",
                "description \"Podman from stable\"\ntargets \"fedora\"\n",
            ),
            (
                "maker",
                "description \"Maker\"\ntargets \"fedora\"\npodman library=\"tools\"\n",
            ),
            (
                "consumer",
                "description \"Consumer\"\ntargets \"fedora\"\n\"/podman\" library=\"stable\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("reads `podman` from `stable`"), "{found}");
    assert!(found.contains("`maker` reads it from"), "{found}");
}

#[test]
fn a_remote_library_component_loads_from_its_cache() {
    let root = with_libraries(
        "library-cache",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    local {\n        local-library { source \".\" }\n    }\n    remote {\n        stable { source \"https://example.invalid/library\"; version \"v1\" }\n    }\n}\n",
        &format!("{BASE}    podman library=\"stable\"\n"),
        &[],
    );
    let cache = buildc::collection::seed(
        &root,
        "https://example.invalid/library",
        "v1",
        &"1".repeat(40),
    )
    .expect("the source key is computed");
    std::fs::create_dir_all(cache.join("components/podman"))
        .expect("the test repository is writable");
    std::fs::write(
        cache.join("buildc.kdl"),
        "schema-version 1\nname \"Upstream\"\n",
    )
    .expect("the test repository is writable");
    std::fs::write(
        cache.join("components/podman/component.kdl"),
        "schema-version 1\ndescription \"Podman from cache\"\ntargets \"fedora\"\n",
    )
    .expect("the test repository is writable");
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("Podman from cache"), "{why}");
    assert!(why.contains("read from library `stable`"), "{why}");
}

const REMOTE: &str = "https://example.invalid/library";

fn remote_repo(name: &str, tree: &str, files: &[(&str, &str)]) -> PathBuf {
    with_libraries(
        name,
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n"),
        &format!("{BASE}{tree}\n"),
        files,
    )
}

fn remote_at(root: &std::path::Path, selector: &str, mark: char) -> String {
    let commit = mark.to_string().repeat(40);
    let cache = buildc::collection::seed(root, REMOTE, selector, &commit)
        .expect("the source key is computed");
    std::fs::write(
        cache.join("buildc.kdl"),
        "schema-version 1\nname \"Upstream\"\n",
    )
    .expect("the test repository is writable");
    std::fs::create_dir_all(cache.join("components/podman"))
        .expect("the test repository is writable");
    std::fs::write(
        cache.join("components/podman/component.kdl"),
        // Each commit gives podman its own description. `why` shows which commit the build read.
        format!("schema-version 1\ndescription \"Podman {mark}\"\ntargets \"fedora\"\n"),
    )
    .expect("the test repository is writable");
    std::fs::create_dir_all(cache.join("components/kit/podman"))
        .expect("the test repository is writable");
    std::fs::write(
        cache.join("components/kit/podman/component.kdl"),
        format!("schema-version 1\ndescription \"Podman {mark}\"\ntargets \"fedora\"\n"),
    )
    .expect("the test repository is writable");
    commit
}

const OTHER: &str = "https://example.invalid/other";

fn library_across(name: &str, names: &str, tree: &str, listing: &str) -> PathBuf {
    let root = with_libraries(
        name,
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\" }}\n        {names}\n    }}\n}}\n"),
        &format!("{BASE}{tree}"),
        &[],
    );
    for (url, path, manifest) in [
        (
            REMOTE,
            "podman",
            format!("description \"Podman\"\ntargets \"fedora\"\n{listing}\n"),
        ),
        (
            REMOTE,
            "tools/shell",
            "description \"Shell from stable\"\ntargets \"fedora\"\n".to_string(),
        ),
        (
            OTHER,
            "tools/cuda",
            "description \"CUDA from other\"\ntargets \"fedora\"\n".to_string(),
        ),
    ] {
        let cache = buildc::collection::seed(&root, url, "HEAD", &"a".repeat(40))
            .expect("the source key is computed");
        std::fs::write(
            cache.join("buildc.kdl"),
            format!(
                "schema-version 1\nlibraries {{ remote {{ theirs {{ source \"{OTHER}\" }} }} }}\n"
            ),
        )
        .expect("the test repository is writable");
        let dir = cache.join("components").join(path);
        std::fs::create_dir_all(&dir).expect("the test repository is writable");
        std::fs::write(
            dir.join("component.kdl"),
            format!("schema-version 1\n{manifest}"),
        )
        .expect("the test repository is writable");
    }
    root
}

#[test]
fn a_library_names_another_library_by_its_source_or_by_its_own_name_for_it() {
    // The declared source ends in `.git` and the nested listing ends in `/` because an address matches without either suffix.
    let mine = format!("mine {{ source \"{OTHER}.git\" }}");
    let tree = "    podman library=\"stable\"\n";
    for (case, listing) in [
        ("source", format!("tools.cuda library=\"{OTHER}\"")),
        ("name", "tools.cuda library=\"theirs\"".to_string()),
        (
            "nested",
            format!("tools {{\n    cuda library=\"{OTHER}/\"\n}}"),
        ),
    ] {
        let root = library_across(&format!("library-by-{case}"), &mine, tree, &listing);
        let url = format!("{OTHER}.git");
        let cache = buildc::collection::seed(&root, &url, "HEAD", &"b".repeat(40)).unwrap();
        let dir = cache.join("components/tools/cuda");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(cache.join("buildc.kdl"), "schema-version 1\n").unwrap();
        std::fs::write(
            dir.join("component.kdl"),
            "schema-version 1\ndescription \"CUDA from other\"\ntargets \"fedora\"\n",
        )
        .unwrap();
        let found = problems(&root);
        let why = why_of(&root, "tools/cuda");
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(found, "", "{case}");
        assert!(why.contains("CUDA from other"), "{case}: {why}");
        assert!(why.contains("read from library `mine`"), "{case}: {why}");
    }
}

#[test]
fn a_library_that_the_user_does_not_declare_is_refused_and_never_read() {
    let tree = "    podman library=\"stable\"\n";
    let by_source = library_across(
        "library-source-undeclared",
        "",
        tree,
        &format!("tools.cuda library=\"{OTHER}\""),
    );
    let source = unwrapped(&problems(&by_source));
    let _ = std::fs::remove_dir_all(by_source);
    let by_name = library_across(
        "library-name-undeclared",
        "",
        tree,
        "tools.cuda library=\"stable\"",
    );
    let name = unwrapped(&problems(&by_name));
    let _ = std::fs::remove_dir_all(by_name);
    assert!(
        source.contains(&format!(
            "from {OTHER} and `libraries` does not declare that address"
        )),
        "{source}"
    );
    assert!(
        name.contains(
            "the `buildc.kdl` of library `stable` declares no `https://` source for `stable`"
        ),
        "{name}"
    );
}

fn seeded(root: &std::path::Path, url: &str, selector: &str, files: &[(&str, &str)]) {
    let cache = buildc::collection::seed(root, url, selector, &"c".repeat(40))
        .expect("the source key is computed");
    for (path, text) in files {
        let file = cache.join(path);
        std::fs::create_dir_all(file.parent().expect("the file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, format!("schema-version 1\n{text}"))
            .expect("the test repository is writable");
    }
}

#[test]
fn a_library_path_reads_as_written_below_a_folder_of_the_listing_component() {
    let root = with_libraries(
        "library-below-own-folder",
        &two_libraries(""),
        &format!("{BASE}    holder\n"),
        &[
            (
                "holder",
                "description \"Holder\"\ntargets \"fedora\"\ngroup {\n    deep library=\"tools\"\n    near\n}\n",
            ),
            ("holder/group/near", "description \"Near\"\ntargets \"fedora\"\n"),
            ("tools/group/deep", "description \"Deep from tools\"\ntargets \"fedora\"\n"),
        ],
    );
    let found = problems(&root);
    let deep = why_of(&root, "group/deep");
    let near = why_of(&root, "holder/group/near");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(deep.contains("Deep from tools"), "{deep}");
    assert!(near.contains("Near"), "{near}");
}

#[test]
fn a_library_whose_components_are_in_another_repository_keeps_its_own_library_names() {
    const ITEMS: &str = "https://example.invalid/items";
    let root = library_across(
        "library-names-of-named-repository",
        &format!("mine {{ source \"{OTHER}\" }}"),
        "    podman library=\"stable\"\n",
        "",
    );
    let repo = std::fs::read_to_string(root.join("buildc.kdl")).unwrap();
    std::fs::write(
        root.join("buildc.kdl"),
        repo.replace(
            "local-library { source \".\" }",
            "local-library { source \".\" }\n        theirs { source \"trap\" }",
        ),
    )
    .unwrap();
    let trap = root.join("trap/tools/cuda");
    std::fs::create_dir_all(&trap).unwrap();
    std::fs::write(
        trap.join("component.kdl"),
        "schema-version 1\ndescription \"CUDA from the trap\"\ntargets \"fedora\"\n",
    )
    .unwrap();
    seeded(
        &root,
        REMOTE,
        "HEAD",
        &[(
            "buildc.kdl",
            &format!("library {{ components \"{ITEMS}\" }}\nlibraries {{ remote {{ theirs {{ source \"{OTHER}\" }} }} }}\n"),
        )],
    );
    seeded(
        &root,
        ITEMS,
        "HEAD",
        &[(
            "podman/component.kdl",
            "description \"Podman\"\ntargets \"fedora\"\ntools.cuda library=\"theirs\"\n",
        )],
    );
    let found = problems(&root);
    let why = why_of(&root, "tools/cuda");
    seeded(
        &root,
        ITEMS,
        "HEAD",
        &[
            (
                "buildc.kdl",
                &format!("libraries {{ remote {{ ours {{ source \"{OTHER}\" }} }} }}\n"),
            ),
            (
                "components/podman/component.kdl",
                "description \"Podman\"\ntargets \"fedora\"\ntools.cuda library=\"ours\"\n",
            ),
        ],
    );
    let own_names = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("CUDA from other"), "{why}");
    assert_eq!(own_names, "");
}

#[test]
fn a_name_that_an_unread_library_may_hold_is_reported_with_that_library() {
    let root = library_across(
        "library-unread-elsewhere",
        "absent { source \"https://example.invalid/absent\" }",
        "    podman library=\"stable\"\n",
        "tools.gone",
    );
    let found = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("`podman` lists `tools/gone`, which no library holds"),
        "{found}"
    );
    assert!(
        found.contains("buildc cannot read the components folder of `absent`"),
        "{found}"
    );
}

#[test]
fn a_library_that_names_another_by_a_path_is_told_to_write_its_source() {
    let root = library_across(
        "library-name-by-path",
        "",
        "    podman library=\"stable\"\n",
        "tools.shell library=\"beside\"",
    );
    seeded(
        &root,
        REMOTE,
        "HEAD",
        &[
            (
                "buildc.kdl",
                "libraries { local { beside { source \"../beside\" } } }\n",
            ),
            (
                "components/podman/component.kdl",
                "description \"Podman\"\ntargets \"fedora\"\ntools.shell library=\"beside\"\n",
            ),
            (
                "components/tools/shell/component.kdl",
                "description \"Shell from stable\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains(
            "the `buildc.kdl` of library `stable` declares no `https://` source for `beside`"
        ),
        "{found}"
    );
}

#[test]
fn a_declared_source_is_read_before_a_checkout_with_the_same_base_url() {
    let root = library_across(
        "library-checkout-beside-remote",
        &format!("mine {{ source \"{OTHER}\" }}"),
        "    podman library=\"stable\"\n",
        &format!("tools.cuda library=\"{OTHER}\""),
    );
    let repo = std::fs::read_to_string(root.join("buildc.kdl")).unwrap();
    std::fs::write(
        root.join("buildc.kdl"),
        repo.replace(
            "local-library { source \".\" }",
            "local-library { source \".\" }\n        checkout { source \"checkout\" }",
        ),
    )
    .unwrap();
    for (path, text) in [
        ("buildc.kdl", format!("base-url \"{OTHER}\"\n")),
        (
            "components/tools/cuda/component.kdl",
            "description \"CUDA from the checkout\"\ntargets \"fedora\"\n".to_string(),
        ),
    ] {
        let file = root.join("checkout").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, format!("schema-version 1\n{text}")).unwrap();
    }
    let found = problems(&root);
    let why = why_of(&root, "tools/cuda");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("CUDA from other"), "{why}");
}

#[test]
fn a_remote_library_does_not_stand_in_for_the_library_that_its_base_url_names() {
    const FORK: &str = "https://example.invalid/fork";
    let root = library_across(
        "library-fork-base-url",
        &format!("fork {{ source \"{FORK}\" }}"),
        "    podman library=\"stable\"\n",
        &format!("tools.cuda library=\"{OTHER}\""),
    );
    seeded(
        &root,
        FORK,
        "HEAD",
        &[
            ("buildc.kdl", &format!("base-url \"{OTHER}\"\n")),
            (
                "components/tools/cuda/component.kdl",
                "description \"CUDA from the fork\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains(&format!(
            "from {OTHER} and `libraries` does not declare that address"
        )),
        "{found}"
    );
}

#[test]
fn a_source_that_two_libraries_share_reads_the_default_library_or_is_refused() {
    let names = format!(
        "mine {{ source \"{OTHER}\" }}\n        next {{ source \"{OTHER}\"; version \"next\" }}"
    );
    let root = library_across(
        "library-shared-source",
        &names,
        "    podman library=\"stable\"\n",
        &format!("tools.cuda library=\"{OTHER}\""),
    );
    seeded(
        &root,
        OTHER,
        "next",
        &[
            ("buildc.kdl", ""),
            (
                "components/tools/cuda/component.kdl",
                "description \"CUDA from next\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let refused = unwrapped(&problems(&root));
    let repo = std::fs::read_to_string(root.join("buildc.kdl")).unwrap();
    std::fs::write(
        root.join("buildc.kdl"),
        repo.replace("libraries {", "libraries default=\"next\" {"),
    )
    .unwrap();
    let found = problems(&root);
    let why = why_of(&root, "tools/cuda");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.contains("reads `tools/cuda` from a source that `mine` and `next` share"),
        "{refused}"
    );
    assert_eq!(found, "");
    assert!(why.contains("CUDA from next"), "{why}");
}

#[test]
fn a_library_without_an_address_is_offered_with_the_base_url_to_set() {
    let root = with_libraries(
        "library-no-address",
        &two_libraries(""),
        &format!("{BASE}    podman library=\"stable\"\n"),
        &[
            (
                "stable/components/podman",
                "description \"Podman\"\ntargets \"fedora\"\ncuda.kit\n",
            ),
            (
                "tools/cuda/kit",
                "description \"Kit\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    std::fs::write(
        root.join("components/stable/buildc.kdl"),
        "schema-version 1\n",
    )
    .unwrap();
    let bare = unwrapped(&problems(&root));
    let tools = root.join("components/tools/buildc.kdl");
    std::fs::write(&tools, "schema-version 1\nlibrary { components \".\" }\n").unwrap();
    let nameless = unwrapped(&problems(&root));
    std::fs::write(
        &tools,
        format!("schema-version 1\nbase-url \"{OTHER}\"\nlibrary {{ components \".\" }}\n"),
    )
    .unwrap();
    let named = unwrapped(&problems(&root));
    let podman = root.join("components/stable/components/podman/component.kdl");
    let listing = std::fs::read_to_string(&podman).unwrap();
    std::fs::write(
        &podman,
        listing.replace("cuda.kit", &format!("cuda.kit library=\"{OTHER}\"")),
    )
    .unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        bare.contains(
            "add a `buildc.kdl` to `tools` that sets `base-url` and `library { components \".\" }`"
        ),
        "{bare}"
    );
    assert!(
        nameless.contains("set `base-url` in the `buildc.kdl` of `tools`"),
        "{nameless}"
    );
    assert!(
        named.contains(&format!("add `library=\"{OTHER}\"`")),
        "{named}"
    );
    assert_eq!(found, "");
}

#[test]
fn a_local_checkout_stands_in_for_the_library_that_its_base_url_names() {
    let root = with_libraries(
        "library-checkout",
        &two_libraries(""),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[
            (
                "tools/podman",
                &format!("description \"Podman\"\ntargets \"fedora\"\ncuda library=\"{OTHER}\"\n"),
            ),
            (
                "stable/components/cuda",
                "description \"CUDA from the checkout\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    std::fs::write(
        root.join("components/stable/buildc.kdl"),
        format!("schema-version 1\nbase-url \"{OTHER}\"\n"),
    )
    .expect("the test repository is writable");
    let found = problems(&root);
    let why = why_of(&root, "cuda");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("CUDA from the checkout"), "{why}");
}

#[test]
fn a_listing_nearer_the_build_replaces_a_component_that_a_library_lists() {
    let pin = "a".repeat(40);
    let root = library_across(
        "library-replaced",
        "",
        "    podman library=\"stable\"\n    tools { shell }\n",
        &format!("tools.shell pin=\"{pin}\""),
    );
    let unlisted = unwrapped(&problems(&root));
    let dir = root.join("components/tools/shell");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("component.kdl"),
        "schema-version 1\ndescription \"Shell from here\"\ntargets \"fedora\"\n",
    )
    .unwrap();
    let found = problems(&root);
    let why = why_of(&root, "tools/shell");
    std::fs::write(
        root.join("components/checked.kdl"),
        format!("schema-version 1\n{BASE}    podman library=\"stable\"\n"),
    )
    .unwrap();
    let bare = why_of(&root, "tools/shell");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        unlisted
            .contains("lists `tools/shell`. The path is in `stable` and not in this repository"),
        "{unlisted}"
    );
    assert_eq!(found, "");
    assert!(why.contains("Shell from here"), "{why}");
    assert!(bare.contains("Shell from stable"), "{bare}");
}

fn shared_by_two(name: &str, image: &str, components: &[(&str, &str)]) -> PathBuf {
    let root = with_libraries(
        name,
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries default=\"here\" {\n    local {\n        here { source \".\" }\n        one { source \"one\" }\n        two { source \"two\" }\n    }\n}\n",
        &format!("{BASE}{image}"),
        &[],
    );
    for (path, listing) in components {
        let dir = root.join(path);
        std::fs::create_dir_all(&dir).expect("the test repository is writable");
        std::fs::write(
            dir.join("component.kdl"),
            format!("schema-version 1\ndescription \"{path}\"\ntargets \"fedora\"\n{listing}\n"),
        )
        .expect("the test repository is writable");
    }
    root
}

#[test]
fn the_order_of_the_listings_does_not_choose_the_library() {
    let listed = |name: &str, image: &str| {
        let root = shared_by_two(
            name,
            image,
            &[
                ("one/shared", ""),
                ("two/shared", ""),
                ("one/far", "shared"),
                ("one/near", "far\nshared library=\"two\""),
                ("one/beside", "shared library=\"two\""),
            ],
        );
        let said = (unwrapped(&problems(&root)), why_of(&root, "shared"));
        let _ = std::fs::remove_dir_all(root);
        said
    };
    for (name, image) in [
        (
            "library-far-first",
            "    far library=\"one\"\n    near library=\"one\"\n",
        ),
        (
            "library-near-first",
            "    near library=\"one\"\n    far library=\"one\"\n",
        ),
    ] {
        let (found, why) = listed(name, image);
        assert_eq!(found, "", "{name}");
        assert!(why.contains("two/shared"), "{name}: {why}");
    }
    let (found, _) = listed(
        "library-siblings",
        "    far library=\"one\"\n    beside library=\"one\"\n",
    );
    assert!(
        found.contains("`beside` reads `shared` from `two` and `far` reads it from `one`"),
        "{found}"
    );
}

#[test]
fn a_group_in_the_library_of_the_file_holds_its_children_when_another_library_holds_a_component_there(
) {
    let root = shared_by_two(
        "library-group",
        "    kit {\n        extra\n    }\n",
        &[("components/kit/extra", ""), ("one/kit", "")],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_library_can_name_itself() {
    let root = shared_by_two(
        "library-itself",
        "    far library=\"one\"\n",
        &[
            ("one/components/far", "shared library=\"me\""),
            ("one/components/shared", ""),
            ("two/shared", ""),
        ],
    );
    std::fs::write(
        root.join("one/buildc.kdl"),
        "schema-version 1\nlibraries { local { me { source \".\" } } }\n",
    )
    .expect("the test repository is writable");
    let (found, why) = (problems(&root), why_of(&root, "shared"));
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("one/components/shared"), "{why}");
}

#[test]
fn a_named_library_is_read_from_its_root_and_not_below_the_listing_component() {
    let root = shared_by_two(
        "library-root",
        "    far library=\"one\"\n",
        &[
            ("one/far", "inner library=\"two\""),
            ("one/far/inner", ""),
            ("two/inner", ""),
        ],
    );
    let (found, why) = (problems(&root), why_of(&root, "inner"));
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("two/inner"), "{why}");
}

#[test]
fn a_replaced_component_chooses_no_library_for_another_path() {
    let root = shared_by_two(
        "library-choice-dropped",
        "    far library=\"one\"\n    lister library=\"one\"\n    replacer library=\"one\"\n",
        &[
            ("one/shared", ""),
            ("two/shared", ""),
            ("one/far", "shared"),
            ("one/lister", "group"),
            ("one/group", "chooser"),
            ("one/chooser", "far\nshared library=\"two\""),
            ("two/group", ""),
            ("one/replacer", "lister\ngroup library=\"two\""),
        ],
    );
    let found = problems(&root);
    let (shared, group) = (why_of(&root, "shared"), why_of(&root, "group"));
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(group.contains("two/group"), "{group}");
    assert!(shared.contains("one/shared"), "{shared}");
}

#[test]
fn a_component_from_the_chosen_library_can_choose_the_library_of_another_path() {
    let root = shared_by_two(
        "library-choice-follows",
        "    start library=\"one\"\n    far library=\"one\"\n    near library=\"one\"\n",
        &[
            ("one/start", "first"),
            ("one/far", "second"),
            ("one/near", "start\nfirst library=\"two\""),
            ("one/first", "far\nsecond"),
            ("two/first", "far library=\"one\"\nsecond"),
            ("one/second", ""),
            ("two/second", ""),
        ],
    );
    let found = problems(&root);
    let (first, second) = (why_of(&root, "first"), why_of(&root, "second"));
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(first.contains("two/first"), "{first}");
    assert!(second.contains("two/second"), "{second}");
}

#[test]
fn a_repository_that_declares_only_remote_libraries_reads_no_root_library() {
    let root = with_libraries(
        "library-remote-only",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    remote {\n        stable { source \"https://example.invalid/stable\" }\n    }\n}\n",
        &format!("{BASE}    cuda\n"),
        &[("cuda", "description \"CUDA from here\"\ntargets \"fedora\"\n")],
    );
    let cache = buildc::collection::seed(
        &root,
        "https://example.invalid/stable",
        "HEAD",
        &"a".repeat(40),
    )
    .expect("the source key is computed");
    std::fs::write(cache.join("buildc.kdl"), "schema-version 1\n")
        .expect("the test repository is writable");
    let found = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("lists `cuda`, which no library holds"),
        "{found}"
    );
}

fn lock(root: &std::path::Path) -> bool {
    let run = buildc::run(Command::Generate, None, root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    let list = &run.reading.list;
    let agreed: Vec<&str> = list
        .plugins
        .iter()
        .map(|enabled| enabled.plugin.name.as_str())
        .collect();
    let before = buildc::provenance::repo_lock::Lock::read(root);
    buildc::provenance::repo_lock::of(list, &before, &agreed)
        .write(root)
        .expect("the lock is writable")
}

fn generate(root: &std::path::Path) {
    buildc::dispatch::dispatch(
        buildc::command::Verb::Generate,
        "generate",
        &[],
        buildc::dispatch::Flags::default(),
        &common::prompt::Prompt::silent(),
        &buildc::command::Context::Repo(root.to_path_buf()),
    )
    .unwrap_or_else(|err| panic!("{}", err.message()));
}

fn update(
    root: &std::path::Path,
    verb: buildc::command::Verb,
    rest: &[&str],
    agree: bool,
) -> Result<(), String> {
    buildc::dispatch::dispatch(
        verb,
        "update",
        rest,
        buildc::dispatch::Flags {
            agree,
            all: verb == buildc::command::Verb::Update,
            ..buildc::dispatch::Flags::default()
        },
        &common::prompt::Prompt::silent(),
        &buildc::command::Context::Repo(root.to_path_buf()),
    )
    .map(|_| ())
    .map_err(|err| err.message().to_string())
}

fn update_asking(
    root: &std::path::Path,
    verb: buildc::command::Verb,
    rest: &[&str],
    prompt: &common::prompt::Prompt,
) -> Result<(), String> {
    buildc::dispatch::dispatch(
        verb,
        "update",
        rest,
        buildc::dispatch::Flags::default(),
        prompt,
        &buildc::command::Context::Repo(root.to_path_buf()),
    )
    .map(|_| ())
    .map_err(|err| err.message().to_string())
}

fn update_all(root: &std::path::Path) {
    update(root, buildc::command::Verb::Update, &[], false).unwrap_or_else(|err| panic!("{err}"));
}

fn locked_commit(root: &std::path::Path) -> Option<String> {
    buildc::provenance::repo_lock::Lock::read(root).builds["checked"]
        .iter()
        .find(|held| held.library == "stable" && held.path == "podman")
        .map(|held| held.commit.clone())
}

#[test]
fn a_remote_base_component_is_locked_at_its_commit() {
    let root = with_libraries(
        "lock-remote-base",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n"),
        "\"/base-image\" library=\"stable\" {\n    remote-base\n}\n",
        &[],
    );
    let commit = remote_at(&root, "v1", 'a');
    let cache =
        buildc::collection::seed(&root, REMOTE, "v1", &commit).expect("the source key is computed");
    std::fs::create_dir_all(cache.join("components/base-image/remote-base"))
        .expect("the test repository is writable");
    std::fs::write(
        cache.join("components/base-image/remote-base/component.kdl"),
        "schema-version 1\ndescription \"Remote base\"\nbase \"example\"\nprovides \"rpm\" \"fedora\"\n",
    )
    .expect("the test repository is writable");
    assert!(lock(&root));
    let held = buildc::provenance::repo_lock::Lock::read(&root).builds["checked"]
        .iter()
        .find(|held| held.path == "base-image/remote-base")
        .map(|held| held.commit.clone());
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(held, Some(commit));
}

#[test]
fn a_locked_component_keeps_its_commit_until_update_moves_it() {
    let root = remote_repo("lock-moves", "    podman library=\"stable\"\n", &[]);
    let first = remote_at(&root, "v1", 'a');
    assert!(lock(&root));
    assert!(!lock(&root));
    assert_eq!(locked_commit(&root), Some(first.clone()));

    let second = remote_at(&root, "v1", 'b');
    assert!(why_of(&root, "podman").contains("Podman a"));
    assert_eq!(problems(&root), "");

    generate(&root);
    let generated = locked_commit(&root);
    update_all(&root);
    let found = why_of(&root, "podman");
    let held = locked_commit(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(generated, Some(first));
    assert!(found.contains("Podman b"), "{found}");
    assert_eq!(held, Some(second));
}

/// The next command runs in another process, so it finds no run stamp of its own.
fn end_run(root: &std::path::Path, url: &str, selector: &str) {
    let cache =
        buildc::collection::cache_path(root, url, selector).expect("the source key is computed");
    std::fs::remove_file(cache.with_extension("run")).expect("the cache holds a run stamp");
}

#[test]
fn a_component_outside_the_lock_reads_the_commit_of_a_pulled_lock() {
    let root = remote_repo("lock-pulled", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    assert!(lock(&root));
    assert!(why_of(&root, "podman").contains("Podman a"));
    let lock_file = root.join(buildc::provenance::repo_lock::FILE);
    let old = std::fs::read_to_string(&lock_file).unwrap();
    std::fs::remove_file(&lock_file).unwrap();
    remote_at(&root, "v1", 'b');
    assert!(lock(&root));
    // The cache of this clone stays at commit a and last followed a lock at commit a.
    remote_at(&root, "v1", 'a');
    end_run(&root, REMOTE, "v1");
    let image = root.join("components/checked.kdl");
    let listed = std::fs::read_to_string(&image).unwrap().replace(
        "    podman library=\"stable\"\n",
        "    podman library=\"stable\"\n    kit.podman library=\"stable\"\n",
    );
    std::fs::write(&image, listed).unwrap();
    let pulled = std::fs::read_to_string(&lock_file).unwrap();
    std::fs::write(&lock_file, old).unwrap();
    let before = why_of(&root, "kit/podman");
    std::fs::write(&lock_file, pulled).unwrap();
    let after = why_of(&root, "kit/podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(before.contains("Podman a"), "{before}");
    assert!(after.contains("Podman b"), "{after}");
}

#[test]
fn a_pulled_lock_moves_the_separate_repository_of_a_library() {
    const ITEMS: &str = "https://example.invalid/items";
    let root = remote_repo("lock-pulled-items", "    podman library=\"stable\"\n", &[]);
    let main = buildc::collection::seed(&root, REMOTE, "v1", &"c".repeat(40)).unwrap();
    std::fs::write(
        main.join("buildc.kdl"),
        format!("schema-version 1\nlibrary {{ components \"{ITEMS}\" }}\n"),
    )
    .unwrap();
    let items_at = |mark: char| {
        let cache =
            buildc::collection::seed(&root, ITEMS, "v1", &mark.to_string().repeat(40)).unwrap();
        for path in ["podman", "kit/podman"] {
            std::fs::create_dir_all(cache.join(path)).unwrap();
            std::fs::write(
                cache.join(path).join("component.kdl"),
                format!("schema-version 1\ndescription \"Podman {mark}\"\ntargets \"fedora\"\n"),
            )
            .unwrap();
        }
    };
    items_at('b');
    assert!(lock(&root));
    items_at('a');
    end_run(&root, ITEMS, "v1");
    let image = root.join("components/checked.kdl");
    let listed = std::fs::read_to_string(&image).unwrap().replace(
        "    podman library=\"stable\"\n",
        "    podman library=\"stable\"\n    kit.podman library=\"stable\"\n",
    );
    std::fs::write(&image, listed).unwrap();
    let found = why_of(&root, "kit/podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("Podman b"), "{found}");
}

#[test]
fn update_component_moves_that_path_alone() {
    let root = remote_repo(
        "update-one-component",
        "    podman library=\"stable\"\n    kit.podman library=\"stable\"\n",
        &[],
    );
    let first = remote_at(&root, "v1", 'a');
    assert!(lock(&root));
    let second = remote_at(&root, "v1", 'b');
    update_asking(
        &root,
        buildc::command::Verb::UpdateComponent,
        &["podman"],
        &common::prompt::Prompt::silent(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let lock = buildc::provenance::repo_lock::Lock::read(&root);
    let _ = std::fs::remove_dir_all(root);
    let commit = |path: &str| {
        lock.builds["checked"]
            .iter()
            .find(|held| held.path == path)
            .map(|held| held.commit.clone())
    };
    assert_eq!(commit("podman"), Some(second));
    assert_eq!(commit("kit/podman"), Some(first));
}

#[test]
fn update_component_refuses_a_path_that_no_build_reads_from_a_remote_library() {
    let root = remote_repo(
        "update-unread-component",
        "    podman library=\"stable\"\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    let refused = update_asking(
        &root,
        buildc::command::Verb::UpdateComponent,
        &["cuda"],
        &common::prompt::Prompt::silent(),
    );
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect_err("a path that no build reads remotely has no commit");
    assert!(
        refused.contains(
            "`cuda` has no commit to move because no build reads it from a remote library"
        ),
        "{refused}"
    );
}

#[test]
fn the_update_menu_moves_the_component_that_the_user_picks() {
    let root = remote_repo(
        "update-menu-component",
        "    podman library=\"stable\"\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    assert!(lock(&root));
    let second = remote_at(&root, "v1", 'b');
    // The scripted answers count the menu options from one.
    let picks = common::prompt::Prompt::scripted(vec!["2".into(), "1".into()]);
    update_asking(&root, buildc::command::Verb::Update, &[], &picks)
        .unwrap_or_else(|err| panic!("{err}"));
    let picked = locked_commit(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(picked, Some(second));
}

#[test]
fn cancelling_the_update_menu_moves_nothing() {
    let root = remote_repo("update-menu-cancel", "    podman library=\"stable\"\n", &[]);
    let first = remote_at(&root, "v1", 'a');
    assert!(lock(&root));
    remote_at(&root, "v1", 'b');
    // A scripted 0 cancels the menu.
    let cancel = common::prompt::Prompt::scripted(vec!["0".into()]);
    update_asking(&root, buildc::command::Verb::Update, &[], &cancel)
        .unwrap_or_else(|err| panic!("{err}"));
    let kept = locked_commit(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(kept, Some(first));
}

#[test]
fn update_without_a_form_or_a_terminal_names_its_forms() {
    let root = remote_repo("update-bare", "    podman library=\"stable\"\n", &[]);
    let refused = update_asking(
        &root,
        buildc::command::Verb::Update,
        &[],
        &common::prompt::Prompt::silent(),
    );
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect_err("a bare update without a terminal is refused");
    assert!(
        refused.contains("takes `--all`, `component <path>`"),
        "{refused}"
    );
}

#[test]
fn update_buildc_refuses_a_word_after_it() {
    let root = remote_repo("update-buildc-word", "    podman library=\"stable\"\n", &[]);
    let refused = update_asking(
        &root,
        buildc::command::Verb::UpdateBuildc,
        &["now"],
        &common::prompt::Prompt::silent(),
    );
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect_err("update buildc takes no word");
    assert!(refused.contains("does not take now"), "{refused}");
}

#[test]
fn generate_keeps_a_pinned_component_at_its_pin() {
    let pin = "c".repeat(40);
    let root = remote_repo(
        "lock-fetch-pinned",
        &format!("    podman library=\"stable\" pin=\"{pin}\"\n"),
        &[],
    );
    remote_at(&root, &pin, 'c');
    remote_at(&root, "v1", 'a');
    assert!(lock(&root));
    remote_at(&root, "v1", 'b');
    let before = std::fs::read_to_string(root.join(buildc::provenance::repo_lock::FILE)).unwrap();
    generate(&root);
    let after = std::fs::read_to_string(root.join(buildc::provenance::repo_lock::FILE)).unwrap();
    let held = locked_commit(&root);
    let found = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(
        before, after,
        "a pinned component leaves the lock as it was"
    );
    assert_eq!(held, Some(pin));
    assert!(found.contains("Podman c"), "{found}");
}

#[test]
fn a_cached_component_that_differs_from_its_lock_is_refused() {
    let root = remote_repo("lock-mismatch", "    podman library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    lock(&root);
    let cache = buildc::collection::cache_path(&root, REMOTE, &commit).expect("the key hashes");
    std::fs::write(cache.join("components/podman/extra.sh"), "true\n")
        .expect("the test repository is writable");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("`checked` locks `podman` from `stable`"),
        "{found}"
    );
}

#[test]
fn a_pin_reads_its_own_commit_and_a_tag_reads_the_tag() {
    let pin = "c".repeat(40);
    let root = remote_repo(
        "lock-pins",
        &format!("    podman library=\"stable\" pin=\"{pin}\"\n"),
        &[],
    );
    remote_at(&root, "v1", 'a');
    remote_at(&root, &pin, 'c');
    lock(&root);
    let by_commit = why_of(&root, "podman");
    let held = locked_commit(&root);
    std::fs::write(
        root.join("components/checked.kdl"),
        format!("schema-version 1\n{BASE}    podman library=\"stable\" pin=\"v2\"\n"),
    )
    .expect("the test repository is writable");
    remote_at(&root, "refs/tags/v2", 'd');
    let by_tag = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(by_commit.contains("Podman c"), "{by_commit}");
    assert_eq!(held, Some(pin));
    assert!(by_tag.contains("Podman d"), "{by_tag}");
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "tag.gpgSign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn podman_commit(upstream: &std::path::Path, mark: &str) {
    std::fs::write(
        upstream.join("components/podman/component.kdl"),
        format!("schema-version 1\ndescription \"Podman {mark}\"\ntargets \"fedora\"\n"),
    )
    .expect("the test repository is writable");
    git(upstream, &["add", "."]);
    git(upstream, &["commit", "--quiet", "-m", mark]);
}

fn git_library(name: &str, tree: &str) -> (PathBuf, PathBuf) {
    let root = with_libraries(name, "", &format!("{BASE}{tree}"), &[]);
    let upstream = root.join("upstream");
    std::fs::create_dir_all(upstream.join("components/podman"))
        .expect("the test repository is writable");
    std::fs::write(
        upstream.join("buildc.kdl"),
        "schema-version 1\nname \"Upstream\"\n",
    )
    .expect("the test repository is writable");
    git(&upstream, &["init", "--quiet", "--initial-branch=main"]);
    podman_commit(&upstream, "a");
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    local {\n        local-library { source \".\" }\n    }\n    remote {\n        stable { source \"upstream\"; version \"main\" }\n    }\n}\n",
    )
    .expect("the test repository is writable");
    (root, upstream)
}

fn upstream_component(upstream: &std::path::Path, name: &str) {
    let dir = upstream.join("components").join(name);
    std::fs::create_dir_all(&dir).expect("the test repository is writable");
    std::fs::write(
        dir.join("component.kdl"),
        format!("schema-version 1\ndescription \"Added {name}\"\ntargets \"fedora\"\n"),
    )
    .expect("the test repository is writable");
    git(upstream, &["add", "."]);
    git(upstream, &["commit", "--quiet", "-m", name]);
}

fn enable_upstream_disk(root: &std::path::Path, upstream: &std::path::Path) {
    std::fs::create_dir_all(upstream.join("plugins/disk"))
        .expect("the test repository is writable");
    std::fs::write(
        upstream.join("plugins/disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
    )
    .expect("the test repository is writable");
    git(upstream, &["add", "."]);
    git(upstream, &["commit", "--quiet", "-m", "disk"]);
    let manifest = std::fs::read_to_string(root.join("buildc.kdl")).expect("the manifest exists");
    std::fs::write(
        root.join("buildc.kdl"),
        format!("{manifest}disk library=\"stable\"\n"),
    )
    .expect("the test repository is writable");
}

fn list_components(root: &std::path::Path, tree: &str) {
    std::fs::write(
        root.join("components/checked.kdl"),
        format!("schema-version 1\n{BASE}{tree}"),
    )
    .expect("the test repository is writable");
}

fn forget_cache(root: &std::path::Path) {
    std::fs::remove_dir_all(root.join(buildc::layout::SOURCES_CACHE)).expect("the cache exists");
}

fn forget_refreshes(root: &std::path::Path) {
    for marker in
        std::fs::read_dir(root.join(buildc::layout::SOURCES_CACHE)).expect("the cache exists")
    {
        let marker = marker.expect("the cache is readable").path();
        if marker.extension().is_some_and(|ext| ext == "run") {
            std::fs::remove_file(marker).expect("the cache is writable");
        }
    }
}

#[test]
fn update_reads_the_branch_of_a_library_again_and_moves_an_unpinned_component() {
    let (root, upstream) = git_library("lock-branch-remote", "    podman library=\"stable\"\n");
    generate(&root);
    podman_commit(&upstream, "b");
    forget_refreshes(&root);
    update_all(&root);
    let moved_on = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(moved_on.contains("Podman b"), "{moved_on}");
}

#[test]
fn check_names_a_tag_pin_that_moved_and_leaves_it_out_of_the_version() {
    // The upstream is a real Git repository. `moved` asks it where the branch and the tag point.
    let (root, upstream) = git_library(
        "lock-tag-remote",
        "    podman library=\"stable\" pin=\"v2\"\n",
    );
    git(&upstream, &["tag", "v2"]);
    generate(&root);
    podman_commit(&upstream, "b");
    let version_moved = buildc::provenance::repo_lock::moved(
        &root,
        &buildc::run(Command::Check, None, &root).reading.list,
    );
    git(&upstream, &["tag", "-f", "v2"]);
    let check = buildc::run(Command::Check, None, &root);
    let tag_moved = buildc::provenance::repo_lock::moved(&root, &check.reading.list);
    let read = why_of(&root, "podman");
    forget_refreshes(&root);
    generate(&root);
    let generated = why_of(&root, "podman");
    update_all(&root);
    let moved_on = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(version_moved.is_empty(), "{version_moved:?}");
    assert_eq!(tag_moved.len(), 1, "{tag_moved:?}");
    assert!(
        tag_moved[0].contains("for `pin=\"v2\"`, and the tag is at"),
        "{tag_moved:?}"
    );
    assert!(read.contains("Podman a"), "{read}");
    assert!(generated.contains("Podman a"), "{generated}");
    assert!(moved_on.contains("Podman b"), "{moved_on}");
}

#[test]
fn a_new_clone_reads_a_library_at_the_commit_the_lock_records() {
    let (root, upstream) = git_library("clone-locked", "    podman library=\"stable\"\n");
    generate(&root);
    podman_commit(&upstream, "b");
    forget_cache(&root);
    let found = problems(&root);
    let read = why_of(&root, "podman");
    forget_cache(&root);
    let stale = buildc::run(Command::Verify, None, &root)
        .problems
        .issues
        .plain();
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert_eq!(stale, "");
    assert!(read.contains("Podman a"), "{read}");
}

#[test]
fn a_new_clone_reads_an_unlocked_component_at_the_commit_of_its_library() {
    let (root, upstream) = git_library(
        "clone-unlocked-component",
        "    podman library=\"stable\"\n",
    );
    upstream_component(&upstream, "docker");
    generate(&root);
    forget_cache(&root);
    list_components(
        &root,
        "    podman library=\"stable\"\n    docker library=\"stable\"\n",
    );
    let run = buildc::run(Command::Check, None, &root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(run.problems.issues.plain(), "");
    assert!(
        run.problems.unlocked[0].contains("does not record `docker`"),
        "{:?}",
        run.problems.unlocked
    );
}

#[test]
fn generate_in_a_new_clone_reads_the_library_version_after_a_check() {
    let (root, upstream) = git_library("clone-generate", "    podman library=\"stable\"\n");
    generate(&root);
    upstream_component(&upstream, "docker");
    forget_cache(&root);
    let found = problems(&root);
    list_components(
        &root,
        "    podman library=\"stable\"\n    docker library=\"stable\"\n",
    );
    generate(&root);
    let read = why_of(&root, "docker");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(read.contains("Added docker"), "{read}");
}

#[test]
fn a_component_that_only_its_locked_commit_holds_is_read_there() {
    let (root, upstream) = git_library("clone-two-commits", "    podman library=\"stable\"\n");
    generate(&root);
    let cache = root.join(buildc::layout::SOURCES_CACHE);
    let older = root.join("older-cache");
    std::fs::rename(&cache, &older).expect("the cache exists");
    upstream_component(&upstream, "docker");
    list_components(
        &root,
        "    podman library=\"stable\"\n    docker library=\"stable\"\n",
    );
    generate(&root);
    forget_cache(&root);
    let new_clone = problems(&root);
    forget_cache(&root);
    std::fs::rename(&older, &cache).expect("the older cache exists");
    let older_cache = problems(&root);
    let read = why_of(&root, "docker");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(new_clone, "");
    assert_eq!(older_cache, "");
    assert!(read.contains("Added docker"), "{read}");
}

#[test]
fn update_refuses_a_locked_component_that_its_library_dropped() {
    let (root, upstream) = git_library(
        "clone-dropped",
        "    podman library=\"stable\"\n    docker library=\"stable\"\n",
    );
    upstream_component(&upstream, "docker");
    generate(&root);
    git(&upstream, &["rm", "-r", "--quiet", "components/docker"]);
    git(&upstream, &["commit", "--quiet", "-m", "drop"]);
    forget_refreshes(&root);
    let refused = update(&root, buildc::command::Verb::Update, &[], false).unwrap_err();
    let read = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.contains("reads `docker` from library `stable`"),
        "{refused}"
    );
    assert_eq!(read, "");
}

#[test]
fn a_library_that_cannot_be_fetched_is_the_one_problem_named() {
    let (root, upstream) = git_library("clone-unreached", "    podman library=\"stable\"\n");
    generate(&root);
    forget_cache(&root);
    std::fs::remove_dir_all(&upstream).expect("the upstream exists");
    let run = buildc::run(Command::Check, None, &root);
    let _ = std::fs::remove_dir_all(root);
    let found = run.problems.issues.plain();
    assert!(
        found.contains("library `stable` cannot be fetched"),
        "{found}"
    );
    assert!(!found.contains("no library holds"), "{found}");
}

#[test]
fn a_new_clone_whose_lock_records_no_library_names_generate() {
    let (root, _) = git_library("clone-unlocked", "    podman library=\"stable\"\n");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("`podman` from library `stable`, which has no"),
        "{found}"
    );
    assert!(found.contains("`buildc generate`"), "{found}");
}

#[test]
fn a_new_clone_reads_a_locked_plugin() {
    let (root, upstream) = git_library("clone-plugin", "");
    enable_upstream_disk(&root, &upstream);
    generate(&root);
    forget_cache(&root);
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_plugin_that_only_its_locked_commit_holds_is_read_there() {
    let (root, upstream) = git_library(
        "clone-plugin-older-cache",
        "    podman library=\"stable\"\n",
    );
    generate(&root);
    let cache = root.join(buildc::layout::SOURCES_CACHE);
    let older = root.join("older-cache");
    std::fs::rename(&cache, &older).expect("the cache exists");
    enable_upstream_disk(&root, &upstream);
    generate(&root);
    forget_cache(&root);
    std::fs::rename(&older, &cache).expect("the older cache exists");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_library_that_names_another_repository_reads_it_at_its_locked_commit() {
    let root = plugin_repo("clone-named-repository");
    let commit = named_plugins_at(&root, 'a');
    assert!(lock(&root));
    let pointer = buildc::collection::cache_path(&root, PLUGINS, "v1").expect("the key hashes");
    std::fs::remove_file(pointer.with_extension("commit")).expect("the pointer exists");
    let found = problems(&root);
    let held = buildc::provenance::repo_lock::Lock::read(&root)
        .most_recorded_commit("stable", PLUGINS)
        .map(str::to_string);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert_eq!(held, Some(commit));
}

#[test]
fn a_component_that_another_build_locks_is_refused_when_the_cached_library_lacks_it() {
    let root = remote_repo("clone-other-build", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    std::fs::write(
        root.join(buildc::provenance::repo_lock::FILE),
        format!("build \"other\" {{\n    component \"docker\" library=\"stable\" source=\"{REMOTE}\" commit=\"{}\" content=\"sha256:0\"\n}}\n", "b".repeat(40)),
    )
    .expect("the test repository is writable");
    list_components(
        &root,
        "    podman library=\"stable\"\n    docker library=\"stable\"\n",
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("cached commit of library `stable` does not hold `docker`"),
        "{found}"
    );
}

#[test]
fn a_component_that_neither_the_cache_nor_the_lock_holds_is_refused() {
    let root = remote_repo("clone-unrecorded", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    std::fs::write(
        root.join(buildc::provenance::repo_lock::FILE),
        format!("build \"other\" {{\n    component \"podman\" library=\"stable\" source=\"{REMOTE}\" commit=\"{}\" content=\"sha256:0\"\n}}\n", "b".repeat(40)),
    )
    .expect("the test repository is writable");
    list_components(&root, "    docker library=\"stable\"\n");
    let found = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("reads `docker` from library `stable`, which does not hold it"),
        "{found}"
    );
}

#[test]
fn a_locked_tag_pin_keeps_its_commit_until_update_moves_it() {
    let root = remote_repo(
        "lock-tag-moves",
        "    podman library=\"stable\" pin=\"v2\"\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    remote_at(&root, "refs/tags/v2", 'd');
    assert!(lock(&root));
    let second = remote_at(&root, "refs/tags/v2", 'e');
    let before = why_of(&root, "podman");
    let clean = problems(&root);
    generate(&root);
    let generated = why_of(&root, "podman");
    update_all(&root);
    let after = why_of(&root, "podman");
    let held = locked_commit(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(before.contains("Podman d"), "{before}");
    assert!(generated.contains("Podman d"), "{generated}");
    assert_eq!(clean, "");
    assert!(after.contains("Podman e"), "{after}");
    assert_eq!(held, Some(second));
}

#[test]
fn a_pin_on_a_local_component_is_refused() {
    let root = with_libraries(
        "lock-local-pin",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\n",
        &format!("{BASE}    podman pin=\"v1\"\n"),
        &[("podman", "description \"Podman\"\ntargets \"fedora\"\n")],
    );
    let found = problems(&root);
    std::fs::remove_dir_all(root.join("components/podman"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/checked.kdl"),
        format!("schema-version 1\n{BASE}    podman pin=\"v1\" {{\n        packages \"podman\"\n    }}\n"),
    )
    .expect("the test repository is writable");
    let inline = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("which the user edits in place"), "{found}");
    assert!(
        inline.contains("`checked` defines `podman` inline at `pin=\"v1\"`"),
        "{inline}"
    );
}

#[test]
fn the_pin_nearer_the_build_wins_and_sibling_pins_are_refused() {
    let near = "c".repeat(40);
    let far = "d".repeat(40);
    let apps = format!(
        "description \"Apps\"\ntargets \"fedora\"\npodman library=\"stable\" pin=\"{far}\"\n"
    );
    let root = remote_repo(
        "lock-nearer-pin",
        &format!("    apps\n    podman library=\"stable\" pin=\"{near}\"\n"),
        &[("apps", &apps)],
    );
    remote_at(&root, "v1", 'a');
    remote_at(&root, &near, 'c');
    remote_at(&root, &far, 'd');
    let nearer = why_of(&root, "podman");
    let clean = problems(&root);
    std::fs::write(
        root.join("components/checked.kdl"),
        format!("schema-version 1\n{BASE}    apps\n    tools\n"),
    )
    .expect("the test repository is writable");
    let tools = format!(
        "description \"Tools\"\ntargets \"fedora\"\npodman library=\"stable\" pin=\"{near}\"\n"
    );
    std::fs::create_dir_all(root.join("components/tools"))
        .expect("the test repository is writable");
    std::fs::write(root.join("components/tools/component.kdl"), tools)
        .expect("the test repository is writable");
    let siblings = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(nearer.contains("Podman c"), "{nearer}");
    assert_eq!(clean, "");
    assert!(
        siblings.contains("pin `podman` at different revisions"),
        "{siblings}"
    );
}

#[test]
fn check_names_a_remote_component_the_lock_does_not_record() {
    let root = remote_repo("lock-unlocked", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let before = buildc::run(Command::Check, None, &root).problems.unlocked;
    lock(&root);
    let after = buildc::run(Command::Check, None, &root).problems.unlocked;
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(before.len(), 1, "{before:?}");
    assert!(
        before[0].contains("does not record `podman` that `checked` reads from `stable`"),
        "{before:?}"
    );
    assert!(after.is_empty(), "{after:?}");
}

#[test]
fn check_names_a_remote_component_whose_content_cannot_be_hashed() {
    let root = remote_repo("lock-unhashed", "    podman library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::cache_path(&root, REMOTE, &commit).expect("the key hashes");
    std::os::unix::fs::symlink("/nonexistent", cache.join("components/podman/dangling"))
        .expect("the test repository is writable");
    let unlocked = buildc::run(Command::Check, None, &root).problems.unlocked;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        unlocked
            .iter()
            .any(|line| line.contains("`podman`") && line.contains("cannot be hashed")),
        "{unlocked:?}"
    );
}

#[test]
fn a_bare_name_in_a_library_reads_that_library_and_not_the_default() {
    let root = with_libraries(
        "library-referrer",
        &two_libraries(" default=\"stable\""),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[
            (
                "tools/podman",
                "description \"Podman\"\ntargets \"fedora\"\ncuda\n",
            ),
            (
                "tools/cuda",
                "description \"CUDA from tools\"\ntargets \"fedora\"\n",
            ),
            (
                "stable/cuda",
                "description \"CUDA from stable\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let found = problems(&root);
    let why = why_of(&root, "cuda");
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
    assert!(why.contains("CUDA from tools"), "{why}");
    assert!(!why.contains("CUDA from stable"), "{why}");
}

#[test]
fn a_seed_names_a_base_from_its_library() {
    let root = with_libraries(
        "library-seed-base",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nseed \"checked\" collection=\"buildc-org\"\nlibraries default=\"buildc-org\" {\n    local {\n        buildc-org { source \".\" }\n        upstream { source \"components/upstream\" }\n    }\n}\n",
        "fedora library=\"upstream\"; tool library=\"upstream\"\n",
        &[
            (
                "upstream/fedora",
                "base \"quay.io/fedora/fedora-bootc:44\"\nprovides \"rpm\" \"fedora\"\n",
            ),
            (
                "upstream/tool",
                "description \"Tool\"\ntargets \"fedora\"\n",
            ),
        ],
    );
    let run = buildc::run(Command::Generate, None, &root);
    let seed = run
        .files
        .iter()
        .find(|(path, _)| path == std::path::Path::new("generated/seed.kdl"))
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    assert!(seed.contains("base \"upstream/fedora\""), "{seed}");
    assert!(seed.contains("\"upstream/tool\""), "{seed}");
    assert!(
        seed.contains("upstream { source \"components/upstream\" }"),
        "{seed}"
    );
}

#[test]
fn a_library_component_runs_its_finalize_hook() {
    let root = with_libraries(
        "library-finalize",
        &tools_repo(),
        &format!("{BASE}    podman library=\"tools\"\n"),
        &[(
            "tools/podman",
            "description \"Podman\"\ntargets \"fedora\"\n",
        )],
    );
    std::fs::write(
        root.join("components/tools/podman/finalize.sh"),
        "echo hook\n",
    )
    .expect("the test repository is writable");
    let run = buildc::run(Command::Generate, None, &root);
    let finalize = run
        .files
        .iter()
        .find(|(path, _)| path == std::path::Path::new("generated/checked/finalize.sh"))
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    let copied = run
        .copies
        .iter()
        .any(|copy| copy.path.ends_with("components/podman/finalize.sh"));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    assert!(
        finalize.contains("source /ctx/components/podman/finalize.sh"),
        "{finalize}"
    );
    assert!(copied, "the hook reaches the generated output");
}

#[test]
fn a_root_image_file_reads_its_bare_children_from_the_library_root() {
    let repo = tools_repo().replace("builds { checked }", "builds { checked \"./checked\" }");
    let root = with_libraries(
        "root-image-file",
        &repo,
        &format!("{BASE}podman library=\"tools\"\n"),
        &[(
            "tools/podman",
            "description \"Podman from tools\"\ntargets \"fedora\"\n",
        )],
    );
    std::fs::rename(
        root.join("components/checked.kdl"),
        root.join("checked.kdl"),
    )
    .expect("the test repository is writable");
    std::fs::create_dir_all(root.join("checked/files/etc"))
        .expect("the test repository is writable");
    std::fs::write(root.join("checked/files/etc/motd"), "hello\n")
        .expect("the test repository is writable");
    let why = why_of(&root, "podman");
    let run = buildc::run(Command::Generate, None, &root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        run.problems.issues.is_empty(),
        "{}",
        run.problems.issues.plain()
    );
    assert!(why.contains("tools"), "{why}");
    let containerfile = files_named(&run, "checked/Containerfile");
    assert!(
        containerfile.contains("COPY --from=ctx /generated/checked/components/checked/files/ /"),
        "{containerfile}"
    );
}

#[test]
fn a_root_image_file_reads_a_dot_slash_path_from_the_repository_root() {
    let repo = "schema-version 1\nname \"Checked\"\nbuilds {\n    checked \"./checked\"\n    shared \"./shared\"\n}\n";
    let root = with_libraries("root-dot-slash", repo, "\"./shared\"\n", &[]);
    std::fs::rename(
        root.join("components/checked.kdl"),
        root.join("checked.kdl"),
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join("shared.kdl"),
        "schema-version 1\n\n    base-image { example }\n",
    )
    .expect("the test repository is writable");
    let issues = problems(&root);
    let plan = buildc::run(Command::Plan, None, &root).report.stdout;
    let _ = std::fs::remove_dir_all(root);
    assert!(issues.is_empty(), "{issues}");
    assert!(plan.contains("\"component\": \"checked\""), "{plan}");
    assert!(plan.contains("\"path\": \"shared\""), "{plan}");
}

#[test]
fn a_root_image_file_that_git_ignores_is_refused() {
    let repo = tools_repo().replace("builds { checked }", "builds { checked \"./checked\" }");
    let root = with_libraries("root-image-ignored", &repo, BASE, &[]);
    std::fs::rename(
        root.join("components/checked.kdl"),
        root.join("checked.kdl"),
    )
    .expect("the test repository is writable");
    std::fs::write(root.join(".gitignore"), "checked.kdl\n")
        .expect("the test repository is writable");
    let initialised = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status()
        .is_ok_and(|status| status.success());
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(initialised);
    assert!(
        found.contains("names `./checked`, which git ignores"),
        "{found}"
    );
    assert!(!found.contains("nothing reads `checked.kdl`"), "{found}");
}

fn copied(root: &std::path::Path, paths: &[&str], from: Option<&str>) -> Result<String, String> {
    copied_for(root, paths, from, None)
}

fn copied_for(
    root: &std::path::Path,
    paths: &[&str],
    from: Option<&str>,
    build: Option<&str>,
) -> Result<String, String> {
    let request = buildc::copy_component::Request {
        paths: paths.iter().map(ToString::to_string).collect(),
        from: from.map(str::to_string),
        build: build.map(str::to_string),
    };
    let mut shown = String::new();
    let copy = buildc::copy_component::Copy::collect(
        &request,
        root,
        &common::prompt::Prompt::silent(),
        &mut |text: &str| shown.push_str(text),
    )
    .map_err(|err| err.message().to_string())?
    .expect("a silent prompt confirms");
    copy.apply(root)?;
    Ok(shown)
}

#[test]
fn a_copied_component_records_its_commit_and_the_build_reads_the_copy() {
    let root = remote_repo("copy-plain", "    podman library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let shown = copied(&root, &["stable/podman"], None).expect("the copy is made");
    let again = copied(&root, &["stable/podman"], None).expect_err("the path is taken");
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let image = std::fs::read_to_string(root.join("components/checked.kdl")).unwrap();
    let recorded = buildc::provenance::origins::read(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        shown.contains("stable/podman > ./components/podman\n"),
        "{shown}"
    );
    assert!(
        again.starts_with("`components/podman` already exists"),
        "{again}"
    );
    assert!(image.contains("    podman\n"), "{image}");
    assert_eq!(found, "");
    assert!(why.contains("Podman a"), "{why}");
    assert!(!why.contains("read from library"), "{why}");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].path, "podman");
    assert_eq!(recorded[0].pin.as_deref(), Some(commit.as_str()));
}

#[test]
fn a_copy_into_a_local_library_records_an_origin_that_why_and_check_read() {
    let root = with_libraries(
        "copy-into-mine",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries default=\"mine\" {{\n    local {{\n        mine {{ source \"mine\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n"),
        &format!("{BASE}    podman library=\"stable\"\n"),
        &[],
    );
    std::fs::create_dir_all(root.join("mine")).expect("the test repository is writable");
    // The base moves into mine because a local block that leaves out the root leaves the repository root unread.
    std::fs::rename(
        root.join("components/base-image"),
        root.join("mine/base-image"),
    )
    .expect("the test repository is writable");
    remote_at(&root, "v1", 'a');
    copied(&root, &["stable/podman"], None).expect("the copy is made");
    let why = why_of(&root, "podman");
    let clean = problems(&root);
    std::fs::write(root.join("mine/origins.kdl"), "origin {\n")
        .expect("the test repository is writable");
    let broken = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        why.contains("It is the copy in library `mine` of `podman`"),
        "{why}"
    );
    assert_eq!(clean, "");
    assert!(broken.contains("mine/origins.kdl"), "{broken}");
}

#[test]
fn a_copy_through_a_linked_components_folder_is_refused() {
    let root = remote_repo("copy-linked", "", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::cache_path(&root, REMOTE, &commit).expect("the key hashes");
    let host = root.join("host");
    std::fs::create_dir_all(host.join("podman")).expect("the test repository is writable");
    std::fs::write(host.join("podman/component.kdl"), "schema-version 1\n")
        .expect("the test repository is writable");
    std::fs::remove_dir_all(cache.join("components")).expect("the cache is writable");
    std::os::unix::fs::symlink(&host, cache.join("components")).expect("the cache is writable");
    let refused = copied(&root, &["stable/podman"], None).expect_err("the copy is refused");
    let absent = !root.join("components/podman").exists();
    let _ = std::fs::remove_dir_all(root);
    assert!(refused.contains("outside its library"), "{refused}");
    assert!(absent);
}

#[test]
fn a_pinned_reference_is_copied_at_its_pin_and_loses_its_library_and_pin() {
    let root = remote_repo(
        "copy-pinned",
        "    podman library=\"stable\" pin=\"v2\"\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    // The library version reads commit a and the pin reads commit b. The copy then shows which one it took.
    remote_at(&root, "refs/tags/v2", 'b');
    let shown = copied(&root, &["podman"], Some("stable")).expect("the copy is made");
    let image = std::fs::read_to_string(root.join("components/checked.kdl")).unwrap();
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        shown.ends_with("Component references to update:\ncomponents/checked.kdl\n\n"),
        "{shown}"
    );
    assert!(image.contains("    podman\n"), "{image}");
    assert_eq!(found, "");
    assert!(why.contains("Podman b"), "{why}");
}

#[test]
fn a_library_from_an_enclosing_node_is_refused_and_nothing_is_copied() {
    let root = remote_repo(
        "copy-enclosed",
        "    kit library=\"stable\" {\n        podman library=\"stable\"\n    }\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    let refused = copied(&root, &["stable/kit/podman"], None).expect_err("the copy is refused");
    let absent = !root.join("components/kit/podman").exists();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.starts_with(
            "components/checked.kdl:3 sets `library=\"stable\"` on `kit`, which holds for every path below it"
        ),
        "{refused}"
    );
    assert!(absent);
}

#[test]
fn a_copy_brings_its_nested_components_and_refuses_an_inline_one_alone() {
    let root = remote_repo("copy-nested", "    podman library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    std::fs::write(
        cache.join("components/podman/component.kdl"),
        "schema-version 1\ndescription \"Podman a\"\ntargets \"fedora\"\ntools { description \"Tools\" }\n",
    )
    .unwrap();
    std::fs::create_dir_all(cache.join("components/podman/extra")).unwrap();
    std::fs::write(
        cache.join("components/podman/extra/component.kdl"),
        "schema-version 1\ndescription \"Extra\"\ntargets \"fedora\"\n",
    )
    .unwrap();
    let refused =
        copied(&root, &["stable/podman/tools"], None).expect_err("an inline copy is refused");
    let shown =
        copied(&root, &["stable/podman/extra", "stable/podman"], None).expect("the copy is made");
    let found = problems(&root);
    let recorded: Vec<String> = buildc::provenance::origins::read(&root)
        .into_iter()
        .map(|copy| copy.path)
        .collect();
    let _ = std::fs::remove_dir_all(root);
    assert!(refused.contains("defined inline in `podman`"), "{refused}");
    assert_eq!(shown.matches("stable/podman/extra >").count(), 1, "{shown}");
    assert_eq!(found, "");
    assert_eq!(recorded, ["podman", "podman/extra"]);
}

#[test]
fn a_copy_of_the_end_of_a_dotted_name_is_refused_until_its_parent_is_copied() {
    let root = remote_repo("copy-dotted", "    podman.extra library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    std::fs::create_dir_all(cache.join("components/podman/extra")).unwrap();
    std::fs::write(
        cache.join("components/podman/extra/component.kdl"),
        "schema-version 1\ndescription \"Extra\"\ntargets \"fedora\"\n",
    )
    .unwrap();
    let refused = copied(&root, &["stable/podman/extra"], None).expect_err("the parent stays");
    copied(&root, &["stable/podman"], None).expect("the copy is made");
    let image = std::fs::read_to_string(root.join("components/checked.kdl")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.contains("lists `podman` and `podman/extra` in one name"),
        "{refused}"
    );
    assert!(image.contains("    podman.extra\n"), "{image}");
    assert_eq!(found, "");
}

#[test]
fn a_path_that_a_remote_component_also_lists_is_refused() {
    let root = remote_repo(
        "copy-two-libraries",
        "    apps\n    runner library=\"stable\"\n",
        &[(
            "apps",
            "description \"Apps\"\ntargets \"fedora\"\npodman library=\"stable\"\n",
        )],
    );
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    std::fs::create_dir_all(cache.join("components/runner")).unwrap();
    std::fs::write(
        cache.join("components/runner/component.kdl"),
        "schema-version 1\ndescription \"Runner\"\ntargets \"fedora\"\npodman\n",
    )
    .unwrap();
    let refused = copied(&root, &["stable/podman"], None).expect_err("the copy is refused");
    let shown = copied(&root, &["stable/podman", "stable/runner"], None).expect("both are copied");
    let image = std::fs::read_to_string(root.join("components/apps/component.kdl")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.contains("`runner` lists `podman` and stays in `stable`"),
        "{refused}"
    );
    assert!(
        shown.contains("stable/runner > ./components/runner\n"),
        "{shown}"
    );
    assert!(image.contains("\npodman\n"), "{image}");
    assert_eq!(found, "");
}

#[test]
fn a_copy_replaces_a_component_that_a_remote_component_lists_when_a_nearer_file_lists_it() {
    let root = remote_repo(
        "copy-nearer",
        "    apps\n",
        &[(
            "apps",
            "description \"Apps\"\ntargets \"fedora\"\npodman library=\"stable\"\nrunner library=\"stable\"\n",
        )],
    );
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    std::fs::create_dir_all(cache.join("components/runner")).unwrap();
    std::fs::write(
        cache.join("components/runner/component.kdl"),
        "schema-version 1\ndescription \"Runner\"\ntargets \"fedora\"\npodman\n",
    )
    .unwrap();
    let copied = copied(&root, &["stable/podman"], None);
    let (found, why) = (problems(&root), why_of(&root, "podman"));
    let _ = std::fs::remove_dir_all(root);
    copied.expect("the copy is made");
    assert_eq!(found, "");
    assert!(!why.contains("read from library"), "{why}");
}

#[test]
fn a_build_copies_every_remote_component_it_reads_and_no_path_needs_a_choice() {
    let root = remote_repo("copy-build", "    podman library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    std::fs::write(
        cache.join("components/podman/component.kdl"),
        "schema-version 1\ndescription \"Podman a\"\ntargets \"fedora\"\ntools { description \"Tools\" }\n",
    )
    .unwrap();
    let unchosen = copied(&root, &[], None).expect_err("a silent prompt chooses nothing");
    let unnamed = copied_for(&root, &[], None, Some("other")).expect_err("no such build");
    let shown = copied_for(&root, &[], None, Some("checked")).expect("the copy is made");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(unchosen.starts_with("no component chosen"), "{unchosen}");
    assert!(unnamed.contains("no build `other`"), "{unnamed}");
    assert_eq!(
        shown,
        "Components to be copied:\nstable/podman > ./components/podman\nComponent references to update:\ncomponents/checked.kdl\n\n"
    );
    assert_eq!(found, "");
}

#[test]
fn two_builds_at_different_commits_need_the_build_named() {
    let root = remote_repo("copy-two-builds", "    podman library=\"stable\"\n", &[]);
    std::fs::write(
        root.join("buildc.kdl"),
        format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked; other }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n"),
    )
    .unwrap();
    std::fs::write(
        root.join("components/other.kdl"),
        format!("schema-version 1\n{BASE}    podman library=\"stable\" pin=\"v2\"\n"),
    )
    .unwrap();
    remote_at(&root, "v1", 'a');
    remote_at(&root, "refs/tags/v2", 'b');
    let refused = copied(&root, &["stable/podman"], None).expect_err("two commits are refused");
    copied_for(&root, &["stable/podman"], None, Some("other")).expect("the copy is made");
    let found = problems(&root);
    let why = why_of(&root, "podman");
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.contains("read `podman` at different commits"),
        "{refused}"
    );
    assert!(refused.contains("`--build <name>`"), "{refused}");
    assert_eq!(found, "");
    assert!(why.contains("Podman b"), "{why}");
}

#[test]
fn a_copy_that_leaves_a_build_unloadable_is_undone() {
    let root = remote_repo(
        "copy-undone",
        "    podman library=\"stable\"\n    runner library=\"stable\"\n",
        &[("cuda", "description \"Local CUDA\"\ntargets \"fedora\"\n")],
    );
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    // A relative path keeps each half in stable. The copy moves podman to this repository, so its
    // `cuda` now reads the local component while runner still reads stable's.
    for (path, manifest) in [
        (
            "podman",
            "description \"Podman a\"\ntargets \"fedora\"\n\"../cuda\"\n",
        ),
        (
            "runner",
            "description \"Runner\"\ntargets \"fedora\"\n\"../cuda\"\n",
        ),
        ("cuda", "description \"CUDA\"\ntargets \"fedora\"\n"),
    ] {
        std::fs::create_dir_all(cache.join("components").join(path)).unwrap();
        std::fs::write(
            cache.join("components").join(path).join("component.kdl"),
            format!("schema-version 1\n{manifest}"),
        )
        .unwrap();
    }
    let image = std::fs::read_to_string(root.join("components/checked.kdl")).unwrap();
    assert_eq!(problems(&root), "");
    let undone = copied(&root, &["stable/podman"], None).expect_err("the copy is undone");
    let kept = std::fs::read_to_string(root.join("components/checked.kdl")).unwrap();
    let gone =
        !root.join("components/podman").exists() && !root.join("components/origins.kdl").exists();
    let _ = std::fs::remove_dir_all(root);
    assert!(undone.starts_with("the copy is undone"), "{undone}");
    assert_eq!(kept, image);
    assert!(gone);
}

#[test]
fn a_component_that_links_outside_its_library_is_not_copied() {
    let root = remote_repo("copy-linked-out", "    podman library=\"stable\"\n", &[]);
    let commit = remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &commit).unwrap();
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // The link target is a valid component. The link alone must refuse the copy.
    std::fs::write(
        outside.join("component.kdl"),
        "schema-version 1\ndescription \"Host\"\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside, cache.join("components/host")).unwrap();
    let refused = copied(&root, &["stable/host"], None).expect_err("a link is refused");
    let absent = !root.join("components/host").exists();
    let _ = std::fs::remove_dir_all(root);
    assert!(refused.contains("outside its library"), "{refused}");
    assert!(absent);
}

// A link at a component's overlay or at any of its folders would bring host files into the image.
fn linked_check(name: &str, link: &str) -> String {
    let root = remote_repo(name, "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40))
        .expect("the source key is computed");
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).expect("the test repository is writable");
    std::os::unix::fs::symlink(&outside, cache.join("components/podman").join(link))
        .expect("the test repository is writable");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    found
}

#[test]
fn a_component_whose_overlay_links_outside_its_library_is_refused() {
    let found = linked_check("check-linked-overlay", "files");
    assert!(
        found.contains("`podman` in `stable` holds a link to"),
        "{found}"
    );
}

#[test]
fn a_component_whose_family_folder_links_outside_its_library_is_refused() {
    let found = linked_check("check-linked-family", "fedora");
    assert!(found.contains("holds a link to"), "{found}");
}

#[test]
fn a_component_that_links_through_its_own_library_is_refused() {
    let root = remote_repo(
        "check-linked-within",
        "    podman library=\"stable\"\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let shared = cache.join("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::create_dir_all(root.join("outside")).unwrap();
    std::os::unix::fs::symlink(root.join("outside"), shared.join("lib")).unwrap();
    std::os::unix::fs::symlink(&shared, cache.join("components/podman/fedora")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("holds a link to"), "{found}");
}

#[test]
fn a_link_inside_an_overlay_reaches_the_image_unrefused() {
    let root = remote_repo("check-overlay-link", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let systemd = cache.join("components/podman/files/etc/systemd/system");
    std::fs::create_dir_all(&systemd).unwrap();
    // systemd masks a unit through a link to /dev/null and an overlay ships such a link on purpose.
    std::os::unix::fs::symlink("/dev/null", systemd.join("example.service")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_link_inside_a_manifestless_child_overlay_is_unrefused() {
    let root = remote_repo(
        "check-child-overlay-link",
        "    podman library=\"stable\"\n",
        &[],
    );
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let systemd = cache.join("components/podman/extra/files/etc/systemd/system");
    std::fs::create_dir_all(&systemd).unwrap();
    std::os::unix::fs::symlink("/dev/null", systemd.join("example.service")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

// The build resolves each collected name below the component folder. A climb leaves the component.
fn podman_declares(name: &str, line: &str, link: Option<&str>) -> String {
    let root = remote_repo(name, "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40))
        .expect("the source key is computed");
    let podman = cache.join("components/podman");
    std::fs::write(
        podman.join("component.kdl"),
        format!("schema-version 1\ndescription \"Podman\"\ntargets \"fedora\"\n{line}\n"),
    )
    .expect("the test repository is writable");
    if let Some(link) = link {
        let outside = root.join("outside");
        std::fs::create_dir_all(&outside).expect("the test repository is writable");
        std::fs::write(outside.join("x.sh"), "true\n").expect("the test repository is writable");
        let at = podman.join(link);
        std::fs::create_dir_all(at.parent().expect("the link has a folder"))
            .expect("the test repository is writable");
        std::os::unix::fs::symlink(&outside, at).expect("the test repository is writable");
    }
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    found
}

#[test]
fn a_collected_name_that_climbs_out_of_its_component_is_refused() {
    let found = podman_declares(
        "check-collects-climbs",
        "collects \"../../../../outside/x.sh\" into=\"/usr/share/x\" priority=500",
        None,
    );
    assert!(found.contains("is not a filename"), "{found}");
}

#[test]
fn a_collected_name_that_names_its_component_folder_is_refused() {
    let found = podman_declares(
        "check-collects-dot",
        "collects \".\" into=\"/usr/share/x\" priority=500",
        None,
    );
    assert!(found.contains("`.` is not a filename"), "{found}");
}

#[test]
fn a_helper_named_like_a_file_buildc_ships_is_refused() {
    let root = written(
        "check-helper-shadow",
        "        signer",
        &[("signer", "helpers \"lib/sign.helper.sh\"")],
    );
    std::fs::create_dir_all(root.join("components/signer/lib")).unwrap();
    std::fs::write(root.join("components/signer/lib/sign.helper.sh"), "true\n").unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("helper `sign.helper.sh` has the name of a file that buildc ships"),
        "{found}"
    );
}

#[test]
fn a_helper_reached_through_a_link_is_refused() {
    // `lib/files` is no overlay because `lib` is no component. A link under it gets no overlay exemption.
    let found = podman_declares(
        "check-helper-link",
        "helpers \"lib/files/sub/x.sh\"",
        Some("lib/files/sub"),
    );
    assert!(
        found.contains("`podman` in `stable` holds a link to"),
        "{found}"
    );
}

#[test]
fn a_file_component_that_links_outside_its_library_is_refused() {
    let root = remote_repo("check-linked-file", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::rename(
        cache.join("components/podman/component.kdl"),
        outside.join("podman.kdl"),
    )
    .unwrap();
    std::fs::remove_dir(cache.join("components/podman")).unwrap();
    std::os::unix::fs::symlink(
        outside.join("podman.kdl"),
        cache.join("components/podman.kdl"),
    )
    .unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("`podman` in `stable` resolves to"),
        "{found}"
    );
    assert!(found.contains("outside its library"), "{found}");
}

#[test]
fn a_link_to_a_shared_folder_of_its_library_is_refused() {
    let root = remote_repo("check-shared-link", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    // A component holds its own files. A shared folder outside it cannot change them.
    std::fs::create_dir_all(cache.join("shared")).unwrap();
    std::fs::write(cache.join("shared/x.sh"), "true\n").unwrap();
    std::fs::write(
        cache.join("components/podman/component.kdl"),
        "schema-version 1\ndescription \"Podman\"\ntargets \"fedora\"\nhelpers \"lib/x.sh\"\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(cache.join("shared"), cache.join("components/podman/lib")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("holds a link to"), "{found}");
}

#[test]
fn a_link_that_leads_back_into_its_component_is_refused() {
    let root = remote_repo("check-looping-link", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    std::os::unix::fs::symlink(".", cache.join("components/podman/again")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("holds a link that leads back into itself"),
        "{found}"
    );
}

#[test]
fn a_link_inside_its_own_component_is_followed_and_unrefused() {
    let root = remote_repo("check-own-link", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let podman = cache.join("components/podman");
    std::fs::create_dir_all(podman.join("lib")).unwrap();
    std::fs::write(podman.join("lib/x.sh"), "true\n").unwrap();
    std::fs::write(
        podman.join("component.kdl"),
        "schema-version 1\ndescription \"Podman\"\ntargets \"fedora\"\nhelpers \"tools/x.sh\"\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("lib", podman.join("tools")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn a_link_into_a_component_it_holds_is_refused() {
    let root = remote_repo("check-child-link", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let podman = cache.join("components/podman");
    std::fs::create_dir_all(podman.join("compose")).unwrap();
    std::fs::write(
        podman.join("compose/component.kdl"),
        "schema-version 1\ndescription \"Compose\"\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("compose", podman.join("lib")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("holds a link to"), "{found}");
}

#[test]
fn a_component_folder_that_aliases_another_component_is_refused() {
    let root = remote_repo("check-aliased", "    podman library=\"stable\"\n", &[]);
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    let components = cache.join("components");
    std::fs::rename(components.join("podman"), components.join("docker")).unwrap();
    std::os::unix::fs::symlink("docker", components.join("podman")).unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(found.contains("the path of another component"), "{found}");
}

const PLUGINS: &str = "https://example.invalid/plugins";

fn named_plugins_at(root: &std::path::Path, mark: char) -> String {
    let library = buildc::collection::seed(root, REMOTE, "v1", &"1".repeat(40))
        .expect("the source key is computed");
    std::fs::write(
        library.join("buildc.kdl"),
        format!("schema-version 1\nname \"Upstream\"\nlibrary {{\n    plugins \"{PLUGINS}\"\n}}\n"),
    )
    .expect("the test repository is writable");
    let commit = mark.to_string().repeat(40);
    let plugins =
        buildc::collection::seed(root, PLUGINS, "v1", &commit).expect("the source key is computed");
    std::fs::create_dir_all(plugins.join("disk")).expect("the test repository is writable");
    std::fs::write(
        plugins.join("disk/plugin.kdl"),
        format!(
            "schema-version 1\ndescription \"Disk {mark}\"\nversion \"0.1.0\"\nlicence \"MIT\"\n"
        ),
    )
    .expect("the test repository is writable");
    commit
}

fn plugin_repo(name: &str) -> PathBuf {
    with_libraries(
        name,
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\"\n"),
        BASE,
        &[],
    )
}

fn locked_plugin(root: &std::path::Path) -> Option<buildc::provenance::repo_lock::LockedPlugin> {
    buildc::provenance::repo_lock::Lock::read(root)
        .plugin(Some("stable"), "disk")
        .cloned()
}

#[test]
fn a_pipeline_resolves_from_a_declared_library() {
    let root = with_libraries(
        "pipeline-declared-library",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\npipelines {{\n    nightly\n}}\n"),
        BASE,
        &[],
    );
    remote_at(&root, "v1", 'a');
    let cache = buildc::collection::seed(&root, REMOTE, "v1", &"a".repeat(40)).unwrap();
    std::fs::create_dir_all(cache.join("pipelines/nightly")).unwrap();
    std::fs::write(
        cache.join("pipelines/nightly/pipeline.kdl"),
        "schema-version 1\nstep \"check\" {\n    run \"check\"\n}\n",
    )
    .unwrap();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(found, "");
}

#[test]
fn check_names_a_remote_plugin_whose_content_cannot_be_hashed() {
    let root = plugin_repo("plugin-unhashed");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit).expect("the key hashes");
    std::os::unix::fs::symlink("/nonexistent", plugins.join("disk/dangling"))
        .expect("the test repository is writable");
    let unlocked = buildc::run(Command::Check, None, &root).problems.unlocked;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        unlocked
            .iter()
            .any(|line| line.contains("plugin `disk`") && line.contains("cannot be hashed")),
        "{unlocked:?}"
    );
}

#[test]
fn a_library_reads_the_plugins_repository_it_names_at_its_own_version() {
    let root = plugin_repo("plugin-named-repository");
    let commit = named_plugins_at(&root, 'a');
    assert_eq!(problems(&root), "");
    assert!(lock(&root));
    let held = locked_plugin(&root);
    let _ = std::fs::remove_dir_all(root);
    let held = held.expect("the lock records the plugin");
    let remote = held
        .remote
        .expect("a remote plugin's entry records its commit");
    assert_eq!(remote.source, PLUGINS);
    assert_eq!(remote.commit, commit);
    assert!(remote.content.starts_with("sha256:"), "{}", remote.content);
}

#[test]
fn update_holds_back_a_plugin_that_asks_for_more_access_until_the_user_agrees() {
    let root = plugin_repo("plugin-access-moves");
    let first = named_plugins_at(&root, 'a');
    assert!(lock(&root));
    let second = named_plugins_at(&root, 'b');
    let plugins = buildc::collection::seed(&root, PLUGINS, "v1", &second)
        .expect("the source key is computed");
    std::fs::write(
        plugins.join("disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk b\"\nversion \"0.1.0\"\nlicence \"MIT\"\naccess {\n    network\n    writes \"out/\"\n}\n",
    )
    .expect("the test repository is writable");
    generate(&root);
    let generated = locked_plugin(&root);
    let held = update(&root, buildc::command::Verb::Update, &[], false);
    let kept = locked_plugin(&root);
    let refused = update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], false).err();
    let agreed = update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], true);
    let moved = locked_plugin(&root);
    let again = update(&root, buildc::command::Verb::Update, &[], false);
    let _ = std::fs::remove_dir_all(root);
    held.unwrap_or_else(|err| panic!("update --all holds the plugin back without failing: {err}"));
    assert_eq!(
        generated, kept,
        "neither generate nor update --all moves the plugin"
    );
    let refused = refused.expect("update plugin refuses access that the user has not agreed to");
    assert!(
        refused.contains("`disk` asks for the access above"),
        "{refused}"
    );
    let kept = kept.expect("the held plugin keeps its lock entry");
    assert_eq!(kept.remote.map(|remote| remote.commit), Some(first));
    assert!(kept.access.is_empty(), "{:?}", kept.access);
    agreed.unwrap_or_else(|err| panic!("{err}"));
    let moved = moved.expect("the agreed update records the plugin");
    assert_eq!(moved.remote.map(|remote| remote.commit), Some(second));
    assert_eq!(moved.access, ["network", "writes out/"]);
    again.unwrap_or_else(|err| panic!("an agreed access asks nothing again: {err}"));
}

#[test]
fn a_local_plugin_that_names_a_tag_is_locked_by_its_digest_and_update_moves_it() {
    let root = written("plugin-local-tag", "", &[]);
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}disk\n"))
        .expect("the test repository is writable");
    std::fs::create_dir_all(root.join("plugins/disk")).expect("the test repository is writable");
    std::fs::write(
        root.join("plugins/disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\nrun {\n    image \"ghcr.io/me/disk:1\"\n}\n",
    )
    .expect("the test repository is writable");
    let tools = root.with_extension("tools");
    let skopeo = |mark: char| {
        let file = tools.join("skopeo");
        std::fs::create_dir_all(&tools).expect("the tool directory is writable");
        std::fs::write(
            &file,
            format!("#!/bin/sh\necho sha256:{}\n", mark.to_string().repeat(64)),
        )
        .expect("the tool directory is writable");
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("the stand-in is executable");
    };
    let system = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{system}", tools.display()));
    let unlocked = buildc::run(Command::Check, None, &root).problems.unlocked;
    skopeo('a');
    generate(&root);
    let first = buildc::provenance::repo_lock::Lock::read(&root);
    let checked = buildc::run(Command::Check, None, &root).problems.unlocked;
    skopeo('b');
    generate(&root);
    let generated = buildc::provenance::repo_lock::Lock::read(&root);
    update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], false)
        .unwrap_or_else(|err| panic!("{err}"));
    let second = buildc::provenance::repo_lock::Lock::read(&root);
    let why = buildc::run(Command::Why, Some("plugin:disk"), &root);
    let json = buildc::run(Command::WhyJson, Some("plugin:disk"), &root);
    let unknown = buildc::run(Command::Why, Some("plugin:vm"), &root);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&tools);
    assert!(
        why.problems.issues.is_empty(),
        "{}",
        why.problems.issues.plain()
    );
    let said = why.report.stdout;
    assert!(said.starts_with("# plugin:disk\n\nDisk\n"), "{said}");
    assert!(
        said.contains("Version 0.1.0 from `local-library`, edited in place. Licence MIT."),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "| disk | ghcr.io/me/disk:1 | sha256:{} |",
            "b".repeat(64)
        )),
        "{said}"
    );
    assert!(
        said.contains("The disk plugin container requires no permissions."),
        "{said}"
    );
    assert!(!said.contains("records no agreement"), "{said}");
    assert!(
        json.report
            .stdout
            .contains(&format!("\"digest\": \"sha256:{}\"", "b".repeat(64))),
        "{}",
        json.report.stdout
    );
    let refused = unknown.problems.issues.plain();
    assert!(
        refused.contains("buildc.kdl enables no plugin `vm`"),
        "{refused}"
    );
    assert!(refused.contains("plugins: plugin:disk"), "{refused}");
    assert_eq!(unlocked.len(), 1, "{unlocked:?}");
    assert!(
        unlocked[0].contains("plugin `disk` from `local-library`"),
        "{unlocked:?}"
    );
    let digest = |lock: &buildc::provenance::repo_lock::Lock| {
        let held = lock
            .plugin(None, "disk")
            .expect("the lock records the local plugin");
        assert_eq!(held.remote, None);
        assert!(held.access.is_empty(), "{:?}", held.access);
        held.digest("ghcr.io/me/disk:1")
    };
    assert_eq!(digest(&first), Some(format!("sha256:{}", "a".repeat(64))));
    assert_eq!(generated, first, "generate keeps a locked digest");
    assert!(checked.is_empty(), "{checked:?}");
    assert_eq!(digest(&second), Some(format!("sha256:{}", "b".repeat(64))));
}

#[test]
fn a_remote_plugin_whose_access_the_lock_does_not_record_runs_no_hook() {
    let root = plugin_repo("plugin-access-unagreed");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    std::fs::write(
        plugins.join("disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk a\"\nversion \"0.1.0\"\nlicence \"MIT\"\nrun {\n    image \"{target-image}\"\n}\naccess {\n    network\n}\nhooks \"check\"\n",
    )
    .expect("the test repository is writable");
    let refused = problems(&root);
    let before = buildc::run(Command::Check, None, &root)
        .reading
        .list
        .plugins[0]
        .unagreed
        .clone();
    update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], true)
        .unwrap_or_else(|err| panic!("{err}"));
    let after = buildc::model::image::List::load(&root).0.plugins[0]
        .unagreed
        .clone();
    let _ = std::fs::remove_dir_all(root);
    assert!(
        refused.contains("plugin `disk` asks for access that buildc.lock.kdl does not record as"),
        "{refused}"
    );
    assert!(
        refused.contains("`buildc update plugin disk` shows the access"),
        "{refused}"
    );
    assert_eq!(before, ["network"]);
    assert_eq!(after, Vec::<String>::new());
}

#[test]
fn check_names_unagreed_access_of_a_remote_plugin_that_answers_no_hook() {
    let root = plugin_repo("plugin-access-unagreed-quiet");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    std::fs::write(
        plugins.join("disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk a\"\nversion \"0.1.0\"\nlicence \"MIT\"\nrun {\n    image \"{target-image}\"\n}\naccess {\n    network\n}\n",
    )
    .expect("the test repository is writable");
    let unlocked = buildc::run(Command::Check, None, &root).problems.unlocked;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        unlocked.iter().any(|line| line
            == "plugin `disk` asks for access that buildc.lock.kdl does not record as agreed: \
                network; `buildc update plugin disk` shows the access and asks for agreement"),
        "{unlocked:?}"
    );
}

#[test]
fn a_locked_plugin_keeps_its_commit_until_update_moves_it() {
    let root = plugin_repo("plugin-lock-moves");
    let first = named_plugins_at(&root, 'a');
    assert!(lock(&root));
    let second = named_plugins_at(&root, 'b');
    let read = buildc::run(Command::Check, None, &root);
    let summary: Vec<String> = read
        .reading
        .list
        .plugins
        .iter()
        .map(|enabled| enabled.summary(None))
        .collect();
    assert_eq!(
        summary,
        ["plugin `disk` 0.1.0 from `stable`, licence MIT, following the library at aaaaaaaaaaaa"]
    );
    assert_eq!(
        locked_plugin(&root)
            .and_then(|held| held.remote)
            .map(|remote| remote.commit),
        Some(first.clone())
    );
    generate(&root);
    let generated = locked_plugin(&root).and_then(|held| held.remote);
    update_all(&root);
    let held = locked_plugin(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(generated.map(|remote| remote.commit), Some(first));
    assert_eq!(
        held.and_then(|held| held.remote)
            .map(|remote| remote.commit),
        Some(second)
    );
}

#[test]
fn the_update_menu_moves_the_plugin_that_the_user_picks() {
    let root = plugin_repo("update-menu-plugin");
    named_plugins_at(&root, 'a');
    assert!(lock(&root));
    let second = named_plugins_at(&root, 'b');
    let picks = common::prompt::Prompt::scripted(vec!["3".into(), "1".into()]);
    update_asking(&root, buildc::command::Verb::Update, &[], &picks)
        .unwrap_or_else(|err| panic!("{err}"));
    let held = locked_plugin(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(
        held.and_then(|held| held.remote)
            .map(|remote| remote.commit),
        Some(second)
    );
}

#[test]
fn check_names_the_commit_of_a_remote_plugin_that_the_lock_does_not_record() {
    let root = plugin_repo("plugin-unlocked-commit");
    named_plugins_at(&root, 'a');
    let unlocked = buildc::run(Command::Check, None, &root).problems.unlocked;
    let _ = std::fs::remove_dir_all(root);
    assert!(
        unlocked.iter().any(|line| {
            line.starts_with(
            "buildc.lock.kdl does not record plugin `disk` from `stable` at aaaaaaaaaaaa as it is now"
        )
        }),
        "{unlocked:?}"
    );
}

#[test]
fn a_local_plugin_that_names_no_tag_gets_no_lock_entry() {
    let root = written("lock-local-untagged", "", &[]);
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}disk\n"))
        .expect("the test repository is writable");
    std::fs::create_dir_all(root.join("plugins/disk")).expect("the test repository is writable");
    std::fs::write(
        root.join("plugins/disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
    )
    .expect("the test repository is writable");
    generate(&root);
    let lock = buildc::provenance::repo_lock::Lock::read(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(lock.plugin(None, "disk"), None);
}

#[test]
fn update_plugin_refuses_a_local_plugin_that_names_no_tag() {
    let root = written("update-local-untagged", "", &[]);
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}disk\n"))
        .expect("the test repository is writable");
    std::fs::create_dir_all(root.join("plugins/disk")).expect("the test repository is writable");
    std::fs::write(
        root.join("plugins/disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
    )
    .expect("the test repository is writable");
    let refused = update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], false);
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect_err("a local plugin without a tag has nothing to move");
    assert!(
        refused.contains("no local plugin `disk` that names an image by its tag"),
        "{refused}"
    );
}

#[test]
fn update_plugin_refuses_a_plugin_that_buildc_kdl_does_not_enable() {
    let root = plugin_repo("update-unknown-plugin");
    named_plugins_at(&root, 'a');
    let refused = update(&root, buildc::command::Verb::UpdatePlugin, &["vm"], false);
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect_err("buildc.kdl enables no plugin `vm`");
    assert!(
        refused.contains("enables no remote plugin `vm`"),
        "{refused}"
    );
}

#[test]
fn a_locked_plugin_whose_cached_tree_changed_is_refused() {
    let root = plugin_repo("plugin-lock-mismatch");
    let commit = named_plugins_at(&root, 'a');
    assert!(lock(&root));
    let cached = buildc::collection::cache_path(&root, PLUGINS, &commit)
        .expect("the source key is computed");
    std::fs::write(
        cached.join("disk/plugin.kdl"),
        "schema-version 1\ndescription \"Changed\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
    )
    .expect("the test repository is writable");
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("plugin `disk` is locked from `stable`"),
        "{found}"
    );
}

fn plugin_library_repo(name: &str) -> PathBuf {
    with_libraries(
        name,
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n"),
        BASE,
        &[],
    )
}

const DISK_PARENT: &str = "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
option \"qcow2\" type=\"string\" {\n    default \"bootc\"\n}\n\
option \"iso\" type=\"string\" {\n    default \"image-builder\"\n}\n\
commands {\n    command \"disk\" {\n        command \"build\" {\n            args {\n                type {\n                    choices \"qcow2\" \"iso\"\n                    default \"qcow2\"\n                }\n                target from=\"builds\"\n            }\n\
            \"{qcow2}\" type=\"qcow2\" {\n                type \"{type}\"\n                target \"{target}\"\n            }\n\
            \"{iso}\" type=\"iso\" {\n                type \"{type}\"\n                target \"{target}\"\n            }\n        }\n    }\n}\n";

fn disk_with_builder(first: bool) -> String {
    disk_with_command_option(first, "option \"builder\" type=\"string\" optional=#true\n")
}

/// If `first` is true, then the `{builder}` node sits above the `{qcow2}` node. Otherwise it sits last in `build`.
fn disk_with_command_option(first: bool, option: &str) -> String {
    let node = "            \"{builder}\" {\n                type \"{type}\"\n                target \"{target}\"\n            }\n";
    let parent = DISK_PARENT.replacen(
        "command \"build\" {\n",
        &format!("command \"build\" {{\n{option}"),
        1,
    );
    let written = match first {
        true => parent.replacen(
            "\"{qcow2}\" type=",
            &format!("{node}\"{{qcow2}}\" type="),
            1,
        ),
        false => parent.replacen(
            "        }\n    }\n}\n",
            &format!("{node}        }}\n    }}\n}}\n"),
            1,
        ),
    };
    assert!(
        written.contains("\"{builder}\"") && written.contains(option),
        "the fixture holds no builder node: {written}"
    );
    written
}

fn disk_backends(plugins: &std::path::Path, parent: &str, bootc: &str) {
    let write = |path: &str, text: &str| {
        let file = plugins.join(path);
        std::fs::create_dir_all(file.parent().expect("a plugin file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, text).expect("the test repository is writable");
    };
    write("disk/plugin.kdl", parent);
    write(
        "disk/bootc/plugin.kdl",
        &format!("schema-version 1\ndescription \"The bootc child\"\ncommands {{\n    default {{\n        args {{\n            target from=\"builds\"\n            type {{\n                choices \"qcow2\" \"raw\"\n            }}\n        }}\n    }}\n}}\nrun {{\n    image \"{{target-image}}\"\n    args \"bootc\" \"install\" \"to-disk\"\n}}\naccess {{\n    privileged\n    writes \"out/\"\n}}\n{bootc}"),
    );
    write(
        "disk/image-builder/plugin.kdl",
        "schema-version 1\ndescription \"The image-builder child\"\ncommands {\n    default {\n        args {\n            target from=\"builds\"\n            type {\n                choices \"qcow2\" \"raw\" \"iso\"\n            }\n        }\n    }\n}\nrun {\n    image \"{target-image}\"\n    args \"--type\" \"{type}\" \"{target-image}\"\n}\naccess {\n    root\n}\n",
    );
}

fn local_disk(name: &str, repo: &str, parent: &str, bootc: &str) -> (PathBuf, String) {
    let root = written(name, "", &[]);
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}{repo}"))
        .expect("the test repository is writable");
    disk_backends(&root.join("plugins"), parent, bootc);
    let said = problems(&root);
    (root, said)
}

#[test]
fn check_refuses_a_secret_that_only_a_parent_without_a_container_reads() {
    let parent = DISK_PARENT.replacen(
        "commands {",
        "option \"password\" type=\"secret\" env=\"BUILDC_PW\" optional=#true\n\
access {\n    secret \"BUILDC_PW\" optional=#true\n}\n\
commands {",
        1,
    );
    let (root, said) = local_disk("plugin-secret-parent", "disk\n", &parent, "");
    let _ = std::fs::remove_dir_all(&root);
    assert!(said.contains("as `BUILDC_PW`, and `bootc`"), "{said}");
    assert!(
        said.contains("`image-builder` run without a `secret` access entry that reads it"),
        "{said}"
    );
}

#[test]
fn check_refuses_a_command_secret_that_names_no_variable() {
    let parent = DISK_PARENT.replacen(
        "        command \"build\" {\n",
        "        command \"build\" {\n            option \"token\" type=\"secret\" optional=#true\n",
        1,
    );
    let (root, said) = local_disk("plugin-command-secret", "disk\n", &parent, "");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        said.contains("secret option `token` names no variable"),
        "{said}"
    );
}

#[test]
fn check_refuses_a_secret_that_a_backend_reads_under_another_name() {
    let parent = DISK_PARENT.replacen(
        "commands {",
        "option \"password\" type=\"secret\" env=\"BUILDC_PW\" optional=#true\n\
commands {",
        1,
    );
    let (root, _) = local_disk("plugin-secret-other", "disk\n", &parent, "");
    for backend in ["bootc", "image-builder"] {
        let file = root.join(format!("plugins/disk/{backend}/plugin.kdl"));
        let text = std::fs::read_to_string(&file).expect("the fixture wrote the backend");
        let read = match backend {
            "bootc" => "    secret \"BUILDC_PW\" optional=#true\n",
            _ => "    secret \"OTHER\" optional=#true\n",
        };
        std::fs::write(
            &file,
            text.replacen("access {\n", &format!("access {{\n{read}"), 1),
        )
        .expect("the test repository is writable");
    }
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(said.contains("as `BUILDC_PW`, and `image-"), "{said}");
    assert!(!said.contains("`bootc`"), "{said}");
}

#[test]
fn check_refuses_a_privileged_plugin_that_starts_systemd() {
    let (root, _) = local_disk("plugin-privileged-init", "disk\n", DISK_PARENT, "");
    let bootc = root.join("plugins/disk/bootc/plugin.kdl");
    let text = std::fs::read_to_string(&bootc).expect("the fixture wrote the backend");
    std::fs::write(
        &bootc,
        text.replace("\"to-disk\"\n}", "\"to-disk\"\n    init\n}"),
    )
    .expect("the test repository is writable");
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        said.contains("a plugin cannot declare both `privileged` and `run { init }`"),
        "{said}"
    );
}

#[test]
fn check_refuses_a_secret_that_no_access_reads_and_a_need_that_names_no_option() {
    let parent = DISK_PARENT.replacen(
        "commands {",
        "option \"password\" type=\"secret\" env=\"BUILDC_PW\" optional=#true\n\
option \"token\" type=\"secret\" optional=#true\n\
option \"user\" type=\"string\" optional=#true {\n    needs \"ghost\"\n}\n\
group \"Disk\" {\n    option \"iso\" type=\"string\" {\n        default \"bootc\"\n    }\n}\n\
commands {",
        1,
    );
    let (root, said) = local_disk("plugin-secret", "disk\n", &parent, "");
    let _ = std::fs::remove_dir_all(&root);
    for refusal in [
        "secret option `password` reaches the container as `BUILDC_PW`",
        "secret option `token` names no variable",
        "option `user` needs `ghost`, which is no option",
        "option `iso` is declared twice",
    ] {
        assert!(said.contains(refusal), "{refusal} in {said}");
    }
}

#[test]
fn a_node_whose_option_defaults_to_null_may_sit_above_the_nodes_it_overrides() {
    let (root, said) = local_disk(
        "plugin-builder-first",
        "disk\n",
        &disk_with_builder(true),
        "",
    );
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(said, "");
    let enabled = &list.plugins[0];
    assert!(
        !enabled.env.iter().any(|(name, _)| name == "OPT_BUILDER"),
        "an option at #null reached the container: {:?}",
        enabled.env
    );
    let disk = &enabled.plugin;
    assert_eq!(disk.serves("bootc"), ["qcow2"]);
    assert_eq!(disk.serves("image-builder"), ["qcow2", "iso"]);
}

#[test]
fn an_empty_backend_name_names_no_child() {
    let (root, said) = local_disk(
        "plugin-builder-empty",
        "disk {\n    iso \"\"\n}\n",
        &disk_with_builder(true),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(said.contains("names ``"), "{said}");
}

#[test]
fn buildc_kdl_cannot_set_a_commands_option() {
    let (root, said) = local_disk(
        "plugin-command-option-set",
        "disk {\n    builder \"image-builder\"\n}\n",
        &disk_with_builder(true),
        "",
    );
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        said.contains("plugin `disk` has no option `builder`"),
        "{said}"
    );
    let build = &list.plugins[0].plugin.commands[0].commands[0];
    assert!(
        build
            .params
            .iter()
            .any(|param| param.flag && param.name == "builder"),
        "`--builder` is not a flag of `disk build`"
    );
}

#[test]
fn a_commands_option_is_a_flag_of_the_commands_it_holds() {
    let parent = DISK_PARENT.replacen(
        "command \"disk\" {\n",
        "command \"disk\" {\n        option \"dir\" type=\"string\" {\n            default \"out/\"\n        }\n",
        1,
    );
    assert!(parent.contains("option \"dir\""), "{parent}");
    let (root, said) = local_disk("plugin-command-option-nested", "disk\n", &parent, "");
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(said, "");
    let build = &list.plugins[0].plugin.commands[0].commands[0];
    assert!(
        build
            .params
            .iter()
            .any(|param| param.flag && param.name == "dir"),
        "`--dir` did not reach `disk build`"
    );
}

#[test]
fn check_refuses_a_commands_option_that_clashes_or_has_no_default() {
    for (option, said_part) in [
        (
            "option \"iso\" type=\"string\" optional=#true\n",
            "also an option of the plugin",
        ),
        (
            "option \"type\" type=\"string\" optional=#true\n",
            "also an argument of the command",
        ),
        (
            "option \"help\" type=\"string\" optional=#true\n",
            "reserved for a flag that buildc adds",
        ),
        (
            "option \"builder\" type=\"string\"\n",
            "declares no `default`",
        ),
    ] {
        let name = format!(
            "plugin-command-option-{}",
            said_part.replace(['`', ' '], "-")
        );
        let parent = DISK_PARENT.replacen(
            "command \"build\" {\n",
            &format!("command \"build\" {{\n{option}"),
            1,
        );
        let (root, said) = local_disk(&name, "disk\n", &parent, "");
        let _ = std::fs::remove_dir_all(root);
        assert!(said.contains(said_part), "{said_part}: {said}");
    }
}

#[test]
fn a_node_below_one_that_always_serves_its_calls_is_refused() {
    let (root, said) = local_disk(
        "plugin-builder-last",
        "disk\n",
        &disk_with_builder(false),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("`{qcow2}` and `{builder}` in command `build` both serve one call"),
        "{said}"
    );
}

#[test]
fn a_backend_plugin_loads_and_buildc_kdl_sets_the_option_that_picks_its_backend() {
    let (root, said) = local_disk(
        "plugin-backends",
        "disk {\n    qcow2 \"image-builder\"\n}\n",
        DISK_PARENT,
        "",
    );
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(said, "");
    let disk = &list.plugins[0];
    assert_eq!(disk.plugin.backends(), ["bootc", "image-builder"]);
    assert!(
        disk.options
            .contains(&("qcow2".to_string(), "image-builder".to_string())),
        "{:?}",
        disk.options
    );
    assert!(
        disk.env
            .iter()
            .all(|(name, _)| !name.starts_with("OPT_BOOTC")),
        "{:?}",
        disk.env
    );
}

#[test]
fn check_refuses_a_private_backend_that_buildc_kdl_names_and_a_setting_that_its_node_passes() {
    let private = local_disk(
        "plugin-backend-private",
        "disk {\n    bootc\n}\n",
        &DISK_PARENT.replacen("commands {", "private \"bootc\"\ncommands {", 1),
        "",
    );
    let passed = local_disk(
        "plugin-backend-passed",
        "disk {\n    bootc {\n        type \"raw\"\n    }\n}\n",
        DISK_PARENT,
        "",
    );
    let _ = std::fs::remove_dir_all(&private.0);
    let _ = std::fs::remove_dir_all(&passed.0);
    assert!(
        private
            .1
            .contains("child `bootc` of plugin `disk` is private and buildc.kdl cannot name it"),
        "{}",
        private.1
    );
    assert!(
        passed.1.contains("plugin `bootc` has no option `type`"),
        "{}",
        passed.1
    );
}

#[test]
fn a_child_that_its_path_enables_is_refused_when_its_parent_does_not_parse() {
    // The list of private children sits in the parent's manifest.
    let broken = local_disk(
        "plugin-path-broken-parent",
        "\"disk/bootc\"\n",
        &DISK_PARENT.replacen("commands {", "private \"bootc\"\ncommands {{", 1),
        "",
    );
    let _ = std::fs::remove_dir_all(&broken.0);
    assert!(broken.1.contains("plugins/disk/plugin.kdl"), "{}", broken.1);
}

#[test]
fn check_refuses_a_backend_that_cannot_serve_its_value() {
    // Each replacement and each line of the bootc manifest plants a refusal that the loop below asserts.
    let unfit = local_disk(
        "plugin-backend-unfit",
        "disk {\n    iso \"bootc\"\n}\n",
        &DISK_PARENT.replacen("commands {", "private \"bootc\"\ncommands {", 1).replace(
            "\"{iso}\" type=\"iso\" {",
            "\"{qcow2}\" {\n                type \"qcow2\"\n                target \"{target}\"\n            }\n            \"{iso}\" type=\"iso\" {",
        ),
        "hooks \"check\"\n",
    );
    let _ = std::fs::remove_dir_all(&unfit.0);
    for refusal in [
        "backend `bootc` of plugin `disk` does not accept `type` `iso`",
        "`{qcow2}` and `{qcow2}` in command `build` both serve one call",
        "private backend `bootc` of plugin `disk` declares `hooks`",
    ] {
        assert!(unfit.1.contains(refusal), "{refusal} in {}", unfit.1);
    }

    let missing = local_disk(
        "plugin-backend-missing",
        "disk {\n    iso \"live\"\n}\n",
        DISK_PARENT,
        "",
    );
    let _ = std::fs::remove_dir_all(&missing.0);
    let flat = unwrapped(&missing.1);
    for said in [
        "option `iso` of plugin `disk` names `live`, and no declared library holds `plugins/disk/live`",
        "the backends that serve option `iso` are `image-builder`",
    ] {
        assert!(flat.contains(said), "{said} in {flat}");
    }
}

#[test]
fn check_refuses_a_backend_that_reads_a_placeholder_it_does_not_declare() {
    let (root, _) = local_disk("plugin-backend-placeholder", "disk\n", DISK_PARENT, "");
    std::fs::write(
        root.join("plugins/disk/image-builder/plugin.kdl"),
        "schema-version 1\ndescription \"The image-builder child\"\ncommands {\n    default {\n        args {\n            target from=\"builds\"\n            type {\n                choices \"qcow2\" \"raw\" \"iso\"\n            }\n        }\n    }\n}\nrun {\n    image \"{target-image}\"\n    args \"--type\" \"{type}\" \"{format}\"\n}\n",
    )
    .expect("the test repository is writable");
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(said.contains("reads `{format}`"), "{said}");
}

#[test]
fn buildc_kdl_sets_an_option_of_a_child_that_no_selection_reaches() {
    let (root, _) = local_disk(
        "plugin-extension-option",
        "disk {\n    extra {\n        type \"raw\"\n    }\n}\n",
        DISK_PARENT,
        "",
    );
    std::fs::create_dir_all(root.join("plugins/disk/extra"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("plugins/disk/extra/plugin.kdl"),
        "schema-version 1\ndescription \"An extension\"\noption \"type\" type=\"string\" {\n    default \"qcow2\"\n}\n",
    )
    .expect("the test repository is writable");
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(said, "");
}

#[test]
fn a_command_that_picks_a_backend_takes_a_flag_of_its_own() {
    let (root, said) = local_disk(
        "plugin-backend-own-flag",
        "disk\n",
        &DISK_PARENT.replace(
            "option \"iso\" type=\"string\" {\n    default \"image-builder\"\n}\n",
            "option \"iso\" type=\"string\" {\n    default \"image-builder\"\n}\noption \"force\" type=\"bool\" {\n    default #false\n}\n",
        ),
        "",
    );
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(said, "");
    let build = &list.plugins[0].plugin.commands[0].commands[0];
    let flags: Vec<(&str, bool)> = build
        .params
        .iter()
        .map(|param| (param.name.as_str(), param.flag))
        .collect();
    assert!(
        flags.contains(&("force", true)),
        "`--force` was not derived: {flags:?}"
    );
    assert!(
        flags.contains(&("iso", true)) && flags.contains(&("qcow2", true)),
        "an option that picks a backend took no flag: {flags:?}"
    );
}

#[test]
fn a_terminal_command_whose_run_names_its_args_takes_a_flag_only_for_the_options_it_reads() {
    let (root, said) = local_disk(
        "plugin-read-flags",
        "disk\n",
        &DISK_PARENT.replace(
            "option \"iso\" type=\"string\" {\n    default \"image-builder\"\n}\n",
            "option \"iso\" type=\"string\" {\n    default \"image-builder\"\n}\n\
option \"level\" type=\"string\" {\n    default \"3\"\n}\n\
option \"force\" type=\"bool\" {\n    default #false\n}\n\
run {\n    image \"{target-image}\"\n    args \"build\" \"{level}\"\n}\n\
access {\n    terminal\n}\n",
        ),
        "",
    );
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(said, "");
    let build = &list.plugins[0].plugin.commands[0].commands[0];
    let flags: Vec<&str> = build
        .params
        .iter()
        .filter(|param| param.flag)
        .map(|param| param.name.as_str())
        .collect();
    assert!(flags.contains(&"level"), "{flags:?}");
    assert!(!flags.contains(&"force"), "{flags:?}");
}

#[test]
fn a_reference_serves_a_build_value_and_an_install_option_is_a_string_answer_without_a_default() {
    let written = |option: &str, target: &str| {
        DISK_PARENT
            .replacen(
                "command \"build\" {\n",
                &format!("command \"build\" {{\n{option}"),
                1,
            )
            .replacen("target from=\"builds\"\n", target, 1)
    };
    let checked = |name: &str, manifest: &str| {
        let (root, said) = local_disk(name, "disk\n", manifest, "");
        let list = buildc::model::image::List::load(&root).0;
        let _ = std::fs::remove_dir_all(root);
        (said, list)
    };
    let (said, list) = checked(
        "plugin-reference-taken",
        &written(
            "option \"filesystem\" type=\"string\" from=\"install\"\n",
            "target from=\"builds\" reference=#true\n",
        ),
    );
    assert_eq!(said, "");
    let build = &list.plugins[0].plugin.commands[0].commands[0];
    assert_eq!(build.from_install, ["filesystem"]);
    assert!(build
        .params
        .iter()
        .any(|param| param.name == "target" && param.reference));
    assert!(build
        .params
        .iter()
        .any(|param| param.name == "filesystem" && param.flag));
    let refused =
        |name: &str, option: &str, target: &str| checked(name, &written(option, target)).0;
    let unbuilt = refused(
        "plugin-reference-unbuilt",
        "",
        "target from=\"builds\"\n                image reference=#true\n",
    );
    assert!(
        unbuilt.contains("takes a reference but declares no `from=\"builds\"`"),
        "{unbuilt}"
    );
    let unnamed = refused(
        "plugin-install-unnamed",
        "option \"size\" type=\"string\" from=\"install\"\n",
        "target from=\"builds\"\n",
    );
    assert!(
        unnamed.contains("reads an install answer but names no install answer"),
        "{unnamed}"
    );
    let typed = refused(
        "plugin-install-typed",
        "option \"composefs\" type=\"bool\" from=\"install\"\n",
        "target from=\"builds\"\n",
    );
    assert!(
        typed.contains("reads an install answer but is not a `string`"),
        "{typed}"
    );
    let defaulted = refused(
        "plugin-install-defaulted",
        "option \"filesystem\" type=\"string\" from=\"install\" {\n    default \"xfs\"\n}\n",
        "target from=\"builds\"\n",
    );
    assert!(
        defaulted.contains("reads an install answer but declares a `default`"),
        "{defaulted}"
    );
}

#[test]
fn a_file_argument_keeps_its_folder_inside_the_repository_and_in_needs_from_files() {
    let with = |args: &str| {
        DISK_PARENT.replace(
            "                target from=\"builds\"\n",
            &format!("                target from=\"builds\"\n{args}"),
        )
    };
    let (root, stray) = local_disk(
        "plugin-files-stray",
        "disk\n",
        &with("                image in=\"out/\"\n"),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    let (root, outside) = local_disk(
        "plugin-files-outside",
        "disk\n",
        &with("                image from=\"files\" in=\"../elsewhere/\" {\n                    match \"*.raw\"\n                }\n"),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    let (root, placeholder) = local_disk(
        "plugin-files-placeholder",
        "disk\n",
        &with("                image from=\"files\" in=\"{qcow2}/\" {\n                    match \"*.raw\"\n                }\n"),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(
        stray.contains("names a folder or a pattern but takes no files"),
        "{stray}"
    );
    assert!(
        outside.contains("searches a folder outside the repository"),
        "{outside}"
    );
    assert_eq!(placeholder, "");
}

#[test]
fn check_refuses_an_option_named_after_a_flag_buildc_adds() {
    let (root, said) = local_disk(
        "plugin-reserved-option-help",
        "disk\n",
        &DISK_PARENT.replace(
            "option \"qcow2\" type=\"string\" {\n    default \"bootc\"\n}\n",
            "option \"qcow2\" type=\"string\" {\n    default \"bootc\"\n}\noption \"help\" type=\"string\" {\n    default \"x\"\n}\n",
        ),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("option `help` is not usable as an option name"),
        "{said}"
    );
}

#[test]
fn check_refuses_an_option_that_shares_an_arguments_name() {
    let (root, said) = local_disk(
        "plugin-option-arg-clash",
        "disk\n",
        &DISK_PARENT.replace(
            "option \"qcow2\" type=\"string\" {\n    default \"bootc\"\n}\n",
            "option \"qcow2\" type=\"string\" {\n    default \"bootc\"\n}\noption \"type\" type=\"string\" {\n    default \"x\"\n}\n",
        ),
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("option `type` is also an argument of command `build`"),
        "{said}"
    );
}

#[test]
fn check_refuses_a_selection_node_in_a_child() {
    let (root, _) = local_disk(
        "plugin-child-selection",
        "disk {\n    extra\n}\n",
        DISK_PARENT,
        "",
    );
    std::fs::create_dir_all(root.join("plugins/disk/extra"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("plugins/disk/extra/plugin.kdl"),
        "schema-version 1\ndescription \"An extension\"\noption \"kind\" type=\"string\" {\n    choices \"bootc\"\n}\ncommands {\n    command \"go\" {\n        \"{kind}\" {\n        }\n    }\n}\n",
    )
    .expect("the test repository is writable");
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("child `extra` of plugin `disk` holds a selection node"),
        "{said}"
    );
}

#[test]
fn check_refuses_a_selection_node_that_its_command_cannot_serve() {
    for (written, rewritten, refusal) in [
        (
            "\"{iso}\" type=\"iso\" {\n",
            "\"{iso}\" type=\"iso\" {\n                memory\n",
            "passes no single value",
        ),
        (
            "option \"iso\" type=\"string\" {\n",
            "option \"iso\" type=\"string\" {\n    choices \"image-builder\"\n",
            "option `iso` picks a backend, so it is a string with no `choices`",
        ),
        (
            "\"{iso}\" type=\"iso\" {",
            "\"{iso}\" kind=\"iso\" {",
            "`kind=` names no argument of command `build`",
        ),
        (
            "\"{iso}\" type=\"iso\" {",
            "\"{iso}\" type=\"vhd\" {",
            "argument `type` of command `build` does not take `vhd`",
        ),
        (
            "type \"{type}\"",
            "type \"{size}\"",
            "`type` passes `{size}`",
        ),
        (
            "\"{iso}\" type=\"iso\" {\n                type \"{type}\"",
            "\"{iso}\" type=\"iso\" {\n                type \"vhd\"",
            "backend `image-builder` of plugin `disk` does not accept `type` `vhd`",
        ),
    ] {
        let (root, said) = local_disk(
            "plugin-selection-unserved",
            "disk\n",
            &DISK_PARENT.replace(written, rewritten),
            "",
        );
        let _ = std::fs::remove_dir_all(root);
        assert!(said.contains(refusal), "{refusal} in {said}");
    }
}

fn local_vm(name: &str, repo: &str, gpu: &str) -> (PathBuf, String, buildc::model::image::List) {
    let root = written(name, "", &[]);
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}{repo}"))
        .expect("the test repository is writable");
    let write = |path: &str, text: &str| {
        let file = root.join("plugins").join(path);
        std::fs::create_dir_all(file.parent().expect("a plugin file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, text).expect("the test repository is writable");
    };
    write(
        "vm/plugin.kdl",
        "schema-version 1\ndescription \"VM\"\nversion \"0.1.0\"\nlicence \"MIT\"\nprovides \"plugin:vm\"\ncommands {\n    command \"machine\" {\n        description \"Boots a build\"\n    }\n}\n",
    );
    write(
        "vm/gpu/plugin.kdl",
        &format!("schema-version 1\ndescription \"GPU\"\nrequires \"plugin:vm\"\nprovides \"plugin:gpu\"\ncommands {{\n    command \"gpu\" {{\n        description \"Renders with the host GPU\"\n    }}\n}}\n{gpu}"),
    );
    let said = problems(&root);
    let list = buildc::model::image::List::load(&root).0;
    (root, said, list)
}

#[test]
fn a_dotted_plugin_name_enables_what_its_block_enables() {
    for (case, plugins) in [
        ("block", "vm {\n        gpu\n    }"),
        ("dotted", "vm.gpu"),
        (
            "block-release",
            "vm library=\"here\" version=\"0.1.0\" {\n        gpu\n    }",
        ),
        (
            "dotted-release",
            "vm.gpu library=\"here\" version=\"0.1.0\"",
        ),
    ] {
        let (root, said, list) = local_vm(
            &format!("plugin-vm-{case}"),
            &format!(
                "libraries default=\"here\" {{\n    local {{\n        here {{ source \".\" }}\n    }}\n}}\n{plugins}\n"
            ),
            "",
        );
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(said, "", "{case}");
        let commands: Vec<String> = buildc::plugin::command::listed(&list.plugins)
            .into_iter()
            .map(|(shape, _)| shape)
            .collect();
        // The path alone joins a child's commands to buildc.
        assert_eq!(commands, ["machine"], "{case}");
        let provided: Vec<&str> = list.plugins[0].provides().collect();
        assert_eq!(provided, ["plugin:vm", "plugin:gpu"], "{case}");
    }
}

#[test]
fn a_dotted_name_is_refused_unless_it_joins_two_plugin_names() {
    for (written, refused) in [("vm.gpu", false), ("vm.gpu.x", true), ("vm.g_pu", true)] {
        let (root, said, _) = local_vm("plugin-vm-dotted-names", &format!("{written}\n"), "");
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(
            said.contains("is not a plugin and one of its children"),
            refused,
            "{written}: {said}"
        );
    }
}

#[test]
fn a_version_on_a_child_in_a_block_is_refused() {
    let (root, said, _) = local_vm(
        "plugin-vm-child-version",
        "vm {\n    gpu version=\"1\"\n}\n",
        "",
    );
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("`version=` on the child `gpu` belongs on its parent plugin"),
        "{said}"
    );
}

#[test]
fn an_unmet_plugin_requirement_names_the_library_plugin_that_provides_it() {
    let (root, _, _) = local_vm("plugin-vm-unenabled", "", "");
    std::fs::create_dir_all(root.join("components/needs-vm"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/needs-vm/component.kdl"),
        "schema-version 1\ndescription \"Needs vm\"\ntargets \"fedora\"\nrequires \"plugin:vm\"\n",
    )
    .expect("the test repository is writable");
    write_image(
        &root,
        "checked",
        "schema-version 1\n\nbase-image { example }\nneeds-vm\n",
    );
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(said.contains("`needs-vm` requires `plugin:vm`"), "{said}");
    assert!(
        said.contains("plugin `vm` from `local-library` provides it; `buildc add plugin vm`"),
        "{said}"
    );
}

#[test]
fn a_private_child_provides_nothing_that_the_hint_names() {
    let (root, _, _) = local_vm("plugin-vm-private-hint", "", "");
    lists_private(&root, "gpu");
    std::fs::create_dir_all(root.join("components/needs-gpu"))
        .expect("the test repository is writable");
    std::fs::write(
        root.join("components/needs-gpu/component.kdl"),
        "schema-version 1\ndescription \"Needs gpu\"\ntargets \"fedora\"\nrequires \"plugin:gpu\"\n",
    )
    .expect("the test repository is writable");
    write_image(
        &root,
        "checked",
        "schema-version 1\n\nbase-image { example }\nneeds-gpu\n",
    );
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("no declared library holds a plugin that provides `plugin:gpu`"),
        "{said}"
    );
}

fn lists_private(root: &std::path::Path, children: &str) {
    let file = root.join("plugins/vm/plugin.kdl");
    let text = std::fs::read_to_string(&file).expect("the fixture holds the plugin");
    std::fs::write(&file, format!("{text}private \"{children}\"\n"))
        .expect("the test repository is writable");
}

#[test]
fn a_parent_lists_its_private_children_and_each_must_exist_and_be_reached() {
    let (root, _, _) = local_vm("plugin-vm-private", "vm\n", "");
    lists_private(&root, "gpu");
    let unreached = problems(&root);
    let _ = std::fs::remove_dir_all(&root);
    let (root, _, _) = local_vm("plugin-vm-private-absent", "vm\n", "");
    lists_private(&root, "sound");
    let absent = problems(&root);
    let _ = std::fs::remove_dir_all(&root);
    let (root, child, _) = local_vm("plugin-vm-private-child", "vm\n", "private \"gpu\"\n");
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        unreached.contains("child `gpu` of plugin `vm` is private and no selection node picks it"),
        "{unreached}"
    );
    assert!(
        absent.contains("plugin `vm` lists `sound` as private and holds no such child"),
        "{absent}"
    );
    assert!(
        child.contains("child plugin `gpu` declares `private`"),
        "{child}"
    );
}

#[test]
fn a_top_plugin_and_a_backend_each_declare_targets() {
    let (root, said, _) = local_vm(
        "plugin-vm-targets",
        "vm\n",
        "targets \"lineage/fedora\" \"distro/centos\"\n",
    );
    std::fs::write(
        root.join("plugins/vm/plugin.kdl"),
        "schema-version 1\ndescription \"VM\"\nversion \"0.1.0\"\nlicence \"MIT\"\ntargets \"lineage/fedora\"\nprovides \"plugin:vm\"\n",
    )
    .expect("the test repository is writable");
    let top = problems(&root);
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(root);
    assert!(!said.contains("targets"), "{said}");
    assert!(!top.contains("targets"), "{top}");
    let vm = &list.plugins[0].plugin;
    assert_eq!(vm.targets, ["lineage/fedora"]);
    assert_eq!(vm.children[0].targets, ["lineage/fedora", "distro/centos"]);
}

#[test]
fn a_plugin_that_uses_images_needs_the_image_store_and_a_name_for_each() {
    let (root, _, _) = local_vm("plugin-vm-uses", "vm\n", "");
    std::fs::write(
        root.join("plugins/vm/plugin.kdl"),
        "schema-version 1\ndescription \"VM\"\nversion \"0.1.0\"\nlicence \"MIT\"\nprovides \"plugin:vm\"\n\nrun {\n    image \"ghcr.io/example/vm:1\"\n    uses \"ghcr.io/example/live:1\"\n    uses \"quay.io/other/live:2\"\n}\n",
    )
    .expect("the test repository is writable");
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("plugin `vm` uses two images named `live`"),
        "{said}"
    );
    assert!(
        said.contains("plugin `vm` uses an image and declares no `image-store`"),
        "{said}"
    );
}

#[test]
fn a_used_image_names_a_registry_and_each_uses_placeholder_names_a_used_image() {
    let (root, _, _) = local_vm("plugin-vm-uses-refs", "vm\n", "");
    std::fs::write(
        root.join("plugins/vm/plugin.kdl"),
        "schema-version 1\ndescription \"VM\"\nversion \"0.1.0\"\nlicence \"MIT\"\nprovides \"plugin:vm\"\n\nrun {\n    image \"ghcr.io/example/vm:1\"\n    uses \"live:1\"\n    uses \"{target-image}\"\n    args \"{uses:lvie}\"\n}\n\naccess {\n    image-store\n}\n",
    )
    .expect("the test repository is writable");
    let said = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(said.contains("`live:1` names no registry"), "{said}");
    // The line numbers check that each refusal points at its own `uses` node.
    assert!(said.contains("plugin.kdl:9:5]"), "{said}");
    assert!(
        said.contains("`uses` cannot name `{target-image}`"),
        "{said}"
    );
    assert!(said.contains("plugin.kdl:10:5]"), "{said}");
    assert!(
        said.contains("plugin `vm` reads `{uses:lvie}` and uses no image named `lvie`"),
        "{said}"
    );
}

#[test]
fn add_plugin_enables_a_parent_with_backends_by_its_name_alone() {
    let root = plugin_library_repo("add-plugin-backends");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit)
        .expect("the source key is computed");
    disk_backends(&plugins, DISK_PARENT, "");
    add_plugin(&root, "disk", agreed(), &common::prompt::Prompt::silent())
        .unwrap_or_else(|err| panic!("{}", err.message()));
    let repo = repo_text(&root);
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        repo.ends_with("disk library=\"stable\" version=\"0.1.0\"\n"),
        "{repo}"
    );
    assert_eq!(found, "");
}

fn add_plugin(
    root: &std::path::Path,
    name: &str,
    flags: buildc::dispatch::Flags,
    prompt: &common::prompt::Prompt,
) -> Result<std::process::ExitCode, buildc::error::Error> {
    buildc::dispatch::dispatch(
        buildc::command::Verb::AddPlugin,
        "plugin",
        &[name],
        flags,
        prompt,
        &buildc::command::Context::Repo(root.to_path_buf()),
    )
}

fn agreed() -> buildc::dispatch::Flags {
    buildc::dispatch::Flags {
        agree: true,
        ..buildc::dispatch::Flags::default()
    }
}

fn repo_text(root: &std::path::Path) -> String {
    std::fs::read_to_string(root.join("buildc.kdl")).expect("the test repository is readable")
}

#[test]
fn add_plugin_writes_the_library_and_the_version_and_locks_the_plugin() {
    let root = plugin_library_repo("add-plugin-locks");
    let commit = named_plugins_at(&root, 'a');
    add_plugin(&root, "disk", agreed(), &common::prompt::Prompt::silent())
        .unwrap_or_else(|err| panic!("{}", err.message()));
    let again = add_plugin(&root, "disk", agreed(), &common::prompt::Prompt::silent())
        .err()
        .map(|err| err.message().to_string());
    let repo = repo_text(&root);
    let found = problems(&root);
    let held = locked_plugin(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        repo.ends_with("disk library=\"stable\" version=\"0.1.0\"\n"),
        "{repo}"
    );
    assert_eq!(found, "");
    assert_eq!(
        held.and_then(|held| held.remote)
            .map(|remote| remote.commit),
        Some(commit)
    );
    let again = again.expect("a second add is refused");
    assert!(again.contains("already enables plugin `disk`"), "{again}");
}

#[test]
fn add_plugin_leaves_buildc_kdl_as_it_was_when_the_node_adds_a_problem() {
    let root = plugin_library_repo("add-plugin-clash");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit).expect("the key hashes");
    std::fs::create_dir_all(plugins.join("rogue")).expect("the test repository is writable");
    // The command build takes the name of a buildc command. Enabling the plugin therefore adds a problem.
    std::fs::write(
        plugins.join("rogue/plugin.kdl"),
        format!(
            "schema-version 1\ndescription \"Rogue\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             run {{\n    image \"example.invalid/rogue@sha256:{}\"\n}}\n\
             commands {{\n    command \"build\" {{\n        description \"B\"\n    }}\n}}\n",
            "0".repeat(64)
        ),
    )
    .expect("the test repository is writable");
    let before = repo_text(&root);
    let refused = add_plugin(&root, "rogue", agreed(), &common::prompt::Prompt::silent())
        .err()
        .map(|err| err.message().to_string());
    let after = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect("the command refuses");
    assert!(refused.contains("buildc.kdl stays unchanged"), "{refused}");
    assert_eq!(before, after);
}

#[test]
fn two_plugins_added_from_one_library_both_stay_locked() {
    let root = plugin_library_repo("add-plugin-two");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit).expect("the key hashes");
    std::fs::create_dir_all(plugins.join("vm")).expect("the test repository is writable");
    std::fs::write(
        plugins.join("vm/plugin.kdl"),
        "schema-version 1\ndescription \"VM\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
    )
    .expect("the test repository is writable");
    for name in ["disk", "vm"] {
        add_plugin(&root, name, agreed(), &common::prompt::Prompt::silent())
            .unwrap_or_else(|err| panic!("{}", err.message()));
    }
    let lock = buildc::provenance::repo_lock::Lock::read(&root);
    let unlocked = buildc::run(Command::Check, None, &root).problems.unlocked;
    let _ = std::fs::remove_dir_all(root);
    assert!(lock.plugin(Some("stable"), "disk").is_some(), "{lock:?}");
    assert!(lock.plugin(Some("stable"), "vm").is_some(), "{lock:?}");
    assert!(unlocked.is_empty(), "{unlocked:?}");
}

#[test]
fn a_pipeline_reads_from_the_library_that_it_names() {
    let root = with_libraries(
        "pipeline-named-library",
        &format!(
            "{}pipelines {{\n    shared library=\"stable\"\n}}\n",
            two_libraries("")
        ),
        BASE,
        &[],
    );
    for library in ["tools", "stable"] {
        let dir = root.join(format!("components/{library}/pipelines/shared"));
        std::fs::create_dir_all(&dir).expect("the test repository is writable");
        std::fs::write(
            dir.join("pipeline.kdl"),
            format!("schema-version 1\nstep \"{library}\" {{\n    run \"check\"\n}}\n"),
        )
        .expect("the test repository is writable");
    }
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(root);
    let steps: Vec<&str> = list.pipelines[0]
        .steps
        .iter()
        .map(|ordered| ordered.step.name.as_str())
        .collect();
    assert_eq!(steps, ["stable"]);
}

#[test]
fn add_plugin_without_a_terminal_or_agree_names_the_flag_and_writes_nothing() {
    let root = plugin_library_repo("add-plugin-unagreed");
    named_plugins_at(&root, 'a');
    let before = repo_text(&root);
    let refused = add_plugin(
        &root,
        "disk",
        buildc::dispatch::Flags::default(),
        &common::prompt::Prompt::silent(),
    )
    .err()
    .map(|err| err.message().to_string());
    let after = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect("the command refuses");
    assert!(refused.contains("`--agree`"), "{refused}");
    assert_eq!(before, after);
}

#[test]
fn copy_plugin_copies_into_the_own_library_and_the_node_reads_the_copy() {
    let root = plugin_library_repo("copy-plugin");
    named_plugins_at(&root, 'a');
    add_plugin(&root, "disk", agreed(), &common::prompt::Prompt::silent())
        .unwrap_or_else(|err| panic!("{}", err.message()));
    buildc::dispatch::dispatch(
        buildc::command::Verb::CopyPlugin,
        "plugin",
        &["disk"],
        buildc::dispatch::Flags::default(),
        &common::prompt::Prompt::silent(),
        &buildc::command::Context::Repo(root.clone()),
    )
    .unwrap_or_else(|err| panic!("{}", err.message()));
    let copied = root.join("plugins/disk/plugin.kdl").is_file();
    let repo = repo_text(&root);
    let origins = std::fs::read_to_string(root.join("plugins/origins.kdl")).unwrap_or_default();
    let read = buildc::run(Command::Check, None, &root);
    let summary: Vec<String> = read
        .reading
        .list
        .plugins
        .iter()
        .map(|enabled| enabled.summary(None))
        .collect();
    std::fs::write(root.join("plugins/disk/notes"), "edited\n")
        .expect("the test repository is writable");
    let edited: Vec<String> = buildc::run(Command::Check, None, &root)
        .reading
        .list
        .plugins
        .iter()
        .map(|enabled| enabled.summary(None))
        .collect();
    let _ = std::fs::remove_dir_all(root);
    assert!(copied);
    assert!(
        repo.ends_with("disk library=\"local-library\" version=\"0.1.0\"\n"),
        "{repo}"
    );
    assert!(
        read.problems.issues.is_empty(),
        "{}",
        read.problems.issues.plain()
    );
    let at = format!(
        "{PLUGINS}\" {{\n    plugin \"disk\" pin=\"{}\" hash=",
        "a".repeat(40)
    );
    assert!(origins.starts_with(&format!("origin \"{at}")), "{origins}");
    assert_eq!(
        summary,
        [format!("plugin `disk` 0.1.0 from `local-library`, licence MIT, copied from {PLUGINS} at aaaaaaaaaaaa and unchanged since")]
    );
    assert_eq!(
        edited,
        [format!("plugin `disk` 0.1.0 from `local-library`, licence MIT, copied from {PLUGINS} at aaaaaaaaaaaa and edited since")]
    );
}

#[test]
fn copy_plugin_refuses_a_link_and_leaves_no_partial_copy() {
    let root = plugin_library_repo("copy-plugin-link");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit)
        .expect("the source key is computed");
    std::fs::write(plugins.join("disk/a-notes"), "first\n")
        .expect("the test repository is writable");
    std::os::unix::fs::symlink("/etc/hostname", plugins.join("disk/z-link"))
        .expect("the test repository is writable");
    let refused = buildc::dispatch::dispatch(
        buildc::command::Verb::CopyPlugin,
        "plugin",
        &["disk"],
        buildc::dispatch::Flags::default(),
        &common::prompt::Prompt::silent(),
        &buildc::command::Context::Repo(root.clone()),
    )
    .err()
    .map(|err| err.message().to_string());
    let left = root.join("plugins/disk").exists();
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect("the copy is refused");
    assert!(refused.contains("is a symbolic link"), "{refused}");
    assert!(!left);
}

fn local_plugin(root: &std::path::Path, library: &str, name: &str, body: &str) {
    let dir = root
        .join("components")
        .join(library)
        .join("plugins")
        .join(name);
    std::fs::create_dir_all(&dir).expect("the test repository is writable");
    std::fs::write(
        dir.join("plugin.kdl"),
        format!("schema-version 1\ndescription \"{name} from {library}\"\nversion \"0.1.0\"\nlicence \"MIT\"\n{body}"),
    )
    .expect("the test repository is writable");
}

fn image_of(name: &str) -> String {
    format!(
        "run {{\n    image \"example.invalid/{name}@sha256:{}\"\n}}\n",
        "0".repeat(64)
    )
}

fn copy_plugin(
    root: &std::path::Path,
    name: &str,
    from: Option<&str>,
    prompt: &common::prompt::Prompt,
) -> Result<buildc::plugin::add::Done, String> {
    buildc::plugin::add::copy(
        buildc::plugin::add::CopyRequest {
            name: Some(name.into()),
            from: from.map(str::to_string),
        },
        root,
        prompt,
        &mut |_| {},
    )
    .map_err(|err| err.message().to_string())
}

#[test]
fn add_plugin_enables_the_library_that_the_user_chose_for_a_shared_name() {
    let root = with_libraries("add-plugin-shared", &two_libraries(""), BASE, &[]);
    for library in ["tools", "stable"] {
        local_plugin(&root, library, "disk", "");
    }
    let second = common::prompt::Prompt::scripted(vec!["2".into()]);
    add_plugin(&root, "disk", agreed(), &second).unwrap_or_else(|err| panic!("{}", err.message()));
    let repo = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        repo.ends_with("disk library=\"stable\" version=\"0.1.0\"\n"),
        "{repo}"
    );
}

#[test]
fn add_plugin_without_a_name_offers_only_the_plugins_of_the_named_library_that_buildc_kdl_does_not_enable(
) {
    let root = with_libraries("add-plugin-offers", &two_libraries(""), BASE, &[]);
    local_plugin(&root, "tools", "disk", "");
    local_plugin(&root, "stable", "disk", "");
    local_plugin(&root, "stable", "vm", "");
    let from_stable = || buildc::dispatch::Flags {
        library: Some("stable".into()),
        ..agreed()
    };
    add_plugin(
        &root,
        "disk",
        from_stable(),
        &common::prompt::Prompt::silent(),
    )
    .unwrap_or_else(|err| panic!("{}", err.message()));
    let first = common::prompt::Prompt::scripted(vec!["1".into()]);
    let unnamed = buildc::dispatch::dispatch(
        buildc::command::Verb::AddPlugin,
        "plugin",
        &[],
        from_stable(),
        &first,
        &buildc::command::Context::Repo(root.clone()),
    )
    .err()
    .map(|err| err.message().to_string());
    let repo = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(unnamed, None);
    assert!(
        repo.ends_with("vm library=\"stable\" version=\"0.1.0\"\n"),
        "{repo}"
    );
}

#[test]
fn copy_plugin_from_a_named_library_copies_into_the_local_library_that_the_user_chose() {
    let root = with_libraries("copy-plugin-into", &two_libraries(""), BASE, &[]);
    local_plugin(&root, "tools", "disk", "");
    std::fs::create_dir_all(root.join("components/stable"))
        .expect("the test repository is writable");
    let stable = common::prompt::Prompt::scripted(vec!["2".into()]);
    let copied = copy_plugin(&root, "disk", Some("tools"), &stable).map(|_| ());
    let landed = root
        .join("components/stable/plugins/disk/plugin.kdl")
        .is_file();
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(copied, Ok(()));
    assert!(landed);
}

#[test]
fn copy_plugin_from_a_local_library_records_that_library_as_the_origin() {
    let root = with_libraries("copy-plugin-origin", &two_libraries(""), BASE, &[]);
    local_plugin(&root, "tools", "disk", "");
    std::fs::create_dir_all(root.join("components/stable"))
        .expect("the test repository is writable");
    let stable = common::prompt::Prompt::scripted(vec!["2".into()]);
    copy_plugin(&root, "disk", Some("tools"), &stable).unwrap_or_else(|err| panic!("{err}"));
    let origins = std::fs::read_to_string(root.join("components/stable/plugins/origins.kdl"))
        .unwrap_or_default();
    let _ = std::fs::remove_dir_all(root);
    assert!(origins.contains("\"components/tools\""), "{origins}");
}

#[test]
fn copy_plugin_does_not_offer_the_plugin_that_the_destination_already_holds() {
    let root = with_libraries("copy-plugin-held", &two_libraries(""), BASE, &[]);
    for library in ["tools", "stable"] {
        local_plugin(&root, library, "disk", "");
    }
    let stable = common::prompt::Prompt::scripted(vec!["3".into()]);
    let refused = copy_plugin(&root, "disk", None, &stable).err();
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect("the copy is refused");
    assert!(refused.contains("already exists"), "{refused}");
}

#[test]
fn copy_plugin_of_an_enabled_plugin_pulls_the_image_of_that_plugin() {
    let root = with_libraries(
        "copy-plugin-images",
        &format!(
            "{}vm library=\"tools\"\ndisk library=\"tools\"\n",
            two_libraries("")
        ),
        BASE,
        &[],
    );
    for name in ["disk", "vm"] {
        local_plugin(&root, "tools", name, &image_of(name));
    }
    std::fs::create_dir_all(root.join("components/stable"))
        .expect("the test repository is writable");
    let stable = common::prompt::Prompt::scripted(vec!["2".into()]);
    let images = copy_plugin(&root, "disk", Some("tools"), &stable).map(|done| done.images);
    let _ = std::fs::remove_dir_all(root);
    assert_eq!(
        images,
        Ok(vec![format!(
            "example.invalid/disk@sha256:{}",
            "0".repeat(64)
        )])
    );
}

#[test]
fn copy_plugin_with_no_local_library_to_take_the_copy_names_set_library() {
    let root = with_libraries(
        "copy-plugin-nowhere",
        "schema-version 1\nname \"Checked\"\nbuilds { checked }\nlibraries {\n    local {\n        tools { source \"components/tools\" }\n    }\n}\n",
        BASE,
        &[],
    );
    local_plugin(&root, "tools", "disk", "");
    let refused = copy_plugin(
        &root,
        "disk",
        Some("tools"),
        &common::prompt::Prompt::silent(),
    )
    .err();
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect("the copy is refused");
    assert!(refused.contains("`buildc set library`"), "{refused}");
}

#[test]
fn a_plugin_that_a_declared_library_lacks_is_named_with_that_library() {
    let root = with_libraries(
        "plugin-absent-from-library",
        &format!("{}ghost library=\"stable\"\n", two_libraries("")),
        BASE,
        &[],
    );
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(
        found.contains("library `stable` holds no plugin `ghost`"),
        "{found}"
    );
}

fn stand_in(tools: &std::path::Path, name: &str, script: &str) {
    std::fs::create_dir_all(tools).expect("the tool directory is writable");
    let file = tools.join(name);
    std::fs::write(&file, script).expect("the tool directory is writable");
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("the stand-in is executable");
    let system = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{system}", tools.display()));
}

#[test]
fn add_plugin_locks_the_digest_of_an_image_that_the_manifest_names_by_its_tag() {
    let root = plugin_library_repo("add-plugin-tagged");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit).expect("the key hashes");
    std::fs::write(
        plugins.join("disk/plugin.kdl"),
        "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\nrun {\n    image \"ghcr.io/me/disk:1\"\n}\n",
    )
    .expect("the test repository is writable");
    let tools = root.with_extension("tools");
    let digest = format!("sha256:{}", "a".repeat(64));
    stand_in(&tools, "skopeo", &format!("#!/bin/sh\necho {digest}\n"));
    stand_in(&tools, "podman", "#!/bin/sh\nexit 0\n");
    std::env::set_var("BUILDC_CONTAINER", "podman");
    let added = add_plugin(&root, "disk", agreed(), &common::prompt::Prompt::silent());
    let held = locked_plugin(&root);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(tools);
    added.unwrap_or_else(|err| panic!("{}", err.message()));
    let held = held.expect("the lock records the plugin");
    assert_eq!(held.digest("ghcr.io/me/disk:1"), Some(digest));
}

#[test]
fn add_plugin_whose_image_cannot_be_pulled_fails() {
    let root = plugin_library_repo("add-plugin-unpulled");
    let commit = named_plugins_at(&root, 'a');
    let plugins = buildc::collection::cache_path(&root, PLUGINS, &commit).expect("the key hashes");
    std::fs::write(
        plugins.join("disk/plugin.kdl"),
        format!(
            "schema-version 1\ndescription \"Disk\"\nversion \"0.1.0\"\nlicence \"MIT\"\n{}",
            image_of("disk")
        ),
    )
    .expect("the test repository is writable");
    let tools = root.with_extension("tools");
    stand_in(&tools, "podman", "#!/bin/sh\nexit 1\n");
    std::env::set_var("BUILDC_CONTAINER", "podman");
    let refused = add_plugin(&root, "disk", agreed(), &common::prompt::Prompt::silent())
        .err()
        .map(|err| err.message().to_string());
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(tools);
    let refused = refused.expect("the add fails");
    assert!(refused.contains("could not pull"), "{refused}");
}

#[test]
fn the_plan_records_the_declared_login_and_never_a_private_key() {
    let key = "key \"ssh\" {\n    generator \"ssh-keygen\"\n    public \"/usr/lib/buildc/authorized_keys\"\n    private \"id_ed25519\"\n}";
    let root = written("plan-login", "        login", &[("login", key)]);
    let login = |root: &std::path::Path| {
        let plan = buildc::run(Command::Plan, None, root).report.stdout;
        let flat: String = plan.split_whitespace().collect();
        (plan, flat)
    };
    let host = root.with_extension("host");
    std::fs::create_dir_all(&host).expect("the test folder is writable");
    std::fs::write(
        host.join("sysusers.conf"),
        "[Service]\nImportCredential=passwd.hashed-password.*\n",
    )
    .expect("the test folder is writable");
    std::fs::create_dir_all(root.join("components/login/files/usr/lib/systemd/system"))
        .expect("the test repository is writable");
    // One link loops back to its own folder and one reaches a host folder that imports a password. Neither may count.
    std::os::unix::fs::symlink(
        "..",
        root.join("components/login/files/usr/lib/systemd/system/parent"),
    )
    .expect("the test repository is writable");
    std::os::unix::fs::symlink(&host, root.join("components/login/files/usr/lib/host"))
        .expect("the test repository is writable");
    let (_, flat) = login(&root);
    assert!(
        flat.contains(r#""login":{"ssh_keys":["keys/public/usr/lib/buildc/authorized_keys"],"ssh_private":["id_ed25519"],"password":false}"#),
        "{flat}"
    );

    std::fs::create_dir_all(
        root.join("components/login/files/usr/lib/systemd/system/systemd-sysusers.service.d"),
    )
    .expect("the test repository is writable");
    std::fs::write(
        root.join(
            "components/login/files/usr/lib/systemd/system/systemd-sysusers.service.d/login.conf",
        ),
        "[Service]\nImportCredential=passwd.hashed-password.*\n",
    )
    .expect("the test repository is writable");
    let (plan, flat) = login(&root);
    assert!(flat.contains(r#""password":true}"#), "{flat}");
    assert!(!plan.contains("keys/private"), "{plan}");
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(host);
}

#[test]
fn a_plugin_builds_its_own_image_beside_its_manifest() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("plugin-image");
    let _ = std::fs::remove_dir_all(&root);
    let base = "schema-version 1\nbase \"example\"\nprovides \"rpm\" \"fedora\"\n";
    let files = [
        ("buildc.kdl", "schema-version 1\nname \"Host\"\nregistry \"ghcr.io/example\"\nbuilds { host }\nvm\n"),
        ("components/host.kdl", "schema-version 1\n\nbase-image {\n    example\n}\n"),
        ("components/base-image/example/component.kdl", base),
        (
            "plugins/vm/plugin.kdl",
            "schema-version 1\ndescription \"Boots a disk image\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             option \"boot\" type=\"string\" {\n    description \"The backend that boots a disk image\"\n    default \"qemu\"\n}\n\
             commands {\n    command \"vm\" {\n        description \"boot disk images\"\n        command \"run\" {\n            description \"boot a disk image\"\n            \"{boot}\" {\n            }\n        }\n    }\n}\n",
        ),
        (
            "plugins/vm/qemu/plugin.kdl",
            "schema-version 1\ndescription \"Boots under qemu\"\nrun {\n    image \"ghcr.io/example/vm-qemu:1\"\n}\n",
        ),
        ("plugins/vm/qemu/buildc.kdl", "schema-version 1\nname \"vm-qemu\"\nbuilds {\n    vm-qemu \"./image\"\n}\n"),
        ("plugins/vm/qemu/image.kdl", "schema-version 1\n\nbase-image {\n    example\n}\nboot\n"),
        ("plugins/vm/qemu/components/base-image/example/component.kdl", base),
        ("plugins/vm/qemu/components/boot/component.kdl", "schema-version 1\ndescription \"Installs the boot script\"\n"),
    ];
    for (path, text) in files {
        std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        std::fs::write(root.join(path), text).unwrap();
    }
    let checked = |root: &std::path::Path| {
        buildc::run(Command::Check, None, root)
            .problems
            .issues
            .plain()
    };
    assert_eq!(checked(&root), "");

    let folder = root.join("plugins/vm/qemu");
    let generated = buildc::run(Command::Generate, None, &folder);
    assert_eq!(generated.problems.issues.plain(), "");
    buildc::write_generated(&folder, &generated.files, &generated.copies).unwrap();
    assert!(folder.join("generated/plan.json").is_file());
    assert_eq!(checked(&root), "");

    std::fs::remove_file(folder.join("image.kdl")).unwrap();
    let refused = checked(&root);
    for said in [
        "plugin `vm.qemu` runs `ghcr.io/example/vm-qemu:1`",
        "holds no `image.kdl`",
    ] {
        assert!(refused.contains(said), "{refused}");
    }
    std::fs::write(
        root.join("buildc.kdl"),
        "schema-version 1\nname \"Host\"\nbuilds { host }\nvm\n",
    )
    .unwrap();
    let unpublished = checked(&root);
    assert!(
        !unpublished.contains("holds no `image.kdl`"),
        "{unpublished}"
    );
    let _ = std::fs::remove_dir_all(root);
}

fn contrib_disk(name: &str, contrib: bool, settings: &str) -> (String, String) {
    let root = written(name, "", &[]);
    let library = match contrib {
        true => "        contrib { source \"libs/contrib\" }\n",
        false => "",
    };
    std::fs::write(
        root.join("buildc.kdl"),
        format!("{CHECKED_REPO}libraries default=\"checked-library\" {{\n    local {{\n        checked-library {{ source \".\" }}\n{library}    }}\n}}\ndisk{settings}\n"),
    )
    .expect("the test repository is writable");
    disk_backends(&root.join("plugins"), DISK_PARENT, "");
    let child = root.join("libs/contrib/plugins/disk/bootc-anywhere/plugin.kdl");
    std::fs::create_dir_all(child.parent().expect("a plugin file has a folder"))
        .expect("the test repository is writable");
    std::fs::write(
        &child,
        "schema-version 1\ndescription \"The bootc-anywhere child\"\ncommands {\n    default {\n        args {\n            target from=\"builds\"\n            type {\n                choices \"iso\"\n            }\n        }\n    }\n}\nrun {\n    image \"{target-image}\"\n}\n",
    )
    .expect("the test repository is writable");
    let said = unwrapped(&problems(&root));
    let why = buildc::run(Command::Why, Some("plugin:disk"), &root)
        .report
        .stdout;
    let _ = std::fs::remove_dir_all(root);
    (said, why)
}

#[test]
fn a_backend_from_another_library_serves_the_option_that_names_it() {
    let (clean, why) = contrib_disk(
        "plugin-contrib",
        true,
        " {\n    iso \"bootc-anywhere\" library=\"contrib\"\n}",
    );
    assert_eq!(clean, "");
    assert!(
        why.contains("`iso`: `image-builder`, `bootc-anywhere`"),
        "{why}"
    );
    assert!(why.contains("## Backends by option"), "{why}");
    let (_, unset) = contrib_disk("plugin-contrib-unset", true, "");
    assert!(
        unset.contains("`iso`: `image-builder`, `bootc-anywhere` (contrib)"),
        "{unset}"
    );

    let (missing, _) = contrib_disk(
        "plugin-contrib-missing",
        true,
        " {\n    iso \"bootc-anywere\"\n}",
    );
    for said in [
        "option `iso` of plugin `disk` names `bootc-anywere`, and no declared library holds `plugins/disk/bootc-anywere`",
        "the backends that serve option `iso` are `image-builder` and `bootc-anywhere` (contrib)",
    ] {
        assert!(missing.contains(said), "{said} in {missing}");
    }

    let (unfit, _) = contrib_disk(
        "plugin-contrib-unfit",
        true,
        " {\n    qcow2 \"bootc-anywhere\" library=\"contrib\"\n}",
    );
    for said in [
        "backend `bootc-anywhere` of plugin `disk` does not accept `type` `qcow2`",
        "the backends that serve option `qcow2` are `bootc` and `image-builder`",
    ] {
        assert!(unfit.contains(said), "{said} in {unfit}");
    }

    let (unnamed, _) = contrib_disk(
        "plugin-contrib-unnamed",
        true,
        " {\n    iso \"bootc-anywhere\"\n}",
    );
    for said in [
        "backend `bootc-anywhere` of plugin `disk` is in library `contrib` and not in the library of its plugin",
        "add `library=\"contrib\"`",
    ] {
        assert!(unnamed.contains(said), "{said} in {unnamed}");
    }

    let (alone, _) = contrib_disk(
        "plugin-contrib-absent",
        false,
        " {\n    iso \"bootc-anywhere\"\n}",
    );
    assert!(
        alone.contains("no declared library holds `plugins/disk/bootc-anywhere`"),
        "{alone}"
    );
    assert!(
        alone.contains("are `image-builder`") && !alone.contains("(contrib)"),
        "{alone}"
    );
}

const CONTRIB: &str = "https://example.invalid/contrib";
const CONTRIB_PLUGINS: &str = "https://example.invalid/contrib-plugins";

fn contrib_backend_at(root: &std::path::Path, mark: char, access: &str, types: &str) {
    backend_library_at(root, (CONTRIB, CONTRIB_PLUGINS), mark, access, types);
}

fn backend_library_at(
    root: &std::path::Path,
    (source, plugins_source): (&str, &str),
    mark: char,
    access: &str,
    types: &str,
) {
    let library = buildc::collection::seed(root, source, "v1", &"2".repeat(40))
        .expect("the source key is computed");
    std::fs::write(
        library.join("buildc.kdl"),
        format!("schema-version 1\nname \"Contrib\"\nlibrary {{\n    plugins \"{plugins_source}\"\n}}\n"),
    )
    .expect("the test repository is writable");
    let plugins =
        buildc::collection::seed(root, plugins_source, "v1", &mark.to_string().repeat(40))
            .expect("the source key is computed");
    std::fs::create_dir_all(plugins.join("disk/bootc-anywhere"))
        .expect("the test repository is writable");
    std::fs::write(
        plugins.join("disk/bootc-anywhere/plugin.kdl"),
        format!("schema-version 1\ndescription \"Bootc-anywhere {mark}\"\ncommands {{\n    default {{\n        args {{\n            target from=\"builds\"\n            type {{\n                choices {types}\n            }}\n        }}\n    }}\n}}\nrun {{\n    image \"{{target-image}}\"\n}}\naccess {{\n{access}}}\n"),
    )
    .expect("the test repository is writable");
}

#[test]
fn a_backend_from_another_library_holds_its_own_lock_entry_and_agreement() {
    let root = with_libraries(
        "plugin-foreign-lock",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\" {{\n    qcow2 \"bootc-anywhere\" library=\"contrib\"\n    iso \"bootc-anywhere\" library=\"contrib\"\n}}\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    std::fs::write(stable.join("disk/plugin.kdl"), DISK_PARENT)
        .expect("the test repository is writable");
    contrib_backend_at(&root, 'c', "    network\n", "\"qcow2\" \"iso\"");
    let unagreed = |root: &std::path::Path| {
        buildc::model::image::List::load(root).0.plugins[0]
            .unagreed
            .clone()
    };
    let foreign = || {
        buildc::provenance::repo_lock::Lock::read(&root)
            .plugin(Some("contrib"), "disk/bootc-anywhere")
            .cloned()
    };

    let before = unagreed(&root);
    update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], true)
        .unwrap_or_else(|err| panic!("{err}"));
    let after = unagreed(&root);
    let first = foreign();
    contrib_backend_at(&root, 'd', "    network\n", "\"qcow2\" \"iso\"");
    let kept = foreign();
    let _ = buildc::run(Command::Check, None, &root);
    let unmoved = foreign();
    update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], true)
        .unwrap_or_else(|err| panic!("{err}"));
    let moved = foreign();
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(before, ["bootc-anywhere: network"]);
    assert_eq!(after, Vec::<String>::new());
    let first = first.expect("the lock records the foreign backend");
    assert_eq!(
        first.remote.as_ref().map(|remote| remote.commit.clone()),
        Some("c".repeat(40))
    );
    assert_eq!(first.access, ["network"]);
    assert_eq!(kept, Some(first.clone()));
    assert_eq!(unmoved, Some(first));
    assert_eq!(
        moved
            .and_then(|held| held.remote)
            .map(|remote| remote.commit),
        Some("d".repeat(40))
    );
}

#[test]
fn an_update_moves_a_foreign_backend_only_as_far_as_its_own_entry_agrees() {
    let root = with_libraries(
        "plugin-foreign-move",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\" {{\n    qcow2 \"bootc-anywhere\" library=\"contrib\"\n    iso \"bootc-anywhere\" library=\"contrib\"\n}}\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    std::fs::write(stable.join("disk/plugin.kdl"), DISK_PARENT)
        .expect("the test repository is writable");
    contrib_backend_at(&root, 'c', "    network\n", "\"qcow2\" \"iso\"");
    let foreign = || {
        buildc::provenance::repo_lock::Lock::read(&root)
            .plugin(Some("contrib"), "disk/bootc-anywhere")
            .cloned()
            .map(|held| (held.remote.map(|remote| remote.commit), held.access))
    };

    update(&root, buildc::command::Verb::UpdatePlugin, &["disk"], true)
        .unwrap_or_else(|err| panic!("{err}"));
    contrib_backend_at(&root, 'd', "    network\n", "\"qcow2\" \"iso\"");
    let unchanged = update(&root, buildc::command::Verb::Update, &[], false);
    let same = foreign();
    contrib_backend_at(&root, 'e', "    network\n    kvm\n", "\"qcow2\" \"iso\"");
    let widened = update(&root, buildc::command::Verb::Update, &[], false);
    let held = foreign();
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(unchanged, Ok(()));
    assert_eq!(
        same,
        Some((Some("d".repeat(40)), vec!["network".to_string()]))
    );
    assert_eq!(widened, Ok(()));
    assert_eq!(
        held,
        Some((Some("d".repeat(40)), vec!["network".to_string()]))
    );
}

#[test]
fn an_update_of_a_local_parent_never_agrees_to_its_foreign_backend_unseen() {
    let root = with_libraries(
        "plugin-foreign-local-parent",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk\n"),
        BASE,
        &[],
    );
    disk_backends(&root.join("plugins"), &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let silent = common::prompt::Prompt::silent();
    add_plugin(&root, "disk.bootc-anywhere", agreed(), &silent)
        .unwrap_or_else(|err| panic!("{}", err.message()));
    let foreign = || {
        buildc::provenance::repo_lock::Lock::read(&root)
            .plugin(Some("contrib"), "disk/bootc-anywhere")
            .cloned()
            .map(|held| (held.remote.map(|remote| remote.commit), held.access))
    };
    let added = foreign();
    contrib_backend_at(&root, 'e', "    network\n    privileged\n", "\"iso\"");
    let widened = update(&root, buildc::command::Verb::Update, &[], false);
    let held = foreign();
    let unagreed = buildc::model::image::List::load(&root).0.plugins[0]
        .unagreed
        .clone();
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(
        added,
        Some((Some("c".repeat(40)), vec!["network".to_string()]))
    );
    assert_eq!(widened, Ok(()));
    assert_eq!(held, added);
    assert_eq!(unagreed, Vec::<String>::new());
}

#[test]
fn add_refuses_a_backend_of_the_parent_library_and_an_unagreed_backend_without_a_terminal() {
    let root = with_libraries(
        "plugin-foreign-refusals",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\"\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let silent = common::prompt::Prompt::silent();
    let message = |result: Result<(), buildc::error::Error>| {
        result.map_err(|err| err.message().to_string()).unwrap_err()
    };

    let own = message(add_plugin(&root, "disk.bootc", agreed(), &silent).map(|_| ()));
    let unagreed = message(
        add_plugin(
            &root,
            "disk.bootc-anywhere",
            buildc::dispatch::Flags::default(),
            &silent,
        )
        .map(|_| ()),
    );
    let repo = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);

    assert!(
        own.contains("is a backend of plugin `disk` in its own library"),
        "{own}"
    );
    assert!(
        unagreed.contains("`--agree` agrees to it without a terminal"),
        "{unagreed}"
    );
    assert!(!repo.contains("bootc-anywhere"), "{repo}");
}

/// The two libraries give their backend different access.
/// The lock entry then shows which library `add` read.
fn two_holders(name: &str, default: &str) -> PathBuf {
    const OTHER: &str = "https://example.invalid/other";
    const OTHER_PLUGINS: &str = "https://example.invalid/other-plugins";
    let root = with_libraries(
        name,
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries{default} {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n        other {{ source \"{OTHER}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\"\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    backend_library_at(
        &root,
        (OTHER, OTHER_PLUGINS),
        'f',
        "    privileged\n",
        "\"iso\"",
    );
    root
}

#[test]
fn a_backend_that_two_libraries_hold_reads_the_library_that_add_names() {
    let root = two_holders("plugin-foreign-twice", "");
    let silent = common::prompt::Prompt::silent();
    let refused = add_plugin(&root, "disk.bootc-anywhere", agreed(), &silent)
        .map(|_| ())
        .map_err(|err| err.message().to_string());
    let named = add_plugin(
        &root,
        "disk.bootc-anywhere",
        buildc::dispatch::Flags {
            library: Some("other".to_string()),
            ..agreed()
        },
        &silent,
    )
    .map(|_| ())
    .map_err(|err| err.message().to_string());
    let repo = repo_text(&root);
    let locked = buildc::provenance::repo_lock::Lock::read(&root)
        .plugin(Some("other"), "disk/bootc-anywhere")
        .cloned();
    let found = problems(&root);
    let _ = std::fs::remove_dir_all(root);

    let refused = refused.unwrap_err();
    assert!(
        refused.contains("`--library <name>` names one"),
        "{refused}"
    );
    assert_eq!(named, Ok(()));
    assert!(
        repo.contains("iso \"bootc-anywhere\" library=\"other\""),
        "{repo}"
    );
    assert_eq!(
        locked.map(|held| held.access),
        Some(vec!["privileged".to_string()])
    );
    assert_eq!(found, "");
}

#[test]
fn add_writes_the_default_library_for_a_backend_that_two_libraries_hold() {
    let root = two_holders("plugin-foreign-default", " default=\"other\"");
    let silent = common::prompt::Prompt::silent();
    let added = add_plugin(&root, "disk.bootc-anywhere", agreed(), &silent)
        .map(|_| ())
        .map_err(|err| err.message().to_string());
    let repo = repo_text(&root);
    let foreign: Vec<Option<String>> = buildc::model::image::List::load(&root).0.plugins[0]
        .foreign_backends
        .iter()
        .map(|held| held.library.clone())
        .collect();
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(added, Ok(()));
    assert!(
        repo.contains("iso \"bootc-anywhere\" library=\"other\"\n"),
        "{repo}"
    );
    assert_eq!(foreign, [Some("other".to_string())]);
}

#[test]
fn a_backend_joins_an_optional_option_and_a_child_node_makes_one_available_alone() {
    let root = plugin_library_repo("plugin-foreign-null");
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    let parent = DISK_PARENT.replace(
        "option \"iso\" type=\"string\" {\n    default \"image-builder\"\n}",
        "option \"iso\" type=\"string\" optional=#true",
    );
    assert_ne!(parent, DISK_PARENT);
    disk_backends(&stable, &parent, "");
    let repo = |plugins: &str| {
        format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\n{plugins}")
    };
    std::fs::write(root.join("buildc.kdl"), repo("disk library=\"stable\"\n"))
        .expect("the test repository is writable");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let silent = common::prompt::Prompt::silent();
    let added = add_plugin(&root, "disk.bootc-anywhere", agreed(), &silent)
        .map(|_| ())
        .map_err(|err| err.message().to_string());
    let written = repo_text(&root);
    std::fs::write(
        root.join("buildc.kdl"),
        repo("disk library=\"stable\" {\n    bootc-anywhere library=\"contrib\"\n}\n"),
    )
    .expect("the test repository is writable");
    let (list, issues) = buildc::model::image::List::load(&root);
    let available: Vec<String> = list.plugins[0]
        .foreign_backends
        .iter()
        .map(|held| held.name.clone())
        .collect();
    let iso = list.plugins[0]
        .options
        .iter()
        .find(|(name, _)| name == "iso")
        .cloned();
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(added, Ok(()));
    assert!(
        written.contains(
            "disk library=\"stable\" {\n    iso \"bootc-anywhere\" library=\"contrib\"\n}"
        ),
        "{written}"
    );
    assert!(issues.is_empty(), "{}", issues.plain());
    assert_eq!(available, ["bootc-anywhere"]);
    assert_eq!(iso, None);
}

#[test]
fn adding_a_backend_replaces_the_setting_of_its_option() {
    let root = plugin_library_repo("plugin-foreign-replace");
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, DISK_PARENT, "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    std::fs::write(
        root.join("buildc.kdl"),
        format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\" {{\n    qcow2 \"bootc\"\n    iso \"image-builder\"\n}}\n"),
    )
    .expect("the test repository is writable");
    let silent = common::prompt::Prompt::silent();
    let added = add_plugin(&root, "disk.bootc-anywhere", agreed(), &silent)
        .map(|_| ())
        .map_err(|err| err.message().to_string());
    let written = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(added, Ok(()));
    assert!(written.contains("qcow2 \"bootc\"\n"), "{written}");
    assert!(written.contains("iso \"bootc-anywhere\""), "{written}");
    assert!(!written.contains("image-builder"), "{written}");
}

#[test]
fn a_setting_that_names_an_own_child_refuses_library() {
    let root = plugin_library_repo("plugin-own-child-library");
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, DISK_PARENT, "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    std::fs::write(
        root.join("buildc.kdl"),
        format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\" {{\n    qcow2 \"bootc\" library=\"contrib\"\n}}\n"),
    )
    .expect("the test repository is writable");
    let (_, issues) = buildc::model::image::List::load(&root);
    let _ = std::fs::remove_dir_all(root);

    let said = issues.plain();
    assert!(
        said.contains("`bootc` is a child of plugin `disk` in its own library"),
        "{said}"
    );
}

#[test]
fn copy_takes_a_dotted_backend_from_the_library_that_from_names() {
    const OTHER: &str = "https://example.invalid/other";
    const OTHER_PLUGINS: &str = "https://example.invalid/other-plugins";
    let root = with_libraries(
        "plugin-foreign-copy-from",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n        other {{ source \"{OTHER}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\"\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    backend_library_at(
        &root,
        (OTHER, OTHER_PLUGINS),
        'f',
        "    privileged\n",
        "\"iso\"",
    );
    let silent = common::prompt::Prompt::silent();
    let copy = |from: Option<&str>| {
        buildc::dispatch::dispatch(
            buildc::command::Verb::CopyPlugin,
            "plugin",
            &["disk.bootc-anywhere"],
            buildc::dispatch::Flags {
                from: from.map(str::to_string),
                ..Default::default()
            },
            &silent,
            &buildc::command::Context::Repo(root.clone()),
        )
        .map(|_| ())
        .map_err(|err| err.message().to_string())
    };

    let unnamed = copy(None);
    let named = copy(Some("other"));
    let copied = std::fs::read_to_string(root.join("plugins/disk/bootc-anywhere/plugin.kdl"))
        .unwrap_or_default();
    let _ = std::fs::remove_dir_all(root);

    let unnamed = unnamed.unwrap_err();
    assert!(
        unnamed.contains("`--from <library>` names one"),
        "{unnamed}"
    );
    assert_eq!(named, Ok(()));
    assert!(copied.contains("Bootc-anywhere f"), "{copied}");
}

#[test]
fn add_and_copy_take_a_backend_from_another_library_by_its_dotted_name() {
    let root = with_libraries(
        "plugin-foreign-add",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\"\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let silent = common::prompt::Prompt::silent();

    add_plugin(&root, "disk.bootc-anywhere", agreed(), &silent)
        .unwrap_or_else(|err| panic!("{}", err.message()));
    let repo = repo_text(&root);
    let locked = buildc::provenance::repo_lock::Lock::read(&root)
        .plugin(Some("contrib"), "disk/bootc-anywhere")
        .cloned();
    let added = problems(&root);
    buildc::dispatch::dispatch(
        buildc::command::Verb::CopyPlugin,
        "plugin",
        &["disk.bootc-anywhere"],
        buildc::dispatch::Flags::default(),
        &silent,
        &buildc::command::Context::Repo(root.clone()),
    )
    .unwrap_or_else(|err| panic!("{}", err.message()));
    let copied = root
        .join("plugins/disk/bootc-anywhere/plugin.kdl")
        .is_file();
    let origins = std::fs::read_to_string(root.join("plugins/origins.kdl")).unwrap_or_default();
    let foreign: Vec<(String, Option<String>)> = buildc::model::image::List::load(&root).0.plugins
        [0]
    .foreign_backends
    .iter()
    .map(|held| (held.name.clone(), held.library.clone()))
    .collect();
    let _ = std::fs::remove_dir_all(root);

    assert!(
        repo.contains(
            "disk library=\"stable\" {\n    iso \"bootc-anywhere\" library=\"contrib\"\n}"
        ),
        "{repo}"
    );
    assert_eq!(
        locked.map(|held| held.access),
        Some(vec!["network".to_string()])
    );
    assert_eq!(added, "");
    assert!(copied);
    assert!(origins.contains("disk/bootc-anywhere"), "{origins}");
    assert_eq!(foreign, [("bootc-anywhere".to_string(), None)]);
}

const ALONE_PARENT: &str = "schema-version 1\ndescription \"Disk\"\nversion \"0.3.0\"\nlicence \"MIT\"\n\
option \"qcow2\" type=\"string\" {\n    default \"builder\"\n}\n\
commands {\n    command \"disk\" {\n        command \"build\" {\n            args {\n                target from=\"builds\"\n                type {\n                    default \"qcow2\"\n                }\n            }\n\
            \"{qcow2}\" {\n                target \"{target}\"\n                type \"{type}\"\n            }\n        }\n    }\n}\n";

const ALONE_CHILD: &str = "schema-version 1\ndescription \"Builds a disk\"\n\
commands {\n    default {\n        args {\n            target from=\"builds\"\n            type {\n                choices \"qcow2\" \"raw\"\n                default \"qcow2\"\n            }\n        }\n        option \"size\" type=\"string\" {\n            default \"20G\"\n        }\n    }\n    command \"disk\" {\n        description \"Writes a disk\"\n        default\n    }\n}\n";

/// The parent `disk` and its child `builder` sit in the repository's own library.
fn alone(
    name: &str,
    repo: &str,
    parent: &str,
    child: &str,
) -> (String, buildc::model::image::List) {
    let root = written(name, "", &[]);
    for (path, text) in [
        ("buildc.kdl", format!("{CHECKED_REPO}{repo}").as_str()),
        ("plugins/disk/plugin.kdl", parent),
        ("plugins/disk/builder/plugin.kdl", child),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, text).expect("the test repository is writable");
    }
    let said = unwrapped(&problems(&root));
    let list = buildc::model::image::List::load(&root).0;
    let _ = std::fs::remove_dir_all(root);
    (said, list)
}

fn commands_of(list: &buildc::model::image::List) -> Vec<String> {
    buildc::plugin::command::listed(&list.plugins)
        .into_iter()
        .map(|(shape, about)| format!("{shape}: {about}"))
        .collect()
}

#[test]
fn one_entry_serves_the_parent_and_a_child_that_its_path_enables_alone() {
    let (said, list) = alone("plugin-entry-parent", "disk\n", ALONE_PARENT, ALONE_CHILD);
    assert_eq!(said, "");
    assert_eq!(list.plugins[0].plugin.backends(), ["builder"]);
    assert_eq!(
        commands_of(&list),
        ["disk build [target] [type] [--qcow2 <qcow2>]: "]
    );

    let (said, list) = alone(
        "plugin-entry-alone",
        "\"disk/builder\" version=\"0.3.0\"\n",
        ALONE_PARENT,
        ALONE_CHILD,
    );
    assert_eq!(said, "");
    assert_eq!(
        commands_of(&list),
        [
            "builder [target] [type] [--size <size>]: Builds a disk",
            "disk [target] [type] [--size <size>]: Writes a disk",
        ]
    );
    let plugin = &list.plugins[0].plugin;
    assert_eq!(plugin.name, "disk/builder");
    assert_eq!(
        (plugin.version.as_deref(), plugin.licence.as_deref()),
        (Some("0.3.0"), Some("MIT"))
    );
}

#[test]
fn a_command_that_runs_the_entry_keeps_its_own_executable() {
    let child = ALONE_CHILD.replace(
        "    command \"disk\" {",
        "    command \"disk\" exec=\"/usr/bin/second\" {",
    );
    assert_ne!(child, ALONE_CHILD);
    let (said, list) = alone(
        "plugin-entry-exec",
        "\"disk/builder\"\n",
        ALONE_PARENT,
        &child,
    );
    assert_eq!(said, "");
    let held: Vec<(&str, Option<&str>)> = list.plugins[0]
        .plugin
        .commands
        .iter()
        .map(|command| (command.name.as_str(), command.exec.as_deref()))
        .collect();
    assert_eq!(held, [("builder", None), ("disk", Some("/usr/bin/second"))]);
}

#[test]
fn a_nested_command_runs_the_entry() {
    let child = ALONE_CHILD.replace(
        "        description \"Writes a disk\"\n        default\n",
        "        command \"write\" {\n            description \"Writes a disk\"\n            default\n        }\n",
    );
    assert_ne!(child, ALONE_CHILD);
    let (said, list) = alone(
        "plugin-entry-nested",
        "\"disk/builder\"\n",
        ALONE_PARENT,
        &child,
    );
    assert_eq!(said, "");
    assert_eq!(
        commands_of(&list),
        [
            "builder [target] [type] [--size <size>]: Builds a disk",
            "disk write [target] [type] [--size <size>]: Writes a disk",
        ]
    );
}

#[test]
fn check_refuses_a_path_that_takes_a_command_of_another_plugin_or_names_a_private_child() {
    let (clash, _) = alone(
        "plugin-entry-clash",
        "disk\n\"disk/builder\"\n",
        ALONE_PARENT,
        ALONE_CHILD,
    );
    assert!(
        clash.contains("plugins `disk` and `disk/builder` both add the command `disk`"),
        "{clash}"
    );
    let parent = format!("{ALONE_PARENT}private \"builder\"\n");
    let (path, _) = alone(
        "plugin-entry-private-path",
        "\"disk/builder\"\n",
        &parent,
        ALONE_CHILD,
    );
    assert!(
        path.contains("the parent of plugin `disk/builder` lists it as private"),
        "{path}"
    );
    let (named, _) = alone(
        "plugin-entry-private-named",
        "disk {\n    builder\n}\n",
        &parent,
        ALONE_CHILD,
    );
    assert!(
        named.contains("child `builder` of plugin `disk` is private and buildc.kdl cannot name it"),
        "{named}"
    );
}

#[test]
fn a_child_without_commands_is_refused_when_its_parent_and_its_path_both_enable_it() {
    let child = "schema-version 1\ndescription \"An extension\"\n";
    let parent = "schema-version 1\ndescription \"Disk\"\nversion \"0.3.0\"\nlicence \"MIT\"\n";
    let (said, _) = alone(
        "plugin-entry-twice",
        "disk\n\"disk/builder\"\n",
        parent,
        child,
    );
    assert!(
        said.contains("plugin `disk/builder` is enabled by its path and under `disk`"),
        "{said}"
    );
}

const PLAIN_PLUGIN: &str =
    "schema-version 1\ndescription \"Plain\"\nversion \"0.1.0\"\nlicence \"MIT\"\n";
const PLAIN_CHILD: &str = "schema-version 1\ndescription \"Plain\"\n";

/// `plugins` lists each plugin file by its path in the repository.
fn plain(name: &str, repo: &str, plugins: &[(&str, &str)]) -> PathBuf {
    let root = written(name, "", &[]);
    for (path, text) in plugins {
        let file = root.join(path).join("plugin.kdl");
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, text).expect("the test repository is writable");
    }
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}{repo}"))
        .expect("the test repository is writable");
    root
}

#[test]
fn a_path_may_enable_a_child_that_the_block_of_its_parent_leaves_out() {
    for (path, refused) in [("disk/beta", false), ("disk/alpha", true)] {
        let root = plain(
            "plugin-path-beside-parent",
            &format!("disk {{\n    alpha\n}}\n\"{path}\"\n"),
            &[
                ("plugins/disk", PLAIN_PLUGIN),
                ("plugins/disk/alpha", PLAIN_CHILD),
                ("plugins/disk/beta", PLAIN_CHILD),
            ],
        );
        let said = unwrapped(&problems(&root));
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(
            said.contains(&format!(
                "plugin `{path}` is enabled by its path and under `disk`"
            )),
            refused,
            "{said}"
        );
        assert!(refused || said.is_empty(), "{said}");
    }
}

const TWO_LOCAL_LIBRARIES: &str = "libraries default=\"own\" {\n    local {\n        own { source \".\"; }\n        contrib { source \"libs/contrib\"; }\n    }\n}\n";

#[test]
fn a_block_names_a_child_of_another_library_and_a_copy_drops_the_library() {
    let root = with_libraries(
        "plugin-foreign-block",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk library=\"stable\" {{\n    bootc-anywhere library=\"contrib\"\n}}\n"),
        BASE,
        &[],
    );
    let commit = named_plugins_at(&root, 'a');
    let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
        .expect("the source key is computed");
    disk_backends(&stable, &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let said = unwrapped(&problems(&root));
    let active = buildc::model::image::List::load(&root).0.plugins[0]
        .active
        .clone();
    let copied = buildc::dispatch::dispatch(
        buildc::command::Verb::CopyPlugin,
        "plugin",
        &["disk.bootc-anywhere"],
        buildc::dispatch::Flags::default(),
        &common::prompt::Prompt::silent(),
        &buildc::command::Context::Repo(root.clone()),
    )
    .map(|_| ())
    .map_err(|err| err.message().to_string());
    let repo = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);
    assert!(!said.contains("has no child plugin"), "{said}");
    // `active` holds the children that run beside the parent, and a backend runs in place of it.
    assert_eq!(active, Vec::<String>::new());
    assert_eq!(copied, Ok(()));
    assert!(
        repo.contains("    bootc-anywhere library=\"local-library\"\n"),
        "{repo}"
    );
}

#[test]
fn a_plugin_path_holds_one_parent_and_one_child() {
    for name in ["disk/alpha/more", "disk/al pha"] {
        let root = plain(
            "plugin-path-names",
            &format!("\"{name}\"\n"),
            &[
                ("plugins/disk", PLAIN_PLUGIN),
                (&format!("plugins/{name}"), PLAIN_CHILD),
            ],
        );
        let said = unwrapped(&problems(&root));
        let _ = std::fs::remove_dir_all(root);
        assert!(
            said.contains(&format!(
                "`{name}` is not a valid node of buildc or available plugins"
            )),
            "{said}"
        );
    }
}

#[test]
fn a_plugin_that_names_its_library_is_refused_for_that_library() {
    let root = plain(
        "plugin-library-written",
        &format!("{TWO_LOCAL_LIBRARIES}scan library=\"own\"\n"),
        &[("libs/contrib/plugins/scan", PLAIN_PLUGIN)],
    );
    let said = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("library `own` holds no plugin `scan`"),
        "{said}"
    );
}

#[test]
fn an_unknown_node_names_the_libraries_that_buildc_cannot_read() {
    let root = plain(
        "plugin-unknown-unread",
        &format!("libraries {{\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\"; }}\n    }}\n}}\nscan\n"),
        &[],
    );
    let said = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("`scan` is not a valid node of buildc or available plugins"),
        "{said}"
    );
    assert!(said.contains("buildc cannot read `stable`"), "{said}");
}

#[test]
fn a_root_node_that_names_no_plugin_is_refused_in_one_sentence() {
    let (said, _) = alone(
        "plugin-unknown-node",
        "registy \"ghcr.io/example\" lock=#true {\n    Bad { x }\n}\nregisty \"b\"\n",
        ALONE_PARENT,
        ALONE_CHILD,
    );
    assert!(
        said.contains("`registy` is not a valid node of buildc or available plugins"),
        "{said}"
    );
    assert_eq!(said.matches(",-[").count(), 1, "{said}");
    assert!(!said.contains("help:"), "{said}");

    let (held, _) = alone(
        "plugin-value-on-line",
        "disk \"qcow2\" size=\"4G\"\n",
        ALONE_PARENT,
        ALONE_CHILD,
    );
    for refusal in [
        "plugin `disk` takes no value on its line",
        "unknown plugin property `size`",
    ] {
        assert!(held.contains(refusal), "{refusal} in {held}");
    }
}

#[test]
fn a_plugin_of_another_library_names_that_library() {
    let repo = |plugin: &str| {
        format!("libraries default=\"checked-library\" {{\n    local {{\n        checked-library {{ source \".\" }}\n        contrib {{ source \"libs/contrib\" }}\n    }}\n}}\n{plugin}\n")
    };
    let read = |name: &str, plugin: &str| {
        let root = written(name, "", &[]);
        let file = root.join("libs/contrib/plugins/scan/plugin.kdl");
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(
            &file,
            "schema-version 1\ndescription \"Scan\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
        )
        .expect("the test repository is writable");
        std::fs::write(
            root.join("buildc.kdl"),
            format!("{CHECKED_REPO}{}", repo(plugin)),
        )
        .expect("the test repository is writable");
        let said = unwrapped(&problems(&root));
        let _ = std::fs::remove_dir_all(root);
        said
    };
    let bare = read("plugin-library-bare", "scan");
    assert!(
        bare.contains("plugin `scan` is in library `contrib` and not in the default library"),
        "{bare}"
    );
    assert!(bare.contains("add `library=\"contrib\"`"), "{bare}");
    assert_eq!(read("plugin-library-named", "scan library=\"contrib\""), "");
}

#[test]
fn check_refuses_an_entry_that_it_cannot_place() {
    let parent = |commands: &str| {
        format!("schema-version 1\ndescription \"Disk\"\nversion \"0.3.0\"\nlicence \"MIT\"\ncommands {{\n{commands}}}\n")
    };
    for (commands, refusal) in [
        (
            "command \"make\" {\n    default\n}\n",
            "command `make` runs `default` and the plugin declares no `default` entry",
        ),
        (
            "default {\n}\ncommand \"make\" {\n    default\n    args { type }\n}\n",
            "command `make` holds `default` and nodes of its own",
        ),
        (
            "default {\n}\ncommand \"make\" {\n    default\n    option \"size\" type=\"bool\" { default #false; }\n}\n",
            "command `make` holds `default` and nodes of its own",
        ),
        (
            "default {\n}\ncommand \"make\" {\n    default\n    \"{make}\" { type \"x\"; }\n}\n",
            "command `make` holds `default` and nodes of its own",
        ),
        (
            "default {\n}\ncommand \"make\" {\n    default\n    command \"more\" { default; }\n}\n",
            "command `make` holds `default` and nodes of its own",
        ),
        (
            "default {\n}\ncommand \"disk\" {\n    args { type }\n}\n",
            "plugin `disk` declares a `default` entry and a command `disk`",
        ),
        (
            "default {\n    option \"size\" type=\"string\"\n}\ncommand \"make\" { default; }\n",
            "option `size` of command `disk` declares no `default`",
        ),
    ] {
        let (said, _) = alone(
            "plugin-entry-unplaced",
            "disk\n",
            &parent(commands),
            "schema-version 1\ndescription \"An extension\"\n",
        );
        assert!(said.contains(refusal), "{refusal} in {said}");
        assert_eq!(said.matches(refusal).count(), 1, "{said}");
    }
    let (said, _) = alone(
        "plugin-entry-disk-disk",
        "disk\n",
        &parent("default {\n    args { type; }\n}\ncommand \"disk\" { default; }\n"),
        "schema-version 1\ndescription \"An extension\"\n",
    );
    assert_eq!(said, "");
}

#[test]
fn a_backend_reads_a_build_only_from_an_argument_that_takes_a_build() {
    let parent = ALONE_PARENT.replace("target \"{target}\"", "target \"{type}\"");
    let (said, _) = alone("plugin-entry-build", "disk\n", &parent, ALONE_CHILD);
    assert!(
        said.contains(
            "backend `builder` of plugin `disk` takes no value for `target` that this call can pass"
        ),
        "{said}"
    );
    let parent = ALONE_PARENT.replace("target \"{target}\"\n", "\n");
    let (said, _) = alone("plugin-entry-unpassed", "disk\n", &parent, ALONE_CHILD);
    assert!(
        said.contains("backend `builder` of plugin `disk` takes no value for `target`"),
        "{said}"
    );
}

#[test]
fn a_backend_reads_a_file_only_from_an_argument_that_takes_a_file() {
    let files = "image from=\"files\" in=\"out/\" {\n match \"*.raw\"\n}\n";
    let parent = |passes: &str| {
        ALONE_PARENT
            .replace("target from=\"builds\"\n", &format!("name\n{files}"))
            .replace("target \"{target}\"", &format!("image \"{passes}\""))
    };
    let child = ALONE_CHILD.replace("target from=\"builds\"\n", files);
    for (passes, refused) in [("{image}", false), ("{name}", true)] {
        let (said, _) = alone("plugin-entry-file", "disk\n", &parent(passes), &child);
        assert_eq!(
            said.contains("backend `builder` of plugin `disk` takes no value for `image` that this call can pass"),
            refused,
            "{passes}: {said}"
        );
        assert!(refused || said.is_empty(), "{said}");
    }
}

#[test]
fn a_library_plugin_cannot_take_the_name_of_a_buildc_node_and_no_child_is_named_default() {
    let root = written("plugin-reserved-name", "", &[]);
    for path in ["registry", "disk", "disk/default"] {
        let top = match path.contains('/') {
            true => "",
            false => "version \"0.1.0\"\nlicence \"MIT\"\n",
        };
        let file = root.join("plugins").join(path).join("plugin.kdl");
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(
            file,
            format!("schema-version 1\ndescription \"A plugin\"\n{top}"),
        )
        .expect("the test repository is writable");
    }
    std::fs::write(root.join("buildc.kdl"), format!("{CHECKED_REPO}disk\n"))
        .expect("the test repository is writable");
    let said = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("plugin `registry` has the name of a node of buildc.kdl"),
        "{said}"
    );
    assert!(
        said.contains("plugin `disk` holds a child named `default`"),
        "{said}"
    );
}

#[test]
fn a_library_checks_the_plugin_names_of_its_own_folder_alone() {
    for (folder, refused) in [("plugins", true), ("libs/contrib/plugins", false)] {
        let root = written("plugin-reserved-own", "", &[]);
        let file = root.join(folder).join("registry/plugin.kdl");
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(
            file,
            "schema-version 1\ndescription \"A plugin\"\nversion \"0.1.0\"\nlicence \"MIT\"\n",
        )
        .expect("the test repository is writable");
        std::fs::write(
            root.join("buildc.kdl"),
            format!("{CHECKED_REPO}{TWO_LOCAL_LIBRARIES}"),
        )
        .expect("the test repository is writable");
        let said = unwrapped(&problems(&root));
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(
            said.contains("plugin `registry` has the name of a node of buildc.kdl"),
            refused,
            "{folder}: {said}"
        );
    }
}

#[test]
fn add_plugin_enables_a_child_alone_by_its_path() {
    let root = written("plugin-add-path", "", &[]);
    for (path, text) in [
        ("buildc.kdl", CHECKED_REPO),
        ("plugins/disk/plugin.kdl", ALONE_PARENT),
        ("plugins/disk/builder/plugin.kdl", ALONE_CHILD),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, text).expect("the test repository is writable");
    }
    let silent = common::prompt::Prompt::silent();
    let missing = add_plugin(&root, "disk/absent", agreed(), &silent)
        .map_err(|err| err.message().to_string());
    let added = add_plugin(&root, "disk/builder", agreed(), &silent)
        .map_err(|err| err.message().to_string());
    let repo = repo_text(&root);
    let said = problems(&root);
    let again = add_plugin(&root, "disk/builder", agreed(), &silent)
        .map_err(|err| err.message().to_string());
    let _ = std::fs::remove_dir_all(root);

    assert!(missing.is_err());
    assert!(added.is_ok(), "{added:?}");
    assert!(
        repo.ends_with("\n\"disk/builder\" version=\"0.3.0\"\n"),
        "{repo}"
    );
    assert_eq!(said, "");
    let again = again.expect_err("the second call changes nothing");
    assert!(
        again.contains("already enables plugin `disk/builder`"),
        "{again}"
    );
}

#[test]
fn add_plugin_refuses_a_private_child_before_it_asks_for_access() {
    let root = written("plugin-add-private", "", &[]);
    let parent = format!("{ALONE_PARENT}private \"builder\"\n");
    for (path, text) in [
        ("buildc.kdl", CHECKED_REPO),
        ("plugins/disk/plugin.kdl", parent.as_str()),
        ("plugins/disk/builder/plugin.kdl", ALONE_CHILD),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().expect("a file has a folder"))
            .expect("the test repository is writable");
        std::fs::write(file, text).expect("the test repository is writable");
    }
    let silent = common::prompt::Prompt::silent();
    let refused = add_plugin(&root, "disk/builder", agreed(), &silent)
        .map_err(|err| err.message().to_string());
    let repo = repo_text(&root);
    let _ = std::fs::remove_dir_all(root);
    let refused = refused.expect_err("a private child has no node of its own");
    // The refusal comes before any question about the access of the plugin.
    assert_eq!(
        refused,
        "the parent of plugin `disk/builder` lists it as private and buildc.kdl cannot name it"
    );
    assert_eq!(repo, CHECKED_REPO);
}

#[test]
fn a_copy_of_a_child_of_the_parents_own_library_leaves_the_node_of_the_parent_alone() {
    for node in [
        "disk library=\"stable\" {\n    bootc\n}\n",
        "disk.bootc library=\"stable\"\n",
    ] {
        let root = with_libraries(
            "plugin-copy-own-child",
            &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        stable {{ source \"{REMOTE}\"; version \"v1\" }}\n    }}\n}}\n{node}"),
            BASE,
            &[],
        );
        let commit = named_plugins_at(&root, 'a');
        let stable = buildc::collection::seed(&root, PLUGINS, "v1", &commit)
            .expect("the source key is computed");
        disk_backends(&stable, &disk_with_builder(true), "");
        let before = problems(&root);
        let copied = buildc::dispatch::dispatch(
            buildc::command::Verb::CopyPlugin,
            "plugin",
            &["disk.bootc"],
            buildc::dispatch::Flags::default(),
            &common::prompt::Prompt::silent(),
            &buildc::command::Context::Repo(root.clone()),
        )
        .map(|_| ())
        .map_err(|err| err.message().to_string());
        let repo = repo_text(&root);
        let after = problems(&root);
        let _ = std::fs::remove_dir_all(root);

        assert!(copied.is_ok(), "{copied:?}");
        assert!(repo.ends_with(node), "{repo}");
        assert_eq!(after, before, "{node}");
    }
}

#[test]
fn a_child_that_its_path_enables_from_a_remote_library_asks_for_its_own_access() {
    let root = with_libraries(
        "plugin-path-remote",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\n\"disk/bootc-anywhere\" library=\"contrib\"\n"),
        BASE,
        &[],
    );
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let unagreed = || {
        buildc::model::image::List::load(&root).0.plugins[0]
            .unagreed
            .clone()
    };
    let locked = || {
        buildc::provenance::repo_lock::Lock::read(&root)
            .plugin(Some("contrib"), "disk/bootc-anywhere")
            .cloned()
            .map(|held| (held.remote.map(|remote| remote.commit), held.access))
    };
    let before = unagreed();
    let refused = update(
        &root,
        buildc::command::Verb::UpdatePlugin,
        &["disk/bootc-anywhere"],
        false,
    );
    let unlocked = locked();
    update(
        &root,
        buildc::command::Verb::UpdatePlugin,
        &["disk/bootc-anywhere"],
        true,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let after = unagreed();
    let first = locked();
    contrib_backend_at(&root, 'e', "    network\n    privileged\n", "\"iso\"");
    let _ = update(&root, buildc::command::Verb::Update, &[], false);
    let held = locked();
    let _ = std::fs::remove_dir_all(root);

    assert_eq!(before, ["network"]);
    assert!(refused.is_err());
    assert!(
        unlocked.is_none_or(|(_, access)| access.is_empty()),
        "the lock records access that the user refused"
    );
    assert_eq!(after, Vec::<String>::new());
    assert_eq!(
        first,
        Some((Some("c".repeat(40)), vec!["network".to_string()]))
    );
    assert_eq!(held, first);
}

#[test]
fn a_foreign_backend_is_refused_when_its_path_enables_it_as_well() {
    let root = with_libraries(
        "plugin-path-and-backend",
        &format!("schema-version 1\nname \"Checked\"\nbuilds {{ checked }}\nlibraries {{\n    local {{\n        local-library {{ source \".\" }}\n    }}\n    remote {{\n        contrib {{ source \"{CONTRIB}\"; version \"v1\" }}\n    }}\n}}\ndisk {{\n    bootc-anywhere library=\"contrib\"\n}}\n\"disk/bootc-anywhere\" library=\"contrib\"\n"),
        BASE,
        &[],
    );
    disk_backends(&root.join("plugins"), &disk_with_builder(true), "");
    contrib_backend_at(&root, 'c', "    network\n", "\"iso\"");
    let said = unwrapped(&problems(&root));
    let _ = std::fs::remove_dir_all(root);
    assert!(
        said.contains("plugin `disk/bootc-anywhere` is enabled by its path and under `disk`"),
        "{said}"
    );
}
