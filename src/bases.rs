use crate::model::component::BaseComponent;
use crate::model::remote::Collection;
use std::path::Path;

pub fn catalog(root: &Path, sources: &[Collection]) -> Vec<BaseComponent> {
    let mut bases: Vec<BaseComponent> = Vec::new();
    let components = crate::layout::components(root);
    let mut trees: Vec<(Option<String>, std::path::PathBuf)> = vec![(None, components)];
    for collection in sources.iter() {
        if let Some(dir) = crate::collection::cached(root, collection) {
            trees.push((
                Some(collection.name.clone()),
                crate::layout::library_components(&dir),
            ));
        }
    }
    for (owner, tree) in &trees {
        for dir in crate::layout::member_dirs(tree) {
            let Ok(name) = dir.strip_prefix(tree) else {
                continue;
            };
            let name = name.display().to_string();
            if bases.iter().any(|base| base.name == name) {
                continue;
            }
            if let Some(base) = crate::parse::component::offered_base(&dir, name, owner.clone()) {
                bases.push(base);
            }
        }
    }
    for base in &mut bases {
        for name in imported_provides(&trees, &base.imports) {
            if !base.provides.contains(&name) {
                base.provides.push(name);
            }
        }
    }
    bases
}

fn imported_provides(
    trees: &[(Option<String>, std::path::PathBuf)],
    imports: &[String],
) -> Vec<String> {
    let mut todo = imports.to_vec();
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    while let Some(path) = todo.pop() {
        if seen.contains(&path) {
            continue;
        }
        seen.push(path.clone());
        let Some(manifest) = trees
            .iter()
            .map(|(_, tree)| crate::layout::manifest_at(&tree.join(&path)))
            .find(|manifest| manifest.is_file())
        else {
            continue;
        };
        let summary = crate::parse::component::summary(&manifest, &path);
        out.extend(summary.provides);
        todo.extend(summary.imports);
    }
    out
}

fn undigested(image: &str) -> &str {
    image.split_once('@').map_or(image, |(before, _)| before)
}

pub fn find<'a>(bases: &'a [BaseComponent], image: &str) -> Option<&'a BaseComponent> {
    let image = undigested(image);
    bases
        .iter()
        .find(|base| undigested(&base.image) == image || base.name == image)
}
