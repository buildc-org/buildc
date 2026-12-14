use crate::diag::Issues;
use crate::error::Error;
use crate::layout;
use crate::model::image::List;
use crate::parse::declaration::Picked;
use crate::pipeline::Wanted;
use crate::resolve::library::shown;
use common::prompt::Prompt;
use common::ui::tree::Change;
use common::ui::{Answer, Choice};
use std::path::{Path, PathBuf};

pub const BY_HAND: &str =
    "buildc cannot ask here; edit the `pipelines` block in buildc.kdl and run `buildc generate`";

const QUESTION: &str = "Which pipelines and fragments run?";

pub struct Pipelines {
    picked: Vec<Picked>,
}

struct Offered {
    library: Option<String>,
    path: String,
    description: String,
}

impl Pipelines {
    pub fn collect(root: &Path, list: &List, prompt: &Prompt) -> Result<Option<Self>, Error> {
        if !prompt.asks() {
            return Err(Error::Invocation(BY_HAND.to_string()));
        }
        let enabled: Vec<&str> = list
            .plugins
            .iter()
            .flat_map(crate::plugin::Enabled::provides)
            .collect();
        let offered: Vec<Offered> = list
            .resolver
            .pipelines()
            .into_iter()
            // A folder named for a trigger or `builds` cannot be chosen because `pipelines` reads a node of that name as a setting.
            .filter(|(_, path)| !path.split('/').any(crate::parse::pipeline::is_setting))
            .filter_map(|(library, path)| {
                let dir = list.resolver.pipeline(&path, library.as_deref()).ok()?.1;
                let mut ignored = Issues::default();
                let read = crate::parse::pipeline::load(
                    &dir.join(layout::PIPELINE_FILE),
                    list.schema_version,
                    &list.repo_src,
                    &mut ignored,
                )?;
                let runs = read
                    .requires
                    .iter()
                    .filter(|(name, _)| name.starts_with("plugin:"))
                    .all(|(name, _)| enabled.contains(&name.as_str()));
                runs.then_some(Offered {
                    library,
                    path,
                    description: read.description,
                })
            })
            .collect();
        if offered.is_empty() {
            return Err(Error::Operation(format!(
                "no declared library holds a pipeline that {} can run; a pipeline is a directory under a library's pipelines folder that holds `{}`",
                root.display(),
                layout::PIPELINE_FILE
            )));
        }
        let mut held_paths = Vec::new();
        named(&list.wanted_pipelines, "", &mut held_paths);
        let options: Vec<Choice> = offered
            .iter()
            .map(|offer| {
                let about = match offer.description.is_empty() {
                    true => format!("from {}", shown(offer.library.as_deref())),
                    false => format!(
                        "{}, from {}",
                        offer.description,
                        shown(offer.library.as_deref())
                    ),
                };
                Choice::new(&offer.path, &about)
            })
            .collect();
        let held: Vec<usize> = offered
            .iter()
            .enumerate()
            .filter(|(_, offer)| held_paths.contains(&offer.path))
            .map(|(at, _)| at)
            .collect();
        let Answer::Chosen(chosen) = prompt.choose_many(QUESTION, &options, &held)? else {
            return Ok(None);
        };
        let mut picked: Vec<Picked> = Vec::new();
        for at in chosen {
            let offer = &offered[at];
            let written = offer.library.as_deref().or(list.root_library.as_deref());
            place(&mut picked, &offer.path, written, &offered, list);
        }
        Ok(Some(Self { picked }))
    }

    pub fn apply(&self, root: &Path) -> Result<Vec<(PathBuf, Change)>, String> {
        let file = root.join(layout::REPO_FILE);
        let text =
            std::fs::read_to_string(&file).map_err(|err| format!("{}: {err}", file.display()))?;
        let out = crate::parse::declaration::pipelines(&text, &self.picked)
            .map_err(|err| format!("{} {err}", file.display()))?;
        std::fs::write(&file, out).map_err(|err| format!("{}: {err}", file.display()))?;
        Ok(vec![(
            PathBuf::from(layout::REPO_FILE),
            Change::Updated("the pipelines it runs".to_string()),
        )])
    }
}

fn named(wanted: &[Wanted], parent: &str, out: &mut Vec<String>) {
    for want in wanted.iter().filter(|want| !want.path.starts_with("./")) {
        let path = crate::parse::tree::join(parent, &want.path);
        named(&want.fragments, &path, out);
        out.push(path);
    }
}

