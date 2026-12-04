use crate::diag::{Issue, Issues};
use crate::model::image::{Entry, Image};
use std::collections::{BTreeMap, BTreeSet};

pub type Index = BTreeMap<String, Vec<usize>>;

pub fn index(image: &Image) -> Index {
    let mut shipped: Index = BTreeMap::new();
    for (index, entry) in image.entries.iter().enumerate() {
        let Some(component) = &entry.component else {
            continue;
        };
        let mut claim = |path: &str| {
            let owners = shipped.entry(path.to_string()).or_default();
            if owners.last() != Some(&index) {
                owners.push(index);
            }
        };
        let variant = crate::layout::variant_home(&component.home, component.variant.as_deref());
        for tree in component.paths(crate::model::component::Phase::Files) {
            for path in &crate::parse::disk::shipped(&component.home.join(tree)) {
                claim(path);
            }
            for path in variant
                .iter()
                .flat_map(|variant| crate::parse::disk::shipped(&variant.join(tree)))
            {
                claim(&path);
            }
        }
        for key in &component.keys {
            claim(&key.public);
        }
    }
    shipped
}

fn pairs<'a>(
    image: &'a Image,
    shipped: &'a Index,
) -> impl Iterator<Item = (&'a String, usize, usize)> {
    let entries = &image.entries;
    shipped.iter().flat_map(move |(path, owners)| {
        owners
            .iter()
            .enumerate()
            .filter_map(move |(position, &later)| {
                let &earlier = owners[..position]
                    .iter()
                    .rev()
                    .find(|&&earlier| coinstalled(&entries[earlier], &entries[later]))?;
                Some((path, later, earlier))
            })
    })
}

pub fn check(image: &Image, shipped: &Index, issues: &mut Issues) {
    let entries = &image.entries;
    let mut used: Vec<BTreeSet<&str>> = vec![BTreeSet::new(); entries.len()];

    for (path, later, earlier) in pairs(image, shipped) {
        let Some(component) = &entries[later].component else {
            continue;
        };
        if let Some(decl) = component.overrides.iter().find(|d| &d.name == path) {
            used[later].insert(decl.name.as_str());
            continue;
        }
        issues.push(
            Issue::new(
                format!(
                    "`{}` overwrites `{path}`, which `{}` also ships",
                    entries[later].path, entries[earlier].path
                ),
                &component.src,
            )
            .help(format!(
                "overlays are copied in build order, so this one wins and the other file never reaches the image. \
                 Rename one of the two, or declare `overrides \"{path}\"` here if replacing it is the point"
            )),
        );
    }

    for (index, entry) in entries.iter().enumerate() {
        let Some(component) = &entry.component else {
            continue;
        };
        for decl in &component.overrides {
            if used[index].contains(decl.name.as_str()) {
                continue;
            }
            issues.push(
                Issue::new(
                    format!(
                        "`{}` overrides `{}`, which no earlier component ships",
                        entry.path, decl.name
                    ),
                    &component.src,
                )
                .at(decl.span, "nothing to replace")
                .help("an override is checked, so it cannot outlive the collision it was added for; drop it, or check the path against what the other component actually ships"),
            );
        }
    }
}

pub fn collisions(image: &Image, shipped: &Index, brought: &BTreeSet<String>) -> Vec<String> {
    let entries = &image.entries;
    let mut out: Vec<String> = Vec::new();
    for (path, later, earlier) in pairs(image, shipped) {
        let Some(component) = &entries[later].component else {
            continue;
        };
        if !brought.contains(&entries[later].path) && !brought.contains(&entries[earlier].path) {
            continue;
        }
        if component.overrides.iter().any(|decl| &decl.name == path) {
            continue;
        }
        out.push(format!(
            "`{}` overwrites `{path}`, which `{}` also ships — declare `overrides \"{path}\"` \
             in `{}` to take the replacement, or rename one of the two",
            entries[later].path, entries[earlier].path, entries[later].path
        ));
    }
    out
}

fn coinstalled(a: &Entry, b: &Entry) -> bool {
    a.path != b.path
}
