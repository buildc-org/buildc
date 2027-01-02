use crate::error::Error;
use crate::model::image::List;
use crate::model::options::{env_value, is_null, Opt, OptType, Value};
use crate::plugin::container::{call, fill, mounted, private_dir, Handoff, Launch};
use crate::plugin::{Command, Enabled, Files, Param, Plugin};
use buildc_plugin::message::{Map, Value as Json};
use common::prompt::Prompt;
use common::ui::Choice;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod form;
mod target;

const TARGET_IMAGE_VALUE: &str = "target-image";
const PUBLISHED_IMAGE_VALUE: &str = "published-image";

pub struct Found<'a> {
    pub enabled: &'a Enabled,
    pub path: Vec<&'a Command>,
    pub rest: &'a [String],
}

pub fn find<'a>(plugins: &'a [Enabled], words: &'a [String]) -> Option<Found<'a>> {
    let first = words.first()?;
    let (enabled, top) = plugins.iter().find_map(|enabled| {
        let top = enabled
            .plugin
            .commands
            .iter()
            .find(|command| command.name == *first)?;
        Some((enabled, top))
    })?;
    let mut path = vec![top];
    let mut at = top;
    let mut rest = &words[1..];
    while let Some(sub) = rest
        .first()
        .and_then(|word| at.commands.iter().find(|command| command.name == *word))
    {
        path.push(sub);
        at = sub;
        rest = &rest[1..];
    }
    Some(Found {
        enabled,
        path,
        rest,
    })
}

fn words(path: &[&Command]) -> String {
    path.iter()
        .map(|command| command.name.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn shape(command: &Command) -> String {
    command
        .params
        .iter()
        .map(|param| match (param.flag, param.ty) {
            (false, _) => format!(" [{}]", param.name),
            (true, OptType::Secret) => String::new(),
            (true, OptType::Bool) => format!(" [--{}]", param.name),
            (true, _) => format!(" [--{} <{}>]", param.name, param.name),
        })
        .collect()
}

pub fn listed(plugins: &[Enabled]) -> Vec<(String, String)> {
    fn leaves<'a>(path: Vec<&'a Command>, out: &mut Vec<Vec<&'a Command>>) {
        let Some(at) = path.last() else {
            return;
        };
        if at.commands.is_empty() {
            out.push(path);
            return;
        }
        for sub in &at.commands {
            let mut deeper = path.clone();
            deeper.push(sub);
            leaves(deeper, out);
        }
    }
    let mut rows = Vec::new();
    for enabled in plugins {
        for top in &enabled.plugin.commands {
            let mut found = Vec::new();
            leaves(vec![top], &mut found);
            for path in found {
                let leaf = path[path.len() - 1];
                rows.push((
                    format!("{}{}", words(&path), shape(leaf)),
                    leaf.description.clone(),
                ));
            }
        }
    }
    rows
}

pub(super) fn variable_of(found: &Found, name: &str) -> String {
    found
        .path
        .iter()
        .flat_map(|command| &command.env_names)
        .chain(&found.enabled.plugin.env_names)
        .find(|(option, _)| option == name)
        .map_or_else(
            || crate::model::options::env_name(name),
            |(_, env)| env.clone(),
        )
}

fn usage(found: &Found, backends: &[(String, Vec<String>)]) -> String {
    let leaf = found.path[found.path.len() - 1];
    let mut out = format!("usage: buildc {}{}\n", words(&found.path), shape(leaf));
    if !leaf.description.is_empty() {
        out.push_str(&format!("\n{}\n", leaf.description));
    }
    if !leaf.commands.is_empty() {
        out.push_str("\ncommands:\n");
        for sub in &leaf.commands {
            out.push_str(&format!(
                "  {}{}  {}\n",
                sub.name,
                shape(sub),
                sub.description
            ));
        }
    }
    let mut params: Vec<&crate::plugin::Param> = leaf.params.iter().collect();
    in_group_order(&mut params, |param| param);
    let names: Vec<String> = params
        .iter()
        .map(|param| match (param.flag, param.ty) {
            (true, OptType::Secret) => variable_of(found, &param.name),
            (true, OptType::Bool) => format!("--{}, --no-{}", param.name, param.name),
            (true, _) => format!("--{}", param.name),
            (false, _) => param.name.clone(),
        })
        .collect();
    let width = names.iter().map(String::len).max().unwrap_or(0);
    if !names.is_empty() {
        out.push('\n');
    }
    let mut heading = None;
    for (name, param) in names.iter().zip(&params) {
        if param.group.is_some() && param.group != heading {
            heading.clone_from(&param.group);
            out.push_str(&format!(
                "\n{}:\n",
                param.group.as_deref().unwrap_or_default()
            ));
        }
        out.push_str(&format!("  {name:width$}  {}\n", param.description));
    }
    for (option, found) in backends.iter().filter(|(option, _)| {
        leaf.selections
            .iter()
            .any(|selection| selection.option == *option)
    }) {
        out.push_str(&format!(
            "\nbackends that serve `{option}`: {}\n",
            found.join(", ")
        ));
    }
    out.push_str(&format!(
        "\nplugin `{}` provides this command.\n",
        found.enabled.plugin.name
    ));
    out
}

fn uses_values(plugin: &Plugin) -> Result<Vec<(String, String)>, Error> {
    let Some(run) = &plugin.run else {
        return Ok(Vec::new());
    };
    run.uses
        .iter()
        .map(|used| {
            let pinned = used.locked(&plugin.name).map_err(Error::Invocation)?;
            Ok((
                format!("{}{}", crate::parse::plugin::USES_PREFIX, used.name()),
                pinned,
            ))
        })
        .collect()
}

fn from_install<'a>(found: &Found<'a>) -> Vec<&'a Opt> {
    found
        .path
        .iter()
        .flat_map(|command| {
            command
                .options
                .iter()
                .filter(|option| command.from_install.contains(&option.name))
        })
        .collect()
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => number.to_string(),
        Value::Null => String::new(),
    }
}

fn parsed(found: &Found, called: &str) -> Result<Vec<(String, String)>, Error> {
    let leaf = found.path[found.path.len() - 1];
    let mut places = leaf.params.iter().filter(|param| !param.flag);
    let mut given: Vec<(String, String)> = Vec::new();
    let mut words = found.rest.iter();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else {
            let param = places.next().ok_or_else(|| {
                Error::Invocation(match leaf.commands.is_empty() {
                    true => format!("`{called}` takes no argument `{word}`"),
                    false => format!("`{called}` has no command `{word}`"),
                })
            })?;
            given.push((param.name.clone(), word.clone()));
            continue;
        };
        let (name, inline) = flag
            .split_once('=')
            .map_or((flag, None), |(name, value)| (name, Some(value)));
        let mut negated = false;
        let param = leaf
            .params
            .iter()
            // A secret never comes from a flag because the process list of the host shows the arguments of buildc.
            .find(|param| param.flag && param.ty != OptType::Secret && param.name == name)
            .or_else(|| {
                name.strip_prefix("no-").and_then(|rest| {
                    leaf.params
                        .iter()
                        .find(|param| param.flag && param.ty == OptType::Bool && param.name == rest)
                        .inspect(|_| negated = true)
                })
            })
            .ok_or_else(|| Error::Invocation(format!("`{called}` does not take `--{name}`")))?;
        if negated && inline.is_some() {
            return Err(Error::Invocation(format!(
                "`--no-{}` takes no value",
                param.name
            )));
        }
        let value = match (inline, param.ty, negated) {
            (Some(value), _, _) => value.to_string(),
            (None, OptType::Bool, true) => "false".to_string(),
            (None, OptType::Bool, false) => "true".to_string(),
            (None, OptType::String | OptType::List | OptType::Secret | OptType::Password, _) => {
                words
                    .next()
                    .cloned()
                    .ok_or_else(|| Error::Invocation(format!("`--{name}` needs a value")))?
            }
        };
        given.push((param.name.clone(), value));
    }
    Ok(given)
}

fn accepted(param: &Param, list: &List) -> Vec<String> {
    match param.from_builds {
        true => list.targets().iter().map(ToString::to_string).collect(),
        false => param.choices.clone(),
    }
}

fn answered(param: &Param, list: &List, called: &str, prompt: &Prompt) -> Result<String, Error> {
    let default = match (param.ty, param.default.is_empty()) {
        (OptType::Bool, true) => Some("false".to_string()),
        (_, true) => None,
        (_, false) => Some(
            param
                .default
                .iter()
                .map(shown)
                .collect::<Vec<_>>()
                .join(" "),
        ),
    };
    let options = accepted(param, list);
    let question = match param.description.is_empty() {
        true => param.name.clone(),
        false => param.description.clone(),
    };
    if default.is_none() && prompt.asks() {
        if prompt.draws() && !options.is_empty() {
            let rows: Vec<Choice> = options
                .iter()
                .map(|option| Choice::new(option, ""))
                .collect();
            return match common::ui::select(&question, &rows)? {
                Some(at) => Ok(options[at].clone()),
                None => Err(Error::Cancelled),
            };
        }
        let flag = format!("--{}", param.name);
        return Ok(prompt.text(None, &question, &flag, default.as_deref())?);
    }
    default.ok_or_else(|| {
        Error::Invocation(match param.flag {
            true => format!(
                "`{called}` needs `--{} <value>` because buildc cannot ask for it here",
                param.name
            ),
            false => format!(
                "`{called}` needs `{}` after it because buildc cannot ask for it here",
                param.name
            ),
        })
    })
}

fn chosen(
    root: &Path,
    source: &Files,
    options: &[(String, String)],
    value: Option<&str>,
    called: &str,
    prompt: &Prompt,
) -> Result<PathBuf, Error> {
    if let Some(value) = value {
        for path in [PathBuf::from(value), root.join(value)] {
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    let within = folder_of(source, options)?;
    let folder = match value {
        Some(value) => Path::new(&within).join(value),
        None => PathBuf::from(&within),
    };
    let (mut found, shown): (Vec<PathBuf>, Vec<String>) = listing(root, &folder, &source.patterns)?
        .into_iter()
        .unzip();
    match found.len() {
        0 => Err(Error::Invocation(format!(
            "`{called}` finds no file under `{}` that matches any of {}",
            folder.display(),
            crate::said(
                &source
                    .patterns
                    .iter()
                    .map(|pattern| format!("`{pattern}`"))
                    .collect::<Vec<_>>()
            )
        ))),
        1 => Ok(found.remove(0)),
        _ if prompt.draws() => {
            let rows: Vec<Choice> = shown.iter().map(|path| Choice::new(path, "")).collect();
            match common::ui::select(called, &rows)? {
                Some(at) => Ok(found.remove(at)),
                None => Err(Error::Cancelled),
            }
        }
        _ => Err(Error::Invocation(format!(
            "`{called}` finds several files under `{}` and needs one named: {}",
            folder.display(),
            crate::said(
                &shown
                    .iter()
                    .map(|path| format!("`{path}`"))
                    .collect::<Vec<_>>()
            )
        ))),
    }
}

pub(super) fn in_group_order<T>(items: &mut [T], param: impl Fn(&T) -> &crate::plugin::Param) {
    let mut groups: Vec<String> = Vec::new();
    for group in items.iter().filter_map(|item| param(item).group.clone()) {
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    // The stable sort keeps the manifest order inside each group.
    items.sort_by_key(|item| {
        let param = param(item);
        match (param.flag, &param.group) {
            (false, _) => 0,
            (true, None) => 1,
            (true, Some(group)) => 2 + groups.iter().position(|held| held == group).unwrap_or(0),
        }
    });
}

pub(super) fn folder_of(source: &Files, options: &[(String, String)]) -> Result<String, Error> {
    let within = fill(std::slice::from_ref(&source.within), options)
        .map_err(Error::Operation)?
        .remove(0);
    match crate::parse::plugin::inside(&within) {
        true => Ok(within),
        false => Err(Error::Invocation(format!(
            "`{within}` is not a folder inside the repository"
        ))),
    }
}

pub(super) fn listing(
    root: &Path,
    folder: &Path,
    patterns: &[String],
) -> Result<Vec<(PathBuf, String)>, Error> {
    let mut found = Vec::new();
    matching(&root.join(folder), patterns, &mut found).map_err(Error::Operation)?;
    found.sort();
    Ok(found
        .into_iter()
        .map(|path| {
            let shown = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .display()
                .to_string();
            (path, shown)
        })
        .collect())
}

fn matching(dir: &Path, patterns: &[String], found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("{}: {err}", dir.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|err| format!("{}: {err}", dir.display()))?;
        let kind = entry
            .file_type()
            .map_err(|err| format!("{}: {err}", entry.path().display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            matching(&entry.path(), patterns, found)?;
        } else if kind.is_file() && patterns.iter().any(|pattern| matches(pattern, &name)) {
            found.push(entry.path());
        }
    }
    Ok(())
}

fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, rest)) => {
            let Some(name) = name.strip_prefix(head) else {
                return false;
            };
            (0..=name.len())
                .filter(|at| name.is_char_boundary(*at))
                .any(|at| matches(rest, &name[at..]))
        }
    }
}

