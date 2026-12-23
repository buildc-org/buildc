pub mod asset;
pub mod component;
pub mod config;
pub(crate) mod declaration;
pub mod disk;
pub mod image;
pub mod local;
pub mod options;
pub mod pipeline;
pub mod plugin;
pub mod remote;
pub mod repo;
pub mod schema;
pub(crate) mod tree;

use crate::diag::{Issue, Issues, Source, Span};
use crate::model::image::{is_name, SCHEMA_VERSION};
use kdl::{KdlDocument, KdlNode};

pub(crate) fn check_file_version(
    doc: &KdlDocument,
    repo_version: Option<u32>,
    repo_src: &Source,
    src: &Source,
    issues: &mut Issues,
) {
    let Some(repo_version) = repo_version else {
        return;
    };
    let Some(node) = doc
        .nodes()
        .iter()
        .find(|node| node.name().value() == "schema-version")
    else {
        return;
    };
    let Some(version) = int_arg(node) else {
        return;
    };
    if version == i128::from(repo_version) {
        return;
    }

    let relation = match version > i128::from(repo_version) {
        true => "newer than the repository",
        false => "older than the repository",
    };
    issues.push(
        Issue::new(
            format!(
                "{} declares schema version {version}, but {} declares {repo_version}",
                src.name(),
                repo_src.name()
            ),
            src,
        )
        .at(node.name().span(), relation)
        .help(match version > i128::from(SCHEMA_VERSION) {
            true => format!(
                "this tool knows schema {SCHEMA_VERSION}; use the release that reads schema {version}, or write the file against schema {repo_version}"
            ),
            false => format!(
                "write the file against schema {repo_version}; an older reader is used only when this release carries that schema"
            ),
        }),
    );
}

pub(crate) fn check_capability(name: &str, span: Span, src: &Source, issues: &mut Issues) {
    if name.split('/').all(is_name) {
        return;
    }
    if name.starts_with('/') {
        issues.push(
            Issue::new(
                format!("`{name}` is a path where a capability is named"),
                src,
            )
            .at(span, "a name, such as `ssh` or `bootc`")
            .help(
                "a capability is a name; a component that ships it at a path writes \
                     `provides \"<name>\" witness=\"<path>\"`, and the build checks that path",
            ),
        );
        return;
    }
    issues.push(
        Issue::new(format!("invalid capability name `{name}`"), src)
            .at(span, "lowercase, digits and dashes, starting with a letter")
            .help(
                "a name is one or more segments joined by `/`, such as `rpm/dnf5`, and each \
                 segment starts with a lowercase letter",
            ),
    );
}

pub(crate) fn variable(name: &str, node: &KdlNode, src: &Source, issues: &mut Issues) -> bool {
    let valid = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid {
        issues.push(
            Issue::new(format!("`{name}` is not a variable name"), src)
                .at(node.name().span(), "not a variable")
                .help(
                    "a variable name starts with a letter or `_` and holds letters, digits and `_`",
                ),
        );
    }
    valid
}

pub(crate) fn check_path(path: &str, span: Span, src: &Source, issues: &mut Issues) {
    if path.starts_with('/') {
        return;
    }
    issues.push(
        Issue::new(format!("`{path}` is not an absolute path"), src)
            .at(span, "an absolute path")
            .help(
                "the path is checked on the finished image, where nothing has a working directory",
            ),
    );
}

pub(crate) fn placeholders(url: &str) -> impl Iterator<Item = &str> {
    url.match_indices('{').map(|(at, _)| {
        url[at..]
            .find('}')
            .map_or(&url[at..], |end| &url[at..=at + end])
    })
}

pub(crate) fn check_sha256(
    sha256: &str,
    subject: &str,
    span: Span,
    src: &Source,
    issues: &mut Issues,
) {
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        issues.push(
            Issue::new(format!("{subject} has a malformed sha256"), src)
                .at(span, "not 64 hex digits")
                .help("sha256sum output, lowercase"),
        );
    } else if sha256.chars().any(|c| c.is_ascii_uppercase()) {
        issues.push(
            Issue::new(format!("{subject} has an uppercase sha256"), src)
                .at(span, "lowercase, as sha256sum writes it")
                .help("the checksum workflow rewrites this line by matching the pinned value, so its case has to be the one sha256sum produces"),
        );
    }
}

