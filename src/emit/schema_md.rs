use crate::layout;
use crate::parse::schema::{Arg, Kind, Node, Prop};
use crate::parse::{component, repo};
use crate::provenance::{origins, repo_lock};
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    Repository,
    Repo,
    Components,
    Component,
    Origins,
    RepoLock,
    Plugin,
    Pipeline,
    Config,
}

impl Area {
    pub fn file(self) -> &'static str {
        match self {
            Area::Repository => "repository.md",
            Area::Repo => "buildc.md",
            Area::Components => "components.md",
            Area::Component => "component.md",
            Area::Origins => "origins.md",
            Area::RepoLock => "buildc-lock.md",
            Area::Plugin => "plugin.md",
            Area::Pipeline => "pipeline.md",
            Area::Config => "config.md",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Area::Repository => "The repository",
            Area::Repo => "The repository file",
            Area::Components => "Components",
            Area::Component => "Component manifests",
            Area::Origins => "The origins of copies",
            Area::RepoLock => "The build lock",
            Area::Plugin => "Plugin manifests",
            Area::Pipeline => "Pipeline manifests",
            Area::Config => "The user's configuration",
        }
    }
}

struct Section {
    name: &'static str,
    node: &'static Node,
    declared: bool,
    area: Area,
    at: &'static str,
}

#[rustfmt::skip]
const SECTIONS: &[Section] = &[
    Section { name: "buildc.kdl", node: &repo::REPO, declared: false, area: Area::Repo,
        at: "The root of the repository." },
    Section { name: "component.kdl", node: &component::COMPONENT, declared: false, area: Area::Component,
        at: "`components/<name>.kdl`, or `components/<name>/component.kdl` in the directory of the component. A `<name>.kdl` file at the repository root is a component when `builds` names it as `./<name>` or another root file reaches it as `\"./<name>\"`." },
    Section { name: "origins.kdl", node: &origins::ORIGINS_FILE, declared: false, area: Area::Origins,
        at: "The root of the components folder of each local library. In this repository that is `components/` unless the `library` block in `buildc.kdl` names another folder." },
    Section { name: "buildc.lock.kdl", node: &repo_lock::LOCK_FILE, declared: false, area: Area::RepoLock,
        at: "The root of the repository." },
    Section { name: "plugin.kdl", node: &crate::parse::plugin::PLUGIN, declared: false, area: Area::Plugin,
        at: "`plugins/<name>/plugin.kdl` in a library, and `plugins/<name>/<child>/plugin.kdl` for a child plugin. The `library` block in `buildc.kdl` can name another folder in place of `plugins/`." },
    Section { name: "pipeline.kdl", node: &crate::parse::pipeline::PIPELINE, declared: false, area: Area::Pipeline,
        at: "`pipelines/<name>/pipeline.kdl` in a library, and `pipelines/<name>/<fragment>/pipeline.kdl` for a fragment. The `library` block in `buildc.kdl` can name another folder in place of `pipelines/`. A root file such as `nightly.pipeline.kdl` is a pipeline when the `pipelines` block names it as `\"./nightly.pipeline\"`." },
    Section { name: "config.kdl", node: &crate::parse::config::CONFIG, declared: false, area: Area::Config,
        at: "`$XDG_CONFIG_HOME/buildc/config.kdl`, or `~/.config/buildc/config.kdl` when `XDG_CONFIG_HOME` is unset or empty. No repository holds it." },
];

/// A `const` schema node is copied into each place that names it.
/// Its name and description identify it because it has no fixed address.
fn section_of(node: &Node) -> Option<&'static Section> {
    SECTIONS
        .iter()
        .find(|s| s.node.name == node.name && s.node.desc == node.desc)
}

fn named(node: &Node) -> String {
    match node.name.is_empty() {
        true => "`<name>`".to_string(),
        false => format!("`{}`", node.name),
    }
}

