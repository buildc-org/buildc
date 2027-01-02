use super::{call_options, folder_of, in_group_order, listing, Found};
use crate::copy;
use crate::error::Error;
use crate::model::image::List;
use crate::model::options::OptType;
use crate::plugin::{Command, Param};
use common::prompt::Prompt;
use common::ui::{Cell, Choice, Field, Filled, HeaderLine};
use std::path::Path;

enum Edit {
    Text,
    Choices(Vec<String>),
    Toggle,
    Files,
    Secret {
        variable: String,
        needs: Option<String>,
    },
    Password {
        needs: Option<String>,
    },
}

struct Row<'a> {
    param: &'a Param,
    edit: Edit,
    start: String,
    /// A change to this row can show another row or open a secret row for input.
    drives: bool,
    /// The backend that the user picked comes back whenever a change of the arguments offers it again.
    chosen: Option<String>,
    /// A shown value that differs from the value that `refresh` wrote is the user's pick.
    written: String,
    again: bool,
    /// The value that the row starts from before a target's build record fills it.
    configured: String,
    /// The run reads the row's value from the target's build record when the call gives none.
    install: bool,
}

pub(super) fn opens(found: &Found, list: &List, prompt: &Prompt) -> Option<Vec<(String, String)>> {
    if !prompt.draws() {
        return None;
    }
    leaves_a_row(found, |param, value| {
        super::checked(param, value, list).is_ok()
    })
}

fn leaves_a_row(
    found: &Found,
    accepts: impl Fn(&Param, &str) -> bool,
) -> Option<Vec<(String, String)>> {
    let command = leaf(found);
    if !command.commands.is_empty() || command.params.is_empty() {
        return None;
    }
    // If the call does not parse or gives a value that buildc refuses, then the command runs without the form. The user then reads the error.
    let given = super::parsed(found, &super::words(&found.path)).ok()?;
    let refused = given.iter().any(|(name, value)| {
        command
            .params
            .iter()
            .find(|param| param.name == *name)
            .is_some_and(|param| !accepts(param, value))
    });
    if refused {
        return None;
    }
    let arguments: Vec<(String, String)> = given
        .iter()
        .filter(|(name, _)| {
            command
                .params
                .iter()
                .any(|param| !param.flag && param.name == *name)
        })
        .cloned()
        .collect();
    let leaves = command
        .params
        .iter()
        .filter(|param| !fills_file_folder(command, param))
        .filter(|param| {
            !picks_backend(command, param)
                || first_serving(command, &arguments) == Some(param.name.as_str())
        })
        .any(|param| {
            let held = match param.ty {
                OptType::Secret => {
                    std::env::var_os(super::variable_of(found, &param.name)).is_some()
                }
                _ => given.iter().any(|(name, _)| *name == param.name),
            };
            !held
        });
    leaves.then_some(given)
}

fn flags_of(command: &Command, given: &[(String, String)]) -> Vec<(String, String)> {
    given
        .iter()
        .filter(|(name, _)| {
            command
                .params
                .iter()
                .any(|param| param.flag && param.name == *name)
        })
        .cloned()
        .collect()
}

fn with_flags(options: &[(String, String)], flags: &[(String, String)]) -> Vec<(String, String)> {
    let mut merged: Vec<(String, String)> = options
        .iter()
        .filter(|(name, _)| !flags.iter().any(|(given, _)| given == name))
        .cloned()
        .collect();
    merged.extend(flags.iter().cloned());
    merged
}

/// The run reads a build's install answers from its image's build record. The form shows them before the user presses Run.
/// A value that the user changed stays. The row of an answer that the record lacks goes back to its configured value.
fn fill_install(root: &Path, found: &Found, rows: &mut [Row], fields: &mut [Field]) {
    let installs = super::from_install(found);
    let Some(at) = rows.iter().position(|row| row.param.from_builds) else {
        return;
    };
    let target = fields[at].value();
    if installs.is_empty() || target.is_empty() || super::target::is_reference(&target) {
        return;
    }
    // If buildc cannot read the plan or run podman, then the rows keep their values. The run reports the failure.
    let Ok(resolved) = super::target::resolve(root, &target, false, false) else {
        return;
    };
    let (mut recorded, mut values) = (Vec::new(), Vec::new());
    super::target::take_answers(&installs, resolved.answers, &mut recorded, &mut values);
    for row in 0..rows.len() {
        let name = rows[row].param.name.clone();
        if rows[row].again || !rows[row].install || !untouched(&rows[row], &fields[row]) {
            continue;
        }
        let value = recorded
            .iter()
            .find(|(held, _)| *held == name)
            .map_or_else(|| rows[row].configured.clone(), |(_, value)| value.clone());
        rows[row].start = shown_value(&rows[row].edit, &value);
        fields[row] = field(&rows[row], &rows[row].start);
    }
}

fn untouched(row: &Row, field_at: &Field) -> bool {
    field_at.value() == field(row, &row.start).value()
}

fn fill_given(rows: &[Row], fields: &mut [Field], given: &[(String, String)]) {
    for (name, value) in given {
        for at in (0..rows.len()).filter(|at| rows[*at].param.name == *name) {
            fields[at] = field(&rows[at], &shown_value(&rows[at].edit, value));
        }
    }
}

fn leaf<'a>(found: &Found<'a>) -> &'a Command {
    found.path[found.path.len() - 1]
}

pub(super) struct Asked {
    pub(super) words: Vec<String>,
    pub(super) secrets: Vec<(String, String)>,
}

pub(super) fn ask(
    root: &Path,
    list: &List,
    found: &Found,
    given: &[(String, String)],
    prompt: &Prompt,
) -> Result<Asked, Error> {
    let command = leaf(found);
    let options = call_options(found);
    let flags_given = flags_of(command, given);
    let options_with_flags = with_flags(&options, &flags_given);
    let targets: Vec<String> = list.targets().iter().map(ToString::to_string).collect();
    let capabilities = capabilities_of(list);
    let mut rows = rows(found, &options, &options_with_flags, &targets, root);
    let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
    fill_given(&rows, &mut fields, given);
    masked_rows(&rows, &mut fields);
    refresh(found, &options, &capabilities, &mut rows, &mut fields);
    fill_install(root, found, &mut rows, &mut fields);
    let header: Vec<HeaderLine> = match command.description.is_empty() {
        true => Vec::new(),
        false => vec![HeaderLine::Section(command.description.clone())],
    };
    let mut visited = Vec::new();
    let mut start = 0;
    loop {
        let titled = headings(&rows, &visible_rows(command, &rows, &fields));
        let sections: Vec<(usize, &str)> = titled
            .iter()
            .map(|(at, heading)| (*at, heading.as_str()))
            .collect();
        match common::ui::form(
            &mut fields,
            &[copy::RUN, copy::CANCEL],
            |fields| blocked(&rows, fields),
            |_| Vec::new(),
            |fields| visible_rows(command, &rows, fields),
            copy::FORM_KEYS,
            &header,
            &sections,
            start,
            &mut visited,
        )? {
            Filled::Took(0) => {
                let visible = visible_rows(command, &rows, &fields);
                let mut words = words(&rows, &fields, &visible);
                words.extend(unshown(&rows, &visible, &flags_given));
                return Ok(Asked {
                    words,
                    secrets: typed(&rows, &fields),
                });
            }
            Filled::Changed(at) => {
                let value = fields[at].value();
                fields[at] = field(&rows[at], &value);
                masked_rows(&rows, &mut fields);
                refresh(found, &options, &capabilities, &mut rows, &mut fields);
                if rows[at].param.from_builds {
                    fill_install(root, found, &mut rows, &mut fields);
                }
                start = common::ui::reopen_at(at);
            }
            Filled::Opened(at) => {
                if let Some(path) = picked(root, &rows, &options_with_flags, at, prompt)? {
                    fields[at] = field(&rows[at], &path);
                }
                masked_rows(&rows, &mut fields);
                refresh(found, &options, &capabilities, &mut rows, &mut fields);
                start = at;
            }
            Filled::Table { .. } => {}
            Filled::Took(_) | Filled::Left => return Err(Error::Cancelled),
        }
    }
}