pub(crate) fn syntax_issue(err: &kdl::KdlError, file: &str, src: &Source) -> Issue {
    let mut issue = Issue::new(format!("{file} is not valid KDL"), src);
    for found in &err.diagnostics {
        let label = found
            .message
            .clone()
            .or_else(|| found.label.clone())
            .unwrap_or_else(|| "here".into());
        issue = issue.at(found.span, label);
    }
    let issue = match err.diagnostics.iter().find_map(|d| d.help.clone()) {
        Some(help) => issue.help(help),
        None => issue,
    };
    issue.blocks_edit()
}

pub(crate) fn string_arg(node: &KdlNode) -> Option<&str> {
    node.entries()
        .iter()
        .find(|e| e.name().is_none())
        .and_then(|e| e.value().as_string())
}

pub(crate) fn bool_arg(node: &KdlNode) -> Option<bool> {
    node.entries()
        .iter()
        .find(|e| e.name().is_none())
        .and_then(|e| e.value().as_bool())
}

pub(crate) fn int_arg(node: &KdlNode) -> Option<i128> {
    node.entries()
        .iter()
        .find(|e| e.name().is_none())
        .and_then(|e| e.value().as_integer())
}

pub(crate) fn string_args(node: &KdlNode) -> Vec<&str> {
    node.entries()
        .iter()
        .filter(|e| e.name().is_none())
        .filter_map(|e| e.value().as_string())
        .collect()
}

pub(crate) struct Named<'a> {
    pub name: &'a str,
    pub node: &'a KdlNode,
    pub span: Span,
}

pub(crate) fn names(node: &KdlNode) -> Vec<Named<'_>> {
    let line = string_args(node);
    match line.is_empty() {
        true => kids(node)
            .iter()
            .map(|kid| Named {
                name: kid.name().value(),
                node: kid,
                span: kid.name().span().into(),
            })
            .collect(),
        false => node
            .entries()
            .iter()
            .filter(|entry| entry.name().is_none())
            .filter_map(|entry| {
                entry.value().as_string().map(|name| Named {
                    name,
                    node,
                    span: entry.span().into(),
                })
            })
            .collect(),
    }
}

pub(crate) fn prop<'a>(node: &'a KdlNode, key: &str) -> Option<&'a str> {
    node.entries()
        .iter()
        .find(|e| e.name().map(|n| n.value()) == Some(key))
        .and_then(|e| e.value().as_string())
}

pub(crate) fn int_prop(node: &KdlNode, key: &str) -> Option<i128> {
    node.entries()
        .iter()
        .find(|e| e.name().map(|n| n.value()) == Some(key))
        .and_then(|e| e.value().as_integer())
}

pub(crate) fn boolean(node: &KdlNode, key: &str) -> Option<bool> {
    node.entries()
        .iter()
        .find(|e| e.name().map(|n| n.value()) == Some(key))
        .and_then(|e| e.value().as_bool())
}

pub(crate) fn flag(node: &KdlNode, key: &str) -> bool {
    boolean(node, key).unwrap_or(false)
}

pub(crate) fn prop_span(node: &KdlNode, key: &str) -> Option<Span> {
    node.entries()
        .iter()
        .find(|e| e.name().map(|n| n.value()) == Some(key))
        .map(|e| e.span().into())
}

pub(crate) fn kids(node: &KdlNode) -> &[KdlNode] {
    node.children().map(|c| c.nodes()).unwrap_or_default()
}

pub(crate) fn block_close(node: &KdlNode, text: &str) -> Option<usize> {
    node.children()?;
    let span: Span = node.span().into();
    text[..span.offset + span.len].rfind('}')
}

pub(crate) fn child<'a>(node: &'a KdlNode, name: &str) -> Option<&'a KdlNode> {
    kids(node).iter().find(|c| c.name().value() == name)
}

pub(crate) fn text(node: &KdlNode, name: &str) -> String {
    child(node, name)
        .and_then(string_arg)
        .unwrap_or_default()
        .to_string()
}