fn accepts(node: &Node, fields: &str) -> Option<String> {
    let value = match node.arg {
        Arg::None => None,
        Arg::Str => Some("*string*".to_string()),
        Arg::MaybeStr => Some("optionally a *string*".to_string()),
        Arg::Bool => Some("*boolean*".to_string()),
        Arg::Int => Some("*number*".to_string()),
        Arg::Strs => Some("*list of strings*".to_string()),
        Arg::Names => {
            return Some(format!(
                "*list of strings*, or {{&nbsp;[one name per line]({fields})&nbsp;}}"
            ))
        }
        Arg::StrPair(first, second) | Arg::Keyed(first, second) => {
            Some(format!("*{first}*, then *{second}*"))
        }
        Arg::One(set) => Some(closed(set)),
        Arg::MaybeOne(set) => Some(format!("optionally {}", closed(set))),
        Arg::Many(None) => Some("optionally a *list of strings*".to_string()),
        Arg::Many(Some(set)) => Some(format!("optionally any of {}", closed(set))),
    };
    let block = match (node.children.is_empty(), block_required(node)) {
        (true, _) => None,
        (false, true) => Some(format!("{{&nbsp;[fields]({fields})&nbsp;}}")),
        (false, false) => Some(format!("optionally {{&nbsp;[fields]({fields})&nbsp;}}")),
    };
    match (value, block) {
        (Some(value), Some(block)) => Some(format!("{value}, then {block}")),
        (value, block) => value.or(block),
    }
}

fn block_required(node: &Node) -> bool {
    !node.empty.text.is_empty() || node.children.iter().any(required)
}

fn required(node: &Node) -> bool {
    is_minimal(node) && !node.pick
}

fn presence(node: &Node) -> String {
    let need = match required(node) {
        true => "required",
        false => "optional",
    };
    match (node.once, node.unique.text.is_empty()) {
        (true, _) => format!("({need})"),
        (false, false) => format!("({need}, unique)"),
        (false, true) => format!("({need}, repeatable)"),
    }
}

fn closed(set: &[&str]) -> String {
    set.iter()
        .map(|v| format!("`{v}`"))
        .collect::<Vec<_>>()
        .join(" or ")
}

fn value(prop: &Prop) -> String {
    match prop.kind {
        Kind::Str => "*string*".to_string(),
        Kind::Bool => "*boolean*".to_string(),
        Kind::Int(low, high) => format!("*number* from {low} to {high}"),
        Kind::One(set) => closed(set),
    }
}

fn href(section: &Section, from: Area) -> String {
    let file = match section.area == from {
        true => "",
        false => section.area.file(),
    };
    format!("{file}#{}", section.name)
}

fn props(node: &Node, out: &mut String) {
    if node.props.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "| Property | Accepts | Description |\n| --- | --- | --- |"
    );
    for prop in node.props {
        let need = match prop.missing.text.is_empty() {
            true => "optional",
            false => "required",
        };
        let _ = writeln!(
            out,
            "| `{}=` ({need}) | {} | {} |",
            prop.name,
            value(prop),
            prop.desc
        );
    }
    out.push('\n');
}

fn cases(node: &Node, out: &mut String) {
    lists(node.lists, out);
    if node.values.is_empty() {
        return;
    }
    out.push_str("| Value | Effect |\n| --- | --- |\n");
    for (label, effect) in node.values {
        let _ = writeln!(out, "| {label} | {effect} |");
    }
    out.push('\n');
}

fn lists(lists: &[(&str, &[&str])], out: &mut String) {
    for (lead, items) in lists {
        let _ = writeln!(out, "{lead}\n");
        for item in *items {
            let _ = writeln!(out, "- {item}");
        }
        out.push('\n');
    }
}

fn alert(notes: &[&str], out: &mut String) {
    if notes.is_empty() {
        return;
    }
    out.push_str("> [!NOTE]\n");
    for line in notes.join("\n\n").lines() {
        match line.is_empty() {
            true => out.push_str(">\n"),
            false => {
                let _ = writeln!(out, "> {line}");
            }
        }
    }
    out.push('\n');
}

fn either(set: &[&str]) -> String {
    set.iter()
        .map(|v| format!("\"{v}\""))
        .collect::<Vec<_>>()
        .join("|")
}