fn rows<'a>(
    found: &Found<'a>,
    options: &[(String, String)],
    options_with_flags: &[(String, String)],
    targets: &[String],
    root: &Path,
) -> Vec<Row<'a>> {
    let command = leaf(found);
    let mut rows: Vec<Row> = command
        .params
        .iter()
        .filter(|param| !fills_file_folder(command, param))
        .map(|param| {
            let picks_backend = picks_backend(command, param);
            let edit = match (&param.files, param.ty) {
                (_, OptType::Secret) => secret_edit(found, &param.name),
                (_, OptType::Password) => Edit::Password {
                    needs: needs_of(found, &param.name),
                },
                (Some(_), _) => Edit::Files,
                (None, OptType::Bool) => Edit::Toggle,
                (None, OptType::String | OptType::List) if param.from_builds => {
                    Edit::Choices(targets.to_vec())
                }
                (None, OptType::String | OptType::List) if picks_backend => {
                    Edit::Choices(backends(found, &param.name, &[], &[]))
                }
                (None, OptType::String | OptType::List) if !param.choices.is_empty() => {
                    Edit::Choices(param.choices.clone())
                }
                (None, OptType::String | OptType::List) => Edit::Text,
            };
            let start = match (param.flag, &param.files) {
                // A flag row starts from the value that `buildc.kdl` or the option's default gives. The call's own flag then reads as a change and reaches the command.
                (true, _) => options
                    .iter()
                    .find(|(name, _)| *name == param.name)
                    .map(|(_, value)| shown_value(&edit, value))
                    .unwrap_or_default(),
                (false, Some(files)) => only_file(root, files, options_with_flags),
                (false, None) if param.default.is_empty() && param.ty != OptType::Bool => {
                    String::new()
                }
                (false, None) => {
                    let value: Vec<String> = param.default.iter().map(super::shown).collect();
                    shown_value(&edit, &value.join(" "))
                }
            };
            Row {
                param,
                edit,
                written: start.clone(),
                configured: start.clone(),
                start,
                drives: !param.flag,
                chosen: None,
                again: false,
                install: super::from_install(found)
                    .iter()
                    .any(|option| option.name == param.name),
            }
        })
        .flat_map(|row| {
            let again = matches!(row.edit, Edit::Password { .. }).then(|| Row {
                param: row.param,
                edit: Edit::Password {
                    needs: needs_of(found, &row.param.name),
                },
                start: String::new(),
                drives: false,
                chosen: None,
                written: String::new(),
                again: true,
                configured: String::new(),
                install: false,
            });
            std::iter::once(row).chain(again)
        })
        .collect();
    let needed: Vec<String> = rows
        .iter()
        .filter_map(|row| match &row.edit {
            Edit::Secret { needs, .. } | Edit::Password { needs } => needs.clone(),
            Edit::Text | Edit::Choices(_) | Edit::Toggle | Edit::Files => None,
        })
        .collect();
    for row in &mut rows {
        row.drives |= needed.contains(&row.param.name);
    }
    in_group_order(&mut rows, |row| row.param);
    rows
}

fn headings(rows: &[Row], visible: &[usize]) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    for at in visible {
        if let Some(group) = &rows[*at].param.group {
            if !out.iter().any(|(_, held)| held == group) {
                out.push((*at, group.clone()));
            }
        }
    }
    out
}

fn needs_of(found: &Found, name: &str) -> Option<String> {
    found
        .path
        .iter()
        .flat_map(|command| &command.options)
        .chain(&found.enabled.plugin.options)
        .find(|option| option.name == name)
        .and_then(|option| option.needs.clone())
}

fn secret_edit(found: &Found, name: &str) -> Edit {
    Edit::Secret {
        variable: super::variable_of(found, name),
        needs: needs_of(found, name),
    }
}

fn waiting(needs: Option<&String>, rows: &[Row], fields: &[Field]) -> bool {
    needs.is_some_and(|needed| {
        rows.iter()
            .zip(fields)
            .any(|(row, field)| row.param.name == *needed && field.value().is_empty())
    })
}

fn masked_rows(rows: &[Row], fields: &mut [Field]) {
    for at in 0..rows.len() {
        if let Edit::Password { needs } = &rows[at].edit {
            let waiting = waiting(needs.as_ref(), rows, fields);
            let held = field(&rows[at], &fields[at].value()).placeholder(copy::NOT_SET);
            fields[at] = match waiting {
                true => held.disabled(),
                false => held,
            };
            continue;
        }
        let Edit::Secret { variable, needs } = &rows[at].edit else {
            continue;
        };
        let waiting = waiting(needs.as_ref(), rows, fields);
        let name = rows[at].param.name.as_str();
        let typed = fields[at].value();
        let held = match (std::env::var_os(variable).is_some(), waiting) {
            (true, _) => Field::secret(name, "").placeholder(copy::MASKED).disabled(),
            (false, true) => Field::secret(name, "")
                .placeholder(copy::NOT_SET)
                .disabled(),
            (false, false) => Field::secret(name, &typed).placeholder(copy::NOT_SET),
        };
        fields[at] = match rows[at].param.description.is_empty() {
            true => held,
            false => held.columns(vec![Cell::new(&rows[at].param.description)]),
        };
    }
}

fn typed(rows: &[Row], fields: &[Field]) -> Vec<(String, String)> {
    rows.iter()
        .zip(fields)
        .filter_map(|(row, field)| match &row.edit {
            Edit::Secret { variable, .. } => {
                Some((variable.clone(), field.value())).filter(|(_, value)| !value.is_empty())
            }
            Edit::Text | Edit::Choices(_) | Edit::Toggle | Edit::Files | Edit::Password { .. } => {
                None
            }
        })
        .collect()
}

fn fills_file_folder(command: &Command, param: &Param) -> bool {
    let placeholder = format!("{{{}}}", param.name);
    param.flag
        && command
            .params
            .iter()
            .filter_map(|other| other.files.as_ref())
            .any(|files| files.within.contains(&placeholder))
}

fn picks_backend(command: &Command, param: &Param) -> bool {
    param.flag
        && command
            .selections
            .iter()
            .any(|selection| selection.option == param.name)
}

fn first_serving<'c>(command: &'c Command, given: &[(String, String)]) -> Option<&'c str> {
    command
        .selections
        .iter()
        .find(|selection| selection.serves(given))
        .map(|selection| selection.option.as_str())
}

type BuildCapabilities = [(String, Vec<String>)];

fn capabilities_of(list: &List) -> Vec<(String, Vec<String>)> {
    list.targets()
        .into_iter()
        .filter_map(|target| {
            let image = list.images.iter().find(|image| image.id == target.image)?;
            Some((
                target.to_string(),
                image.capabilities().map(str::to_string).collect(),
            ))
        })
        .collect()
}