fn checked(param: &Param, value: &str, list: &List) -> Result<(), Error> {
    if param.reference && target::is_reference(value) {
        return Ok(());
    }
    let options = accepted(param, list);
    let fits = match param.ty {
        OptType::Bool => matches!(value, "true" | "false"),
        OptType::List => value
            .split(' ')
            .all(|one| options.is_empty() || options.iter().any(|option| option == one)),
        OptType::String | OptType::Secret | OptType::Password => {
            options.is_empty() || options.iter().any(|option| option == value)
        }
    };
    match fits {
        true => Ok(()),
        false if param.ty == OptType::Bool => Err(Error::Invocation(format!(
            "`{}` takes `true` or `false`, not `{value}`",
            param.name
        ))),
        false => Err(Error::Invocation(format!(
            "`{}` takes {}, not `{value}`",
            param.name,
            crate::said(
                &options
                    .iter()
                    .map(|option| format!("`{option}`"))
                    .collect::<Vec<_>>()
            )
        ))),
    }
}

struct Runner<'a> {
    plugin: &'a Plugin,
    values: Vec<(String, String)>,
    env: Vec<(String, String)>,
    input_env: Vec<(String, String)>,
}

fn runner<'a>(
    enabled: &'a Enabled,
    command: &Command,
    values: &[(String, String)],
    options: &[(String, String)],
    called: &str,
    target: Option<&(String, Vec<String>)>,
) -> Result<Runner<'a>, Error> {
    let parent = &enabled.plugin;
    let mut env = enabled.env.clone();
    for option in &parent.options {
        let variable = crate::plugin::variable(parent, None, &option.name);
        env.retain(|(name, _)| *name != variable);
        if let Some((_, value)) = options.iter().find(|(name, _)| *name == option.name) {
            env.push((variable, value.clone()));
        }
    }
    let serves_target = |held: &Plugin| {
        target.is_none_or(|(_, present)| crate::resolve::targets(&held.targets, present))
    };
    if let (false, Some((name, _))) = (serves_target(parent), target) {
        return Err(Error::Invocation(format!(
            "plugin `{}` {}",
            parent.name,
            parent.serves_only(name)
        )));
    }
    if command.selections.is_empty() {
        return Ok(Runner {
            plugin: parent,
            values: values.to_vec(),
            env,
            input_env: Vec::new(),
        });
    }
    let mut passed_over = None;
    let (selection, chosen) = command
        .selections
        .iter()
        .filter(|selection| selection.serves(values))
        .filter_map(|selection| {
            options
                .iter()
                .find(|(name, _)| *name == selection.option)
                .map(|(_, value)| (selection, value.clone()))
        })
        .find(|(selection, chosen)| {
            let held = parent.children.iter().find(|child| child.name == *chosen);
            // A chosen name that no child carries passes here.
            // The backend lookup below then refuses it and lists the backends that serve the call.
            let fit = held.is_none_or(&serves_target);
            if !fit && passed_over.is_none() {
                passed_over = held.map(|held| (*selection, held));
            }
            fit
        })
        .ok_or_else(|| unserved(parent, command, values, called, target, passed_over))?;
    let serving: Vec<String> = parent
        .children
        .iter()
        .filter(|held| crate::plugin::fits(selection, held).is_ok())
        .map(|held| format!("`{}`", held.name))
        .collect();
    let listed = match serving.is_empty() {
        true => format!(
            "plugin `{}` has no backend here that serves `{called}`",
            parent.name
        ),
        false => format!(
            "the backends that serve `{called}` here are {}",
            crate::said(&serving)
        ),
    };
    let child_plugin = parent
        .children
        .iter()
        .find(|child| child.name == chosen)
        .ok_or_else(|| {
            Error::Invocation(format!(
                "plugin `{}` has no backend `{chosen}`; {listed}",
                parent.name
            ))
        })?;
    let unfit = crate::plugin::fits(selection, child_plugin)
        .err()
        .or_else(|| {
            crate::plugin::unpassed(selection, child_plugin)
                .map(|name| (name.to_string(), String::new()))
        });
    if let Some((name, passed)) = unfit {
        return Err(Error::Invocation(format!(
            "{}; {listed}",
            crate::plugin::refused(&parent.name, &chosen, &name, &passed)
        )));
    }
    let mut passed: Vec<(String, String)> = values
        .iter()
        .filter(|(name, _)| crate::parse::plugin::PROVIDED.contains(&name.as_str()))
        .cloned()
        .collect();
    let unset = |name: &str| {
        parent
            .options
            .iter()
            .chain(&command.options)
            .any(|option| option.name == name)
            && !options.iter().any(|(held, _)| held == name)
    };
    let mut keep = |name: &str, value: String| {
        passed.retain(|(held, _)| held != name);
        passed.push((name.to_string(), value));
    };
    let mut input_env = Vec::new();
    for held in child_plugin.inputs() {
        let set = selection
            .settings
            .iter()
            .find(|set| set.name == held.name)
            .filter(|set| !reads_any(&set.values, &unset));
        let value = match set {
            Some(set) => {
                let raw: Vec<String> = set.values.iter().map(shown).collect();
                fill(&raw, values).map_err(Error::Operation)?.join(" ")
            }
            None => match child_plugin.default_of(held) {
                Some(default) if is_null(default) => continue,
                Some(default) => env_value(held.ty, default),
                None if held.flag => continue,
                None => {
                    return Err(Error::Invocation(format!(
                        "backend `{chosen}` of plugin `{}` needs `{}` and this call gives no value for it",
                        parent.name, held.name
                    )))
                }
            },
        };
        accepts(parent, selection, &chosen, held, &value)?;
        if held.flag {
            let named = child_plugin
                .entry
                .iter()
                .flat_map(|entry| &entry.env_names)
                .find(|(option, _)| *option == held.name);
            let variable = match named {
                Some((_, variable)) => variable.clone(),
                None => crate::model::options::env_name(&held.name),
            };
            input_env.push((variable, value.clone()));
        }
        keep(&held.name, value);
    }
    for option in &child_plugin.options {
        let set = enabled
            .child_options
            .iter()
            .find(|(named, held, _)| *named == child_plugin.name && *held == option.name)
            .map(|(_, _, value)| value.clone());
        let value = match set {
            Some(value) => value,
            None if is_null(&option.default) => continue,
            None => env_value(option.ty, &option.default),
        };
        let variable =
            crate::plugin::variable(child_plugin, Some(&child_plugin.name), &option.name);
        env.retain(|(name, _)| *name != variable);
        env.push((variable, value.clone()));
        keep(&option.name, value);
    }
    Ok(Runner {
        plugin: child_plugin,
        values: passed,
        env,
        input_env,
    })
}

fn unserved(
    parent: &Plugin,
    command: &Command,
    values: &[(String, String)],
    called: &str,
    target: Option<&(String, Vec<String>)>,
    passed_over: Option<(&crate::plugin::Selection, &Plugin)>,
) -> Error {
    if let (Some((selection, held)), Some((name, present))) = (passed_over, target) {
        let serving: Vec<String> = parent
            .children
            .iter()
            .filter(|other| {
                crate::resolve::targets(&other.targets, present)
                    && crate::plugin::fits_call(selection, other, values).is_ok()
            })
            .map(|other| format!("`{}`", other.name))
            .collect();
        let named = match serving.is_empty() {
            true => format!("no backend here serves `{name}` for `{called}`"),
            false => format!(
                "the backends that serve `{name}` for `{called}` here are {}",
                crate::said(&serving)
            ),
        };
        return Error::Invocation(format!(
            "backend `{}` of plugin `{}` {}; {named}. Option `{}` of plugin `{}` names `{}`",
            held.name,
            parent.name,
            held.serves_only(name),
            selection.option,
            parent.name,
            held.name,
        ));
    }
    if let Some(unset) = command
        .selections
        .iter()
        .find(|selection| selection.serves(values))
    {
        return Error::Invocation(format!(
            "`{called}` needs a backend; option `{}` of plugin `{}` names one",
            unset.option, parent.name
        ));
    }
    let given: Vec<String> = values
        .iter()
        .map(|(name, value)| format!("`{name}` `{value}`"))
        .collect();
    Error::Invocation(format!(
        "plugin `{}` has no backend for `{called}` with {}",
        parent.name,
        crate::said(&given)
    ))
}

fn accepts(
    parent: &Plugin,
    selection: &crate::plugin::Selection,
    chosen: &str,
    held: &crate::plugin::Param,
    value: &String,
) -> Result<(), Error> {
    if held.choices.is_empty() || held.choices.contains(value) {
        return Ok(());
    }
    let accepting: Vec<String> = parent
        .children
        .iter()
        .filter(|other| crate::plugin::fits(selection, other).is_ok())
        .filter(|other| {
            other
                .input(&held.name)
                .is_some_and(|input| input.choices.is_empty() || input.choices.contains(value))
        })
        .map(|other| format!("`{}`", other.name))
        .collect();
    let named = match accepting.is_empty() {
        true => format!("no backend here accepts `{value}`"),
        false => format!(
            "the backends that accept it here are {}",
            crate::said(&accepting)
        ),
    };
    Err(Error::Invocation(format!(
        "backend `{chosen}` of plugin `{}` does not accept `{}` `{value}`; {named}",
        parent.name, held.name
    )))
}

pub fn run(root: &Path, list: &List, found: &Found, prompt: &Prompt) -> Result<ExitCode, Error> {
    if found
        .rest
        .iter()
        .any(|word| word == "--help" || word == "-h")
    {
        let backends = crate::plugin::backends_by_option(
            &found.enabled.plugin,
            &found.enabled.foreign_backends,
            found.enabled.library.as_deref(),
            &list.resolver,
            list.schema_version,
            &list.repo_src,
        );
        print!("{}", usage(found, &backends));
        return Ok(ExitCode::SUCCESS);
    }
    if let Err(issue) = found.enabled.agreed() {
        let mut issues = crate::diag::Issues::default();
        issues.push(issue);
        return Err(Error::Operation(issues.plain()));
    }
    let asked;
    let answered;
    let mut typed_secrets = Vec::new();
    let found = match form::opens(found, list, prompt) {
        Some(given) => {
            let form::Asked { words, secrets } = form::ask(root, list, found, &given, prompt)?;
            asked = words;
            typed_secrets = secrets;
            answered = Found {
                enabled: found.enabled,
                path: found.path.clone(),
                rest: &asked,
            };
            &answered
        }
        None => found,
    };
    let prepared = invocation(root, list, found, prompt)?;
    let held = match &prepared.handoff {
        Some(plan) if !plan.pulled => Some(saved(&plan.image)?),
        _ => None,
    };
    let archive = held.as_ref().map(|dir| dir.0.join("target.tar"));
    let handoff = match (&prepared.handoff, &archive) {
        (Some(plan), _) if plan.pulled => Some(Handoff::Pull {
            reference: &plan.image,
            tag: plan.tag.as_deref(),
        }),
        (Some(plan), Some(archive)) => Some(Handoff::Load {
            archive,
            image: &plan.image,
            tag: plan.tag.as_deref(),
        }),
        _ => None,
    };
    let plan = mounted(
        root,
        &format!("{}/plan.json", crate::layout::GENERATED),
        false,
    )?
    .filter(|plan| plan.is_file());
    let (stdin, terminal) = attached(
        prepared.plugin.access.terminal,
        std::io::stdin().is_terminal(),
    );
    let launch = Launch {
        plugin: prepared.plugin,
        env: &prepared.env,
        repo: root,
        args: prepared.args,
        plan: plan.as_deref(),
        image: prepared.image,
        exec: prepared.exec,
        handoff,
        writable: true,
        stdin,
        terminal,
        files: &prepared.files,
        unconfined: prepared.unconfined,
        typed_secrets: &typed_secrets,
    };
    if prepared.plugin.access.terminal {
        let (status, _) = call(&launch, None)?;
        return Ok(exit(status));
    }
    let options = protocol_options(found, prepared.plugin, &prepared.values)?;
    let env = declared_env(found, prepared.plugin, &prepared.env);
    let launch = Launch {
        env: &env,
        ..launch
    };
    match crate::plugin::container::talk(&launch, prompt, None, options)? {
        crate::plugin::protocol::Ended::Exited { status, .. } => Ok(exit(status)),
        crate::plugin::protocol::Ended::Cancelled => Ok(ExitCode::SUCCESS),
        crate::plugin::protocol::Ended::Stopped => Ok(ExitCode::from(INTERRUPTED)),
    }
}

