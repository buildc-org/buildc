use crate::diag::Issues;
use crate::model::image::List;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn root(name: &str) -> tempfile::TempDir {
    let prefix = format!("buildc-fuzz-{name}-");
    let mut builder = tempfile::Builder::new();
    builder
        .prefix(&prefix)
        .permissions(Permissions::from_mode(0o700));
    builder
        .tempdir()
        .unwrap_or_else(|error| panic!("cannot create fuzz input directory: {error}"))
}

fn write(path: &Path, text: &str) {
    let parent = path.parent().expect("fuzz input path has a parent");
    std::fs::create_dir_all(parent).unwrap_or_else(|error| {
        panic!(
            "cannot create fuzz input directory {}: {error}",
            parent.display()
        )
    });
    std::fs::write(path, text)
        .unwrap_or_else(|error| panic!("cannot write fuzz input {}: {error}", path.display()));
}

const REPO: &str = "schema-version 1\nname \"Fuzz\"\nbuilds { fuzz \"./image\"; }\n";
const IMAGE: &str =
    "schema-version 1\ncomponent \"/\" {\n    base-image {\n        fuzz\n    }\n    fuzz\n}\n";
const BASE: &str = "components/base-image/fuzz/component.kdl";
const BASE_MANIFEST: &str =
    "schema-version 1\nbase \"example.invalid/fuzz:1\"\nprovides \"rpm\" \"fedora\"\n";

pub fn repository_kdl(kind: u8, text: &str) {
    let root = root(&kind.to_string());
    match kind % 4 {
        0 => {
            write(&root.path().join("buildc.kdl"), text);
            let _ = List::load(root.path());
        }
        1 => {
            write(&root.path().join("buildc.kdl"), REPO);
            write(&root.path().join("image.kdl"), text);
            let _ = List::load(root.path());
        }
        2 => {
            write(&root.path().join("buildc.kdl"), REPO);
            write(&root.path().join("image.kdl"), IMAGE);
            write(&root.path().join(BASE), BASE_MANIFEST);
            write(&root.path().join("components/fuzz/component.kdl"), text);
            let _ = crate::load(root.path());
        }
        _ => {
            write(&root.path().join("buildc.kdl"), REPO);
            write(&root.path().join("image.kdl"), IMAGE);
            write(&root.path().join(BASE), text);
            let _ = crate::bases::catalog(root.path(), &[]);
            let _ = crate::load(root.path());
        }
    }
}

pub fn kdl_rewrites(text: &str) {
    fuzz_rewrites(text);
    let root = root("rewrite");
    let file = root.path().join("image.kdl");
    write(&file, text);
    crate::create::fuzz_rewrite(&file);
}

fn fuzz_rewrites(text: &str) {
    let spans = [
        crate::parse::repo::github_span(text),
        crate::parse::component::satisfies_span(text),
    ];
    for span in spans {
        let _ = crate::parse::declaration::splice(text, span, "fuzz \"value\"");
        let _ = crate::parse::declaration::splice(text, span, "");
    }
    let _ = crate::parse::declaration::argument(
        text,
        "conforms",
        "fuzz",
        crate::parse::image::is_header,
    );
}

pub fn provenance_record(text: &str) {
    let root = root("record");
    write(&crate::layout::origins(root.path()), text);
    let _ = crate::provenance::origins::read(root.path());
    crate::provenance::origins::check(root.path(), &[], &mut Issues::default());
}

pub fn component_scripts(text: &str) {
    let root = root("scripts");
    let component = "schema-version 1\ndescription \"Fuzz\"\ntargets \"fedora\"\n";
    let repo = "schema-version 1\nname \"Fuzz\"\nbuilds { fuzz \"./image\"; }\nsecurity-policy {\n    network {\n        scripts \"deny\"\n    }\n}\n";
    write(&root.path().join("buildc.kdl"), repo);
    write(&root.path().join("image.kdl"), IMAGE);
    write(&root.path().join(BASE), BASE_MANIFEST);
    write(
        &root.path().join("components/fuzz/component.kdl"),
        component,
    );
    write(&root.path().join("components/fuzz/component.sh"), text);
    let _ = crate::load(root.path());
}