fn head(node: &Node) -> String {
    let mut line = match node.name.is_empty() {
        true => "<name>".to_string(),
        false => node.name.to_string(),
    };
    let arg = match node.arg {
        Arg::None => String::new(),
        Arg::Str | Arg::MaybeStr => " \"…\"".into(),
        Arg::Bool => " #true|#false".into(),
        Arg::Int => " <number>".into(),
        Arg::Strs | Arg::Names | Arg::Many(None) => " \"…\" …".into(),
        Arg::Many(Some(set)) => format!(" {} …", either(set)),
        Arg::StrPair(..) => " \"…\" \"…\"".into(),
        Arg::Keyed(..) => " \"…\" …".into(),
        Arg::One(set) | Arg::MaybeOne(set) => format!(" {}", either(set)),
    };
    line.push_str(&arg);
    for prop in node.props {
        let value = match prop.kind {
            Kind::Str => "\"…\"".to_string(),
            Kind::Bool => "#true|#false".to_string(),
            Kind::Int(..) => "<number>".to_string(),
            Kind::One(set) => either(set),
        };
        let _ = write!(line, " {}={value}", prop.name);
    }
    line
}

fn intro(node: &Node) -> &'static str {
    match node.about.is_empty() {
        true => node.desc,
        false => node.about,
    }
}

fn is_minimal(node: &Node) -> bool {
    node.minimal || !node.missing.text.is_empty()
}

fn example(node: &Node) -> String {
    match (node.example.is_empty(), node.name.is_empty()) {
        (true, false) if matches!(node.arg, Arg::MaybeStr) => node.name.to_string(),
        (true, _) => head(node),
        (false, true) => node.example.to_string(),
        (false, false) => format!("{} {}", node.name, node.example),
    }
}