fn declared_env(found: &Found, plugin: &Plugin, env: &[(String, String)]) -> Vec<(String, String)> {
    let declared = found
        .path
        .iter()
        .flat_map(|command| &command.env_names)
        .chain(&found.enabled.plugin.env_names)
        .chain(plugin.entry.iter().flat_map(|entry| &entry.env_names))
        .chain(&plugin.env_names);
    crate::plugin::declared_env(declared, env)
}

fn protocol_options(
    found: &Found,
    plugin: &Plugin,
    values: &[(String, String)],
) -> Result<Map<String, Json>, Error> {
    let provided = |name: &str| crate::parse::plugin::PROVIDED.contains(&name);
    let type_of = |name: &str| {
        plugin
            .input(name)
            .map(|input| input.ty)
            .or_else(|| plugin.option_type(name))
            .or_else(|| {
                found
                    .path
                    .iter()
                    .flat_map(|command| &command.options)
                    .find(|option| option.name == name)
                    .map(|option| option.ty)
            })
            .or_else(|| {
                found
                    .path
                    .iter()
                    .flat_map(|command| &command.params)
                    .find(|param| param.name == name)
                    .map(|param| param.ty)
            })
            .or_else(|| provided(name).then_some(OptType::String))
    };
    let held: Vec<(String, String)> = values
        .iter()
        .filter(|(name, value)| !(provided(name) && value.is_empty()))
        .cloned()
        .collect();
    crate::plugin::typed_options(type_of, &held).map_err(Error::Operation)
}

/// A protocol plugin reads buildc's messages on its standard input.
fn attached(terminal_access: bool, in_a_terminal: bool) -> (bool, bool) {
    match terminal_access {
        true => (in_a_terminal, in_a_terminal),
        false => (true, false),
    }
}

const INTERRUPTED: u8 = 128 + 2;

struct HandoffPlan {
    image: String,
    pulled: bool,
    tag: Option<String>,
}

struct Invocation<'a> {
    plugin: &'a Plugin,
    handoff: Option<HandoffPlan>,
    values: Vec<(String, String)>,
    env: Vec<(String, String)>,
    image: Option<String>,
    exec: Option<String>,
    args: Vec<String>,
    files: Vec<(PathBuf, String)>,
    unconfined: bool,
}

const FILES: &str = "/files";

/// A confined container cannot read a file outside the repository because buildc leaves the SELinux label of that file alone.
fn outside_confinement(
    root: &Path,
    plugin: &Plugin,
    files: &[(PathBuf, String)],
    called: &str,
    (selinux, prompt): (bool, &Prompt),
) -> Result<bool, Error> {
    let repo = root
        .canonicalize()
        .map_err(|err| Error::Operation(format!("{}: {err}", root.display())))?;
    let Some((outside, _)) = files.iter().find(|(file, _)| !file.starts_with(&repo)) else {
        return Ok(false);
    };
    if !crate::plugin::container::separated(plugin) {
        return Ok(false);
    }
    // If SELinux does not enforce on the host, then dropping separation changes nothing and needs no agreement.
    if !selinux {
        return Ok(true);
    }
    let file = outside.display();
    if !prompt.asks() {
        return Err(Error::Invocation(format!(
            "`{file}` sits outside the repository, and `{called}` reads it only without SELinux separation; run it in a terminal to agree, or move the file into the repository"
        )));
    }
    let question = format!(
        "`{file}` sits outside the repository. Run `{called}` without SELinux separation to read it?"
    );
    match prompt.confirm_current(&question, crate::copy::YES, crate::copy::NO, false)? {
        true => Ok(true),
        false => Err(Error::Cancelled),
    }
}

fn call_options(found: &Found) -> Vec<(String, String)> {
    let mut options = found.enabled.options.clone();
    for option in found
        .path
        .iter()
        .flat_map(|command| &command.options)
        .filter(|option| !is_null(&option.default))
    {
        options.push((option.name.clone(), env_value(option.ty, &option.default)));
    }
    options
}

fn invocation<'a>(
    root: &Path,
    list: &List,
    found: &Found<'a>,
    prompt: &Prompt,
) -> Result<Invocation<'a>, Error> {
    let called = words(&found.path);
    let leaf = found.path[found.path.len() - 1];
    if !leaf.commands.is_empty() && found.rest.is_empty() {
        return Err(Error::Invocation(format!(
            "`{called}` takes one of {}",
            crate::said(
                &leaf
                    .commands
                    .iter()
                    .map(|sub| format!("`{}`", sub.name))
                    .collect::<Vec<_>>()
            )
        )));
    }
    let given = parsed(found, &called)?;

    let mut options = call_options(found);
    for flag in leaf.params.iter().filter(|param| param.flag) {
        let Some((_, raw)) = given.iter().find(|(name, _)| *name == flag.name) else {
            continue;
        };
        checked(flag, raw, list)?;
        let value = match flag.ty {
            OptType::Bool => env_value(OptType::Bool, &[Value::Bool(raw != "false")]),
            _ => raw.clone(),
        };
        if let Some(slot) = options.iter_mut().find(|(name, _)| *name == flag.name) {
            slot.1 = value;
        } else {
            options.push((flag.name.clone(), value));
        }
    }

    let mut values: Vec<(String, String)> = Vec::new();
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    for param in leaf.params.iter().filter(|param| !param.flag) {
        let named = given
            .iter()
            .find(|(name, _)| *name == param.name)
            .map(|(_, value)| value.as_str());
        if let Some(source) = &param.files {
            let file = chosen(root, source, &options, named, &called, prompt)?;
            // The real path decides whether the file sits inside the repository. A symlink inside the repository can lead to a file outside it.
            let file = file
                .canonicalize()
                .map_err(|err| Error::Operation(format!("{}: {err}", file.display())))?;
            if file.to_string_lossy().contains(':') {
                return Err(Error::Invocation(format!(
                    "`{}` holds a colon, and a container mount cannot name it; rename the file or a folder above it",
                    file.display()
                )));
            }
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let inside = format!("{FILES}/{}/{name}", param.name);
            values.push((param.name.clone(), inside.clone()));
            files.push((file, inside));
            continue;
        }
        let value = match named {
            Some(value) => value.to_string(),
            None => answered(param, list, &called, prompt)?,
        };
        checked(param, &value, list)?;
        values.push((param.name.clone(), value));
    }
    for flag in leaf.params.iter().filter(|param| param.flag) {
        if let Some((_, value)) = options.iter().find(|(name, _)| *name == flag.name) {
            values.push((flag.name.clone(), value.clone()));
        }
    }

    let mut pulled = false;
    let mut published = None;
    let mut unpublished = None;
    let mut unbuilt = None;
    let mut target_capabilities = None;
    let build = leaf.params.iter().find(|param| param.from_builds);
    let given_target = build
        .and_then(|param| values.iter().find(|(name, _)| *name == param.name))
        .map(|(_, given)| given.clone());
    if let (Some(param), Some(given)) = (build, given_target) {
        let from_install = from_install(found);
        let resolved = target::resolve(root, &given, param.reference, !from_install.is_empty())?;
        if let Some(slot) = values.iter_mut().find(|(name, _)| *name == param.name) {
            slot.1 = resolved.argument;
        }
        target::take_answers(&from_install, resolved.answers, &mut options, &mut values);
        values.push((TARGET_IMAGE_VALUE.to_string(), resolved.target_image));
        values.push((
            PUBLISHED_IMAGE_VALUE.to_string(),
            resolved.published.clone().unwrap_or_default(),
        ));
        pulled = resolved.pulled;
        published = resolved.published;
        unpublished = resolved.unpublished;
        target_capabilities = resolved
            .capabilities
            .map(|present| (given.clone(), present));
        unbuilt = resolved.unbuilt.then_some(given);
    }
    let Runner {
        plugin,
        values,
        mut env,
        input_env,
    } = runner(
        found.enabled,
        leaf,
        &values,
        &options,
        &called,
        target_capabilities.as_ref(),
    )?;
    let mut values = [values, uses_values(plugin)?].concat();
    let handoff = hand_over(
        plugin,
        &mut values,
        pulled,
        published.as_ref(),
        unpublished.as_ref(),
    );
    for command in &found.path {
        for option in &command.options {
            let variable = variable_of(found, &option.name);
            env.retain(|(name, _)| *name != variable);
            if let Some((_, value)) = options.iter().find(|(name, _)| *name == option.name) {
                env.push((variable, value.clone()));
            }
        }
    }
    env.retain(|(name, _)| !input_env.iter().any(|(input, _)| input == name));
    env.extend(input_env);
    let run = crate::plugin::container::run_of(plugin).map_err(Error::Operation)?;
    let unanswered = unanswered(found, &reads(found, plugin, &run.args), &values);
    if !unanswered.is_empty() {
        if let Some(build) = &unbuilt {
            return Err(Error::Invocation(format!(
                "the install answers of `{build}` are unknown because the local store holds no image of it; run `buildc build {build}`"
            )));
        }
        let named = |prefix: &str| -> Vec<String> {
            unanswered
                .iter()
                .map(|name| format!("`{prefix}{name}`"))
                .collect()
        };
        return Err(Error::Invocation(format!(
            "the target image records no usable install answer for {}; give {}",
            crate::said(&named("")),
            crate::said(&named("--"))
        )));
    }
    let selinux = crate::plugin::Confinement::of_host().selinux;
    let unconfined = outside_confinement(root, plugin, &files, &called, (selinux, prompt))?;

    let image = match run.image.contains('{') {
        true => Some(fill(std::slice::from_ref(&run.image), &values)?.remove(0)),
        false => None,
    };
    let exec = match std::ptr::eq(plugin, &found.enabled.plugin) {
        true => found
            .path
            .iter()
            .rev()
            .find_map(|command| command.exec.clone())
            .or_else(|| run.exec.clone()),
        false => plugin
            .entry
            .as_ref()
            .and_then(|entry| entry.exec.clone())
            .or_else(|| run.exec.clone()),
    };
    let args = call_args(found, plugin, &run.args, &values)?;
    Ok(Invocation {
        plugin,
        handoff,
        values,
        env,
        image,
        exec,
        args,
        files,
        unconfined,
    })
}

fn call_args(
    found: &Found,
    plugin: &Plugin,
    args: &[String],
    values: &[(String, String)],
) -> Result<Vec<String>, Error> {
    let leaf = found.path[found.path.len() - 1];
    let entry = match std::ptr::eq(plugin, &found.enabled.plugin) {
        true => Some(leaf).filter(|leaf| leaf.is_entry),
        false => plugin.entry.as_ref(),
    };
    let mut words: Vec<String> = match entry {
        // An entry gets no command words so that the program runs the same way under each name and under a parent.
        Some(_) => Vec::new(),
        None => found
            .path
            .iter()
            .map(|command| command.name.clone())
            .collect(),
    };
    if !args.is_empty() {
        return Ok(fill(args, values)?);
    }
    if !plugin.access.terminal {
        return Ok(words);
    }
    for param in &entry.unwrap_or(leaf).params {
        let Some((_, value)) = values.iter().find(|(name, _)| *name == param.name) else {
            continue;
        };
        match param.flag {
            true if param.ty == OptType::Bool => {
                let flag = match value.as_str() {
                    "0" => format!("--no-{}", param.name),
                    _ => format!("--{}", param.name),
                };
                words.push(flag);
            }
            true => words.push(format!("--{}={value}", param.name)),
            false => words.push(value.clone()),
        }
    }
    Ok(words)
}