fn backends(
    found: &Found,
    option: &str,
    given: &[(String, String)],
    capabilities: &BuildCapabilities,
) -> Vec<String> {
    let command = leaf(found);
    let present = command
        .params
        .iter()
        .find(|param| param.from_builds)
        .and_then(|param| given.iter().find(|(name, _)| *name == param.name))
        .and_then(|(_, build)| capabilities.iter().find(|(held, _)| held == build))
        .map(|(_, present)| present.as_slice());
    found
        .enabled
        .plugin
        .children
        .iter()
        .filter(|child| {
            crate::plugin::serves_every(&command.selections, option, child)
                && command
                    .selections
                    .iter()
                    .filter(|selection| selection.option == option && selection.serves(given))
                    .all(|selection| crate::plugin::fits_call(selection, child, given).is_ok())
                && present.is_none_or(|present| crate::resolve::targets(&child.targets, present))
        })
        .map(|child| child.name.clone())
        .collect()
}

/// A backend row offers the backends that accept the call's arguments.
/// It starts at the backend that would serve the call.
/// An untouched row then adds no flag.
fn refresh(
    found: &Found,
    options: &[(String, String)],
    capabilities: &BuildCapabilities,
    rows: &mut [Row],
    fields: &mut [Field],
) {
    let command = leaf(found);
    let given = argument_values(rows, fields);
    let value_of = |name: &str| {
        options
            .iter()
            .find(|(held, _)| held == name)
            .map(|(_, value)| value.clone())
            .filter(|value| !value.is_empty())
    };
    for at in 0..rows.len() {
        if !picks_backend(command, rows[at].param) {
            continue;
        }
        let name = rows[at].param.name.clone();
        let serving = value_of(&name).or_else(|| {
            command
                .selections
                .iter()
                .filter(|selection| selection.option != name && selection.serves(&given))
                .find_map(|selection| value_of(&selection.option))
        });
        let listed = backends(found, &name, &given, capabilities);
        let shown = fields[at].value();
        if shown != rows[at].written {
            rows[at].chosen = (shown != rows[at].start).then_some(shown);
        }
        rows[at].edit = Edit::Choices(listed.clone());
        rows[at].start = serving
            .filter(|value| listed.contains(value))
            .unwrap_or_default();
        let value = rows[at]
            .chosen
            .clone()
            .filter(|chosen| listed.contains(chosen))
            .unwrap_or_else(|| rows[at].start.clone());
        fields[at] = field(&rows[at], &value);
        rows[at].written = value;
    }
}

fn shown_value(edit: &Edit, value: &str) -> String {
    match edit {
        Edit::Toggle => match matches!(value, "1" | "true") {
            true => copy::ON.to_string(),
            false => copy::OFF.to_string(),
        },
        Edit::Text
        | Edit::Choices(_)
        | Edit::Files
        | Edit::Secret { .. }
        | Edit::Password { .. } => value.to_string(),
    }
}

fn only_file(root: &Path, files: &crate::plugin::Files, options: &[(String, String)]) -> String {
    let found = listed(root, files, options);
    match found.as_slice() {
        [one] => one.clone(),
        _ => String::new(),
    }
}

fn listed(root: &Path, files: &crate::plugin::Files, options: &[(String, String)]) -> Vec<String> {
    folder_of(files, options)
        .and_then(|folder| listing(root, Path::new(&folder), &files.patterns))
        .map(|found| found.into_iter().map(|(_, shown)| shown).collect())
        // A folder that cannot be read lists no file in the form. The call reports the failure when it runs.
        .unwrap_or_default()
}

fn field(row: &Row, value: &str) -> Field {
    let name = row.param.name.as_str();
    let text: fn(&str, &str) -> Field = match row.drives {
        true => Field::text_change,
        false => Field::text,
    };
    let pick: fn(&str, Vec<Choice>, Option<usize>) -> Field = match row.drives {
        true => Field::pick_change,
        false => Field::pick,
    };
    let field = match &row.edit {
        Edit::Text => text(name, value).placeholder(copy::NOT_SET),
        Edit::Files => Field::action(name, value).placeholder(copy::NOT_SET),
        Edit::Secret { .. } => Field::secret(name, value),
        Edit::Password { .. } if row.again => {
            let again = Field::secret(&copy::again(name), value).again();
            return again.optional();
        }
        Edit::Password { .. } => Field::secret(name, value),
        Edit::Toggle => pick(
            name,
            vec![Choice::new(copy::ON, ""), Choice::new(copy::OFF, "")],
            Some(usize::from(value != copy::ON)),
        ),
        Edit::Choices(listed) => pick(
            name,
            listed
                .iter()
                .map(|choice| Choice::new(choice, ""))
                .collect(),
            listed.iter().position(|choice| choice == value),
        )
        .placeholder(copy::NOT_SET),
    };
    let field = match row.param.description.is_empty() {
        true => field,
        false => field.columns(vec![Cell::new(&row.param.description)]),
    };
    match row.param.flag {
        true => field.optional(),
        false => field,
    }
}

fn blocked(rows: &[Row], fields: &[Field]) -> Option<String> {
    rows.iter()
        .zip(fields)
        .find(|(row, field)| !row.param.flag && field.value().is_empty())
        .map(|(row, _)| copy::needs_value(&row.param.name))
}

fn argument_values(rows: &[Row], fields: &[Field]) -> Vec<(String, String)> {
    rows.iter()
        .zip(fields)
        .filter(|(row, _)| !row.param.flag)
        .map(|(row, field)| (row.param.name.clone(), word(row, &field.value())))
        .collect()
}

/// The first serving node's option sets the backend of this call whatever the later options hold.
/// A row for a later option would only repeat that choice.
fn visible_rows(command: &Command, rows: &[Row], fields: &[Field]) -> Vec<usize> {
    let given = argument_values(rows, fields);
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            !picks_backend(command, row.param)
                || first_serving(command, &given) == Some(row.param.name.as_str())
        })
        .map(|(at, _)| at)
        .collect()
}

fn word(row: &Row, value: &str) -> String {
    match row.edit {
        Edit::Toggle => (value == copy::ON).to_string(),
        Edit::Text
        | Edit::Choices(_)
        | Edit::Files
        | Edit::Secret { .. }
        | Edit::Password { .. } => value.to_string(),
    }
}

fn words(rows: &[Row], fields: &[Field], visible: &[usize]) -> Vec<String> {
    let mut out = Vec::new();
    for at in visible {
        let (row, value) = (&rows[*at], fields[*at].value());
        let name = &row.param.name;
        match (row.param.flag, &row.edit) {
            (_, Edit::Secret { .. }) => {}
            _ if row.again => {}
            (false, _) => out.push(word(row, &value)),
            // An untouched flag adds no word. An option left unset then stays unset and takes no empty value.
            (true, _) if untouched(row, &fields[*at]) => {}
            // A cleared install row leaves the answer to the target's build record.
            (true, _) if row.install && value.is_empty() => {}
            (true, Edit::Toggle) if value == copy::ON => out.push(format!("--{name}")),
            (true, Edit::Toggle) => out.push(format!("--no-{name}")),
            (true, _) => out.push(format!("--{name}={value}")),
        }
    }
    out
}

