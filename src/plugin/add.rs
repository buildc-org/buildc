use crate::copy;
use crate::create::Change;
use crate::error::Error;
use crate::layout;
use crate::model::image::List;
use crate::parse::declaration;
use crate::plugin::{container, Confinement, Enabled, Plugin};
use crate::provenance::repo_lock::short;
use crate::resolve::library::{own_library, plugin_source, shown, Unresolved};
use common::prompt::Prompt;
use common::ui::Choice;
use std::io::{BufRead, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Request {
    pub name: Option<String>,
    pub library: Option<String>,
    pub agree: bool,
}

pub struct CopyRequest {
    pub name: Option<String>,
    pub from: Option<String>,
}

pub struct Done {
    pub wrote: Vec<(PathBuf, Change)>,
    pub images: Vec<String>,
}

struct Offer {
    library: Option<String>,
    plugin: Plugin,
}

fn fetched_list(root: &Path) -> Result<List, Error> {
    let list = List::editable(root).map_err(|issues| Error::Operation(issues.plain()))?;
    crate::collection::fetch(root, &list.libraries).map_err(Error::Operation)?;
    // The list read before the fetch cannot see a plugin of a remote library when the cache does not hold the plugin yet.
    List::editable(root).map_err(|issues| Error::Operation(issues.plain()))
}

fn offers(list: &List) -> Vec<Offer> {
    list.resolver
        .plugin_manifests(list.schema_version, &list.repo_src)
        .into_iter()
        .map(|(library, plugin)| Offer { library, plugin })
        .collect()
}

fn choice(offer: &Offer, root_library: Option<&str>) -> Choice {
    Choice::new(
        offer.plugin.name.clone(),
        format!(
            "{}   {}",
            offer.plugin.description,
            offer
                .library
                .as_deref()
                .unwrap_or(own_library(root_library))
        ),
    )
}

fn enabled_names(list: &List) -> Vec<&str> {
    list.wanted_plugins
        .iter()
        .map(|want| want.name.as_str())
        .collect()
}

fn resolved(
    list: &List,
    name: &str,
    library: Option<&str>,
    prompt: &Prompt,
) -> Result<(Option<String>, PathBuf), Error> {
    let (library, dir) = match list.resolver.plugin(name, library) {
        Ok(found) => found,
        Err(Unresolved::Ambiguous(holders)) => {
            let options: Vec<Choice> = holders
                .iter()
                .map(|library| {
                    Choice::new(
                        plugin_source(library.as_deref(), list.root_library.as_deref()),
                        "",
                    )
                })
                .collect();
            let names: Vec<String> = holders
                .iter()
                .map(|library| plugin_source(library.as_deref(), list.root_library.as_deref()))
                .collect();
            let at = prompt
                .choose(&copy::which_plugin_library(name), &options)?
                .ok_or_else(|| {
                    format!(
                        "{} each hold plugin `{name}`; `--library <name>` names one",
                        crate::said(&names)
                    )
                })?;
            list.resolver
                .plugins()
                .into_iter()
                .find(|(library, dir)| *library == holders[at] && dir.ends_with(name))
                .ok_or_else(|| format!("plugin `{name}` is no longer readable"))?
        }
        Err(why) => {
            let (problem, _, help) = why.said(
                "plugin",
                layout::PLUGIN_FILE,
                name,
                Some(list.resolver.own_library()),
            );
            return Err(Error::Operation(format!("{problem}\n{help}")));
        }
    };
    revised(list, library, name, dir)
}

fn revised(
    list: &List,
    library: Option<String>,
    name: &str,
    dir: PathBuf,
) -> Result<(Option<String>, PathBuf), Error> {
    let (dir, _) = list
        .resolver
        .revise_plugin(library.as_deref(), name, dir)
        .map_err(Error::Operation)?;
    Ok((library, dir))
}

fn load(list: &List, dir: &Path) -> Result<Plugin, Error> {
    let mut issues = crate::diag::Issues::default();
    let plugin = crate::parse::plugin::load(dir, list.schema_version, &list.repo_src, &mut issues);
    match (plugin, issues.is_empty()) {
        (Some(plugin), true) => Ok(plugin),
        _ => Err(Error::Operation(format!(
            "{}buildc stops because the plugin has the problems above",
            issues.plain()
        ))),
    }
}

pub fn add(
    request: Request,
    root: &Path,
    prompt: &Prompt,
    say: crate::report::Say<'_>,
) -> Result<Done, Error> {
    let list = fetched_list(root)?;
    let taken = enabled_names(&list);
    if let Some(name) = request.name.as_deref().filter(|name| taken.contains(name)) {
        return Err(Error::Operation(format!(
            "`plugins` in buildc.kdl already enables `{name}`"
        )));
    }
    let (library, dir) = match &request.name {
        Some(name) => resolved(&list, name, request.library.as_deref(), prompt)?,
        None => {
            let mut offered: Vec<Offer> = offers(&list)
                .into_iter()
                .filter(|offer| !taken.contains(&offer.plugin.name.as_str()))
                .filter(|offer| {
                    request
                        .library
                        .as_deref()
                        .is_none_or(|name| offer.library.as_deref() == list.resolver.written(name))
                })
                .collect();
            if offered.is_empty() {
                return Err(Error::Operation(
                    "no declared library holds a plugin that buildc.kdl does not enable yet"
                        .to_string(),
                ));
            }
            let options: Vec<Choice> = offered
                .iter()
                .map(|offer| choice(offer, list.root_library.as_deref()))
                .collect();
            let at = prompt
                .choose(copy::WHICH_PLUGIN, &options)?
                .ok_or_else(|| {
                    "no plugin named; `buildc add plugin <name>` names one".to_string()
                })?;
            let offer = offered.swap_remove(at);
            revised(&list, offer.library, &offer.plugin.name, offer.plugin.dir)?
        }
    };
    let mut plugin = load(&list, &dir)?;
    let unresolved = super::resolve(&mut plugin);
    if !unresolved.is_empty() {
        return Err(Error::Operation(unresolved.join("\n")));
    }
    say(&asked(
        &plugin,
        library.as_deref(),
        list.root_library.as_deref(),
        Confinement::of_host(),
    ));
    if !request.agree {
        if !prompt.asks() {
            return Err(Error::Operation(format!(
                "enabling `{}` grants the access above; `--agree` agrees to it without a terminal",
                plugin.name
            )));
        }
        if !prompt.confirm_current(
            &copy::enable_plugin(&plugin.name),
            copy::YES,
            copy::NO,
            false,
        )? {
            return Err(Error::Cancelled);
        }
    }
    let written = library.as_deref().or(list.root_library.as_deref());
    let node = node(&plugin, written);
    let mut enabled = enable(root, &plugin.name, &node)?;
    enabled.plugin.pin(&plugin.locked_images());
    let mut wrote = vec![(
        PathBuf::from(layout::REPO_FILE),
        Change::Updated(format!("plugin `{}` enabled", plugin.name)),
    )];
    if let Some(change) =
        crate::provenance::repo_lock::record_plugin(root, &enabled).map_err(Error::Operation)?
    {
        wrote.push((PathBuf::from(crate::provenance::repo_lock::FILE), change));
    }
    Ok(Done {
        wrote,
        images: enabled.plugin.images(),
    })
}

fn asked(
    plugin: &Plugin,
    library: Option<&str>,
    root_library: Option<&str>,
    host: Confinement,
) -> String {
    let mut head = head(plugin, library, root_library);
    if !plugin.description.is_empty() {
        head.push_str(&format!("\n{}", plugin.description));
    }
    let members = members(plugin);
    if !members.is_empty() {
        head.push_str(&format!("\n\n{members}\n"));
    }
    let marked = listing(&[], &plugin.access_entries(), host);
    if marked.is_empty() {
        return format!("{head}\n{}\n\n", intro(plugin, false));
    }
    listed(&head, plugin, &marked, true)
}

fn head(plugin: &Plugin, library: Option<&str>, root_library: Option<&str>) -> String {
    format!(
        "{} {} from {}",
        plugin.name,
        plugin.version.as_deref().unwrap_or("with no version"),
        plugin_source(library, root_library)
    )
}

pub(crate) fn agree_moved(
    root: &Path,
    plugins: &[Enabled],
    followed: &[&str],
    agree: bool,
    hold_back: bool,
    prompt: &Prompt,
) -> Result<Vec<String>, Error> {
    let lock = crate::provenance::repo_lock::Lock::read(root);
    let host = Confinement::of_host();
    let mut asks = String::new();
    let mut names = Vec::new();
    let mut held_back = Vec::new();
    for enabled in plugins
        .iter()
        .filter(|enabled| followed.contains(&enabled.plugin.name.as_str()))
    {
        let (Some(library), Some(revision)) = (&enabled.library, &enabled.revision) else {
            continue;
        };
        let plugin = &enabled.plugin;
        let held = lock.plugin(Some(library), &plugin.name);
        let agreed = held.map_or(&[][..], |held| &held.access[..]);
        let marked = listing(agreed, &plugin.access_entries(), host);
        if marked.is_empty() {
            continue;
        }
        let whole = agreed.is_empty();
        let was = held
            .and_then(|held| held.remote.as_ref())
            .map(|remote| remote.commit.as_str())
            .filter(|commit| *commit != revision.commit);
        let head = match was {
            Some(was) => format!(
                "{name} has been updated from {} to {}. The permissions for plugin {name} have changed.",
                short(was),
                short(&revision.commit),
                name = plugin.name
            ),
            None => head(plugin, Some(library), None),
        };
        let removed = marked.iter().all(|entry| entry.mark == Mark::Removed);
        if removed {
            eprint!("warning: {}", listed(&head, plugin, &marked, whole));
        } else if hold_back {
            let head = match was {
                Some(was) => format!(
                    "{} has been updated from {} to {}. It stays at {} because it asks for access that buildc.lock.kdl does not record as agreed.",
                    plugin.name,
                    short(was),
                    short(&revision.commit),
                    short(was)
                ),
                None => format!(
                    "{} asks for access that buildc.lock.kdl does not record as agreed. It runs nothing until the user agrees.",
                    plugin.name
                ),
            };
            eprintln!(
                "warning: {}`buildc update plugin {}` shows the access and asks for agreement",
                listed(&head, plugin, &marked, whole),
                plugin.name
            );
            held_back.push(plugin.name.clone());
        } else {
            asks.push_str(&listed(&head, plugin, &marked, whole));
            names.push(format!("`{}`", plugin.name));
        }
    }
    if asks.is_empty() {
        return Ok(held_back);
    }
    print!("{asks}");
    if agree {
        return Ok(held_back);
    }
    if !prompt.asks() {
        return Err(Error::Operation(format!(
            "{} {} for the access above and buildc changed nothing; `--agree` agrees to it without a terminal",
            crate::said(&names),
            match names.len() {
                1 => "asks",
                _ => "ask",
            }
        )));
    }
    match prompt.confirm_current(copy::AGREE_MOVED, copy::YES, copy::NO, false)? {
        true => Ok(held_back),
        false => Err(Error::Cancelled),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Added,
    Modified,
    Removed,
}

impl Mark {
    fn shown(self) -> String {
        let (symbol, colour) = match self {
            Self::Added => ('+', 32),
            Self::Modified => ('~', 33),
            Self::Removed => ('-', 31),
        };
        match std::io::stdout().is_terminal() {
            true => format!("\x1b[{colour}m{symbol}\x1b[0m"),
            false => symbol.to_string(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Marked {
    mark: Mark,
    entry: String,
    was: Option<String>,
    root: bool,
    said: Option<String>,
}

fn kind(entry: &str) -> (&str, &str) {
    let (child, rest) = match entry.split_once(' ') {
        Some((head, rest)) if head.ends_with(':') => (head, rest),
        _ => ("", entry),
    };
    (child, rest.split_once(' ').map_or(rest, |(word, _)| word))
}

fn marked(agreed: &[String], now: &[String]) -> Vec<Marked> {
    let count = |list: &[String], entry: &str| {
        list.iter()
            .filter(|other| kind(other) == kind(entry))
            .count()
    };
    let root = |list: &[String], entry: &str| {
        let child = kind(entry).0;
        list.iter().any(|other| kind(other) == (child, "root"))
    };
    let mut out: Vec<Marked> = Vec::new();
    for entry in now.iter().filter(|entry| !agreed.contains(entry)) {
        // A pairing of an old entry with a new one is certain only when each list holds one entry of that kind.
        let was = agreed
            .iter()
            .find(|old| kind(old) == kind(entry) && !now.contains(old))
            .filter(|_| count(agreed, entry) == 1 && count(now, entry) == 1);
        out.push(Marked {
            mark: match was {
                Some(_) => Mark::Modified,
                None => Mark::Added,
            },
            entry: entry.clone(),
            was: was.cloned(),
            root: root(now, entry),
            said: None,
        });
    }
    for entry in agreed.iter().filter(|entry| !now.contains(entry)) {
        if !out.iter().any(|held| held.was.as_ref() == Some(entry)) {
            out.push(Marked {
                mark: Mark::Removed,
                entry: entry.clone(),
                was: None,
                root: root(agreed, entry),
                said: None,
            });
        }
    }
    grouped(&mut out);
    out
}

fn grouped(out: &mut [Marked]) {
    let mut groups: Vec<String> = Vec::new();
    for held in out.iter() {
        let child = kind(&held.entry).0;
        if !groups.iter().any(|seen| seen == child) {
            groups.push(child.to_string());
        }
    }
    out.sort_by_key(|held| {
        let child = kind(&held.entry).0;
        (
            !child.is_empty(),
            groups.iter().position(|seen| seen == child),
        )
    });
}

/// The lock never records a confinement row because the row depends on the host.
fn confined(agreed: &[String], now: &[String], host: Confinement) -> Vec<Marked> {
    let of = |list: &[String], child: &str| -> Vec<String> {
        list.iter()
            .filter(|entry| kind(entry).0 == child)
            .map(|entry| {
                entry
                    .strip_prefix(child)
                    .map_or(entry.as_str(), str::trim_start)
                    .to_string()
            })
            .collect()
    };
    let mut children: Vec<&str> = Vec::new();
    for entry in agreed.iter().chain(now) {
        let child = kind(entry).0;
        if !children.contains(&child) {
            children.push(child);
        }
    }
    let mut out = Vec::new();
    for child in children {
        let (before, after) = (of(agreed, child), of(now, child));
        let before: Vec<&str> = before.iter().map(String::as_str).collect();
        let after: Vec<&str> = after.iter().map(String::as_str).collect();
        let apparmor = |entries: &[&str]| match super::apparmor_refuses(entries) {
            true => vec!["use the image store as root".to_string()],
            false => Vec::new(),
        };
        let modules = [
            (
                host.selinux,
                "SELinux",
                "selinux off",
                super::selinux_refuses(&before),
                super::selinux_refuses(&after),
            ),
            (
                host.apparmor,
                "AppArmor",
                "apparmor off",
                apparmor(&before),
                apparmor(&after),
            ),
        ];
        for (active, module, word, before, after) in modules {
            let (mark, reasons) = match (before.is_empty(), after.is_empty()) {
                (true, false) => (Mark::Added, after),
                (false, true) => (Mark::Removed, before),
                _ => continue,
            };
            if !active {
                continue;
            }
            out.push(Marked {
                mark,
                entry: match child.is_empty() {
                    true => word.to_string(),
                    false => format!("{child} {word}"),
                },
                was: None,
                root: false,
                said: Some(format!(
                    "runs outside the host's {module} confinement. {module} does not let a confined container {}.",
                    either(&reasons)
                )),
            });
        }
    }
    out
}

fn either(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

fn listing(agreed: &[String], now: &[String], host: Confinement) -> Vec<Marked> {
    let mut out = marked(agreed, now);
    out.extend(confined(agreed, now, host));
    grouped(&mut out);
    out
}

fn cells(name: &str, marked: &[Marked]) -> Vec<(String, Mark, String, String)> {
    let mut rows = Vec::new();
    let mut last = None;
    for held in marked {
        let (child, _) = kind(&held.entry);
        let entry = held
            .entry
            .strip_prefix(child)
            .map_or(held.entry.as_str(), str::trim_start);
        let who = match (last == Some(child), child.is_empty()) {
            (true, _) => String::new(),
            (false, true) => name.to_string(),
            (false, false) => format!("{name}/{}", child.trim_end_matches(':')),
        };
        last = Some(child);
        let mut allows = held
            .said
            .clone()
            .unwrap_or_else(|| super::allows(entry, held.root));
        if let Some(was) = &held.was {
            let (_, word) = kind(was);
            let value = was
                .strip_prefix(child)
                .map_or(was.as_str(), str::trim_start)
                .strip_prefix(word)
                .map_or(was.as_str(), str::trim_start);
            allows.push_str(&format!(", in place of {value}"));
        }
        rows.push((who, held.mark, entry.to_string(), allows));
    }
    rows
}

pub(super) fn access_rows(plugin: &Plugin, host: Confinement) -> Vec<Vec<String>> {
    cells(&plugin.name, &listing(&[], &plugin.access_entries(), host))
        .into_iter()
        .map(|(who, _, entry, allows)| vec![who, entry, allows])
        .collect()
}

pub(super) fn intro(plugin: &Plugin, any: bool) -> String {
    let containers = std::iter::once(plugin)
        .chain(&plugin.children)
        .filter(|held| held.run.is_some())
        .count();
    let (noun, verb) = match containers > 1 {
        true => ("containers", "require"),
        false => ("container", "requires"),
    };
    match any {
        true => format!(
            "The {} plugin {noun} {verb} the following permissions:",
            plugin.name
        ),
        false => format!("The {} plugin {noun} {verb} no permissions.", plugin.name),
    }
}

fn listed(head: &str, plugin: &Plugin, marked: &[Marked], whole: bool) -> String {
    let rows = cells(&plugin.name, marked);
    let who = rows
        .iter()
        .map(|(who, ..)| who.len())
        .chain(["Container".len()])
        .max()
        .unwrap_or(0);
    let width = rows
        .iter()
        .map(|(_, _, entry, _)| entry.len())
        // The mark and its space take two columns under the Permission heading.
        .chain(["Permission".len() - 2])
        .max()
        .unwrap_or(0);
    let intro = match whole {
        true => format!("{}\n", intro(plugin, true)),
        false => String::new(),
    };
    let mut out = format!(
        "{head}\n{intro}\n  {:who$}   {:permission$}   Description\n",
        "Container",
        "Permission",
        permission = width + 2
    );
    for (name, mark, entry, allows) in &rows {
        out.push_str(&format!(
            "  {name:who$}   {} {entry:width$}   {allows}\n",
            mark.shown()
        ));
    }
    out.push('\n');
    out
}

fn members(plugin: &Plugin) -> String {
    let backends = plugin.backends();
    let about = |child: &Plugin| {
        let mut said: Vec<String> = Vec::new();
        let description = child.description.trim();
        if !description.is_empty() {
            said.push(match description.ends_with('.') {
                true => description.to_string(),
                false => format!("{description}."),
            });
        }
        let serves = plugin.serves(&child.name);
        if !serves.is_empty() {
            said.push(format!("Serves {}.", crate::said(&serves)));
        }
        if child.access.root {
            said.push("Requires root.".into());
        }
        if child.access.privileged {
            said.push(
                "Runs without the limits of its container and reaches every device of this host."
                    .into(),
            );
        }
        said.join(" ")
    };
    let mut blocks = Vec::new();
    for (title, backend) in [("Backends", true), ("Includes", false)] {
        let rows: Vec<(String, String)> = plugin
            .children
            .iter()
            .filter(|child| backends.contains(&child.name.as_str()) == backend)
            .map(|child| (format!("{}/{}", plugin.name, child.name), about(child)))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let width = rows.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
        let mut block = format!("{title}:");
        for (name, about) in rows {
            block.push_str(format!("\n  {name:width$}   {about}").trim_end());
        }
        blocks.push(block);
    }
    blocks.join("\n\n")
}

fn node(plugin: &Plugin, library: Option<&str>) -> String {
    let mut out = plugin.name.clone();
    if let Some(library) = library {
        out.push_str(&format!(" library={library:?}"));
    }
    if let Some(version) = &plugin.version {
        out.push_str(&format!(" version={version:?}"));
    }
    out
}

fn enable(root: &Path, name: &str, node: &str) -> Result<Enabled, Error> {
    let file = root.join(layout::REPO_FILE);
    let before = std::fs::read_to_string(&file)
        .map_err(|err| Error::Operation(format!("{}: {err}", file.display())))?;
    let (_, issues) = List::load(root);
    let had = issues.len();
    declaration::append(&file, &["plugins"], node).map_err(Error::Operation)?;
    let (mut after, issues) = List::load(root);
    let found = after
        .plugins
        .iter()
        .position(|enabled| enabled.plugin.name == name);
    match found {
        // buildc.kdl may hold issues before the edit. The edit stands only if it adds none.
        Some(at) if issues.len() <= had => Ok(after.plugins.swap_remove(at)),
        _ => {
            std::fs::write(&file, before)
                .map_err(|err| Error::Operation(format!("{}: {err}", file.display())))?;
            Err(Error::Operation(format!(
                "{}buildc.kdl stays unchanged because enabling `{name}` gives it the problems above",
                issues.plain()
            )))
        }
    }
}

pub fn copy(
    request: CopyRequest,
    root: &Path,
    prompt: &Prompt,
    say: crate::report::Say<'_>,
) -> Result<Done, Error> {
    let list = fetched_list(root)?;
    let (into, folder) = destination(&list, request.from.as_deref(), prompt)?;
    let mut offered: Vec<Offer> = offers(&list)
        .into_iter()
        .filter(|offer| offer.library.is_some() && offer.library != into)
        .filter(|offer| {
            request
                .from
                .as_deref()
                .is_none_or(|from| offer.library.as_deref() == Some(from))
        })
        .filter(|offer| {
            request
                .name
                .as_deref()
                .is_none_or(|name| offer.plugin.name == name)
        })
        .collect();
    let at = match (offered.len(), &request.name) {
        (0, Some(name)) => {
            return Err(Error::Operation(format!(
                "no library other than the one that takes the copy holds plugin `{name}`"
            )))
        }
        (0, None) => {
            return Err(Error::Operation(
                "no library other than the one that takes the copy holds a plugin".to_string(),
            ))
        }
        (1, Some(_)) => 0,
        (_, name) => {
            let options: Vec<Choice> = offered
                .iter()
                .map(|offer| choice(offer, list.root_library.as_deref()))
                .collect();
            let question = match name {
                Some(name) => copy::which_plugin_library(name),
                None => copy::WHICH_PLUGIN_TO_COPY.to_string(),
            };
            prompt
                .choose(&question, &options)?
                .ok_or_else(|| match name {
                    Some(name) => format!(
                        "more than one library holds plugin `{name}`; `--from <library>` names one"
                    ),
                    None => "no plugin named; `buildc copy plugin <name>` names one".to_string(),
                })?
        }
    };
    let offer = offered.swap_remove(at);
    let name = offer.plugin.name.clone();
    let source = offer.library;
    let (dir, revision) = list
        .resolver
        .revise_plugin(source.as_deref(), &name, offer.plugin.dir)
        .map_err(Error::Operation)?;
    let (origin, pin) = match revision {
        Some(revision) => (revision.source, Some(revision.commit)),
        None => {
            let library = list
                .libraries
                .iter()
                .find(|library| Some(library.name.as_str()) == source.as_deref())
                .ok_or_else(|| format!("library {} is not declared", shown(source.as_deref())))?;
            crate::provenance::origins::source(root, library)
        }
    };
    let to = folder.join(&name);
    if to.exists() {
        return Err(Error::Operation(format!(
            "{} already exists; the copy would overwrite it",
            layout::under(root, &to).display()
        )));
    }
    let origins_file = folder.join(crate::provenance::origins::FILE);
    // Reading origins.kdl first refuses a broken file before buildc writes a plugin folder.
    crate::provenance::origins::with_plugins_at(&origins_file, &[]).map_err(Error::Operation)?;
    if let Err(err) = crate::init::copy_plugin_tree(&dir, &to) {
        let left = std::fs::remove_dir_all(&to)
            .err()
            .map(|left| {
                format!(
                    "\nthe partial copy at {} stays because buildc could not remove it: {left}",
                    layout::under(root, &to).display()
                )
            })
            .unwrap_or_default();
        return Err(Error::Operation(format!("{err}{left}")));
    }
    say(&format!(
        "Copied plugin `{name}` from {} into {}\n",
        plugin_source(source.as_deref(), list.root_library.as_deref()),
        layout::under(root, &to).display()
    ));
    let mut wrote = vec![(layout::under(root, &to), Change::Created)];
    let copied = crate::provenance::origins::Origin {
        origin,
        path: name.clone(),
        name: name.clone(),
        pin,
        hash: crate::provenance::origins::hash(&to).ok_or_else(|| {
            format!(
                "the copy at {} cannot be hashed for origins.kdl",
                layout::under(root, &to).display()
            )
        })?,
    };
    let existed = origins_file.is_file();
    let text = crate::provenance::origins::with_plugins_at(&origins_file, &[copied])
        .map_err(Error::Operation)?;
    crate::init::put(&origins_file, &text).map_err(Error::Operation)?;
    wrote.push((
        layout::under(root, &origins_file),
        match existed {
            true => Change::Updated(format!("plugin `{name}` recorded")),
            false => Change::Created,
        },
    ));
    let images = match list.wanted_plugins.iter().find(|want| want.name == name) {
        Some(want) => {
            let file = root.join(layout::REPO_FILE);
            let text = std::fs::read_to_string(&file)
                .map_err(|err| Error::Operation(format!("{}: {err}", file.display())))?;
            let written = into.as_deref().or(list.root_library.as_deref());
            let text = declaration::relibrary(&text, want.span, written)
                .map_err(|err| Error::Operation(format!("{} {err}", file.display())))?;
            crate::init::put(&file, &text).map_err(Error::Operation)?;
            wrote.push((
                PathBuf::from(layout::REPO_FILE),
                Change::Updated(format!("plugin `{name}` reads the copy")),
            ));
            let (after, _) = List::load(root);
            after
                .plugins
                .iter()
                .find(|enabled| enabled.plugin.name == name)
                .map(|enabled| enabled.plugin.images())
                .unwrap_or_default()
        }
        None => load(&list, &to)?.images(),
    };
    Ok(Done { wrote, images })
}

fn destination(
    list: &List,
    from: Option<&str>,
    prompt: &Prompt,
) -> Result<(Option<String>, PathBuf), Error> {
    let mut all: Vec<(Option<String>, PathBuf)> = Vec::new();
    if list.resolver.reads_own() {
        all.extend(
            list.resolver
                .plugins_folder(None)
                .map(|folder| (None, folder)),
        );
    }
    for library in list
        .libraries
        .iter()
        .filter(|library| library.pin().is_none())
    {
        if from == Some(library.name.as_str()) {
            continue;
        }
        if let Some(folder) = list.resolver.plugins_folder(Some(&library.name)) {
            all.push((Some(library.name.clone()), folder));
        }
    }
    match all.len() {
        0 => Err(Error::Operation(
            "`libraries` declares no `local` library to take the copy; add one with `buildc set library`"
                .to_string(),
        )),
        1 => Ok(all.remove(0)),
        _ => {
            let options: Vec<Choice> = all
                .iter()
                .map(|(library, folder)| {
                    Choice::new(
                        library
                            .as_deref()
                            .unwrap_or(own_library(list.root_library.as_deref())),
                        folder.display().to_string(),
                    )
                })
                .collect();
            let at = prompt.choose(copy::COPY_INTO, &options)?.ok_or_else(|| {
                "`libraries` declares more than one `local` library; run `buildc copy plugin` in a terminal to choose the one that takes the copy".to_string()
            })?;
            Ok(all.swap_remove(at))
        }
    }
}

pub fn pull(images: &[String], prompt: &Prompt) -> Result<(), Error> {
    if images.is_empty() {
        return Ok(());
    }
    let tool = container::tool().map_err(Error::Operation)?;
    let program = tool.program();
    if !prompt.draws() {
        for image in images {
            let status = Command::new(program)
                .args(["pull", image])
                .status()
                .map_err(|err| Error::Operation(format!("{program}: {err}")))?;
            if !status.success() {
                return Err(pulled_not(program, image));
            }
        }
        return Ok(());
    }
    let mut view = common::ui::Progress::open("")?;
    let share = u16::try_from(100 / images.len()).unwrap_or(100);
    for (at, image) in images.iter().enumerate() {
        let pct = u16::try_from(at).unwrap_or(0).saturating_mul(share);
        view.step(pct, share, &format!("Pulling {image}"))?;
        let mut child = Command::new(program);
        child.args(["pull", image]).stdin(Stdio::null());
        // Podman writes its pull progress to stderr and docker writes it to stdout.
        match tool {
            container::Tool::Podman => child.stdout(Stdio::null()).stderr(Stdio::piped()),
            container::Tool::Docker => child.stdout(Stdio::piped()).stderr(Stdio::null()),
        };
        let mut child = child
            .spawn()
            .map_err(|err| Error::Operation(format!("{program}: {err}")))?;
        let lines: Box<dyn std::io::Read> = match tool {
            container::Tool::Podman => Box::new(child.stderr.take().expect("stderr is piped")),
            container::Tool::Docker => Box::new(child.stdout.take().expect("stdout is piped")),
        };
        for line in std::io::BufReader::new(lines).lines().map_while(Result::ok) {
            let line: String = line.chars().filter(|c| !c.is_control()).collect();
            view.note(&line)?;
        }
        let status = child
            .wait()
            .map_err(|err| Error::Operation(format!("{program}: {err}")))?;
        if !status.success() {
            view.close();
            return Err(pulled_not(program, image));
        }
    }
    view.close();
    for image in images {
        println!("Pulled {image}");
    }
    Ok(())
}

fn pulled_not(program: &str, image: &str) -> Error {
    Error::Operation(format!(
        "{program} could not pull {image}. The plugin's first run pulls the image again."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{probe, Access};
    use crate::screen_tests::{assert_screen, screen};

    fn named(name: &str, description: &str, access: Access, init: bool) -> Plugin {
        let mut plugin = probe(access, init);
        plugin.name = name.into();
        plugin.description = description.into();
        plugin
    }

    #[test]
    fn the_access_of_a_plugin_and_its_children_is_stated_as_what_it_allows() {
        let mut disk = named("disk", "", Access::default(), false);
        disk.version = Some("0.1.0".into());
        disk.children = vec![
            named(
                "image-builder",
                "",
                Access {
                    root: true,
                    image_store: true,
                    writes: vec!["out/".into()],
                    ..Access::default()
                },
                false,
            ),
            named(
                "vmspawn",
                "",
                Access {
                    kvm: true,
                    display: true,
                    reads: vec!["out/".into()],
                    ..Access::default()
                },
                true,
            ),
        ];
        assert_eq!(
            asked(&disk, Some("buildc"), None, Confinement::default()),
            "disk 0.1.0 from `buildc`\n\
             \n\
             Includes:\n\
             \x20 disk/image-builder   Requires root.\n\
             \x20 disk/vmspawn\n\
             \n\
             The disk plugin containers require the following permissions:\n\
             \n\
             \x20 Container            Permission      Description\n\
             \x20 disk/image-builder   + writes out/   reads and writes out/ in this repository\n\
             \x20                      + image-store   reads and writes the image store of root on this host\n\
             \x20                      + root          runs as root after the user grants it\n\
             \x20 disk/vmspawn         + reads out/    reads out/ in this repository\n\
             \x20                      + kvm           uses the hardware virtualisation of this host\n\
             \x20                      + display       opens a window on the display of the user\n\
             \x20                      + init          runs systemd inside its container\n\n"
        );
        assert_eq!(
            asked(
                &named("quiet", "", Access::default(), false),
                None,
                None,
                Confinement::default()
            ),
            "quiet with no version from `local-library`\n\
             The quiet plugin container requires no permissions.\n\n"
        );
    }

    #[test]
    fn a_moved_access_list_marks_each_new_replaced_and_removed_entry() {
        let entries = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let agreed = entries(&[
            "writes out/",
            "qemu: display",
            "qemu: reads a/",
            "qemu: reads b/",
        ]);
        let now = entries(&["kvm", "writes build/", "qemu: reads a/", "qemu: reads c/"]);
        assert_eq!(
            listed("head", &named("disk", "", Access::default(), false), &marked(&agreed, &now), false),
            "head\n\
             \n\
             \x20 Container   Permission        Description\n\
             \x20 disk        + kvm             uses the hardware virtualisation of this host\n\
             \x20             ~ writes build/   reads and writes build/ in this repository, in place of out/\n\
             \x20 disk/qemu   + reads c/        reads c/ in this repository\n\
             \x20             - display         opens a window on the display of the user\n\
             \x20             - reads b/        reads b/ in this repository\n\n"
        );
        assert_eq!(marked(&now, &now), Vec::new());
    }

    #[test]
    fn a_short_permission_column_is_as_wide_as_its_heading() {
        let now = vec!["kvm".to_string()];
        assert_eq!(
            listed(
                "head",
                &named("disk", "", Access::default(), false),
                &marked(&[], &now),
                false
            ),
            "head\n\
             \n\
             \x20 Container   Permission   Description\n\
             \x20 disk        + kvm        uses the hardware virtualisation of this host\n\n"
        );
    }

    #[test]
    fn an_entry_is_modified_only_when_it_replaces_the_one_agreed_entry_of_its_kind() {
        let entries = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let shown = |agreed: &[&str], now: &[&str]| {
            marked(&entries(agreed), &entries(now))
                .into_iter()
                .map(|held| (held.mark, held.entry, held.was, held.root))
                .collect::<Vec<_>>()
        };
        let entry = |mark, entry: &str, was: Option<&str>| {
            (mark, entry.to_string(), was.map(ToString::to_string), false)
        };
        assert_eq!(
            shown(&["display", "writes out/"], &["writes build/"]),
            [
                entry(Mark::Modified, "writes build/", Some("writes out/")),
                entry(Mark::Removed, "display", None)
            ]
        );
        assert_eq!(
            shown(&["writes a/"], &["writes b/", "writes c/"]),
            [
                entry(Mark::Added, "writes b/", None),
                entry(Mark::Added, "writes c/", None),
                entry(Mark::Removed, "writes a/", None)
            ]
        );
        assert_eq!(
            shown(&[], &["network", "image-store"]),
            [
                entry(Mark::Added, "network", None),
                entry(Mark::Added, "image-store", None)
            ]
        );
    }

    #[test]
    fn marked_entries_of_one_child_sit_together_in_the_order_the_children_first_appear() {
        let entries = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let order: Vec<String> = marked(
            &entries(&["qemu: display"]),
            &entries(&["qemu: kvm", "vmspawn: kvm"]),
        )
        .into_iter()
        .map(|held| held.entry)
        .collect();
        assert_eq!(order, ["qemu: kvm", "qemu: display", "vmspawn: kvm"]);
    }

    #[test]
    fn a_moved_image_store_names_the_store_of_root_when_root_is_already_agreed() {
        let entries = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let agreed = entries(&["root", "qemu: root", "qemu: image-store"]);
        let now = entries(&["root", "image-store"]);
        assert_eq!(
            listed("head", &named("disk", "", Access::default(), false), &marked(&agreed, &now), false),
            "head\n\
             \n\
             \x20 Container   Permission      Description\n\
             \x20 disk        + image-store   reads and writes the image store of root on this host\n\
             \x20 disk/qemu   - root          runs as root after the user grants it\n\
             \x20             - image-store   reads and writes the image store of root on this host\n\n"
        );
    }

    #[test]
    fn a_plugin_with_backends_lists_them_before_its_permissions_and_each_confinement_it_leaves() {
        let root = std::env::temp_dir().join(format!("buildc-add-backends-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let digest = "0".repeat(64);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"Builds a disk image or an installer ISO from a build\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             option \"qcow2\" type=\"string\" {\n    choices \"bootc\" \"image-builder\"\n    default \"bootc\"\n}\n\
             option \"iso\" type=\"string\" {\n    choices \"image-builder\"\n    default \"image-builder\"\n}\n\
             commands {\n    command \"disk\" {\n        command \"build\" {\n            args {\n                type {\n                    choices \"qcow2\" \"raw\" \"iso\"\n                    default \"qcow2\"\n                }\n            }\n\
             \x20           \"{qcow2}\" type=\"qcow2\"\n            \"{qcow2}\" type=\"raw\"\n            \"{iso}\" type=\"iso\"\n        }\n    }\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/bootc/plugin.kdl"),
            &format!("schema-version 1\ndescription \"Installs a build to a disk image with bootc install\"\nrun {{\n    image \"example.invalid/bootc@sha256:{digest}\"\n}}\naccess {{\n    privileged\n    writes \"out/\"\n}}\n"),
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/image-builder/plugin.kdl"),
            &format!("schema-version 1\ndescription \"Builds disk images and installer ISOs with image-builder.\"\nrun {{\n    image \"example.invalid/image-builder@sha256:{digest}\"\n}}\naccess {{\n    root\n    image-store\n}}\n"),
        )
        .unwrap();
        let (list, issues) = List::load(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        let host = Confinement {
            selinux: true,
            apparmor: true,
        };
        assert_eq!(
            asked(&list.plugins[0].plugin, None, None, host),
            "disk 0.1.0 from `local-library`\n\
             Builds a disk image or an installer ISO from a build\n\
             \n\
             Backends:\n\
             \x20 disk/bootc           Installs a build to a disk image with bootc install. Serves qcow2 and raw. Runs without the limits of its container and reaches every device of this host.\n\
             \x20 disk/image-builder   Builds disk images and installer ISOs with image-builder. Serves qcow2, raw and iso. Requires root.\n\
             \n\
             The disk plugin containers require the following permissions:\n\
             \n\
             \x20 Container            Permission       Description\n\
             \x20 disk/bootc           + writes out/    reads and writes out/ in this repository\n\
             \x20                      + privileged     runs without the limits of its container and reaches every device of this host\n\
             \x20                      + selinux off    runs outside the host's SELinux confinement. SELinux does not let a confined container write out/.\n\
             \x20 disk/image-builder   + image-store    reads and writes the image store of root on this host\n\
             \x20                      + root           runs as root after the user grants it\n\
             \x20                      + selinux off    runs outside the host's SELinux confinement. SELinux does not let a confined container use the image store.\n\
             \x20                      + apparmor off   runs outside the host's AppArmor confinement. AppArmor does not let a confined container use the image store as root.\n\n"
        );
    }

    #[test]
    fn a_confinement_row_is_marked_only_when_its_container_starts_or_stops_leaving_the_module() {
        let entries = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let selinux = Confinement {
            selinux: true,
            apparmor: false,
        };
        let rows = |agreed: &[&str], now: &[&str], host| {
            listing(&entries(agreed), &entries(now), host)
                .into_iter()
                .map(|held| (held.mark, held.entry))
                .collect::<Vec<_>>()
        };
        let row = |mark, entry: &str| (mark, entry.to_string());
        assert_eq!(
            rows(
                &["network"],
                &["network", "qemu: reads src/", "qemu: display"],
                selinux
            ),
            [
                row(Mark::Added, "qemu: reads src/"),
                row(Mark::Added, "qemu: display"),
                row(Mark::Added, "qemu: selinux off")
            ]
        );
        assert_eq!(
            rows(&["writes out/"], &[], selinux),
            [
                row(Mark::Removed, "writes out/"),
                row(Mark::Removed, "selinux off")
            ]
        );
        assert_eq!(
            rows(&["writes out/"], &["writes build/"], selinux),
            [row(Mark::Modified, "writes build/")]
        );
        assert_eq!(
            rows(&[], &["writes out/"], Confinement::default()),
            [row(Mark::Added, "writes out/")]
        );
    }

    #[test]
    fn the_plugin_picker_names_each_plugin_with_its_library() {
        let offers = [
            (
                "disk",
                "Builds a disk image or an installer ISO from a build",
                "buildc",
            ),
            (
                "github",
                "Renders GitHub workflows from the pipelines",
                "contrib",
            ),
            ("renovate", "Writes the Renovate configuration", "contrib"),
        ];
        let options: Vec<Choice> = offers
            .iter()
            .map(|(name, description, library)| {
                choice(
                    &Offer {
                        library: Some((*library).into()),
                        plugin: named(name, description, Access::default(), false),
                    },
                    None,
                )
            })
            .collect();
        assert_screen(
            "add-plugin-choose",
            screen().picker(copy::WHICH_PLUGIN, &options, None, "enter confirms", 0),
        );
    }

    #[test]
    fn the_pull_shows_the_image_and_the_lines_of_the_container_tool() {
        let notes = [
            "Trying to pull ghcr.io/buildc-org/library/disk@sha256:0123…",
            "Getting image source signatures",
            "Copying blob sha256:9d16cba9fb961d1aafec9542f2bf7cb64acfc55245f9e4eb5abecd4cdc38d749",
        ]
        .map(String::from);
        assert_screen(
            "add-plugin-pull",
            screen().progress(
                61,
                0,
                "Pulling ghcr.io/buildc-org/library/disk@sha256:0123…",
                &notes,
                "",
            ),
        );
    }

    #[test]
    fn a_pull_that_fails_is_refused_and_one_that_succeeds_is_not() {
        let dir = std::env::temp_dir().join(format!("buildc-pull-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::plugin::stand_in(&dir.join("failing"), "podman", "exit 1");
        crate::plugin::stand_in(&dir.join("passing"), "podman", "exit 0");
        std::env::set_var("BUILDC_CONTAINER", "podman");
        let image = [format!("example.invalid/disk@sha256:{}", "0".repeat(64))];
        let silent = Prompt::silent();
        std::env::set_var("PATH", dir.join("failing"));
        let refused = pull(&image, &silent);
        let nothing = pull(&[], &silent);
        std::env::set_var("PATH", dir.join("passing"));
        let pulled = pull(&image, &silent);
        std::fs::remove_dir_all(&dir).unwrap();
        let refused = refused.unwrap_err();
        assert!(
            refused.message().contains("could not pull"),
            "{}",
            refused.message()
        );
        assert!(nothing.is_ok());
        assert!(pulled.is_ok());
    }
}