fn hand_over(
    plugin: &Plugin,
    values: &mut [(String, String)],
    pulled: bool,
    published: Option<&String>,
    unpublished: Option<&String>,
) -> Option<HandoffPlan> {
    let handoff = target_to_load(plugin, values).map(|image| HandoffPlan {
        image: image.to_string(),
        pulled,
        tag: published.cloned(),
    });
    // An installer records the name that it installs from as the source of updates. The root store therefore holds the target under its published reference.
    if let (Some(_), Some(published)) = (&handoff, published) {
        if let Some(slot) = values
            .iter_mut()
            .find(|(name, _)| name == TARGET_IMAGE_VALUE)
        {
            slot.1.clone_from(published);
        }
    }
    let reads_published = plugin.run.as_ref().is_some_and(|run| {
        run.args
            .iter()
            .flat_map(|arg| crate::parse::plugin::placeholders(arg))
            .any(|name| name == PUBLISHED_IMAGE_VALUE)
    });
    if let (None, Some(note), true) = (published, unpublished, handoff.is_some() || reads_published)
    {
        eprintln!("buildc: {note}");
    }
    handoff
}

fn reads(found: &Found, plugin: &Plugin, args: &[String]) -> Vec<String> {
    let mut names: Vec<String> = args
        .iter()
        .flat_map(|arg| crate::parse::plugin::placeholders(arg))
        .collect();
    if !plugin.access.terminal {
        names.extend(
            plugin
                .options
                .iter()
                .filter(|option| is_required(option))
                .map(|option| option.name.clone()),
        );
        names.extend(
            plugin
                .entry
                .iter()
                .flat_map(|entry| entry.from_install.iter().cloned()),
        );
        let runs_own_command = std::ptr::eq(plugin, &found.enabled.plugin);
        if runs_own_command {
            names.extend(
                found
                    .path
                    .iter()
                    .flat_map(|command| command.from_install.iter().cloned()),
            );
        }
    }
    names
}

fn is_required(option: &Opt) -> bool {
    !is_null(&option.default)
}

fn unanswered(found: &Found, reads: &[String], values: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in reads.iter().cloned() {
        let missing = found
            .path
            .iter()
            .any(|command| command.from_install.contains(&name))
            && !values.iter().any(|(held, _)| *held == name);
        if missing && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn reads_any(values: &[crate::model::options::Value], named: &impl Fn(&str) -> bool) -> bool {
    values.iter().any(|value| {
        let mut found = false;
        crate::resolve::options::interpolate(&shown(value), |name| {
            found |= named(name);
            String::new()
        });
        found
    })
}

fn target_to_load<'v>(plugin: &Plugin, values: &'v [(String, String)]) -> Option<&'v str> {
    let run = plugin.run.as_ref()?;
    let placeholder = crate::parse::plugin::TARGET_IMAGE;
    let uses_target =
        run.image.contains(placeholder) || run.args.iter().any(|arg| arg.contains(placeholder));
    match plugin.access.root && uses_target {
        true => values
            .iter()
            .find(|(name, _)| name == TARGET_IMAGE_VALUE)
            .map(|(_, image)| image.as_str()),
        false => None,
    }
}

fn exit(status: std::process::ExitStatus) -> ExitCode {
    match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    }
}