fn unshown(rows: &[Row], visible: &[usize], given: &[(String, String)]) -> Vec<String> {
    given
        .iter()
        .filter(|(name, _)| !visible.iter().any(|at| rows[*at].param.name == *name))
        .map(|(name, value)| match value.as_str() {
            "true" if is_bool(rows, name) => format!("--{name}"),
            "false" if is_bool(rows, name) => format!("--no-{name}"),
            _ => format!("--{name}={value}"),
        })
        .collect()
}

fn is_bool(rows: &[Row], name: &str) -> bool {
    rows.iter()
        .any(|row| row.param.name == name && row.param.ty == OptType::Bool)
}

fn picked(
    root: &Path,
    rows: &[Row],
    options: &[(String, String)],
    at: usize,
    prompt: &Prompt,
) -> Result<Option<String>, Error> {
    let Some(files) = &rows[at].param.files else {
        return Ok(None);
    };
    let found = listed(root, files, options);
    if found.is_empty() {
        return Ok(None);
    }
    let choices: Vec<Choice> = found.iter().map(|path| Choice::new(path, "")).collect();
    Ok(prompt
        .choose(&rows[at].param.name, &choices)?
        .map(|chosen| found[chosen].clone()))
}

#[cfg(test)]
mod tests {
    use super::{field, rows, visible_rows, words};
    use crate::model::options::OptType;
    use crate::plugin::command::{find, Found};
    use crate::plugin::{probe, Access, Command, Enabled, Files, Param, Selection};
    use common::prompt::Prompt;
    use common::ui::Field;

    fn param(name: &str, flag: bool, ty: OptType, description: &str) -> Param {
        Param {
            name: name.into(),
            flag,
            ty,
            description: description.into(),
            default: Vec::new(),
            choices: Vec::new(),
            from_builds: false,
            reference: false,
            files: None,
            group: None,
        }
    }

    fn vm() -> Enabled {
        let mut image = param(
            "image",
            false,
            OptType::String,
            "The disk image file, or the build whose disk image boots",
        );
        image.files = Some(Files {
            within: "{dir}".into(),
            patterns: vec!["*.qcow2".into(), "*.raw".into()],
        });
        let run = Command {
            name: "run".into(),
            description: "boot a disk image in a virtual machine".into(),
            exec: None,
            params: vec![
                image,
                param(
                    "boot",
                    true,
                    OptType::String,
                    "The backend that boots a disk image",
                ),
                param(
                    "dir",
                    true,
                    OptType::String,
                    "The folder that holds the disk images",
                ),
                param(
                    "ram",
                    true,
                    OptType::String,
                    "Memory for the virtual machine",
                ),
                param(
                    "gpu",
                    true,
                    OptType::Bool,
                    "Whether the viewer renders with the host GPU",
                ),
                param(
                    "user",
                    true,
                    OptType::String,
                    "The account to log in to the virtual machine with",
                ),
                param(
                    "password",
                    true,
                    OptType::Secret,
                    "The password of the account that user names",
                ),
            ],
            options: Vec::new(),
            env_names: Vec::new(),
            from_install: Vec::new(),
            selections: vec![Selection {
                option: "boot".into(),
                when: Vec::new(),
                settings: Vec::new(),
                span: crate::diag::Span::default(),
                ..Selection::default()
            }],
            commands: Vec::new(),
            ..Command::default()
        };
        let mut run = run;
        for param in &mut run.params {
            param.group = match param.name.as_str() {
                "ram" | "gpu" => Some("Virtual machine".into()),
                "user" | "password" => Some("Login".into()),
                _ => None,
            };
        }
        let mut plugin = probe(Access::default(), false);
        plugin.name = "vm".into();
        plugin.options = vec![crate::model::options::Opt {
            name: "password".into(),
            ty: OptType::Secret,
            description: String::new(),
            default: vec![crate::model::options::Value::Null],
            choices: Vec::new(),
            span: crate::diag::Span::default(),
            renovate: None,
            needs: Some("user".into()),
            group: None,
        }];
        // No environment sets this variable. The password row then waits for the option user.
        plugin.env_names = vec![("password".into(), "BUILDC_TEST_VM_PASSWORD".into())];
        plugin.commands = vec![Command {
            name: "vm".into(),
            description: String::new(),
            exec: None,
            params: Vec::new(),
            options: Vec::new(),
            env_names: Vec::new(),
            from_install: Vec::new(),
            selections: Vec::new(),
            commands: vec![run],
            ..Command::default()
        }];
        for name in ["qemu", "vmspawn"] {
            let mut child = probe(Access::default(), false);
            child.name = name.into();
            plugin.children.push(child);
        }
        Enabled {
            plugin,
            library: None,
            pin: None,
            revision: None,
            env: Vec::new(),
            options: Vec::new(),
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: Vec::new(),
        }
    }

    fn disk() -> Enabled {
        let typed = |name: &str, when: Option<&str>| Selection {
            option: name.into(),
            when: when
                .map(|value| vec![("type".to_string(), value.to_string())])
                .unwrap_or_default(),
            settings: vec![crate::model::options::Setting {
                name: "type".into(),
                values: vec![crate::model::options::Value::String("{type}".into())],
                removes: Vec::new(),
                backend_library: None,
                span: crate::diag::Span::default(),
            }],
            span: crate::diag::Span::default(),
            ..Selection::default()
        };
        let mut kind = param("type", false, OptType::String, "The disk image to build");
        kind.choices = vec!["qcow2".into(), "raw".into(), "iso".into()];
        kind.default = vec![crate::model::options::Value::String("qcow2".into())];
        let mut target = param("target", false, OptType::String, "The build to write");
        target.from_builds = true;
        let build = Command {
            name: "build".into(),
            description: "write the disk image for the target under out/".into(),
            exec: None,
            params: vec![
                kind,
                target,
                param(
                    "builder",
                    true,
                    OptType::String,
                    "The backend that builds the disk image",
                ),
                param(
                    "qcow2",
                    true,
                    OptType::String,
                    "The backend that builds a qcow2 image",
                ),
                param(
                    "iso",
                    true,
                    OptType::String,
                    "The backend that builds an installer ISO",
                ),
            ],
            options: Vec::new(),
            env_names: Vec::new(),
            from_install: Vec::new(),
            selections: vec![
                typed("builder", None),
                typed("qcow2", Some("qcow2")),
                typed("iso", Some("iso")),
            ],
            commands: Vec::new(),
            ..Command::default()
        };
        let mut plugin = probe(Access::default(), false);
        plugin.name = "disk".into();
        plugin.commands = vec![Command {
            name: "disk".into(),
            description: String::new(),
            exec: None,
            params: Vec::new(),
            options: Vec::new(),
            env_names: Vec::new(),
            from_install: Vec::new(),
            selections: Vec::new(),
            commands: vec![build],
            ..Command::default()
        }];
        // `bootc` builds no installer ISO.
        // Only `image-builder` then accepts `type` `iso`.
        for (name, types) in [
            ("bootc", &["qcow2", "raw"][..]),
            ("image-builder", &["qcow2", "raw", "iso"][..]),
        ] {
            let mut child = probe(Access::default(), false);
            child.name = name.into();
            let kind = crate::model::options::Opt {
                name: "type".into(),
                ty: OptType::String,
                description: String::new(),
                default: Vec::new(),
                choices: types.iter().map(|kind| kind.to_string()).collect(),
                span: crate::diag::Span::default(),
                renovate: None,
                needs: None,
                group: None,
            };
            crate::plugin::takes(&mut child, vec![kind], Vec::new());
            plugin.children.push(child);
        }
        let mut enabled = vm();
        enabled.plugin = plugin;
        enabled
    }

