use crate::error::Error;
use crate::model::image::List;
use crate::model::options::{OptType, Value};
use crate::plugin::container::{call, fill, mounted, private_dir, Launch};
use crate::plugin::{Command, Enabled, Param, Plugin};
use common::prompt::Prompt;
use common::ui::Choice;
use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

const TARGET_IMAGE_VALUE: &str = "target-image";
const BACKEND: &str = crate::parse::plugin::BACKEND_FLAG;

pub struct Found<'a> {
    pub enabled: &'a Enabled,
    pub owner: &'a Plugin,
    pub path: Vec<&'a Command>,
    pub rest: &'a [String],
}

pub fn find<'a>(plugins: &'a [Enabled], words: &'a [String]) -> Option<Found<'a>> {
    let first = words.first()?;
    let (enabled, owner, top) = plugins.iter().find_map(|enabled| {
        enabled.interfaces().find_map(|owner| {
            owner
                .commands
                .iter()
                .find(|command| command.name == *first)
                .map(|command| (enabled, owner, command))
        })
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
        owner,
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
    let mut out: String = command
        .params
        .iter()
        .map(|param| match (param.flag, param.ty) {
            (false, _) => format!(" [{}]", param.name),
            (true, OptType::Bool) => format!(" [--{}]", param.name),
            (true, _) => format!(" [--{} <{}>]", param.name, param.name),
        })
        .collect();
    if !command.selections.is_empty() {
        out.push_str(&format!(" [--{BACKEND} <child>]"));
    }
    out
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
        for top in enabled.interfaces().flat_map(|owner| &owner.commands) {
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

fn usage(found: &Found) -> String {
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
    let names: Vec<String> = leaf
        .params
        .iter()
        .map(|param| match param.flag {
            true => format!("--{}", param.name),
            false => param.name.clone(),
        })
        .collect();
    let width = names.iter().map(String::len).max().unwrap_or(0);
    if !names.is_empty() {
        out.push('\n');
    }
    for (name, param) in names.iter().zip(&leaf.params) {
        out.push_str(&format!("  {name:width$}  {}\n", param.description));
    }
    if !leaf.selections.is_empty() {
        out.push_str(&format!(
            "  --{BACKEND} <child>  the backend that serves this call in place of the one that buildc.kdl sets\n"
        ));
    }
    let owner = match std::ptr::eq(found.owner, &found.enabled.plugin) {
        true => found.owner.name.clone(),
        false => format!("{}/{}", found.enabled.plugin.name, found.owner.name),
    };
    out.push_str(&format!("\nplugin `{owner}` provides this command.\n"));
    out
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

struct Given {
    values: Vec<(String, String)>,
    backend: Option<String>,
}

fn parsed(found: &Found, called: &str) -> Result<Given, Error> {
    let leaf = found.path[found.path.len() - 1];
    let mut places = leaf.params.iter().filter(|param| !param.flag);
    let mut given: Vec<(String, String)> = Vec::new();
    let mut backend = None;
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
        if name == BACKEND && !leaf.selections.is_empty() {
            let value = match inline {
                Some(value) => value.to_string(),
                None => words.next().cloned().ok_or_else(|| {
                    Error::Invocation(format!("`--{BACKEND}` needs the name of a backend"))
                })?,
            };
            backend = Some(value);
            continue;
        }
        let param = leaf
            .params
            .iter()
            .find(|param| param.flag && param.name == name)
            .ok_or_else(|| Error::Invocation(format!("`{called}` does not take `--{name}`")))?;
        let value = match (inline, param.ty) {
            (Some(value), _) => value.to_string(),
            (None, OptType::Bool) => "true".to_string(),
            (None, OptType::String | OptType::List) => words
                .next()
                .cloned()
                .ok_or_else(|| Error::Invocation(format!("`--{name}` needs a value")))?,
        };
        given.push((name.to_string(), value));
    }
    Ok(Given {
        values: given,
        backend,
    })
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

fn checked(param: &Param, value: &str, list: &List) -> Result<(), Error> {
    let options = accepted(param, list);
    let fits = match param.ty {
        OptType::Bool => matches!(value, "true" | "false"),
        OptType::List => value
            .split(' ')
            .all(|one| options.is_empty() || options.iter().any(|option| option == one)),
        OptType::String => options.is_empty() || options.iter().any(|option| option == value),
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
}

fn runner<'a>(
    enabled: &'a Enabled,
    owner: &'a Plugin,
    command: &Command,
    values: &[(String, String)],
    backend: Option<&str>,
    called: &str,
) -> Result<Runner<'a>, Error> {
    let parent = &enabled.plugin;
    if command.selections.is_empty() {
        return Ok(Runner {
            plugin: owner,
            values: values.to_vec(),
            env: enabled.env.clone(),
        });
    }
    let selection = command
        .selections
        .iter()
        .find(|selection| selection.serves(values))
        .ok_or_else(|| {
            let given: Vec<String> = values
                .iter()
                .map(|(name, value)| format!("`{name}` `{value}`"))
                .collect();
            Error::Invocation(format!(
                "plugin `{}` has no backend for `{called}` with {}",
                parent.name,
                crate::said(&given)
            ))
        })?;
    let option = parent
        .options
        .iter()
        .find(|option| option.name == selection.option)
        .ok_or_else(|| {
            Error::Operation(format!(
                "plugin `{}` declares no option `{}`",
                parent.name, selection.option
            ))
        })?;
    let chosen = match backend {
        Some(named) if option.choices.iter().any(|choice| choice == named) => named.to_string(),
        Some(named) => {
            let choices: Vec<String> = option
                .choices
                .iter()
                .map(|choice| format!("`{choice}`"))
                .collect();
            return Err(Error::Invocation(format!(
                "`--{BACKEND}` takes {} for `{called}` here, not `{named}`",
                crate::said(&choices)
            )));
        }
        None => enabled
            .options
            .iter()
            .find(|(name, _)| *name == option.name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default(),
    };
    let child = parent
        .children
        .iter()
        .find(|child| child.name == chosen)
        .ok_or_else(|| {
            Error::Operation(format!(
                "plugin `{}` has no backend `{chosen}`",
                parent.name
            ))
        })?;
    // A backend reads only its own options and the install answers.
    let mut passed: Vec<(String, String)> = values
        .iter()
        .filter(|(name, _)| crate::parse::plugin::PROVIDED.contains(&name.as_str()))
        .cloned()
        .collect();
    let mut env = enabled.env.clone();
    for held in &child.options {
        let value = match selection.settings.iter().find(|set| set.name == held.name) {
            Some(set) => {
                let raw: Vec<String> = set.values.iter().map(shown).collect();
                fill(&raw, values).map_err(Error::Operation)?.join(" ")
            }
            None => match enabled
                .child_options
                .iter()
                .find(|(named, option, _)| *named == child.name && *option == held.name)
            {
                Some((_, _, value)) => value.clone(),
                None => held.default.iter().map(shown).collect::<Vec<_>>().join(" "),
            },
        };
        if !held.choices.is_empty() && !held.choices.contains(&value) {
            return Err(Error::Invocation(format!(
                "backend `{chosen}` of plugin `{}` does not accept `{}` `{value}`",
                parent.name, held.name
            )));
        }
        let variable = crate::plugin::variable(child, Some(&child.name), &held.name);
        env.retain(|(name, _)| *name != variable);
        env.push((variable, value.clone()));
        passed.retain(|(name, _)| *name != held.name);
        passed.push((held.name.clone(), value));
    }
    Ok(Runner {
        plugin: child,
        values: passed,
        env,
    })
}

pub fn run(root: &Path, list: &List, found: &Found, prompt: &Prompt) -> Result<ExitCode, Error> {
    if found
        .rest
        .iter()
        .any(|word| word == "--help" || word == "-h")
    {
        print!("{}", usage(found));
        return Ok(ExitCode::SUCCESS);
    }
    if let Err(issue) = found.enabled.agreed() {
        let mut issues = crate::diag::Issues::default();
        issues.push(issue);
        return Err(Error::Operation(issues.plain()));
    }
    let prepared = invocation(root, list, found, prompt)?;
    let held = match target_to_load(prepared.plugin, &prepared.values) {
        Some(image) => Some(saved(image)?),
        None => None,
    };
    let archive = held.as_ref().map(|dir| dir.0.join("target.tar"));
    let plan = mounted(
        root,
        &format!("{}/plan.json", crate::layout::GENERATED),
        false,
    )?
    .filter(|plan| plan.is_file());
    let launch = Launch {
        plugin: prepared.plugin,
        env: &prepared.env,
        repo: root,
        args: prepared.args,
        plan: plan.as_deref(),
        image: prepared.image,
        exec: prepared.exec,
        load: archive.as_deref(),
        writable: true,
        stdin: true,
        terminal: std::io::stdin().is_terminal(),
    };
    let (status, _) = call(&launch, None)?;
    Ok(exit(status))
}

struct Invocation<'a> {
    plugin: &'a Plugin,
    values: Vec<(String, String)>,
    env: Vec<(String, String)>,
    image: Option<String>,
    exec: Option<String>,
    args: Vec<String>,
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
    let mut values: Vec<(String, String)> = Vec::new();
    for param in &leaf.params {
        let value = match given.values.iter().find(|(name, _)| *name == param.name) {
            Some((_, value)) => value.clone(),
            None => answered(param, list, &called, prompt)?,
        };
        checked(param, &value, list)?;
        values.push((param.name.clone(), value));
    }

    let build = leaf
        .params
        .iter()
        .find(|param| param.from_builds)
        .and_then(|param| values.iter().find(|(name, _)| *name == param.name))
        .map(|(_, build)| build.clone());
    if let Some(build) = &build {
        let plan = crate::planned::Planned::checked(root)?.ok_or_else(|| {
            Error::Operation("generated/plan.json is not there; run `buildc generate`".to_string())
        })?;
        let target = plan.target(Some(build))?;
        values.push((
            TARGET_IMAGE_VALUE.to_string(),
            crate::publish::built_image(&target)?,
        ));
        values.extend(target.layout());
    }
    let Runner {
        plugin,
        values,
        env,
    } = runner(
        found.enabled,
        found.owner,
        leaf,
        &values,
        given.backend.as_deref(),
        &called,
    )?;
    let run = crate::plugin::container::run_of(plugin).map_err(Error::Operation)?;

    let image = match run.image.contains('{') {
        true => Some(fill(std::slice::from_ref(&run.image), &values)?.remove(0)),
        false => None,
    };
    let exec = match std::ptr::eq(plugin, found.owner) {
        true => found
            .path
            .iter()
            .rev()
            .find_map(|command| command.exec.clone())
            .or_else(|| run.exec.clone()),
        false => run.exec.clone(),
    };
    let args = match run.args.is_empty() {
        false => fill(&run.args, &values)?,
        true => {
            let mut args: Vec<String> = found
                .path
                .iter()
                .map(|command| command.name.clone())
                .collect();
            for param in &leaf.params {
                let Some((_, value)) = values.iter().find(|(name, _)| *name == param.name) else {
                    continue;
                };
                match param.flag {
                    true => args.push(format!("--{}={value}", param.name)),
                    false => args.push(value.clone()),
                }
            }
            args
        }
    };
    Ok(Invocation {
        plugin,
        values,
        env,
        image,
        exec,
        args,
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
        answered, checked, exit, find, invocation, listed, parsed, run, runner, target_to_load,
        usage, Found, TARGET_IMAGE_VALUE,
    };
    use crate::model::image::List;
    use crate::model::options::{Opt, Setting};
    use crate::model::options::{OptType, Value};
    use crate::plugin::{probe, Access, Command, Enabled, Param, Selection};
    use common::prompt::Prompt;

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
        }
    }

    fn command(name: &str, params: Vec<Param>, commands: Vec<Command>) -> Command {
        Command {
            name: name.into(),
            description: String::new(),
            exec: None,
            params,
            selections: Vec::new(),
            commands,
        }
    }

    fn option(name: &str, choices: &[&str], default: &[&str]) -> Opt {
        Opt {
            name: name.into(),
            ty: OptType::String,
            default: default
                .iter()
                .map(|value| Value::String(value.to_string()))
                .collect(),
            choices: choices.iter().map(|choice| choice.to_string()).collect(),
            span: crate::diag::Span::default(),
            renovate: None,
        }
    }

    fn passes(name: &str, value: &str) -> Setting {
        Setting {
            name: name.into(),
            values: vec![Value::String(value.into())],
            removes: Vec::new(),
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
        }];
        plugin.options = vec![option("iso", &["iso", "live"], &["iso"])];
        let mut iso = probe(Access::default(), false);
        iso.name = "iso".into();
        iso.options = vec![option("type", &["iso"], &[]), option("size", &[], &[])];
        let mut live = probe(Access::default(), false);
        live.name = "live".into();
        live.options = vec![option("type", &["iso"], &[]), option("size", &[], &[])];
        plugin.children = vec![iso, live];
        Enabled {
            plugin,
            library: None,
            pin: None,
            revision: None,
            env: Vec::new(),
            options: vec![("iso".into(), "iso".into())],
            parent_on: true,
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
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
            given.values,
            [
                ("type".to_string(), "iso".to_string()),
                ("size".to_string(), "4G".to_string())
            ]
        );
        assert_eq!(given.backend, None);
        let said = words("disk build iso --backend live");
        let found = find(&plugins, &said).unwrap();
        assert_eq!(
            parsed(&found, "disk build").unwrap().backend.as_deref(),
            Some("live")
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
        let chosen = runner(&enabled, &enabled.plugin, build, &iso, None, "disk build").unwrap();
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
        assert!(chosen
            .env
            .contains(&("OPT_ISO_SIZE".to_string(), "4G".to_string())));
        let overridden = runner(
            &enabled,
            &enabled.plugin,
            build,
            &iso,
            Some("live"),
            "disk build",
        )
        .unwrap();
        assert_eq!(overridden.plugin.name, "live");
        let Err(refused) = runner(
            &enabled,
            &enabled.plugin,
            build,
            &iso,
            Some("bootc"),
            "disk build",
        ) else {
            panic!("`--backend` took a child that the option does not name");
        };
        assert!(
            refused.message().contains("takes `iso` and `live`"),
            "{}",
            refused.message()
        );
        let raw = [("type".to_string(), "raw".to_string())];
        let Err(refused) = runner(&enabled, &enabled.plugin, build, &raw, None, "disk build")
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
        let chosen = runner(&enabled, &enabled.plugin, build, &iso, None, "disk build").unwrap();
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
                "disk build [type] [--size <size>] [--quiet] [--backend <child>]".to_string(),
                "Builds a disk image".to_string()
            )]
        );
        let said = words("disk build --help");
        let found = find(&plugins, &said).unwrap();
        assert_eq!(
            usage(&found),
            "usage: buildc disk build [type] [--size <size>] [--quiet] [--backend <child>]\n\nBuilds a disk image\n\n  \
             type     The disk format\n  --size   \n  --quiet  \n  --backend <child>  the backend that serves this call in place of \
             the one that buildc.kdl sets\n\nplugin `disk` provides this command.\n"
        );
        let said = words("disk --help");
        let found = find(&plugins, &said).unwrap();
        assert_eq!(
            usage(&found),
            "usage: buildc disk\n\ncommands:\n  build [type] [--size <size>] [--quiet] [--backend <child>]  \
             Builds a disk image\n\nplugin `disk` provides this command.\n"
        );
    }

    #[test]
    fn a_call_reaches_its_child_with_its_values_in_manifest_order() {
        let (root, list) = listing("argv");
        let mut enabled = disk();
        enabled.plugin.commands[0].commands[0].exec = Some("/bin/build".into());
        enabled.plugin.children[0].run.as_mut().unwrap().exec = Some("/bin/iso".into());
        let plugins = [enabled];
        let said = words("disk build iso --size=4G");
        let found = find(&plugins, &said).unwrap();
        let child = invocation(&root, &list, &found, &Prompt::silent()).unwrap();
        assert_eq!(child.plugin.name, "iso");
        assert_eq!(child.exec.as_deref(), Some("/bin/iso"));
        assert_eq!(child.args, words("disk build iso --size=4G"));

        let mut alone = disk();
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
}