fn opener(node: &Node) -> String {
    match node.arg {
        Arg::Names => node.name.to_string(),
        Arg::None
        | Arg::Str
        | Arg::MaybeStr
        | Arg::Bool
        | Arg::Int
        | Arg::Strs
        | Arg::StrPair(..)
        | Arg::Keyed(..)
        | Arg::One(..)
        | Arg::MaybeOne(..)
        | Arg::Many(..) => example(node),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Minimal,
    Scaffold,
    #[cfg(test)]
    All,
}

impl Show {
    fn keeps(self, parent: &Node, node: &Node) -> bool {
        match self {
            Show::Minimal => is_minimal(node),
            Show::Scaffold => match parent.scaffolds.is_empty() {
                true => is_minimal(node),
                false => parent.scaffolds.contains(&node.name) || !node.missing.text.is_empty(),
            },
            #[cfg(test)]
            Show::All => true,
        }
    }
}

fn kdl(
    node: &Node,
    depth: usize,
    show: Show,
    from: Area,
    pointer: Option<String>,
    out: &mut String,
) {
    let pad = "    ".repeat(depth);
    let comment = pointer.map(|p| format!("  // {p}")).unwrap_or_default();
    let mut shown: Vec<&Node> = node
        .children
        .iter()
        .filter(|c| show.keeps(node, c))
        .collect();
    // A node that refuses an empty block shows its first child so that the example stays valid.
    if shown.is_empty() && !node.empty.text.is_empty() {
        shown.extend(node.children.first());
    }
    if shown.is_empty() {
        let _ = writeln!(out, "{pad}{}{comment}", example(node));
        return;
    }
    let _ = writeln!(out, "{pad}{} {{{comment}", opener(node));
    for child in shown {
        match section_of(child) {
            None => kdl(child, depth + 1, show, from, None, out),
            Some(s) => {
                let page = match s.area == from {
                    true => String::new(),
                    false => format!(" in {}", s.area.file()),
                };
                let pointer = format!("see {}{page}", s.name);
                kdl(child, depth + 1, Show::Minimal, from, Some(pointer), out);
            }
        }
    }
    let _ = writeln!(out, "{pad}}}");
}

fn file(section: &Section, show: Show) -> String {
    let mut out = String::new();
    match section.declared {
        true => kdl(section.node, 0, show, section.area, None, &mut out),
        false => {
            for child in section
                .node
                .children
                .iter()
                .filter(|c| show.keeps(section.node, c))
            {
                kdl(child, 0, show, section.area, None, &mut out);
            }
        }
    }
    out
}

pub fn scaffold(area: Area) -> Vec<String> {
    paths(area, |parent, child| parent.scaffolds.contains(&child.name))
}

pub fn grammar(area: Area) -> Vec<String> {
    paths(area, |_, _| true)
}

fn paths(area: Area, keep: fn(&Node, &Node) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    for s in SECTIONS.iter().filter(|s| s.area == area && !s.declared) {
        walked(s.node, "", keep, &mut out);
    }
    out
}

fn walked(parent: &Node, prefix: &str, keep: fn(&Node, &Node) -> bool, out: &mut Vec<String>) {
    for child in parent.children.iter().filter(|c| keep(parent, c)) {
        let name = match child.name.is_empty() {
            true => "*",
            false => child.name,
        };
        let path = match prefix.is_empty() {
            true => name.to_string(),
            false => format!("{prefix}/{name}"),
        };
        match section_of(child) {
            Some(_) => out.push(format!("{path}/**")),
            None if child.name.is_empty() && child.children.is_empty() => {
                out.push(format!("{path}/**"));
                out.push(path);
            }
            None => {
                walked(child, &path, keep, out);
                out.push(path);
            }
        }
    }
}

fn snippet(path: &[&Node], node: &Node, from: Area) -> String {
    let mut out = String::from("```kdl\n");
    for (depth, outer) in path.iter().enumerate() {
        let _ = writeln!(out, "{}{} {{", "    ".repeat(depth), opener(outer));
    }
    kdl(node, path.len(), Show::Minimal, from, None, &mut out);
    for depth in (0..path.len()).rev() {
        let _ = writeln!(out, "{}}}", "    ".repeat(depth));
    }
    out.push_str("```\n\n");
    out
}

fn anchor(path: &[&Node], node: &Node) -> String {
    // The plugin node has no name and the anchor `name` already belongs to the buildc `name` node.
    if path.is_empty() && node.desc == crate::parse::plugin::ENABLED.desc {
        return "plugin-name".to_string();
    }
    path.iter()
        .copied()
        .chain(std::iter::once(node))
        .map(|n| match n.name.is_empty() {
            true => "name",
            false => n.name,
        })
        .collect::<Vec<_>>()
        .join("-")
}

fn table(
    node: &'static Node,
    path: &[&'static Node],
    from: Area,
    id: Option<&str>,
    seen: &mut Vec<(&'static str, String)>,
    out: &mut String,
) -> Vec<&'static Node> {
    let mut here: Vec<&'static Node> = Vec::new();
    if node.children.is_empty() {
        return here;
    }
    if let Some(id) = id {
        let _ = writeln!(out, "<a id=\"{id}-fields\"></a>\n");
    }
    out.push_str("| Field | Accepts | Description |\n| --- | --- | --- |\n");
    for child in node.children {
        // A node that recurs under another parent links to the first section written for it.
        let link = match (
            section_of(child),
            seen.iter().find(|(desc, _)| *desc == child.desc),
        ) {
            (Some(s), _) => href(s, from),
            (None, Some((_, at))) => format!("#{at}"),
            (None, None) => {
                let at = anchor(path, child);
                seen.push((child.desc, at.clone()));
                here.push(child);
                format!("#{at}")
            }
        };
        let _ = writeln!(
            out,
            "| [{}]({link}) {} | {} | {} |",
            named(child),
            presence(child).replace(' ', "&nbsp;"),
            accepts(child, &format!("{link}-fields")).unwrap_or_default(),
            child.desc
        );
    }
    out.push('\n');
    here
}

fn node_section(
    node: &'static Node,
    path: &mut Vec<&'static Node>,
    depth: usize,
    from: Area,
    seen: &mut Vec<(&'static str, String)>,
    out: &mut String,
) {
    let id = anchor(path, node);
    let _ = writeln!(
        out,
        "<a id=\"{id}\"></a>\n\n{} {} {}\n\n{}\n",
        "#".repeat(depth.min(6)),
        named(node),
        presence(node),
        intro(node)
    );
    out.push_str(&snippet(path, node, from));
    if let Some(what) = accepts(node, &format!("#{id}-fields")) {
        let _ = writeln!(out, "Accepts: {what}\n");
    }
    cases(node, out);
    props(node, out);
    path.push(node);
    let here = table(node, path, from, Some(&id), seen, out);
    alert(node.notes, out);
    for child in here {
        node_section(child, path, depth + 1, from, seen, out);
    }
    path.pop();
}

fn section(section: &Section, depth: usize) -> String {
    let root = section.node;
    let mut out = format!(
        "<a id=\"{}\"></a>\n\n{} `{}`\n\nLocation: {}\n\n{}\n\n",
        section.name,
        "#".repeat(depth),
        section.name,
        section.at,
        intro(root)
    );
    let _ = writeln!(out, "```kdl\n{}```\n", file(section, Show::Scaffold));
    let mut path: Vec<&'static Node> = Vec::new();
    if section.declared {
        if let Some(what) = accepts(root, &format!("#{}-fields", section.name)) {
            let _ = writeln!(out, "Accepts: {what}\n");
        }
        cases(root, &mut out);
        props(root, &mut out);
        path.push(root);
    }
    let id = section.declared.then_some(section.name);
    let seen = &mut Vec::new();
    let here = table(root, &path, section.area, id, seen, &mut out);
    if !section.declared {
        cases(root, &mut out);
    }
    alert(root.notes, &mut out);
    for child in here {
        node_section(child, &mut path, depth + 1, section.area, seen, &mut out);
    }
    out
}

const AREAS: [Area; 9] = [
    Area::Repository,
    Area::Repo,
    Area::Components,
    Area::Component,
    Area::Origins,
    Area::RepoLock,
    Area::Plugin,
    Area::Pipeline,
    Area::Config,
];

pub fn areas() -> Vec<Area> {
    AREAS.to_vec()
}

#[derive(Default)]
struct Dir {
    children: std::collections::BTreeMap<String, Dir>,
    dir: bool,
    ignored: bool,
}

fn drawn(root: &str, places: &[layout::Place]) -> String {
    let mut top = Dir::default();
    for place in places {
        let path = place.path.concat();
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        let mut node = &mut top;
        for (at, part) in parts.iter().enumerate() {
            node = node.children.entry(part.to_string()).or_default();
            node.dir |= at + 1 < parts.len() || path.ends_with('/');
            if at + 1 == parts.len() {
                node.ignored = !place.tracked;
            }
        }
    }
    let indent = root.trim_end_matches('/').rfind('/').map_or(0, |at| at + 1);
    let mut out = format!("```text\n{root}\n");
    branch(&top, &" ".repeat(indent), &mut out);
    out.push_str("```\n\n");
    out
}

fn branch(node: &Dir, prefix: &str, out: &mut String) {
    let mut names: Vec<&String> = node.children.keys().collect();
    names.sort_by_key(|name| !node.children[*name].dir);
    for (index, name) in names.iter().enumerate() {
        let child = &node.children[*name];
        let (fork, carry) = match index + 1 == names.len() {
            true => ("└── ", "    "),
            false => ("├── ", "│   "),
        };
        let slash = match child.dir {
            true => "/",
            false => "",
        };
        let untracked = match child.ignored {
            true => "  (not in git)",
            false => "",
        };
        let _ = writeln!(out, "{prefix}{fork}{name}{slash}{untracked}");
        branch(child, &format!("{prefix}{carry}"), out);
    }
}

fn tree_page(title: &str, tree: &layout::Tree) -> String {
    let mut out = format!("# {title}\n\n{}\n\n", tree.intro);
    out.push_str(&drawn(tree.root, tree.places));
    let writer = tree.places.iter().any(|place| !place.writer.is_empty());
    match writer {
        true => out
            .push_str("| Path | Written by | In git | Description |\n| --- | --- | --- | --- |\n"),
        false => out.push_str("| Path | Description |\n| --- | --- |\n"),
    }
    for place in tree.places {
        let path = place.path.concat();
        let _ = match writer {
            true => writeln!(
                out,
                "| `{path}` | {} | {} | {} |",
                place.writer,
                match place.tracked {
                    true => "yes",
                    false => "no",
                },
                place.what
            ),
            false => writeln!(out, "| `{path}` | {} |", place.what),
        };
    }
    out.push('\n');
    lists(tree.lists, &mut out);
    alert(tree.notes, &mut out);
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

pub fn page(area: Area) -> String {
    match area {
        Area::Repository => return tree_page(area.title(), &layout::REPOSITORY),
        Area::Components => return tree_page(area.title(), &layout::COMPONENT_DIR),
        Area::Repo
        | Area::Component
        | Area::Origins
        | Area::RepoLock
        | Area::Plugin
        | Area::Pipeline
        | Area::Config => {}
    }
    let schemas: Vec<&Section> = SECTIONS.iter().filter(|s| s.area == area).collect();
    let mut out = String::new();
    let depth = match schemas.len() {
        1 => 1,
        _ => {
            let _ = writeln!(out, "# {}\n", area.title());
            2
        }
    };
    for s in schemas {
        out.push_str(&section(s, depth));
    }
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests;
