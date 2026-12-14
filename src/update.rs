use crate::create::Change;
use crate::error::Error;
use crate::model::image::List;
use crate::resolve::library::Follow;
use common::prompt::Prompt;
use std::path::{Path, PathBuf};

pub fn remote_components(list: &List) -> Vec<String> {
    let mut out: Vec<String> = list
        .images
        .iter()
        .flat_map(|image| &image.entries)
        .filter(|entry| {
            entry
                .held
                .as_ref()
                .is_some_and(|held| held.remote.is_some())
        })
        .map(|entry| entry.path.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn movable_plugins(list: &List) -> Vec<String> {
    list.plugins
        .iter()
        .filter(|enabled| enabled.revision.is_some() || enabled.plugin.tagged())
        .map(|enabled| enabled.plugin.name.clone())
        .collect()
}

fn named(list: &List, follow: &Follow) -> Result<(), Error> {
    match follow {
        Follow::Nothing | Follow::Everything { .. } => Ok(()),
        Follow::Component(path) if remote_components(list).contains(path) => Ok(()),
        Follow::Component(path) => Err(Error::Operation(format!(
            "`{path}` has no commit to move because no build reads it from a remote library"
        ))),
        Follow::Plugin(name) if movable_plugins(list).contains(name) => Ok(()),
        Follow::Plugin(name) => Err(Error::Operation(format!(
            "`plugins` in buildc.kdl enables no remote plugin `{name}` and no local plugin `{name}` that names an image by its tag"
        ))),
    }
}

fn loaded(root: &Path, follow: &Follow) -> Result<crate::Loaded, Error> {
    let mut loaded = crate::load_following(root, follow.clone());
    if !loaded.issues.is_empty() {
        return Err(Error::Operation(format!(
            "{}buildc changed nothing because the repository has the problems above",
            loaded.issues.plain()
        )));
    }
    for enabled in &mut loaded.list.plugins {
        let notes = match follow.plugin(&enabled.plugin.name) {
            true => crate::plugin::resolve(&mut enabled.plugin),
            false => crate::plugin::resolve_unlocked(&mut enabled.plugin),
        };
        for note in notes {
            eprintln!("buildc: {note}");
        }
    }
    Ok(loaded)
}

fn followed<'a>(list: &'a List, follow: &Follow) -> Vec<&'a str> {
    list.plugins
        .iter()
        .map(|enabled| enabled.plugin.name.as_str())
        .filter(|name| follow.plugin(name))
        .collect()
}

pub fn update(
    root: &Path,
    follow: &Follow,
    agree: bool,
    prompt: &Prompt,
) -> Result<Vec<(PathBuf, Change)>, Error> {
    let (list, _, _) = crate::declarations(root);
    for note in crate::collection::refresh(root, &list.libraries) {
        eprintln!("buildc: {note}");
    }
    let mut loaded = loaded(root, follow)?;
    named(&loaded.list, follow)?;
    let hold_back = matches!(follow, Follow::Everything { .. }) && !agree && !prompt.asks();
    let held_back = crate::plugin::add::agree_moved(
        root,
        &loaded.list.plugins,
        &followed(&loaded.list, follow),
        agree,
        hold_back,
        prompt,
    )?;
    let follow = match held_back.is_empty() {
        true => follow.clone(),
        false => {
            let follow = Follow::Everything { held_back };
            // The first load read each held-back plugin at the new commit of its library.
            loaded = self::loaded(root, &follow)?;
            follow
        }
    };
    let followed = followed(&loaded.list, &follow);
    for line in crate::provenance::repo_lock::unhashable(&loaded.list) {
        eprintln!("buildc: {line}");
    }
    let changed = crate::provenance::repo_lock::record(root, &loaded.list, &followed)
        .map_err(Error::Operation)?;
    Ok(changed
        .map(|change| (PathBuf::from(crate::provenance::repo_lock::FILE), change))
        .into_iter()
        .collect())
}