    #[test]
    fn the_disk_form_keeps_one_backend_row_that_offers_the_backends_of_its_type() {
        use crate::screen_tests::{assert_screen, screen};
        use common::ui::testing::{FormFrame, FormMode};
        let root = repository();
        let plugins = [disk()];
        let said = words_of("disk build");
        let found = find(&plugins, &said).unwrap();
        let options: Vec<(String, String)> = [("qcow2", "bootc"), ("iso", "image-builder")]
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let targets = ["deb".to_string(), "fedora".to_string()];
        let mut rows = rows(&found, &options, &options, &targets, &root);
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        let kind = rows
            .iter()
            .position(|row| row.param.name == "type")
            .unwrap();
        let builder = rows
            .iter()
            .position(|row| row.param.name == "builder")
            .unwrap();
        let drawn = |rows: &[super::Row], fields: &[Field], name: &str| {
            let command = found.path[1];
            let visible = visible_rows(command, rows, fields);
            let header = [common::ui::HeaderLine::Section(command.description.clone())];
            let actions = [crate::copy::RUN, crate::copy::CANCEL];
            let frame = FormFrame {
                fields,
                visible: &visible,
                cursor: 0,
                button: 0,
                mode: &FormMode::Rows,
                actions: &actions,
                blocked: None,
                tried: false,
                keys: crate::copy::FORM_KEYS,
                header: &header,
                sections: &[],
            };
            let names: Vec<&str> = visible
                .iter()
                .map(|at| rows[*at].param.name.as_str())
                .collect();
            (
                names.join(" "),
                words(rows, fields, &visible),
                assert_screen(name, frame.render(&screen())),
            )
        };

        super::refresh(&found, &options, &[], &mut rows, &mut fields);
        let builder_choices = match &rows[builder].edit {
            super::Edit::Choices(listed) => listed.clone(),
            _ => Vec::new(),
        };
        let (qcow2_rows, qcow2_words, qcow2_screen) =
            drawn(&rows, &fields, "plugin-disk-form-qcow2");
        let qcow2_builder = fields[builder].value();

        fields[kind] = field(&rows[kind], "iso");
        super::refresh(&found, &options, &[], &mut rows, &mut fields);
        let iso_choices = match &rows[builder].edit {
            super::Edit::Choices(listed) => listed.clone(),
            _ => Vec::new(),
        };
        let iso_builder = fields[builder].value();
        let (iso_rows, iso_words, iso_screen) = drawn(&rows, &fields, "plugin-disk-form-iso");
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(qcow2_rows, "type target builder");
        assert_eq!(qcow2_builder, "bootc");
        assert_eq!(builder_choices, ["bootc", "image-builder"]);
        assert_eq!(qcow2_words, ["qcow2", ""]);
        assert!(!qcow2_screen.contains("iso"), "{qcow2_screen}");
        assert_eq!(iso_rows, "type target builder");
        assert_eq!(iso_builder, "image-builder");
        assert_eq!(iso_choices, ["image-builder"]);
        assert_eq!(iso_words, ["iso", ""]);
        assert!(
            iso_screen.contains("builder  image-builder"),
            "{iso_screen}"
        );
    }

    #[test]
    fn a_picked_backend_is_sent_and_comes_back_when_its_type_returns() {
        let root = repository();
        let plugins = [disk()];
        let said = words_of("disk build");
        let found = find(&plugins, &said).unwrap();
        let options: Vec<(String, String)> = [("qcow2", "bootc"), ("iso", "image-builder")]
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let mut rows = rows(&found, &options, &options, &[], &root);
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        super::refresh(&found, &options, &[], &mut rows, &mut fields);
        let kind = rows
            .iter()
            .position(|row| row.param.name == "type")
            .unwrap();
        let builder = rows
            .iter()
            .position(|row| row.param.name == "builder")
            .unwrap();
        let set_type = |rows: &mut Vec<super::Row>, fields: &mut Vec<Field>, value: &str| {
            fields[kind] = field(&rows[kind], value);
            super::refresh(&found, &options, &[], rows, fields);
            fields[builder].value()
        };

        fields[builder] = field(&rows[builder], "image-builder");
        let sent = words(&rows, &fields, &visible_rows(found.path[1], &rows, &fields));
        let through_iso = set_type(&mut rows, &mut fields, "iso");
        let back = set_type(&mut rows, &mut fields, "qcow2");

        fields[builder] = field(&rows[builder], "bootc");
        let unoffered = set_type(&mut rows, &mut fields, "iso");
        let restored = set_type(&mut rows, &mut fields, "qcow2");
        std::fs::remove_dir_all(&root).unwrap();

        assert!(
            sent.contains(&"--builder=image-builder".to_string()),
            "{sent:?}"
        );
        assert_eq!(through_iso, "image-builder");
        assert_eq!(back, "image-builder");
        assert_eq!(unoffered, "image-builder");
        assert_eq!(restored, "bootc");
    }

    #[test]
    fn a_backend_row_offers_only_the_backends_that_serve_the_chosen_build() {
        let root = repository();
        let mut enabled = disk();
        enabled.plugin.children[1].targets = vec!["lineage/fedora".to_string()];
        let plugins = [enabled];
        let said = words_of("disk build");
        let found = find(&plugins, &said).unwrap();
        let options: Vec<(String, String)> = Vec::new();
        let capabilities = [
            ("fedora".to_string(), vec!["lineage/fedora".to_string()]),
            ("deb".to_string(), vec!["lineage/debian".to_string()]),
        ];
        let builds = ["fedora".to_string(), "deb".to_string()];
        let mut rows = rows(&found, &options, &options, &builds, &root);
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        let at = |name: &str| rows.iter().position(|row| row.param.name == name).unwrap();
        let (target, builder) = (at("target"), at("builder"));
        let mut offered = |build: &str| {
            fields[target] = field(&rows[target], build);
            super::refresh(&found, &options, &capabilities, &mut rows, &mut fields);
            match &rows[builder].edit {
                super::Edit::Choices(listed) => listed.clone(),
                _ => panic!("the builder row offers choices"),
            }
        };
        let for_fedora = offered("fedora");
        let for_deb = offered("deb");
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(for_fedora, ["bootc", "image-builder"]);
        assert_eq!(for_deb, ["bootc"]);
    }

    fn options() -> Vec<(String, String)> {
        [
            ("boot", "qemu"),
            ("dir", "out/"),
            ("ram", "16G"),
            ("gpu", "0"),
        ]
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
    }

    fn repository() -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("buildc-plugin-form-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("out/web")).unwrap();
        std::fs::write(root.join("out/web/disk.qcow2"), "").unwrap();
        root
    }

