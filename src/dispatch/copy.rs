use super::{collection_repo, open, Call, REPO_ERROR};
use crate::error::Error;
use std::process::ExitCode;

pub(super) fn copy_component(call: Call) -> Result<ExitCode, Error> {
    let Call {
        rest,
        prompt,
        here,
        flags,
        ..
    } = call;
    let (root, _) = collection_repo(here)?;
    let request = crate::copy_component::Request {
        paths: rest.iter().map(ToString::to_string).collect(),
        from: flags.from,
        build: flags.builds.last().cloned(),
    };
    let mut say = |text: &str| print!("{text}");
    let Some(copy) = crate::copy_component::Copy::collect(&request, &root, prompt, &mut say)?
    else {
        return Ok(ExitCode::SUCCESS);
    };
    let wrote = copy.apply(&root)?;
    crate::report::report(&root, &wrote);
    Ok(ExitCode::SUCCESS)
}

pub(super) fn add_plugin(call: Call) -> Result<ExitCode, Error> {
    let Call {
        rest,
        prompt,
        here,
        flags,
        ..
    } = call;
    let Some(root) = open(here)? else {
        return Ok(ExitCode::from(REPO_ERROR));
    };
    let request = crate::plugin::add::Request {
        name: rest.first().map(ToString::to_string),
        library: flags.library,
        agree: flags.agree,
    };
    let mut say = |text: &str| print!("{text}");
    let done = crate::plugin::add::add(request, &root, prompt, &mut say)?;
    pulled(&root, &done, prompt)
}

pub(super) fn copy_plugin(call: Call) -> Result<ExitCode, Error> {
    let Call {
        rest,
        prompt,
        here,
        flags,
        ..
    } = call;
    let Some(root) = open(here)? else {
        return Ok(ExitCode::from(REPO_ERROR));
    };
    let request = crate::plugin::add::CopyRequest {
        name: rest.first().map(ToString::to_string),
        from: flags.from,
    };
    let mut say = |text: &str| print!("{text}");
    let done = crate::plugin::add::copy(request, &root, prompt, &mut say)?;
    pulled(&root, &done, prompt)
}

fn pulled(
    root: &std::path::Path,
    done: &crate::plugin::add::Done,
    prompt: &common::prompt::Prompt,
) -> Result<ExitCode, Error> {
    crate::report::report(root, &done.wrote);
    crate::plugin::add::pull(&done.images, prompt)?;
    Ok(ExitCode::SUCCESS)
}