/// The root container tool reads a separate image store from the user's. The archive carries the target image into the root store.
fn saved(image: &str) -> Result<crate::init::Scratch, Error> {
    let held = private_dir("buildc-image")?;
    let archive = held.0.join("target.tar");
    let status = std::process::Command::new("podman")
        .args(["save", "-q", "-o"])
        .arg(&archive)
        .arg(image)
        .status()
        .map_err(|err| Error::Operation(format!("cannot run `podman save`: {err}")))?;
    match status.success() {
        true => Ok(held),
        false => Err(Error::Operation(format!(
            "`podman save {image}` failed; run `buildc build` for the target first"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        answered, checked, exit, find, hand_over, invocation, listed, parsed, run, runner, target,
        target_to_load, usage, uses_values, Found, TARGET_IMAGE_VALUE,
    };
    use crate::model::image::List;
    use crate::model::options::{Opt, Setting};
    use crate::model::options::{OptType, Value};
    use crate::plugin::{probe, takes, Access, Command, Enabled, Param, Selection};
    use buildc_plugin::message::{Map, Value as Json};
    use common::prompt::Prompt;

    fn typed(name: &str, ty: OptType) -> Opt {
        Opt {
            ty,
            ..option(name, &[], &[])
        }
    }

    fn pairs(values: &[(&str, &str)]) -> Vec<(String, String)> {
        values
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn a_protocol_plugin_receives_each_declared_value_as_its_type() {
        let declared = |name: &str| match name {
            "ram" => Some(OptType::String),
            "tpm" => Some(OptType::Bool),
            "packages" => Some(OptType::List),
            "pass" => Some(OptType::Secret),
            _ => None,
        };
        let values = pairs(&[
            ("ram", "8G"),
            ("tpm", "1"),
            ("packages", "a b"),
            ("pass", "x"),
            ("target-image", "y"),
        ]);
        let options =
            crate::plugin::typed_options(declared, &values).expect("every value fits its type");
        let expected = Map::from_iter([
            ("ram".to_string(), Json::from("8G")),
            ("tpm".to_string(), Json::Bool(true)),
            ("packages".to_string(), Json::from(vec!["a", "b"])),
        ]);
        assert_eq!(options, expected);
    }

    #[test]
    fn a_bool_option_that_holds_no_bool_is_refused() {
        let declared = |_: &str| Some(OptType::Bool);
        assert!(crate::plugin::typed_options(declared, &pairs(&[("tpm", "yes")])).is_err());
    }

    #[test]
    fn a_command_option_reaches_a_protocol_plugin_and_only_its_named_variable_stays() {
        let (root, list) = listing("protocol-command-option");
        let mut alone = disk();
        alone.plugin.children.clear();
        let build = &mut alone.plugin.commands[0].commands[0];
        build.selections.clear();
        build.exec = Some("/bin/build".into());
        build.options = vec![option("label", &[], &["x"]), typed("loud", OptType::Bool)];
        build.env_names = vec![("label".into(), "LABEL".into())];
        build
            .params
            .push(param("label", true, OptType::String, &[]));
        build.params.push(param("loud", true, OptType::Bool, &[]));
        let plugins = [alone];
        let said = words("disk build qcow2 --loud");
        let found = find(&plugins, &said).unwrap();
        let called = invocation(&root, &list, &found, &Prompt::silent()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let options =
            super::protocol_options(&found, called.plugin, &called.values).expect("the values fit");
        assert_eq!(options.get("label"), Some(&Json::from("x")));
        assert_eq!(options.get("loud"), Some(&Json::Bool(true)));
        let env = super::declared_env(&found, called.plugin, &called.env);
        assert_eq!(
            env.iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["LABEL"]
        );
    }

    #[test]
    fn only_a_terminal_plugin_in_a_terminal_gets_a_terminal() {
        assert_eq!(super::attached(true, true), (true, true));
        assert_eq!(super::attached(true, false), (false, false));
        assert_eq!(super::attached(false, true), (true, false));
        assert_eq!(super::attached(false, false), (true, false));
    }

    #[test]
    fn a_file_argument_takes_a_named_file_or_the_one_file_under_its_folder() {
        let root = std::env::temp_dir().join(format!("buildc-plugin-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for file in [
            "out/web/disk.qcow2",
            "out/web/disk.iso",
            "out/db/disk.raw",
            "out/db/notes.txt",
            "images/lab/disk.raw",
        ] {
            crate::init::put(&root.join(file), "").unwrap();
        }
        let outside = root.with_extension("outside.qcow2");
        std::fs::write(&outside, "").unwrap();
        let source = super::Files {
            within: "{dir}".into(),
            patterns: vec!["*.qcow2".into(), "*.raw".into(), "*.iso".into()],
        };
        let dir = |folder: &str| vec![("dir".to_string(), folder.to_string())];
        let chosen = |options: &[(String, String)], value: Option<&str>| {
            super::chosen(&root, &source, options, value, "vm run", &Prompt::silent())
        };
        let shown = |result: Result<std::path::PathBuf, crate::error::Error>| match result {
            Ok(path) => path
                .strip_prefix(&root)
                .unwrap_or(&path)
                .display()
                .to_string(),
            Err(err) => err.to_string(),
        };

        assert_eq!(shown(chosen(&dir("images/"), None)), "images/lab/disk.raw");
        assert_eq!(shown(chosen(&dir("out/"), Some("db"))), "out/db/disk.raw");
        assert_eq!(
            shown(chosen(&dir("out/"), Some("out/db/disk.raw"))),
            "out/db/disk.raw"
        );
        assert_eq!(
            shown(chosen(&dir("out/"), Some(&outside.display().to_string()))),
            outside.display().to_string()
        );
        let several = shown(chosen(&dir("out/"), None));
        for file in ["out/db/disk.raw", "out/web/disk.iso", "out/web/disk.qcow2"] {
            assert!(several.contains(file), "{several}");
        }
        let narrowed = shown(chosen(&dir("out/"), Some("web")));
        assert!(
            narrowed.contains("out/web/disk.iso") && !narrowed.contains("db"),
            "{narrowed}"
        );
        let none = shown(chosen(&dir("out/"), Some("api")));
        assert!(
            none.contains("finds no file") && none.contains("out/api"),
            "{none}"
        );
        let escaped = shown(chosen(&dir("../"), None));
        assert!(
            escaped.contains("is not a folder inside the repository"),
            "{escaped}"
        );

        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_file(&outside).unwrap();
    }

    #[test]
    fn a_file_outside_the_repository_drops_separation_only_when_the_user_agrees() {
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join("out/disk.raw"), "").unwrap();
        let outside = root.with_extension("outside.raw");
        std::fs::write(&outside, "").unwrap();
        let confined = probe(Access::default(), false);
        let asked = |file: &std::path::Path, selinux: bool, prompt: &Prompt| {
            super::outside_confinement(
                &root,
                &confined,
                &[(file.to_path_buf(), "/files/image/disk.raw".into())],
                "vm run",
                (selinux, prompt),
            )
        };

        let inside = asked(&root.join("out/disk.raw"), true, &Prompt::silent());
        let refused = asked(&outside, true, &Prompt::silent());
        let agreed = asked(&outside, true, &Prompt::scripted(vec!["Yes".into()]));
        let declined = asked(&outside, true, &Prompt::scripted(vec!["No".into()]));
        let unenforced = asked(&outside, false, &Prompt::silent());
        let unenforced_inside = asked(&root.join("out/disk.raw"), false, &Prompt::silent());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_file(&outside).unwrap();
        assert!(!inside.unwrap());
        let Err(refused) = refused else {
            panic!("a file outside the repository needs a terminal to agree");
        };
        assert!(
            refused.to_string().contains("outside the repository"),
            "{refused}"
        );
        assert!(agreed.unwrap());
        assert!(matches!(declined, Err(crate::error::Error::Cancelled)));
        assert!(unenforced.unwrap());
        assert!(!unenforced_inside.unwrap());
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_named_and_a_missing_folder_holds_no_file() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("buildc-plugin-unreadable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("out/locked")).unwrap();
        std::fs::set_permissions(
            root.join("out/locked"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        let patterns = ["*.raw".to_string()];
        let missing = super::listing(&root, std::path::Path::new("gone/"), &patterns);
        let locked = super::listing(&root, std::path::Path::new("out/"), &patterns);
        std::fs::set_permissions(
            root.join("out/locked"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(missing.unwrap().is_empty());
        let Err(refused) = locked else {
            panic!("an unreadable folder read as empty");
        };
        assert!(
            refused.message().contains("locked"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_pattern_star_matches_any_run_of_characters() {
        assert!(super::matches("*.qcow2", "disk.qcow2"));
        assert!(super::matches("disk.*", "disk.raw"));
        assert!(super::matches("*", ""));
        assert!(!super::matches("*.raw", "disk.raw.part"));
        assert!(!super::matches("disk.iso", "install.iso"));
    }

    fn param(name: &str, flag: bool, ty: OptType, default: &[&str]) -> Param {
        Param {
            name: name.into(),
            flag,
            ty,
            description: String::new(),
            default: default
                .iter()
                .map(|value| Value::String(value.to_string()))
                .collect(),
            choices: Vec::new(),
            from_builds: false,
            reference: false,
            files: None,
            group: None,
        }
    }

    fn command(name: &str, params: Vec<Param>, commands: Vec<Command>) -> Command {
        Command {
            name: name.into(),
            description: String::new(),
            exec: None,
            params,
            options: Vec::new(),
            env_names: Vec::new(),
            from_install: Vec::new(),
            selections: Vec::new(),
            commands,
            ..Command::default()
        }
    }

    fn option(name: &str, choices: &[&str], default: &[&str]) -> Opt {
        Opt {
            name: name.into(),
            ty: OptType::String,
            description: String::new(),
            default: default
                .iter()
                .map(|value| Value::String(value.to_string()))
                .collect(),
            choices: choices.iter().map(|choice| choice.to_string()).collect(),
            span: crate::diag::Span::default(),
            renovate: None,
            needs: None,
            group: None,
        }
    }

    fn passes(name: &str, value: &str) -> Setting {
        Setting {
            name: name.into(),
            values: vec![Value::String(value.into())],
            removes: Vec::new(),
            backend_library: None,
            span: crate::diag::Span::default(),
        }
    }

    fn disk() -> Enabled {
        let mut plugin = probe(Access::default(), false);
        plugin.name = "disk".into();
        plugin.commands = vec![command(
            "disk",
            Vec::new(),
            vec![command(
                "build",
                vec![
                    param("type", false, OptType::String, &["qcow2"]),
                    param("size", true, OptType::String, &[]),
                ],
                Vec::new(),
            )],
        )];
        plugin.commands[0].commands[0].selections = vec![Selection {
            option: "iso".into(),
            when: vec![("type".into(), "iso".into())],
            settings: vec![passes("type", "{type}"), passes("size", "{size}")],
            span: crate::diag::Span::default(),
            ..Selection::default()
        }];
        plugin.options = vec![option("iso", &[], &["iso"])];
        let mut iso = probe(Access::default(), false);
        iso.name = "iso".into();
        takes(
            &mut iso,
            vec![option("type", &["iso"], &[]), option("size", &[], &[])],
            Vec::new(),
        );
        let mut live = probe(Access::default(), false);
        live.name = "live".into();
        takes(
            &mut live,
            vec![option("type", &["iso"], &[]), option("size", &[], &[])],
            Vec::new(),
        );
        plugin.children = vec![iso, live];
        Enabled {
            plugin,
            library: None,
            pin: None,
            revision: None,
            env: Vec::new(),
            options: vec![("iso".into(), "iso".into())],
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: Vec::new(),
        }
    }

    fn words(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn a_call_names_the_deepest_command_that_its_words_reach() {
        let plugins = [disk()];
        let said = words("disk build iso --size 4G");
        let found = find(&plugins, &said).unwrap();
        let path: Vec<&str> = found
            .path
            .iter()
            .map(|command| command.name.as_str())
            .collect();
        assert_eq!(path, ["disk", "build"]);
        assert_eq!(found.rest, words("iso --size 4G"));
        assert!(find(&plugins, &words("vm run")).is_none());
    }

    #[test]
    fn an_argument_and_a_flag_are_read_and_an_unknown_flag_is_refused() {
        let plugins = [disk()];
        let said = words("disk build iso --size=4G");
        let found = find(&plugins, &said).unwrap();
        let given = parsed(&found, "disk build").unwrap();
        assert_eq!(
            given,
            [
                ("type".to_string(), "iso".to_string()),
                ("size".to_string(), "4G".to_string())
            ]
        );
        let said = words("disk build --colour red");
        let found: Found = find(&plugins, &said).unwrap();
        let Err(refused) = parsed(&found, "disk build") else {
            panic!("an unknown flag was read");
        };
        assert!(
            refused.message().contains("does not take `--colour`"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_flag_names_only_an_option_and_a_negation_only_a_bool() {
        let mut enabled = disk();
        let build = &mut enabled.plugin.commands[0].commands[0];
        build.params.extend([
            param("password", true, OptType::Secret, &[]),
            param("quiet", true, OptType::Bool, &[]),
            // The option no-cache starts with no- itself. Its flag sets the option no-cache and negates no option named cache.
            param("no-cache", true, OptType::Bool, &[]),
        ]);
        let plugins = [enabled];
        let read = |text: &str| {
            let said = words(text);
            let found = find(&plugins, &said).unwrap();
            parsed(&found, "disk build").map_err(|err| err.message().to_string())
        };
        let refused = |text: &str| read(text).expect_err(text);

        assert!(refused("disk build --type=raw").contains("does not take `--type`"));
        assert!(refused("disk build --password=hunter2").contains("does not take `--password`"));
        assert!(refused("disk build --no-size").contains("does not take `--no-size`"));
        assert!(refused("disk build --no-quiet=1").contains("`--no-quiet` takes no value"));
        assert_eq!(
            read("disk build --quiet --no-cache").unwrap(),
            [
                ("quiet".to_string(), "true".to_string()),
                ("no-cache".to_string(), "true".to_string())
            ]
        );
        assert_eq!(
            read("disk build --no-quiet").unwrap(),
            [("quiet".to_string(), "false".to_string())]
        );
    }

    #[test]
    fn without_a_tui_a_default_stands_in_and_a_missing_value_names_its_flag() {
        let root = std::env::temp_dir().join(format!("buildc-command-{}", std::process::id()));
        crate::init::put(&root.join("buildc.kdl"), "schema-version 1\n").unwrap();
        let (list, _) = List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let silent = Prompt::silent();
        let kind = param("type", false, OptType::String, &["qcow2"]);
        assert_eq!(
            answered(&kind, &list, "disk build", &silent).unwrap(),
            "qcow2"
        );
        let size = param("size", true, OptType::String, &[]);
        let refused = answered(&size, &list, "disk build", &silent).unwrap_err();
        assert!(
            refused.message().contains("`--size <value>`"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn the_backend_that_the_option_names_runs_with_the_values_that_its_node_passes() {
        let enabled = disk();
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
            (
                TARGET_IMAGE_VALUE.to_string(),
                "localhost/one:latest".to_string(),
            ),
        ];
        let chosen = runner(&enabled, build, &iso, &enabled.options, "disk build", None).unwrap();
        assert_eq!(chosen.plugin.name, "iso");
        assert_eq!(
            chosen.values,
            [
                (
                    TARGET_IMAGE_VALUE.to_string(),
                    "localhost/one:latest".to_string()
                ),
                ("type".to_string(), "iso".to_string()),
                ("size".to_string(), "4G".to_string())
            ]
        );
        let live = [("iso".to_string(), "live".to_string())];
        let overridden = runner(&enabled, build, &iso, &live, "disk build", None).unwrap();
        assert_eq!(overridden.plugin.name, "live");
        let bootc = [("iso".to_string(), "bootc".to_string())];
        let Err(refused) = runner(&enabled, build, &iso, &bootc, "disk build", None) else {
            panic!("the option took a child that the parent does not hold");
        };
        assert!(
            refused
                .message()
                .contains("the backends that serve `disk build` here are `iso` and `live`"),
            "{}",
            refused.message()
        );
        let raw = [("type".to_string(), "raw".to_string())];
        let Err(refused) = runner(&enabled, build, &raw, &enabled.options, "disk build", None)
        else {
            panic!("a backend ran for `raw`, which no node serves");
        };
        assert!(
            refused.message().contains("has no backend for"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_node_whose_option_is_empty_serves_no_call_and_the_first_node_that_serves_runs() {
        let mut enabled = disk();
        let mut builder = option("builder", &[], &[]);
        builder.default = vec![Value::Null];
        enabled.plugin.options.push(builder);
        enabled.plugin.commands[0].commands[0].selections.insert(
            0,
            Selection {
                option: "builder".into(),
                when: Vec::new(),
                settings: vec![passes("type", "{type}"), passes("size", "{size}")],
                span: crate::diag::Span::default(),
                ..Selection::default()
            },
        );
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let unset = [("iso".to_string(), "iso".to_string())];
        let chosen = runner(&enabled, build, &iso, &unset, "disk build", None).unwrap();
        assert_eq!(chosen.plugin.name, "iso");
        let set = [
            ("iso".to_string(), "iso".to_string()),
            ("builder".to_string(), "live".to_string()),
        ];
        let chosen = runner(&enabled, build, &iso, &set, "disk build", None).unwrap();
        assert_eq!(chosen.plugin.name, "live");
    }

    #[test]
    fn a_backend_reads_the_option_that_buildc_kdl_sets_for_that_backend() {
        let mut enabled = disk();
        enabled.plugin.children[0]
            .options
            .push(option("memory", &[], &["1G"]));
        enabled.child_options = vec![
            ("live".into(), "memory".into(), "9G".into()),
            ("iso".into(), "memory".into(), "2G".into()),
        ];
        enabled.env = vec![
            ("OPT_ISO_MEMORY".into(), "1G".into()),
            ("KEPT".into(), "yes".into()),
        ];
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let chosen = runner(&enabled, build, &iso, &enabled.options, "disk build", None).unwrap();
        assert!(chosen
            .values
            .contains(&("memory".to_string(), "2G".to_string())));
        let memory: Vec<&str> = chosen
            .env
            .iter()
            .filter(|(name, _)| name == "OPT_ISO_MEMORY")
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(memory, ["2G"]);
        assert!(chosen
            .env
            .contains(&("KEPT".to_string(), "yes".to_string())));
    }

    #[test]
    fn a_backend_that_refuses_a_value_names_the_backends_that_accept_it() {
        let mut enabled = disk();
        takes(
            &mut enabled.plugin.children[0],
            vec![option("type", &["qcow2"], &[]), option("size", &[], &[])],
            Vec::new(),
        );
        enabled.plugin.commands[0].commands[0].selections[0]
            .when
            .clear();
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let Err(refused) = runner(&enabled, build, &iso, &enabled.options, "disk build", None)
        else {
            panic!("backend `iso` ran for a type that it does not accept");
        };
        assert!(
            refused.message().contains(
                "does not accept `type` `iso`; the backends that accept it here are `live`"
            ),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_backend_whose_targets_the_target_lacks_is_passed_over_and_the_call_names_the_backends_that_serve_it(
    ) {
        let mut enabled = disk();
        enabled.plugin.children[0].targets = vec!["lineage/fedora".to_string()];
        // Backend `raw` serves every target but its `type` option refuses `iso`.
        let mut raw = probe(Access::default(), false);
        raw.name = "raw".into();
        takes(
            &mut raw,
            vec![option("type", &["qcow2"], &[]), option("size", &[], &[])],
            Vec::new(),
        );
        enabled.plugin.children.push(raw);
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let call = |target: Option<&(String, Vec<String>)>| {
            runner(
                &enabled,
                build,
                &iso,
                &enabled.options,
                "disk build",
                target,
            )
        };
        let fedora = (
            "fedora".to_string(),
            vec!["lineage/fedora".to_string(), "rpm".to_string()],
        );
        assert_eq!(call(Some(&fedora)).unwrap().plugin.name, "iso");
        assert_eq!(call(None).unwrap().plugin.name, "iso");
        let deb = (
            "deb".to_string(),
            vec![
                "lineage/debian".to_string(),
                "package-manager/apt".to_string(),
            ],
        );
        let Err(refused) = call(Some(&deb)) else {
            panic!("backend `iso` ran for a target that it does not build");
        };
        assert!(
            refused.message().contains(
                "backend `iso` of plugin `disk` serves only a target that provides `lineage/fedora`. `deb` does not provide it; the backends that serve `deb` for `disk build` here are `live`. Option `iso` of plugin `disk` names `iso`"
            ),
            "{}",
            refused.message()
        );
        assert!(
            !refused.message().contains("`raw`"),
            "{}",
            refused.message()
        );
        enabled.plugin.children[1].targets = vec!["lineage/fedora".to_string()];
        // A spare selection picks `live` after `iso` refuses `deb`. `live` refuses `deb` too.
        // The error then names the first backend that the call passed over.
        enabled.plugin.commands[0].commands[0]
            .selections
            .push(Selection {
                option: "spare".into(),
                when: vec![("type".into(), "iso".into())],
                settings: vec![passes("type", "{type}"), passes("size", "{size}")],
                span: crate::diag::Span::default(),
                ..Selection::default()
            });
        enabled.options.push(("spare".into(), "live".into()));
        let build = &enabled.plugin.commands[0].commands[0];
        let Err(refused) = runner(
            &enabled,
            build,
            &iso,
            &enabled.options,
            "disk build",
            Some(&deb),
        ) else {
            panic!("a backend ran for a target that no backend builds");
        };
        assert!(
            refused
                .message()
                .starts_with("backend `iso` of plugin `disk` serves only"),
            "{}",
            refused.message()
        );
        assert!(
            refused
                .message()
                .contains("no backend here serves `deb` for `disk build`"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_command_reads_the_options_that_it_takes_from_the_install_answers() {
        let mut enabled = disk();
        let build = &mut enabled.plugin.commands[0].commands[0];
        build.options = vec![option("filesystem", &[], &[]), option("size", &[], &[])];
        build.from_install = vec!["filesystem".to_string()];
        let plugins = [enabled];
        let said = words("disk build");
        let found = find(&plugins, &said).unwrap();
        let names: Vec<&str> = super::from_install(&found)
            .iter()
            .map(|option| option.name.as_str())
            .collect();
        assert_eq!(names, ["filesystem"]);
    }

    #[test]
    fn a_plugin_that_declares_targets_refuses_a_target_that_provides_none_of_them() {
        let mut enabled = disk();
        enabled.plugin.targets = vec!["lineage/fedora".to_string()];
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let fedora = ("fedora".to_string(), vec!["lineage/fedora".to_string()]);
        let deb = ("deb".to_string(), vec!["lineage/debian".to_string()]);
        let call = |target| {
            runner(
                &enabled,
                build,
                &iso,
                &enabled.options,
                "disk build",
                target,
            )
        };
        assert_eq!(call(Some(&fedora)).unwrap().plugin.name, "iso");
        let Err(refused) = call(Some(&deb)) else {
            panic!("plugin `disk` ran for a target that it does not serve");
        };
        assert!(
            refused.message().contains("plugin `disk` serves only a target that provides `lineage/fedora`. `deb` does not provide it"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_node_that_passes_an_option_at_null_leaves_the_backend_option_unset() {
        let mut enabled = disk();
        let mut user = option("user", &[], &[]);
        user.default = vec![Value::Null];
        enabled.plugin.options.push(user);
        for selection in &mut enabled.plugin.commands[0].commands[0].selections {
            selection.settings.push(passes("user", "{user}"));
        }
        for child in &mut enabled.plugin.children {
            let mut user = option("user", &[], &[]);
            user.default = vec![Value::Null];
            takes(
                child,
                vec![option("type", &["iso"], &[])],
                vec![option("size", &[], &["1G"]), user],
            );
        }
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let chosen = runner(&enabled, build, &iso, &enabled.options, "disk build", None).unwrap();
        assert!(chosen.values.iter().all(|(name, _)| name != "user"));
        assert_eq!(chosen.input_env, pairs(&[("OPT_SIZE", "4G")]));
        let named = [
            enabled.options.clone(),
            vec![("user".to_string(), "ada".to_string())],
        ]
        .concat();
        let iso_with_user = [iso.to_vec(), vec![("user".to_string(), "ada".to_string())]].concat();
        let chosen = runner(&enabled, build, &iso_with_user, &named, "disk build", None).unwrap();
        assert_eq!(
            chosen.input_env,
            pairs(&[("OPT_SIZE", "4G"), ("OPT_USER", "ada")])
        );
    }

    #[test]
    fn a_value_that_the_parent_leaves_unset_comes_from_the_entry() {
        let mut enabled = disk();
        takes(
            &mut enabled.plugin.children[0],
            vec![option("type", &["iso"], &[])],
            vec![option("size", &[], &["1G"]), option("level", &[], &["3"])],
        );
        let entry = enabled.plugin.children[0].entry.as_mut().unwrap();
        entry.env_names = pairs(&[("size", "DISK_SIZE"), ("level", "DISK_LEVEL")]);
        let build = &enabled.plugin.commands[0].commands[0];
        let iso = pairs(&[("type", "iso"), ("size", "4G")]);
        let chosen = runner(&enabled, build, &iso, &enabled.options, "disk build", None).unwrap();
        assert_eq!(
            chosen.input_env,
            pairs(&[("DISK_SIZE", "4G"), ("DISK_LEVEL", "3")])
        );
    }

    #[test]
    fn only_an_argument_needs_a_value_when_the_entry_sets_no_default() {
        let mut enabled = disk();
        takes(
            &mut enabled.plugin.children[0],
            vec![option("type", &["iso"], &[]), option("size", &[], &[])],
            vec![option("filesystem", &[], &[])],
        );
        let entry = enabled.plugin.children[0].entry.as_mut().unwrap();
        entry.from_install = vec!["filesystem".into()];
        let mut level = option("level", &[], &[]);
        level.default = vec![Value::Null];
        enabled.plugin.options.push(level);
        let iso = pairs(&[("type", "iso"), ("size", "4G")]);
        for (size, refused) in [("{size}", false), ("{level}", true)] {
            let selection = &mut enabled.plugin.commands[0].commands[0].selections[0];
            selection.settings = vec![
                passes("type", "{type}"),
                passes("size", size),
                passes("filesystem", "{level}"),
            ];
            let build = &enabled.plugin.commands[0].commands[0];
            let called = runner(&enabled, build, &iso, &enabled.options, "disk build", None);
            let said = called
                .map(|run| run.input_env)
                .map_err(|err| err.message().to_string());
            match refused {
                false => assert_eq!(said, Ok(Vec::new())),
                true => assert_eq!(
                    said,
                    Err("backend `iso` of plugin `disk` needs `size` and this call gives no value for it".into())
                ),
            }
        }
    }

    fn listing(name: &str) -> (std::path::PathBuf, List) {
        let root =
            std::env::temp_dir().join(format!("buildc-command-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nname \"Root\"\nbuilds {\n    one \"./one\"\n    two \"./two\"\n}\n",
        )
        .unwrap();
        for build in ["one", "two"] {
            crate::init::put(
                &root.join(format!("{build}.kdl")),
                "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n",
            )
            .unwrap();
        }
        let (list, _) = List::load(&root);
        (root, list)
    }

    #[test]
    fn the_help_lists_each_leaf_with_its_shape_and_the_usage_names_each_value() {
        let mut enabled = disk();
        let build = &mut enabled.plugin.commands[0].commands[0];
        build.description = "Builds a disk image".into();
        build.params[0].description = "The disk format".into();
        build.params.push(param("quiet", true, OptType::Bool, &[]));
        let plugins = [enabled];
        assert_eq!(
            listed(&plugins),
            [(
                "disk build [type] [--size <size>] [--quiet]".to_string(),
                "Builds a disk image".to_string()
            )]
        );
        let said = words("disk build --help");
        let found = find(&plugins, &said).unwrap();
        assert_eq!(
            usage(&found, &[]),
            "usage: buildc disk build [type] [--size <size>] [--quiet]\n\nBuilds a disk image\n\n  \
             type                 The disk format\n  --size               \n  --quiet, --no-quiet  \n\
             \nplugin `disk` provides this command.\n"
        );
        let said = words("disk --help");
        let found = find(&plugins, &said).unwrap();
        assert_eq!(
            usage(&found, &[]),
            "usage: buildc disk\n\ncommands:\n  build [type] [--size <size>] [--quiet]  \
             Builds a disk image\n\nplugin `disk` provides this command.\n"
        );
    }

    #[test]
    fn the_usage_gathers_each_group_under_its_heading_and_names_the_backends_of_its_own_options() {
        let mut enabled = disk();
        let build = &mut enabled.plugin.commands[0].commands[0];
        let grouped = |name: &str, ty: OptType, group: &str| {
            let mut held = param(name, true, ty, &[]);
            held.group = Some(group.into());
            held
        };
        build.params.extend([
            grouped("ram", OptType::String, "Machine"),
            grouped("user", OptType::String, "Login"),
            grouped("gpu", OptType::Bool, "Machine"),
            grouped("password", OptType::Secret, "Login"),
        ]);
        enabled.plugin.env_names = vec![("password".into(), "VM_PASSWORD".into())];
        let plugins = [enabled];
        let said = words("disk build --help");
        let found = find(&plugins, &said).unwrap();
        let backends = [
            (
                "iso".to_string(),
                vec!["iso".to_string(), "live".to_string()],
            ),
            ("boot".to_string(), vec!["qemu".to_string()]),
        ];
        let page = usage(&found, &backends);
        let at = |text: &str| {
            page.find(text)
                .unwrap_or_else(|| panic!("{text} in {page}"))
        };
        assert!(at("  type") < at("  --size"));
        assert!(at("  --size") < at("\nMachine:\n"));
        assert!(at("\nMachine:\n") < at("  --ram"));
        assert!(at("  --ram") < at("  --gpu, --no-gpu"));
        assert!(at("  --gpu, --no-gpu") < at("\nLogin:\n"));
        assert!(at("\nLogin:\n") < at("  --user"));
        assert!(at("  --user") < at("  VM_PASSWORD"));
        assert_eq!(page.matches("Machine:").count(), 1, "{page}");
        assert!(
            page.contains("backends that serve `iso`: iso, live"),
            "{page}"
        );
        assert!(!page.contains("`boot`"), "{page}");
        assert!(!page.contains("--password"), "{page}");
    }

    #[test]
    fn a_flag_replaces_its_option_variable_and_a_backend_option_at_null_stays_unset() {
        let mut enabled = disk();
        enabled.env = vec![("OPT_ISO".into(), "iso".into())];
        let mut extra = option("extra", &[], &[]);
        extra.default = vec![Value::Null];
        enabled.plugin.children[0].options.push(extra);
        enabled.plugin.children[0]
            .options
            .push(option("level", &[], &["3"]));
        let plugins = [enabled];
        let said = words("disk build iso");
        let found = find(&plugins, &said).unwrap();
        let command = found.path[1];
        let values = [
            ("type".to_string(), "iso".to_string()),
            ("size".to_string(), "4G".to_string()),
        ];
        let options = [("iso".to_string(), "iso".to_string())];
        let run = runner(
            found.enabled,
            command,
            &values,
            &options,
            "disk build",
            None,
        )
        .unwrap_or_else(|err| panic!("{}", err.message()));
        let overridden = [("iso".to_string(), "live".to_string())];
        let live = runner(
            found.enabled,
            command,
            &values,
            &overridden,
            "disk build",
            None,
        )
        .unwrap_or_else(|err| panic!("{}", err.message()));

        assert_eq!(run.plugin.name, "iso");
        assert!(
            !run.values.iter().any(|(name, _)| name == "extra"),
            "{:?}",
            run.values
        );
        assert!(
            run.values.contains(&("level".to_string(), "3".to_string())),
            "{:?}",
            run.values
        );
        let iso: Vec<&(String, String)> = live
            .env
            .iter()
            .filter(|(name, _)| name == "OPT_ISO")
            .collect();
        assert_eq!(iso, [&("OPT_ISO".to_string(), "live".to_string())]);
        assert_eq!(live.plugin.name, "live");
    }

    #[test]
    fn a_terminal_backend_gets_its_values_and_a_command_gets_its_words_before_them() {
        let (root, list) = listing("argv");
        let mut enabled = disk();
        enabled.plugin.children[0].access.terminal = true;
        enabled.plugin.commands[0].commands[0].exec = Some("/bin/build".into());
        enabled.plugin.children[0].run.as_mut().unwrap().exec = Some("/bin/iso".into());
        let plugins = [enabled];
        let said = words("disk build iso --size=4G");
        let found = find(&plugins, &said).unwrap();
        let child = invocation(&root, &list, &found, &Prompt::silent()).unwrap();
        assert_eq!(child.plugin.name, "iso");
        assert_eq!(child.exec.as_deref(), Some("/bin/iso"));
        assert_eq!(child.args, words("iso 4G"));

        let mut alone = disk();
        alone.plugin.access.terminal = true;
        alone.plugin.children.clear();
        alone.plugin.commands[0].commands[0].selections.clear();
        alone.plugin.commands[0].commands[0].exec = Some("/bin/build".into());
        let plugins = [alone];
        let said = words("disk build --size 8G");
        let found = find(&plugins, &said).unwrap();
        let parent = invocation(&root, &list, &found, &Prompt::silent()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(parent.plugin.name, "disk");
        assert_eq!(parent.exec.as_deref(), Some("/bin/build"));
        assert_eq!(parent.args, words("disk build qcow2 --size=8G"));
        assert_eq!(parent.image, None);
    }

    #[test]
    fn a_value_for_the_backend_replaces_one_variable_and_keeps_the_others() {
        let (root, list) = listing("backend-env");
        let mut enabled = disk();
        enabled.env = pairs(&[("OPT_ISO", "iso"), ("OPT_SIZE", "9G")]);
        takes(
            &mut enabled.plugin.children[0],
            vec![option("type", &["iso"], &[])],
            vec![option("size", &[], &["1G"])],
        );
        let plugins = [enabled];
        let said = words("disk build iso --size=4G");
        let found = find(&plugins, &said).unwrap();
        let env = invocation(&root, &list, &found, &Prompt::silent())
            .unwrap()
            .env;
        std::fs::remove_dir_all(&root).unwrap();
        let held: Vec<&(String, String)> = env
            .iter()
            .filter(|(name, _)| name == "OPT_ISO" || name == "OPT_SIZE")
            .collect();
        assert_eq!(
            held,
            [
                &("OPT_ISO".to_string(), "iso".to_string()),
                &("OPT_SIZE".to_string(), "4G".to_string())
            ]
        );
    }

    #[test]
    fn a_command_option_reaches_the_container_and_its_flag_overrides_it() {
        let (root, list) = listing("command-option");
        let mut alone = disk();
        alone.plugin.children.clear();
        let build = &mut alone.plugin.commands[0].commands[0];
        build.selections.clear();
        build.exec = Some("/bin/build".into());
        let mut unset = option("note", &[], &[]);
        unset.default = vec![Value::Null];
        build.options = vec![option("label", &[], &["x"]), unset];
        build
            .params
            .push(param("label", true, OptType::String, &[]));
        build.params.push(param("note", true, OptType::String, &[]));
        let plugins = [alone];
        let env = |said: &str| {
            let said = words(said);
            let found = find(&plugins, &said).unwrap();
            invocation(&root, &list, &found, &Prompt::silent())
                .unwrap()
                .env
        };
        let held = env("disk build qcow2");
        let given = env("disk build qcow2 --label=y");
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            held.contains(&("OPT_LABEL".to_string(), "x".to_string())),
            "{held:?}"
        );
        assert!(
            given.contains(&("OPT_LABEL".to_string(), "y".to_string())),
            "{given:?}"
        );
        assert!(!held.iter().any(|(name, _)| name == "OPT_NOTE"), "{held:?}");
    }

    #[test]
    fn an_extension_is_a_public_child_that_no_selection_picks() {
        let mut enabled = disk();
        let mut gpu = probe(Access::default(), false);
        gpu.name = "gpu".into();
        let mut hidden = probe(Access::default(), false);
        hidden.name = "hidden".into();
        hidden.private = true;
        enabled.plugin.children.extend([gpu, hidden]);
        let names: Vec<&str> = enabled
            .plugin
            .extensions()
            .into_iter()
            .map(|held| held.name.as_str())
            .collect();
        assert_eq!(names, ["gpu"]);
    }

    #[test]
    fn a_plan_file_that_links_out_of_the_repository_is_not_mounted() {
        let (root, list) = listing("plan-link");
        let tools = root.with_extension("tools");
        let _ = std::fs::remove_dir_all(&tools);
        crate::plugin::stand_in(&tools, "podman", "printf '%s\\n' \"$@\" > \"$0.args\"");
        let system = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{system}", tools.display()));
        std::env::set_var("BUILDC_CONTAINER", "podman");
        let outside = root.with_extension("outside");
        std::fs::write(&outside, "{}").unwrap();
        let plan = root.join("generated/plan.json");
        std::fs::create_dir_all(root.join("generated")).unwrap();
        std::os::unix::fs::symlink(&outside, &plan).unwrap();
        let mut alone = disk();
        alone.plugin.children.clear();
        alone.plugin.commands[0].commands[0].selections.clear();
        let plugins = [alone];
        let said = words("disk build --size 8G");
        let found = find(&plugins, &said).unwrap();
        let refused = run(&root, &list, &found, &Prompt::silent()).unwrap_err();
        std::fs::remove_file(&plan).unwrap();
        std::fs::write(&plan, "{}").unwrap();
        let ran = run(&root, &list, &found, &Prompt::silent());
        let args = std::fs::read_to_string(tools.join("podman.args")).unwrap_or_default();
        for dir in [&root, &tools] {
            std::fs::remove_dir_all(dir).unwrap();
        }
        std::fs::remove_file(&outside).unwrap();
        assert!(
            refused.message().contains("outside the repository"),
            "{}",
            refused.message()
        );
        assert!(ran.is_ok());
        assert!(
            args.lines()
                .any(|word| word.ends_with("generated/plan.json:/plan/plan.json:ro,z")),
            "{args}"
        );
    }

    #[test]
    fn a_parent_called_alone_names_its_commands_and_help_runs_nothing() {
        let (root, list) = listing("parent");
        let plugins = [disk()];
        let said = words("disk");
        let found = find(&plugins, &said).unwrap();
        let Err(refused) = invocation(&root, &list, &found, &Prompt::silent()) else {
            panic!("a parent command ran without a subcommand");
        };
        assert!(
            refused.message().contains("takes one of `build`"),
            "{}",
            refused.message()
        );
        for help in ["-h", "--help"] {
            let said = words(&format!("disk build {help}"));
            let found = find(&plugins, &said).unwrap();
            assert!(run(&root, &list, &found, &Prompt::silent()).is_ok());
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_a_root_plugin_that_runs_the_target_image_loads_it_into_the_root_store() {
        let values = [(
            TARGET_IMAGE_VALUE.to_string(),
            "localhost/one:latest".to_string(),
        )];
        let mut plugin = probe(
            Access {
                root: true,
                ..Access::default()
            },
            false,
        );
        plugin.run.as_mut().unwrap().image = "{target-image}".into();
        assert_eq!(
            target_to_load(&plugin, &values),
            Some("localhost/one:latest")
        );
        plugin.access.root = false;
        assert_eq!(target_to_load(&plugin, &values), None);
        plugin.access.root = true;
        plugin.run.as_mut().unwrap().image = "example.invalid/disk:1".into();
        plugin.run.as_mut().unwrap().args = vec!["--image".into(), "{target-image}".into()];
        assert_eq!(
            target_to_load(&plugin, &values),
            Some("localhost/one:latest")
        );
        plugin.run.as_mut().unwrap().args.clear();
        assert_eq!(target_to_load(&plugin, &values), None);
    }

    #[test]
    fn the_exit_status_of_the_plugin_is_the_exit_status_of_buildc() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{ExitCode, ExitStatus};
        assert_eq!(exit(ExitStatus::from_raw(0)), ExitCode::SUCCESS);
        assert_eq!(exit(ExitStatus::from_raw(3 << 8)), ExitCode::from(3));
        assert_eq!(exit(ExitStatus::from_raw(9)), ExitCode::FAILURE);
    }

    #[test]
    fn a_value_is_checked_against_its_type_its_choices_and_the_builds() {
        let (root, list) = listing("checked");
        std::fs::remove_dir_all(&root).unwrap();
        let quiet = param("quiet", true, OptType::Bool, &[]);
        assert!(checked(&quiet, "true", &list).is_ok());
        let refused = checked(&quiet, "yes", &list).unwrap_err();
        assert!(
            refused.message().contains("takes `true` or `false`"),
            "{}",
            refused.message()
        );
        let mut kind = param("type", false, OptType::String, &[]);
        kind.choices = vec!["qcow2".into(), "raw".into()];
        assert!(checked(&kind, "raw", &list).is_ok());
        let refused = checked(&kind, "iso", &list).unwrap_err();
        assert!(
            refused
                .message()
                .contains("takes `qcow2` and `raw`, not `iso`"),
            "{}",
            refused.message()
        );
        let mut kinds = param("types", false, OptType::List, &[]);
        kinds.choices = vec!["qcow2".into(), "raw".into()];
        assert!(checked(&kinds, "qcow2 raw", &list).is_ok());
        assert!(checked(&kinds, "qcow2 iso", &list).is_err());
        let open = param("label", false, OptType::String, &[]);
        assert!(checked(&open, "anything", &list).is_ok());
        let mut build = param("build", false, OptType::String, &[]);
        build.from_builds = true;
        assert!(checked(&build, "two", &list).is_ok());
        assert!(checked(&build, "three", &list).is_err());
    }

    #[test]
    fn a_prompt_asks_only_for_a_value_with_no_default_and_never_for_a_bool() {
        let (root, list) = listing("asked");
        std::fs::remove_dir_all(&root).unwrap();
        let mut kind = param("type", false, OptType::String, &["qcow2"]);
        kind.choices = vec!["qcow2".into(), "raw".into()];
        let asks = Prompt::scripted(vec!["raw".into()]);
        assert_eq!(
            answered(&kind, &list, "disk build", &asks).unwrap(),
            "qcow2"
        );
        let size = param("size", true, OptType::String, &[]);
        let asks = Prompt::scripted(vec!["8G".into()]);
        assert_eq!(answered(&size, &list, "disk build", &asks).unwrap(), "8G");
        let quiet = param("quiet", true, OptType::Bool, &[]);
        let asks = Prompt::scripted(vec!["true".into()]);
        assert_eq!(
            answered(&quiet, &list, "disk build", &asks).unwrap(),
            "false"
        );
    }

    #[test]
    fn a_chosen_file_whose_path_holds_a_colon_is_refused_before_the_mount() {
        let root = crate::build::generated_fixture("invocation-colon");
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::fs::write(root.join("out/fedora:44.qcow2"), "").unwrap();
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        alone.plugin.commands[0].commands[0].selections.clear();
        let mut image = param("image", false, OptType::String, &[]);
        image.files = Some(crate::plugin::Files {
            within: "out/".into(),
            patterns: vec!["*.qcow2".into()],
        });
        alone.plugin.commands[0].commands[0].params.push(image);
        let plugins = [alone];
        let said = words("disk build raw out/fedora:44.qcow2");
        let found = find(&plugins, &said).unwrap();
        let call = invocation(&root, &list, &found, &Prompt::silent());
        std::fs::remove_dir_all(&root).unwrap();
        let Err(refused) = call else {
            panic!("a path with a colon reached the mount");
        };
        assert!(
            refused.message().contains("holds a colon"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_bool_flag_reaches_a_terminal_command_without_args_as_its_flag_or_its_negation() {
        let root = crate::build::generated_fixture("invocation-bool");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.access.terminal = true;
        alone.plugin.children.clear();
        alone.plugin.commands[0].commands[0].selections.clear();
        alone.plugin.commands[0].commands[0].params.push(param(
            "quiet",
            true,
            OptType::Bool,
            &["true"],
        ));
        let plugins = [alone];
        let args = |text: &str| {
            let said = words(text);
            let found = find(&plugins, &said).unwrap();
            invocation(&root, &list, &found, &Prompt::silent())
                .map(|call| call.args)
                .unwrap_or_else(|err| panic!("{}", err.message()))
        };
        let negated = args("disk build raw --no-quiet");
        let given = args("disk build raw --quiet");
        let said = words("disk build raw --quiet");
        let found = find(&plugins, &said).unwrap();
        let values = invocation(&root, &list, &found, &Prompt::silent())
            .map(|call| call.values)
            .unwrap_or_else(|err| panic!("{}", err.message()));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(negated.contains(&"--no-quiet".to_string()), "{negated:?}");
        assert!(!negated.contains(&"--quiet".to_string()), "{negated:?}");
        assert!(given.contains(&"--quiet".to_string()), "{given:?}");
        assert!(
            values.contains(&("quiet".to_string(), "1".to_string())),
            "{values:?}"
        );
        assert!(negated.contains(&"raw".to_string()), "{negated:?}");
    }

    #[test]
    fn a_reference_passes_the_build_check_only_where_the_value_takes_one() {
        let root = crate::build::generated_fixture("checked-reference");
        let (list, _) = List::load(&root);
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        let refused = checked(&target, "quay.io/fedora/fedora-bootc:44", &list).is_err();
        target.reference = true;
        let taken = checked(&target, "quay.io/fedora/fedora-bootc:44", &list).is_ok();
        let unknown = checked(&target, "nowhere", &list).is_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(refused && taken && unknown);
    }

    #[test]
    fn an_install_answer_option_takes_its_flag_or_names_it_when_the_image_records_none() {
        let root = crate::build::generated_fixture("invocation-install");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        let build = &mut alone.plugin.commands[0].commands[0];
        build.selections.clear();
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        build.params.push(target);
        build
            .params
            .push(param("filesystem", true, OptType::String, &[]));
        let mut filesystem = option("filesystem", &[], &[]);
        filesystem.default = vec![Value::Null];
        build.options.push(filesystem);
        build.from_install.push("filesystem".into());
        alone.plugin.run.as_mut().unwrap().args = vec!["{filesystem}".into()];
        let plugins = [alone];
        let bare = words("disk build raw workstation");
        let flagged = words("disk build raw workstation --filesystem=ext4");
        let refused = invocation(
            &root,
            &list,
            &find(&plugins, &bare).unwrap(),
            &Prompt::silent(),
        )
        .err()
        .map(|err| err.message().to_string());
        let taken = invocation(
            &root,
            &list,
            &find(&plugins, &flagged).unwrap(),
            &Prompt::silent(),
        )
        .map(|call| call.args);
        target::UNBUILT.set(true);
        let unbuilt = invocation(
            &root,
            &list,
            &find(&plugins, &bare).unwrap(),
            &Prompt::silent(),
        )
        .err()
        .map(|err| err.message().to_string());
        target::UNBUILT.set(false);
        std::fs::remove_dir_all(&root).unwrap();
        let unbuilt = unbuilt.expect("the call on an unbuilt image is refused");
        assert!(
            unbuilt.contains("install answers of `workstation` are unknown")
                && unbuilt.contains("buildc build workstation"),
            "{unbuilt}"
        );
        let refused = refused.expect("the call without a flag is refused");
        assert!(
            refused
                .contains("records no usable install answer for `filesystem`; give `--filesystem`"),
            "{refused}"
        );
        assert_eq!(
            taken.unwrap_or_else(|err| panic!("{}", err.message())),
            ["ext4".to_string()]
        );
    }

    #[test]
    fn a_protocol_command_that_takes_an_install_answer_is_refused_without_one() {
        let root = crate::build::generated_fixture("invocation-install-command");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        let build = &mut alone.plugin.commands[0].commands[0];
        build.selections.clear();
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        build.params.push(target);
        build
            .params
            .push(param("filesystem", true, OptType::String, &[]));
        let mut filesystem = option("filesystem", &[], &[]);
        filesystem.default = vec![Value::Null];
        build.options.push(filesystem);
        build.from_install.push("filesystem".into());
        alone.plugin.run.as_mut().unwrap().args = Vec::new();
        let plugins = [alone];
        let bare = words("disk build raw workstation");
        let refused = invocation(
            &root,
            &list,
            &find(&plugins, &bare).unwrap(),
            &Prompt::silent(),
        )
        .err()
        .map(|err| err.message().to_string());
        std::fs::remove_dir_all(&root).unwrap();
        let refused = refused.expect("the call without the install answer is refused");
        assert!(refused.contains("give `--filesystem`"), "{refused}");
    }

    #[test]
    fn a_protocol_backend_gets_no_command_words() {
        let (root, list) = listing("protocol-backend-words");
        let mut enabled = disk();
        enabled.plugin.children[0].run.as_mut().unwrap().exec = Some("/bin/iso".into());
        let plugins = [enabled];
        let said = words("disk build iso --size=4G");
        let found = find(&plugins, &said).unwrap();
        let child = invocation(&root, &list, &found, &Prompt::silent()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(child.plugin.name, "iso");
        assert!(child.args.is_empty());
        let options =
            super::protocol_options(&found, child.plugin, &child.values).expect("the values fit");
        assert_eq!(options.get("size"), Some(&Json::from("4G")));
    }

    #[test]
    fn a_protocol_command_without_args_gets_only_its_command_words() {
        let root = crate::build::generated_fixture("invocation-protocol-words");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        let build = &mut alone.plugin.commands[0].commands[0];
        build.selections.clear();
        build.params.push(param("pass", true, OptType::String, &[]));
        let plugins = [alone];
        let said = words("disk build raw --pass=hunter2");
        let found = find(&plugins, &said).unwrap();
        let args = invocation(&root, &list, &found, &Prompt::silent()).map(|call| call.args);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            args.unwrap_or_else(|err| panic!("{}", err.message())),
            ["disk", "build"]
        );
    }

    #[test]
    fn a_protocol_plugin_with_run_args_still_reads_every_option() {
        let manifest = "schema-version 1\ndescription \"Says hello\"\nversion \"0.1.0\"\nlicence \"Apache-2.0\"\noption \"greeting\" type=\"string\" {\n    default \"hi\"\n}\ncommands {\n    command \"hello\" {\n        description \"say hello\"\n    }\n}\nrun {\n    image \"ghcr.io/example/hello:1\"\n    args \"/usr/bin/hello\"\n}\n";
        let dir = std::env::temp_dir().join(format!("buildc-protocol-args-{}", std::process::id()));
        crate::init::put(&dir.join("plugin.kdl"), manifest).unwrap();
        let mut issues = crate::diag::Issues::default();
        let src = crate::diag::Source::new("buildc.kdl", "");
        let plugin = crate::parse::plugin::load(&dir, Some(1), &src, &mut issues);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        let plugin = plugin.expect("the manifest parses");
        assert!(plugin.commands[0]
            .params
            .iter()
            .any(|param| param.name == "greeting" && param.flag));
    }

    #[test]
    fn a_protocol_plugin_that_declares_an_install_answer_is_refused_without_one() {
        let root = crate::build::generated_fixture("invocation-install-protocol");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        alone.plugin.options.push(option("filesystem", &[], &[]));
        let build = &mut alone.plugin.commands[0].commands[0];
        build.selections.clear();
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        build.params.push(target);
        build.from_install.push("filesystem".into());
        alone.plugin.run.as_mut().unwrap().args = Vec::new();
        let plugins = [alone];
        let bare = words("disk build raw workstation");
        let refused = invocation(
            &root,
            &list,
            &find(&plugins, &bare).unwrap(),
            &Prompt::silent(),
        )
        .err()
        .map(|err| err.message().to_string());
        std::fs::remove_dir_all(&root).unwrap();
        let refused = refused.expect("the call without the install answer is refused");
        assert!(
            refused.contains("records no usable install answer for `filesystem`"),
            "{refused}"
        );
    }

    #[test]
    fn a_build_record_names_a_published_reference_only_for_the_plan_own_repository() {
        let root = crate::build::generated_fixture("invocation-published");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        alone.plugin.access.root = true;
        alone.plugin.run.as_mut().unwrap().args = vec!["{target-image}".into()];
        alone.plugin.commands[0].commands[0].selections.clear();
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        alone.plugin.commands[0].commands[0].params.push(target);
        let plugins = [alone];
        let said = words("disk build raw workstation");
        let call = || {
            let found = find(&plugins, &said).unwrap();
            invocation(&root, &list, &found, &Prompt::silent())
                .unwrap_or_else(|err| panic!("{}", err.message()))
        };
        target::RECORD.set(Some(r#"{"published": "ghcr.io/me/workstation:latest"}"#));
        let recorded = call();
        target::RECORD.set(None);
        let unrecorded = call();
        std::fs::remove_dir_all(&root).unwrap();
        // The fixture's build declares no registry. A recorded reference therefore names no repository of the plan.
        assert_eq!(recorded.args, ["localhost/workstation:latest"]);
        assert_eq!(recorded.handoff.and_then(|handoff| handoff.tag), None);
        assert_eq!(unrecorded.args, ["localhost/workstation:latest"]);
    }

    #[test]
    fn a_pulled_target_keeps_its_pull_and_takes_the_published_name_for_a_root_plugin() {
        let mut plugin = probe(Access::default(), false);
        plugin.access.root = true;
        plugin.run.as_mut().unwrap().args = vec!["{target-image}".into()];
        let pinned = "quay.io/fedora/fedora-bootc@sha256:abc";
        let mut values = vec![(TARGET_IMAGE_VALUE.to_string(), pinned.to_string())];
        let published = "quay.io/fedora/fedora-bootc:44".to_string();
        let handoff = hand_over(&plugin, &mut values, true, Some(&published), None)
            .expect("a root plugin that reads the target hands it over");
        assert!(handoff.pulled);
        assert_eq!(handoff.image, pinned);
        assert_eq!(
            handoff.tag.as_deref(),
            Some("quay.io/fedora/fedora-bootc:44")
        );
        assert_eq!(values[0].1, "quay.io/fedora/fedora-bootc:44");
        let mut unpublished = vec![(TARGET_IMAGE_VALUE.to_string(), pinned.to_string())];
        let kept = hand_over(&plugin, &mut unpublished, true, None, None)
            .expect("a root plugin that reads the target hands it over");
        assert_eq!(kept.tag, None);
        assert_eq!(unpublished[0].1, pinned);
    }

    #[test]
    fn a_bare_name_stays_a_build_where_the_value_takes_a_reference() {
        let root = crate::build::generated_fixture("invocation-bare-name");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        alone.plugin.commands[0].commands[0].selections.clear();
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        target.reference = true;
        alone.plugin.commands[0].commands[0].params.push(target);
        let plugins = [alone];
        let said = words("disk build raw workstation");
        let found = find(&plugins, &said).unwrap();
        let call = invocation(&root, &list, &found, &Prompt::silent());
        std::fs::remove_dir_all(&root).unwrap();
        let call = call.unwrap_or_else(|err| panic!("{}", err.message()));
        assert!(call.values.contains(&(
            TARGET_IMAGE_VALUE.to_string(),
            "localhost/workstation:latest".to_string()
        )));
    }

    #[test]
    fn a_build_argument_fills_the_target_image_of_the_build_it_names() {
        let root = crate::build::generated_fixture("invocation-build");
        let (list, _) = List::load(&root);
        let mut alone = disk();
        alone.plugin.children.clear();
        alone.plugin.commands[0].commands[0].selections.clear();
        let mut target = param("target", false, OptType::String, &[]);
        target.from_builds = true;
        alone.plugin.commands[0].commands[0].params.push(target);
        let plugins = [alone];
        let said = words("disk build raw workstation --size=4G");
        let found = find(&plugins, &said).unwrap();
        let call = invocation(&root, &list, &found, &Prompt::silent());
        std::fs::remove_dir_all(&root).unwrap();
        let call = call.unwrap_or_else(|err| panic!("{}", err.message()));
        assert!(
            call.values.contains(&(
                TARGET_IMAGE_VALUE.to_string(),
                "localhost/workstation:latest".to_string()
            )),
            "{:?}",
            call.values
        );
    }

    #[test]
    fn a_uses_placeholder_reads_the_pinned_reference_of_the_image_that_it_names() {
        let mut plugin = probe(Access::default(), false);
        let digest = format!("sha256:{}", "1".repeat(64));
        plugin.run.as_mut().unwrap().uses = vec![crate::plugin::UsedImage {
            image: "ghcr.io/example/installer_base:1".into(),
            digest: Some(digest.clone()),
            span: crate::diag::Span::default(),
        }];
        let values = uses_values(&plugin).unwrap();
        let filled =
            crate::plugin::container::fill(&["--base={uses:installer_base}".to_string()], &values)
                .unwrap();
        assert_eq!(
            filled,
            [format!("--base=ghcr.io/example/installer_base@{digest}")]
        );
        assert!(crate::parse::plugin::placeholders("{uses:Live}").is_empty());
    }
}