    fn words_of(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn a_bare_call_opens_the_form_with_each_value_and_its_description() {
        use crate::screen_tests::{assert_screen, screen};
        use common::ui::testing::{FormFrame, FormMode};
        let root = repository();
        let plugins = [vm()];
        let said = words_of("vm run");
        let found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &root);
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        super::masked_rows(&rows, &mut fields);
        let visible = visible_rows(found.path[1], &rows, &fields);
        let header = [common::ui::HeaderLine::Section(
            found.path[1].description.clone(),
        )];
        let actions = [crate::copy::RUN, crate::copy::CANCEL];
        let titled = super::headings(&rows, &visible);
        let sections: Vec<(usize, &str)> = titled
            .iter()
            .map(|(at, heading)| (*at, heading.as_str()))
            .collect();
        let frame = FormFrame {
            fields: &fields,
            visible: &visible,
            cursor: 0,
            button: 0,
            mode: &FormMode::Rows,
            actions: &actions,
            blocked: None,
            tried: false,
            keys: crate::copy::FORM_KEYS,
            header: &header,
            sections: &sections,
        };
        let drawn = assert_screen("plugin-command-form", frame.render(&screen()));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(drawn.contains("out/web/disk.qcow2"), "{drawn}");
        assert!(drawn.contains("Memory for the virtual machine"), "{drawn}");
        assert!(!drawn.contains("default"), "{drawn}");
        assert!(!drawn.contains("dir "), "{drawn}");
    }

    #[test]
    fn only_a_row_that_drives_another_redraws_and_an_untouched_row_sends_no_flag() {
        let root = repository();
        let mut plugins = [vm()];
        let said = words_of("vm run");
        let redraws = |rows: &[super::Row], fields: &[Field], name: &str| {
            let at = rows.iter().position(|row| row.param.name == name).unwrap();
            match fields[at].kind {
                common::ui::Kind::Text { change, .. } => change,
                _ => panic!("`{name}` is a text row"),
            }
        };

        let found = find(&plugins, &said).unwrap();
        let unset: Vec<(String, String)> = options()
            .into_iter()
            .filter(|(name, _)| name != "boot")
            .collect();
        let rows_unset = rows(&found, &unset, &unset, &[], &root);
        let fields: Vec<Field> = rows_unset
            .iter()
            .map(|row| field(row, &row.start))
            .collect();
        let visible = visible_rows(found.path[1], &rows_unset, &fields);
        let said_unset = words(&rows_unset, &fields, &visible);
        let boot = rows_unset
            .iter()
            .position(|row| row.param.name == "boot")
            .unwrap();
        let boot_shown = fields[boot].value();
        let ram = redraws(&rows_unset, &fields, "ram");
        let user = redraws(&rows_unset, &fields, "user");

        // The path climbs out of the repository and back into the same folder. The files exist there and only the folder check keeps them out of the row.
        let outside = format!("../{}/out/", root.file_name().unwrap().to_string_lossy());
        let escaped: Vec<(String, String)> = options()
            .into_iter()
            .map(|(name, value)| match name.as_str() {
                "dir" => (name, outside.clone()),
                _ => (name, value),
            })
            .collect();
        let rows_escaped = rows(&found, &escaped, &escaped, &[], &root);
        let image = rows_escaped
            .iter()
            .find(|row| row.param.name == "image")
            .map(|row| row.start.clone());

        plugins[0]
            .plugin
            .children
            .retain(|child| child.name == "qemu");
        let found = find(&plugins, &said).unwrap();
        let mut rows_single = rows(&found, &options(), &options(), &[], &root);
        let mut fields: Vec<Field> = rows_single
            .iter()
            .map(|row| field(row, &row.start))
            .collect();
        super::refresh(&found, &options(), &[], &mut rows_single, &mut fields);
        let single_boot = rows_single
            .iter()
            .position(|row| row.param.name == "boot")
            .filter(|at| visible_rows(found.path[1], &rows_single, &fields).contains(at))
            .map(|at| fields[at].value());
        std::fs::remove_dir_all(&root).unwrap();

        assert!(!ram);
        assert!(user);
        assert_eq!(boot_shown, "");
        assert!(
            said_unset.iter().all(|word| !word.starts_with("--boot")),
            "{said_unset:?}"
        );
        assert_eq!(image, Some(String::new()));
        assert_eq!(single_boot.as_deref(), Some("qemu"));
    }

    #[test]
    fn each_row_edits_by_its_kind_and_the_form_turns_its_values_into_a_call() {
        let root = repository();
        std::fs::create_dir_all(root.join("out/db")).unwrap();
        std::fs::write(root.join("out/db/disk.qcow2"), "").unwrap();
        let mut enabled = vm();
        let run = &mut enabled.plugin.commands[0].commands[0];
        let mut target = param("target", false, OptType::String, "The build");
        target.from_builds = true;
        let mut size = param("size", false, OptType::String, "The disk size");
        size.default = vec![crate::model::options::Value::String("20G".into())];
        let mut format = param("format", true, OptType::String, "The disk format");
        format.choices = vec!["qcow2".into(), "raw".into()];
        let fresh = param(
            "fresh",
            false,
            OptType::Bool,
            "Whether the disk starts empty",
        );
        run.params.extend([target, size, format, fresh]);
        run.selections[0].when = vec![("target".into(), "web".into())];
        let plugins = [enabled];
        let said = words_of("vm run");
        let found = find(&plugins, &said).unwrap();
        let targets = ["web".to_string(), "db".to_string()];
        let rows = rows(&found, &options(), &options(), &targets, &root);
        let at = |name: &str| rows.iter().position(|row| row.param.name == name).unwrap();
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        super::masked_rows(&rows, &mut fields);

        let image_edit = matches!(rows[at("image")].edit, super::Edit::Files);
        let target_edit =
            matches!(&rows[at("target")].edit, super::Edit::Choices(listed) if listed == &targets);
        let boot_edit = matches!(&rows[at("boot")].edit, super::Edit::Choices(listed) if listed == &["qemu".to_string(), "vmspawn".to_string()]);
        let format_edit =
            matches!(&rows[at("format")].edit, super::Edit::Choices(listed) if listed.len() == 2);
        let gpu_edit = matches!(rows[at("gpu")].edit, super::Edit::Toggle);
        let size_start = rows[at("size")].start.clone();
        let target_start = rows[at("target")].start.clone();
        let image_start = rows[at("image")].start.clone();
        let blocked_empty = super::blocked(&rows, &fields);
        let before = visible_rows(found.path[1], &rows, &fields);
        let hidden = !before.contains(&at("boot")) && before.contains(&at("ram"));
        let fresh_start = rows[at("fresh")].start.clone();

        fields[at("target")] = field(&rows[at("target")], "web");
        let picked = super::picked(
            &root,
            &rows,
            &options(),
            at("image"),
            &Prompt::scripted(vec!["2".into()]),
        )
        .unwrap();
        fields[at("image")] = field(&rows[at("image")], picked.as_deref().unwrap_or_default());
        fields[at("gpu")] = field(&rows[at("gpu")], crate::copy::ON);
        let blocked_filled = super::blocked(&rows, &fields);
        let visible = visible_rows(found.path[1], &rows, &fields);
        let arguments = super::argument_values(&rows, &fields);
        let said = words(&rows, &fields, &visible);
        fields[at("gpu")] = field(&rows[at("gpu")], crate::copy::OFF);
        let unchanged = words(&rows, &fields, &visible);
        let mut on = options();
        on.retain(|(name, _)| name != "gpu");
        on.push(("gpu".into(), "1".into()));
        let rows_on = super::rows(&found, &on, &on, &targets, &root);
        let mut fields_on: Vec<Field> = rows_on.iter().map(|row| field(row, &row.start)).collect();
        let gpu_on = rows_on
            .iter()
            .position(|row| row.param.name == "gpu")
            .unwrap();
        fields_on[gpu_on] = field(&rows_on[gpu_on], crate::copy::OFF);
        let all: Vec<usize> = (0..rows_on.len()).collect();
        let turned_off = words(&rows_on, &fields_on, &all);
        std::fs::remove_dir_all(&root).unwrap();

        assert!(image_edit && target_edit && boot_edit && format_edit && gpu_edit);
        assert_eq!(size_start, "20G");
        assert_eq!(target_start, "");
        assert_eq!(image_start, "");
        assert!(blocked_empty.is_some_and(|said| said.contains("image")));
        assert!(hidden);
        assert_eq!(picked.as_deref(), Some("out/web/disk.qcow2"));
        assert_eq!(blocked_filled, None);
        assert!(visible.contains(&at("boot")));
        assert_eq!(
            arguments,
            [
                ("image".to_string(), "out/web/disk.qcow2".to_string()),
                ("target".to_string(), "web".to_string()),
                ("size".to_string(), "20G".to_string()),
                ("fresh".to_string(), "false".to_string()),
            ]
        );
        assert_eq!(fresh_start, crate::copy::OFF);
        assert_eq!(said, words_of("out/web/disk.qcow2 web 20G false --gpu"));
        assert_eq!(unchanged, words_of("out/web/disk.qcow2 web 20G false"));
        assert!(
            turned_off.contains(&"--no-gpu".to_string()),
            "{turned_off:?}"
        );
    }