fn place(
    into: &mut Vec<Picked>,
    path: &str,
    library: Option<&str>,
    offered: &[Offered],
    list: &List,
) {
    let mut level = into;
    let mut at = String::new();
    let segments: Vec<&str> = path.split('/').collect();
    for (depth, segment) in segments.iter().enumerate() {
        at = crate::parse::tree::join(&at, segment);
        let last = depth + 1 == segments.len();
        let position = match level.iter().position(|held| held.name == *segment) {
            Some(position) => position,
            None => {
                let written = match last {
                    true => library.map(str::to_string),
                    false => offered
                        .iter()
                        .find(|offer| offer.path == at)
                        .and_then(|offer| offer.library.as_deref().or(list.root_library.as_deref()))
                        .map(str::to_string),
                };
                level.push(Picked {
                    name: (*segment).to_string(),
                    library: written,
                    fragments: Vec::new(),
                });
                level.len() - 1
            }
        };
        level = &mut level[position].fragments;
    }
}

#[cfg(test)]
mod tests {
    use super::Pipelines;
    use common::prompt::Prompt;

    const CHECK: &str = "schema-version 1\nstep \"check\" {\n    run \"check\"\n}\n";
    const SBOM: &str = "schema-version 1\nrequires \"plugin:sbom\"\nstep \"sbom\" {\n    run \"sbom\" \"{build}\"\n}\n";

    fn chosen(name: &str, pipelines: &str, answer: &str) -> Result<String, String> {
        let root = crate::pipeline::tests::repo(
            name,
            pipelines,
            &[
                ("pipelines/image-build/pipeline.kdl", CHECK),
                ("pipelines/image-build/gate/pipeline.kdl", CHECK),
                ("pipelines/image-build/sbom/pipeline.kdl", SBOM),
                ("nightly.pipeline.kdl", CHECK),
            ],
        );
        let list = crate::load(&root).list;
        let prompt = Prompt::scripted(vec![answer.to_string()]);
        let set = Pipelines::collect(&root, &list, &prompt)
            .map_err(|err| err.to_string())?
            .expect("the scripted answer chooses");
        set.apply(&root)?;
        let text = std::fs::read_to_string(root.join("buildc.kdl")).expect("buildc.kdl");
        let _ = std::fs::remove_dir_all(&root);
        Ok(text)
    }

    #[test]
    fn a_chosen_fragment_brings_its_pipeline_and_a_kept_pipeline_keeps_its_triggers() {
        let text = chosen(
            "set-keep",
            "    image-build {\n        trigger {\n            push\n        }\n        builds \"one\"\n    }\n    \"./nightly.pipeline\"",
            "image-build/gate",
        )
        .expect("the choice is written");
        assert!(
            text.contains("    image-build {\n        trigger {\n            push\n        }\n        builds \"one\"\n        gate\n    }\n    \"./nightly.pipeline\"\n"),
            "{text}"
        );
    }

    #[test]
    fn an_unchosen_fragment_leaves_the_block() {
        let text = chosen(
            "set-drop",
            "    image-build {\n        gate\n    }",
            "image-build",
        )
        .expect("the choice is written");
        assert!(text.contains("pipelines {\n    image-build\n}"), "{text}");
    }

    #[test]
    fn a_fragment_whose_plugin_is_not_enabled_is_not_offered() {
        let refused = chosen("set-plugin", "    image-build", "image-build/sbom")
            .expect_err("the fragment is not offered");
        assert!(
            refused.contains("`image-build/sbom` is not one of them"),
            "{refused}"
        );
    }

    #[test]
    fn an_empty_answer_keeps_the_pipelines_that_the_block_names() {
        let text = chosen(
            "set-held",
            "    image-build {\n        gate\n    }\n    \"./nightly.pipeline\"",
            "",
        )
        .unwrap();
        assert!(
            text.ends_with("pipelines {\n    image-build {\n        gate\n    }\n    \"./nightly.pipeline\"\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn a_chosen_fragment_nests_under_its_own_pipeline() {
        let text = chosen(
            "set-place",
            "    \"./nightly.pipeline\"\n    image-build",
            "image-build image-build/gate",
        )
        .unwrap();
        assert!(
            text.ends_with("pipelines {\n    \"./nightly.pipeline\"\n    image-build {\n        gate\n    }\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn nothing_picked_writes_no_block_and_no_terminal_refuses() {
        let text = "schema-version 1\nname \"Root\"\n";
        assert_eq!(
            crate::parse::declaration::pipelines(text, &[]).unwrap(),
            text
        );
        let root = crate::pipeline::tests::repo("set-silent", "    image-build", &[]);
        let refused = crate::dispatch::dispatch(
            crate::command::Verb::SetPipelines,
            "pipelines",
            &[],
            crate::dispatch::Flags::default(),
            &Prompt::silent(),
            &crate::command::Context::Repo(root.clone()),
        );
        std::fs::remove_dir_all(&root).unwrap();
        assert!(refused.is_err());
    }
}
