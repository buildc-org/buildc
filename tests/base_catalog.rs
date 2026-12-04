#![expect(
    clippy::unwrap_used,
    reason = "a test helper panics on a failed step, which fails the calling test"
)]

use buildc::diag::Span;
use buildc::model::remote::{At, Collection};
use std::path::PathBuf;

struct Library {
    root: PathBuf,
}

impl Library {
    fn new(name: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("library")).unwrap();
        Self { root }
    }

    fn component(&self, library: bool, path: &str, text: &str) {
        let tree = match library {
            true => self.root.join("library"),
            false => self.root.join("components"),
        };
        std::fs::create_dir_all(tree.join(path)).unwrap();
        std::fs::write(tree.join(path).join("component.kdl"), text).unwrap();
    }

    fn source(&self) -> Collection {
        Collection {
            name: "core".to_string(),
            at: At::Dir("library".to_string()),
            span: Span::default(),
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const FEDORA: &str = r#"schema-version 1

description "Fedora bootc"
provides "rechunking" "bootc" "rpm" "fedora"
base "quay.io/fedora/fedora-bootc:{version}" {
    bootloader "grub2" "systemd"
}

option "edition" type="string" {
    default "server"
}

option "version" type="string" {
    default "44"
}
"#;

#[test]
fn a_base_component_is_offered_with_its_default_version() {
    let library = Library::new("catalog-base");
    library.component(true, "base-image/fedora", FEDORA);
    library.component(true, "tools", "schema-version 1\nprovides \"tools\"\n");

    let bases = buildc::bases::catalog(&library.root, &[library.source()]);

    let [base] = bases.as_slice() else {
        panic!("one base is offered, and the component is not");
    };
    assert_eq!(base.name, "base-image/fedora");
    assert_eq!(base.owner.as_deref(), Some("core"));
    assert_eq!(base.image, "quay.io/fedora/fedora-bootc:44");
    assert_eq!(base.version.as_deref(), Some("44"));
    assert_eq!(base.provides, ["rechunking", "bootc", "rpm", "fedora"]);
    assert_eq!(base.bootloaders, ["grub2", "systemd"]);
}

#[test]
fn a_base_offers_what_its_imports_provide() {
    let library = Library::new("catalog-imports");
    library.component(
        true,
        "base-image/rocky",
        "schema-version 1\nbase \"quay.io/rockylinux/rockylinux:10\"\nprovides \"rpm\"\ncomponent \"/bootc-base/rhel\"\n",
    );
    // `bootc-base/rhel` provides `rpm` a second time. The catalogue lists the name once.
    library.component(
        true,
        "bootc-base/rhel",
        "schema-version 1\nprovides \"selinux-policy\" \"rpm\"\ncomponent \"/bootc-base/shared\"\n",
    );
    library.component(
        true,
        "bootc-base/shared",
        "schema-version 1\nprovides \"bootc\"\n",
    );

    let bases = buildc::bases::catalog(&library.root, &[library.source()]);

    let [base] = bases.as_slice() else {
        panic!("one base is offered");
    };
    assert_eq!(base.provides, ["rpm", "selinux-policy", "bootc"]);
}

#[test]
fn the_repository_s_own_base_shadows_the_library_s() {
    let library = Library::new("catalog-shadow");
    library.component(true, "base-image/fedora", FEDORA);
    library.component(
        false,
        "base-image/fedora",
        "schema-version 1\nbase \"example.invalid/own:1\"\n",
    );

    let bases = buildc::bases::catalog(&library.root, &[library.source()]);

    let [base] = bases.as_slice() else {
        panic!("one base is offered");
    };
    assert_eq!(base.owner, None);
    assert_eq!(base.image, "example.invalid/own:1");
}

#[test]
fn a_base_is_found_by_its_path_or_its_image_reference() {
    let library = Library::new("catalog-find");
    library.component(true, "base-image/fedora", FEDORA);
    let bases = buildc::bases::catalog(&library.root, &[library.source()]);

    for name in [
        "base-image/fedora",
        "quay.io/fedora/fedora-bootc:44",
        "quay.io/fedora/fedora-bootc:44@sha256:abc",
    ] {
        assert!(buildc::bases::find(&bases, name).is_some(), "{name}");
    }
    assert!(buildc::bases::find(&bases, "quay.io/fedora/fedora-bootc:43").is_none());
}

#[test]
fn a_source_that_is_not_on_this_machine_offers_nothing() {
    let library = Library::new("catalog-absent");
    let absent = Collection {
        at: At::Dir("nowhere".to_string()),
        ..library.source()
    };
    assert!(buildc::bases::catalog(&library.root, &[absent]).is_empty());
}
