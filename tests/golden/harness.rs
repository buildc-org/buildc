use std::path::{Path, PathBuf};

pub(super) fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub(super) fn given(root: &Path) -> PathBuf {
    let here = std::env::current_dir().expect("the test process has a working directory");
    root.strip_prefix(&here)
        .unwrap_or_else(|_| {
            panic!(
                "run the tests from {} so {} stays relative",
                here.display(),
                root.display()
            )
        })
        .to_path_buf()
}

pub(super) fn snapshot_body(name: &str, file: &str) -> String {
    let path = crate_dir()
        .join("tests/snapshots")
        .join(format!("{name}__{file}.snap"));
    insta::Snapshot::from_file(&path)
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        .as_text()
        .expect("the golden is a text snapshot")
        .to_string()
}

pub(super) fn normalize_snapshot_body(text: &str) -> String {
    text.trim_end().replace("\r\n", "\n")
}

pub(super) fn assert_golden(name: &str, file: &str, actual: &str) {
    let mut settings = insta::Settings::clone_current();
    settings.set_snapshot_path(crate_dir().join("tests/snapshots"));
    settings.set_prepend_module_to_snapshot(false);
    settings.set_omit_expression(true);
    settings.add_filter(&env!("CARGO_PKG_VERSION").replace('.', r"\."), "{version}");
    // The crate path differs on each machine. The filter escapes each character in its regex set that a test path holds.
    let crate_path: String = crate_dir()
        .display()
        .to_string()
        .chars()
        .flat_map(|at| match r"\.+*?()|[]{}^$".contains(at) {
            true => vec!['\\', at],
            false => vec![at],
        })
        .collect();
    settings.add_filter(&crate_path, "{crate}");
    settings.bind(|| insta::assert_snapshot!(format!("{name}__{file}"), actual));
}

fn scratch_root(at: PathBuf) -> PathBuf {
    match at.strip_prefix(crate_dir()) {
        Ok(_) => at,
        Err(_) => crate_dir().join("target/test-tmp"),
    }
}

pub(super) fn tmp() -> PathBuf {
    static AT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    AT.get_or_init(|| {
        let at = scratch_root(PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
        std::fs::create_dir_all(&at).expect("a scratch directory the tests can write");
        at
    })
    .clone()
}

#[test]
fn an_out_of_package_scratch_root_moves_under_the_package() {
    assert_eq!(
        scratch_root(PathBuf::from("/tmp/elsewhere/tmp")),
        crate_dir().join("target/test-tmp")
    );
    let inside = crate_dir().join("target/tmp");
    assert_eq!(scratch_root(inside.clone()), inside);
}

pub(super) fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dest) = (entry.path(), to.join(entry.file_name()));
        match src.is_dir() {
            true => copy(&src, &dest),
            false => drop(std::fs::copy(&src, &dest).unwrap()),
        }
    }
}

pub(super) fn relist(root: &Path, from: &str, to: &str) {
    let file = root.join("example.kdl");
    let image = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, image.replace(from, to)).unwrap();
}

pub(super) const LIBRARY_COMMIT: &str = "1111111111111111111111111111111111111111";

pub(super) fn library_url() -> String {
    buildc::collection::defaults(&crate_dir().join("assets"))
        .into_iter()
        .next()
        .expect("the assets offer a default library")
        .source
}

pub(super) fn seed_bases(root: &Path) {
    let keyed = buildc::collection::seed(root, &library_url(), "HEAD", LIBRARY_COMMIT)
        .expect("the default library URL hashes");
    let collections = crate_dir().join("tests/collections/upstream");
    copy(
        &collections.join("base-image"),
        &keyed.join("components/base-image"),
    );
    copy(
        &collections.join("fedora-family"),
        &keyed.join("components/fedora-family"),
    );
    library_root(&keyed);
}

// A cache with a `buildc.kdl` is read as a repository. A repository keeps its components in `components/`.
fn library_root(keyed: &Path) {
    std::fs::write(keyed.join("buildc.kdl"), "schema-version 1\n").unwrap();
}

pub(super) fn seed_library(root: &Path) {
    let keyed = buildc::collection::seed(root, &library_url(), "HEAD", LIBRARY_COMMIT)
        .expect("the default library URL hashes");
    let collections = crate_dir().join("tests/collections/upstream");
    copy(&collections, &keyed.join("components"));
    library_root(&keyed);
}

pub(super) fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        match path.is_dir() {
            true => out.extend(walk(&path)),
            false => out.push(path),
        }
    }
    out
}

pub(super) fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = walk(dir)
        .into_iter()
        .map(|path| {
            let name = path.strip_prefix(dir).unwrap().to_path_buf();
            (name, std::fs::read(path).unwrap())
        })
        .collect();
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}