    #[test]
    fn a_secret_row_waits_for_the_option_it_needs_and_never_leaves_as_a_word() {
        let root = repository();
        let plugins = [vm()];
        let said = words_of("vm run");
        let found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &root);
        std::fs::remove_dir_all(&root).unwrap();
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        super::masked_rows(&rows, &mut fields);
        let user = rows
            .iter()
            .position(|row| row.param.name == "user")
            .unwrap();
        let password = rows
            .iter()
            .position(|row| row.param.name == "password")
            .unwrap();
        assert!(fields[password].is_disabled());
        assert!(fields[password].value().is_empty());
        fields[user] = field(&rows[user], "ada");
        super::masked_rows(&rows, &mut fields);
        assert!(!fields[password].is_disabled());
        let common::ui::Kind::Secret { value, .. } = &mut fields[password].kind else {
            panic!("the password row takes no input once user holds a value");
        };
        value.push_str("hunter2");
        let visible = visible_rows(found.path[1], &rows, &fields);
        let said = words(&rows, &fields, &visible);
        assert!(
            said.iter().all(|word| !word.contains("hunter2")),
            "{said:?}"
        );
        assert_eq!(
            super::typed(&rows, &fields),
            [("BUILDC_TEST_VM_PASSWORD".to_string(), "hunter2".to_string())]
        );
    }

    #[test]
    fn the_form_runs_the_call_with_each_argument_and_each_changed_flag() {
        let root = repository();
        let plugins = [vm()];
        let said = words_of("vm run");
        let found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &root);
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        std::fs::remove_dir_all(&root).unwrap();
        let visible = visible_rows(found.path[1], &rows, &fields);
        assert_eq!(words(&rows, &fields, &visible), ["out/web/disk.qcow2"]);
        let at = |name: &str| rows.iter().position(|row| row.param.name == name).unwrap();
        fields[at("ram")] = field(&rows[at("ram")], "32G");
        fields[at("gpu")] = field(&rows[at("gpu")], crate::copy::ON);
        fields[at("boot")] = field(&rows[at("boot")], "vmspawn");
        assert_eq!(
            words(&rows, &fields, &visible),
            ["out/web/disk.qcow2", "--boot=vmspawn", "--ram=32G", "--gpu"]
        );
    }

    #[test]
    fn each_group_follows_the_options_outside_one_under_its_heading() {
        let root = repository();
        let plugins = [vm()];
        let said = words_of("vm run");
        let found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &root);
        std::fs::remove_dir_all(&root).unwrap();
        let order: Vec<&str> = rows.iter().map(|row| row.param.name.as_str()).collect();
        assert_eq!(order, ["image", "boot", "ram", "gpu", "user", "password"]);
        let visible: Vec<usize> = (0..rows.len()).collect();
        assert_eq!(
            super::headings(&rows, &visible),
            [(2, "Virtual machine".to_string()), (4, "Login".to_string())]
        );
        let help = crate::plugin::command::usage(&found, &[]);
        assert!(
            help.find("Virtual machine:") < help.find("Login:"),
            "{help}"
        );
    }

    #[test]
    fn a_secret_option_is_never_a_flag() {
        let plugins = [vm()];
        let said = words_of("vm run --password=hunter2");
        let found = find(&plugins, &said).unwrap();
        let Err(refused) = crate::plugin::command::parsed(&found, "vm run") else {
            panic!("a secret was read from the command line");
        };
        assert!(
            refused.message().contains("does not take `--password`"),
            "{}",
            refused.message()
        );
        assert!(!crate::plugin::command::shape(found.path[1]).contains("password"));
    }

    #[test]
    fn a_call_opens_the_form_unless_it_gives_every_row() {
        let plugins = [vm()];
        for call in ["vm run", "vm run out/web/disk.qcow2", "vm run --ram=32G"] {
            let said = words_of(call);
            let found: Found = find(&plugins, &said).unwrap();
            assert!(super::leaves_a_row(&found, |_, _| true).is_some(), "{call}");
        }
        let bare_words = words_of("vm run");
        let every = words_of("vm run out/web/disk.qcow2 --boot=qemu --ram=8G --no-gpu --user=core");
        let found: Found = find(&plugins, &every).unwrap();
        assert!(
            std::env::var_os("BUILDC_TEST_VM_PASSWORD").is_none(),
            "the case needs the fixture's secret unset"
        );
        assert!(super::leaves_a_row(&found, |_, _| true).is_some());
        let typo = words_of("vm run --ram=32G");
        let found: Found = find(&plugins, &typo).unwrap();
        assert!(super::leaves_a_row(&found, |param, _| param.name != "ram").is_none());
        let mut unsecret = vm();
        unsecret.plugin.commands[0].commands[0]
            .params
            .retain(|param| param.name != "password");
        let unsecret = [unsecret];
        let found: Found = find(&unsecret, &every).unwrap();
        assert!(super::leaves_a_row(&found, |_, _| true).is_none());
        let mut plain = vm();
        plain.plugin.commands[0].commands[0].params.clear();
        let plain = [plain];
        let found: Found = find(&plain, &bare_words).unwrap();
        assert!(super::leaves_a_row(&found, |_, _| true).is_none());
    }

    #[test]
    fn a_password_takes_two_rows_and_reaches_the_call_as_one_flag() {
        let mut plugin = vm();
        plugin.plugin.commands[0].commands[0].params.push(param(
            "temp-pass",
            true,
            OptType::Password,
            "The temporary account's password",
        ));
        let plugins = [plugin];
        let said = words_of("vm run");
        let found: Found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &repository());
        let held: Vec<usize> = (0..rows.len())
            .filter(|at| rows[*at].param.name == "temp-pass")
            .collect();
        assert_eq!(held.len(), 2);
        assert!(!rows[held[0]].again && rows[held[1]].again);
        assert_eq!(field(&rows[held[1]], "").label, "temp-pass again");
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        fields[held[0]] = field(&rows[held[0]], "hunter2");
        fields[held[1]] = field(&rows[held[1]], "hunter2");
        let visible: Vec<usize> = (0..rows.len()).collect();
        let passed: Vec<String> = words(&rows, &fields, &visible)
            .into_iter()
            .filter(|word| word.contains("temp-pass"))
            .collect();
        assert_eq!(passed, ["--temp-pass=hunter2"]);
    }

    #[test]
    fn a_chosen_build_fills_its_install_answers_and_keeps_a_changed_value() {
        let root = crate::build::generated_fixture("form-install");
        let mut plugin = vm();
        let run = &mut plugin.plugin.commands[0].commands[0];
        let mut target = param("target", false, OptType::String, "The build");
        target.from_builds = true;
        run.params.push(target);
        for name in ["filesystem", "bootloader"] {
            run.params.push(param(name, true, OptType::String, ""));
            run.options.push(crate::model::options::Opt {
                name: name.into(),
                ty: OptType::String,
                description: String::new(),
                default: vec![crate::model::options::Value::Null],
                choices: Vec::new(),
                span: crate::diag::Span::default(),
                renovate: None,
                needs: None,
                group: None,
            });
            run.from_install.push(name.into());
        }
        let plugins = [plugin];
        let said = words_of("vm run");
        let found: Found = find(&plugins, &said).unwrap();
        let mut rows = rows(
            &found,
            &options(),
            &options(),
            &["workstation".to_string()],
            &root,
        );
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        let at = |name: &str| rows.iter().position(|row| row.param.name == name).unwrap();
        let (target, filesystem, bootloader) = (at("target"), at("filesystem"), at("bootloader"));
        fields[target] = field(&rows[target], "workstation");
        fields[bootloader] = field(&rows[bootloader], "systemd");
        crate::plugin::command::target::RECORD.set(Some(
            r#"{"install": {"filesystem": "ext4", "bootloader": "grub2"}}"#,
        ));
        super::fill_install(&root, &found, &mut rows, &mut fields);
        assert_eq!(fields[filesystem].value(), "ext4");
        assert_eq!(
            fields[bootloader].value(),
            "systemd",
            "the user's value stays"
        );
        let visible: Vec<usize> = (0..rows.len()).collect();
        let passed = words(&rows, &fields, &visible);
        assert!(
            !passed.iter().any(|word| word.starts_with("--filesystem")),
            "{passed:?}"
        );
        fields[filesystem] = field(&rows[filesystem], "");
        let cleared = words(&rows, &fields, &visible);
        assert!(
            !cleared.iter().any(|word| word.starts_with("--filesystem")),
            "{cleared:?}"
        );
        fields[filesystem] = field(&rows[filesystem], "ext4");
        crate::plugin::command::target::RECORD.set(Some(r#"{"install": {}}"#));
        super::fill_install(&root, &found, &mut rows, &mut fields);
        crate::plugin::command::target::RECORD.set(None);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            fields[filesystem].value(),
            "",
            "a record without the answer resets the row"
        );
    }

    #[test]
    fn a_call_that_leaves_only_the_backend_still_opens_the_form() {
        let mut unsecret = vm();
        unsecret.plugin.commands[0].commands[0]
            .params
            .retain(|param| param.name != "password");
        let plugins = [unsecret];
        let said = words_of("vm run out/web/disk.qcow2 --ram=8G --no-gpu --user=core");
        let found: Found = find(&plugins, &said).unwrap();
        assert!(super::leaves_a_row(&found, |_, _| true).is_some());
    }

    #[test]
    fn a_secret_that_the_environment_sets_counts_as_given() {
        let mut plugin = vm();
        // HOME stands in for a secret that the user set because every test run sets it.
        plugin.plugin.env_names = vec![("password".into(), "HOME".into())];
        let plugins = [plugin];
        let said = words_of("vm run out/web/disk.qcow2 --boot=qemu --ram=8G --no-gpu --user=core");
        let found: Found = find(&plugins, &said).unwrap();
        assert!(std::env::var_os("HOME").is_some());
        assert!(super::leaves_a_row(&found, |_, _| true).is_none());
    }

    #[test]
    fn the_call_flags_replace_the_configured_values_and_fill_their_rows() {
        let plugins = [vm()];
        let said = words_of("vm run --ram=32G");
        let found: Found = find(&plugins, &said).unwrap();
        let given = vec![
            ("image".to_string(), "out/web/disk.qcow2".to_string()),
            ("ram".to_string(), "32G".to_string()),
        ];
        let flags = super::flags_of(found.path[1], &given);
        assert_eq!(flags, [("ram".to_string(), "32G".to_string())]);
        let configured = vec![
            ("ram".to_string(), "8G".to_string()),
            ("dir".to_string(), "out/".to_string()),
        ];
        assert_eq!(
            super::with_flags(&configured, &flags),
            [
                ("dir".to_string(), "out/".to_string()),
                ("ram".to_string(), "32G".to_string())
            ]
        );
        let rows = rows(&found, &options(), &options(), &[], &repository());
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        super::fill_given(&rows, &mut fields, &given);
        let at = |name: &str| rows.iter().position(|row| row.param.name == name).unwrap();
        assert_eq!(fields[at("ram")].value(), "32G");
        assert_eq!(fields[at("image")].value(), "out/web/disk.qcow2");
    }

    #[test]
    fn a_hidden_bool_flag_reaches_the_call_as_its_flag_or_its_negation() {
        let plugins = [vm()];
        let said = words_of("vm run");
        let found: Found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &repository());
        let shown: Vec<usize> = (0..rows.len())
            .filter(|at| rows[*at].param.name != "gpu")
            .collect();
        let on = vec![("gpu".to_string(), "true".to_string())];
        let off = vec![("gpu".to_string(), "false".to_string())];
        assert_eq!(super::unshown(&rows, &shown, &on), ["--gpu"]);
        assert_eq!(super::unshown(&rows, &shown, &off), ["--no-gpu"]);
    }

    #[test]
    fn a_row_waits_while_the_option_it_needs_is_empty() {
        let plugins = [vm()];
        let said = words_of("vm run");
        let found: Found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &repository());
        let mut fields: Vec<Field> = rows.iter().map(|row| field(row, &row.start)).collect();
        let user = rows
            .iter()
            .position(|row| row.param.name == "user")
            .unwrap();
        let needed = "user".to_string();
        assert!(super::waiting(Some(&needed), &rows, &fields));
        fields[user] = field(&rows[user], "core");
        assert!(!super::waiting(Some(&needed), &rows, &fields));
        assert!(!super::waiting(None, &rows, &fields));
    }

    #[test]
    fn a_given_value_fills_its_row_and_a_given_flag_without_a_row_reaches_the_call() {
        let plugins = [vm()];
        let said = words_of("vm run --dir=images/ --ram=32G");
        let found: Found = find(&plugins, &said).unwrap();
        let rows = rows(&found, &options(), &options(), &[], &repository());
        let visible: Vec<usize> = (0..rows.len()).collect();
        let given = vec![
            ("dir".to_string(), "images/".to_string()),
            ("ram".to_string(), "32G".to_string()),
        ];
        assert_eq!(super::unshown(&rows, &visible, &given), ["--dir=images/"]);
    }

    #[test]
    fn each_build_carries_the_capabilities_of_its_own_image() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/repos/install-recipe");
        let list = crate::load(&root).list;
        let found = super::capabilities_of(&list);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "deb");
        assert!(
            found[0].1.contains(&"debian".to_string()),
            "{:?}",
            found[0].1
        );
    }
}
