use super::{one_name, open, Call, REPO_ERROR};
use crate::copy;
use crate::error::Error;
use crate::resolve::library::Follow;
use common::prompt::Prompt;
use common::ui::Choice;
use std::path::Path;
use std::process::ExitCode;

const FORMS: &str = "`--all`, `component <path>`, `plugin <name>` or `buildc`";

pub(super) fn update(call: Call) -> Result<ExitCode, Error> {
    let Call {
        name,
        rest,
        prompt,
        here,
        flags,
    } = call;
    if let [word, ..] = rest {
        return Err(Error::Invocation(format!("`{name}` does not take {word}")));
    }
    if !flags.all && !prompt.asks() {
        return Err(Error::Invocation(format!("`{name}` takes {FORMS}")));
    }
    let Some(root) = open(here)? else {
        return Ok(ExitCode::from(REPO_ERROR));
    };
    let follow = match flags.all {
        true => Follow::Everything {
            held_back: Vec::new(),
        },
        false => {
            let options = [
                Choice::new(copy::UPDATE_EVERYTHING, ""),
                Choice::new(copy::UPDATE_COMPONENT, ""),
                Choice::new(copy::UPDATE_PLUGIN, ""),
                Choice::new(copy::UPDATE_BUILDC, ""),
            ];
            match prompt.choose(copy::WHAT_TO_UPDATE, &options)? {
                Some(0) => Follow::Everything {
                    held_back: Vec::new(),
                },
                Some(1) => Follow::Component(picked_component(&root, None, prompt)?),
                Some(2) => Follow::Plugin(picked_plugin(&root, None, prompt)?),
                Some(_) => {
                    crate::upgrade::run()?;
                    return Ok(ExitCode::SUCCESS);
                }
                None => return Ok(ExitCode::SUCCESS),
            }
        }
    };
    moved(&root, &follow, flags.agree, prompt)
}

pub(super) fn component(call: Call) -> Result<ExitCode, Error> {
    let Call {
        name,
        rest,
        prompt,
        here,
        ..
    } = call;
    let path = one_name(rest, name)?;
    let Some(root) = open(here)? else {
        return Ok(ExitCode::from(REPO_ERROR));
    };
    let path = picked_component(&root, path, prompt)?;
    moved(&root, &Follow::Component(path), false, prompt)
}

pub(super) fn plugin(call: Call) -> Result<ExitCode, Error> {
    let Call {
        name,
        rest,
        prompt,
        here,
        flags,
    } = call;
    let plugin = one_name(rest, name)?;
    let Some(root) = open(here)? else {
        return Ok(ExitCode::from(REPO_ERROR));
    };
    let plugin = picked_plugin(&root, plugin, prompt)?;
    moved(&root, &Follow::Plugin(plugin), flags.agree, prompt)
}

pub(super) fn buildc(call: Call) -> Result<ExitCode, Error> {
    let Call { name, rest, .. } = call;
    if let [word, ..] = rest {
        return Err(Error::Invocation(format!("`{name}` does not take {word}")));
    }
    crate::upgrade::run()?;
    Ok(ExitCode::SUCCESS)
}

fn moved(root: &Path, follow: &Follow, agree: bool, prompt: &Prompt) -> Result<ExitCode, Error> {
    let wrote = crate::update::update(root, follow, agree, prompt)?;
    match wrote.is_empty() {
        true => eprintln!("buildc: buildc.lock.kdl is unchanged"),
        false => {
            crate::report::report(root, &wrote);
            eprintln!("buildc: `buildc generate` writes the build files from the new lock");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn picked_component(root: &Path, path: Option<String>, prompt: &Prompt) -> Result<String, Error> {
    if let Some(path) = path {
        return Ok(path);
    }
    let loaded = crate::load(root);
    if !loaded.issues.is_empty() {
        return Err(Error::Operation(loaded.issues.plain()));
    }
    let known = crate::update::remote_components(&loaded.list);
    picked(&known, copy::WHICH_COMPONENT_TO_UPDATE, prompt)?.ok_or_else(|| {
        Error::Invocation("no component named; `buildc update component <path>` names one".into())
    })
}

fn picked_plugin(root: &Path, name: Option<String>, prompt: &Prompt) -> Result<String, Error> {
    if let Some(name) = name {
        return Ok(name);
    }
    let list = crate::model::image::List::editable(root)
        .map_err(|issues| Error::Operation(issues.plain()))?;
    let known = crate::update::movable_plugins(&list);
    picked(&known, copy::WHICH_PLUGIN_TO_UPDATE, prompt)?.ok_or_else(|| {
        Error::Invocation("no plugin named; `buildc update plugin <name>` names one".into())
    })
}

fn picked(known: &[String], question: &str, prompt: &Prompt) -> Result<Option<String>, Error> {
    let options: Vec<Choice> = known.iter().map(|item| Choice::new(item, "")).collect();
    let at = prompt.choose(question, &options)?;
    Ok(at.and_then(|at| known.get(at).cloned()))
}
