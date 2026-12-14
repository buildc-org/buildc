use crate::diag::{Issue, Issues, Source, Span};
use crate::parse::{bool_arg, int_arg, kids, string_arg, string_args};
use kdl::{KdlDocument, KdlNode};

#[rustfmt::skip]
pub const FILE_SCHEMA_VERSION: Node = Node::new("schema-version",
    "The schema release that this file is written against.")
    .about("The number states the release the file is written against. `buildc` reports a file \
        whose number differs from the one `buildc.kdl` declares, and it reports a file that \
        carries none.")
    .example("1")
    .arg(Arg::Int, Say::new("`{}` needs a number", "not a version", "`schema-version 1`"))
    .missing(Say::new("this file declares no `{}`", "no schema version",
        "`schema-version 1`, so the repository and every file state which reader they need"))
    .once("")
    .notes(&[
        "A file cannot declare a schema newer than `buildc.kdl`.",
        "Every command that writes a new schema file declares the current version. `buildc` never changes the schema version.",
    ]);

pub struct Say {
    pub text: &'static str,
    pub label: &'static str,
    pub help: &'static str,
}

impl Say {
    pub const NONE: Self = Self::new("", "", "");

    pub const fn new(text: &'static str, label: &'static str, help: &'static str) -> Self {
        Self { text, label, help }
    }

    const fn silent(&self) -> bool {
        self.text.is_empty()
    }

    pub(crate) fn raise(
        &self,
        about: &str,
        span: impl Into<Span>,
        src: &Source,
        issues: &mut Issues,
    ) {
        if self.silent() {
            return;
        }
        let issue = Issue::new(self.text.replace("{}", about), src).at(span, self.label);
        issues.push(match self.help.is_empty() {
            true => issue,
            false => issue.help(self.help.replace("{}", about)),
        });
    }
}

pub const NEEDS_VALUE: Say = Say::new("`{}` needs a value", "nothing given", "");

pub enum Arg {
    None,
    Str,
    MaybeStr,
    Bool,
    Int,
    Strs,
    Names,
    StrPair(&'static str, &'static str),
    /// The node takes a string key and then values of any type, as `set "dotnet" #false` does.
    Keyed(&'static str, &'static str),
    One(&'static [&'static str]),
    MaybeOne(&'static [&'static str]),
    Many(Option<&'static [&'static str]>),
}

pub enum Kind {
    Str,
    Bool,
    Int(i128, i128),
    One(&'static [&'static str]),
}

pub struct Prop {
    pub name: &'static str,
    pub desc: &'static str,
    pub kind: Kind,
    pub say: Say,
    pub missing: Say,
}

pub struct Node {
    pub name: &'static str,
    pub desc: &'static str,
    pub about: &'static str,
    pub arg: Arg,
    pub arg_say: Say,
    pub missing: Say,
    pub once: bool,
    pub dup_help: &'static str,
    pub unique: Say,
    pub empty: Say,
    pub props: &'static [Prop],
    pub prop_say: Say,
    pub children: &'static [Self],
    pub child_say: Say,
    pub notes: &'static [&'static str],
    pub values: &'static [(&'static str, &'static str)],
    pub lists: &'static [(&'static str, &'static [&'static str])],
    pub example: &'static str,
    pub minimal: bool,
    pub pick: bool,
    pub scaffolds: &'static [&'static str],
}

impl Node {
    pub const fn new(name: &'static str, desc: &'static str) -> Self {
        Self {
            name,
            desc,
            about: "",
            arg: Arg::None,
            arg_say: Say::NONE,
            missing: Say::NONE,
            once: false,
            dup_help: "",
            unique: Say::NONE,
            empty: Say::NONE,
            props: &[],
            prop_say: Say::NONE,
            children: &[],
            child_say: Say::NONE,
            notes: &[],
            values: &[],
            lists: &[],
            example: "",
            minimal: false,
            pick: false,
            scaffolds: &[],
        }
    }

    pub const fn scaffolds(mut self, names: &'static [&'static str]) -> Self {
        self.scaffolds = names;
        self
    }

    pub const fn about(mut self, about: &'static str) -> Self {
        self.about = about;
        self
    }

    pub const fn example(mut self, example: &'static str) -> Self {
        self.example = example;
        self
    }

    pub const fn minimal(mut self) -> Self {
        self.minimal = true;
        self
    }

    pub const fn pick(mut self) -> Self {
        self.minimal = true;
        self.pick = true;
        self
    }

    pub const fn notes(mut self, notes: &'static [&'static str]) -> Self {
        self.notes = notes;
        self
    }

    pub const fn values(mut self, values: &'static [(&'static str, &'static str)]) -> Self {
        self.values = values;
        self
    }

    pub const fn lists(
        mut self,
        lists: &'static [(&'static str, &'static [&'static str])],
    ) -> Self {
        self.lists = lists;
        self
    }

    pub const fn arg(mut self, arg: Arg, say: Say) -> Self {
        self.arg = arg;
        self.arg_say = say;
        self
    }

    pub const fn once(mut self, help: &'static str) -> Self {
        self.once = true;
        self.dup_help = help;
        self
    }

    pub const fn unique(mut self, say: Say) -> Self {
        self.unique = say;
        self
    }

    pub const fn missing(mut self, say: Say) -> Self {
        self.missing = say;
        self
    }

    pub const fn empty(mut self, say: Say) -> Self {
        self.empty = say;
        self
    }

    pub const fn props(mut self, props: &'static [Prop], say: Say) -> Self {
        self.props = props;
        self.prop_say = say;
        self
    }

    pub const fn children(mut self, children: &'static [Self], say: Say) -> Self {
        self.children = children;
        self.child_say = say;
        self
    }
}

#[cfg(test)]
pub fn check_text(text: &str, schema: &Node, declared: bool) -> Result<Issues, String> {
    let doc: KdlDocument = text.parse().map_err(|err| format!("{err}"))?;
    let src = Source::new(schema.name, text);
    let mut issues = Issues::default();
    match (declared, doc.nodes().first()) {
        (true, Some(node)) => check(node, schema, &src, &mut issues),
        (true, None) => return Err(format!("`{}` writes no node", schema.name)),
        (false, _) => check_doc(&doc, schema, &src, &mut issues),
    }
    Ok(issues)
}

pub fn check_doc(doc: &KdlDocument, schema: &Node, src: &Source, issues: &mut Issues) {
    walk(doc.nodes(), schema, Span::default(), src, issues);
}

pub fn check_part(nodes: &[KdlNode], schema: &Node, src: &Source, issues: &mut Issues) {
    visit(nodes, schema, src, issues);
}

pub fn check(node: &KdlNode, schema: &Node, src: &Source, issues: &mut Issues) {
    let here: Span = node.name().span().into();
    let about = match schema.name.is_empty() {
        true => node.name().value(),
        false => schema.name,
    };
    match schema.arg {
        Arg::None => {
            if let Some(stray) = node.entries().iter().find(|e| e.name().is_none()) {
                let shown = stray.value().to_string();
                let stray = stray.value().as_string().unwrap_or(&shown);
                schema.arg_say.raise(stray, here, src, issues);
            }
        }
        Arg::Str | Arg::Keyed(..) => {
            if string_arg(node).is_none_or(str::is_empty) {
                schema.arg_say.raise(about, here, src, issues);
            }
        }
        Arg::MaybeStr => {
            let positional = node.entries().iter().find(|entry| entry.name().is_none());
            if positional.is_some() && string_arg(node).is_none_or(str::is_empty) {
                schema.arg_say.raise(about, here, src, issues);
            }
        }
        Arg::Bool => {
            if bool_arg(node).is_none() {
                schema.arg_say.raise(about, here, src, issues);
            }
        }
        Arg::Int => {
            if int_arg(node).is_none() {
                schema.arg_say.raise(about, here, src, issues);
            }
        }
        Arg::Strs => {
            if string_args(node).is_empty() {
                schema.arg_say.raise(about, here, src, issues);
            }
        }
        Arg::Names => {
            if !names_fit(node, about, schema, here, src, issues) {
                return;
            }
        }
        Arg::StrPair(..) => {
            let args: Vec<_> = node
                .entries()
                .iter()
                .filter(|entry| entry.name().is_none())
                .collect();
            if args.len() != 2 || args.iter().any(|entry| entry.value().as_string().is_none()) {
                schema.arg_say.raise(about, here, src, issues);
            }
        }
        Arg::One(set) => {
            let given = string_arg(node);
            if !given.is_some_and(|value| set.contains(&value)) {
                schema
                    .arg_say
                    .raise(given.unwrap_or(about), here, src, issues);
            }
        }
        Arg::Many(set) => {
            for entry in node.entries().iter().filter(|e| e.name().is_none()) {
                let shown = entry.value().to_string();
                let given = entry.value().as_string();
                let fits = given.is_some_and(|value| set.is_none_or(|set| set.contains(&value)));
                if !fits {
                    schema
                        .arg_say
                        .raise(given.unwrap_or(&shown), here, src, issues);
                }
            }
        }
        Arg::MaybeOne(set) => {
            let positional = node.entries().iter().find(|entry| entry.name().is_none());
            if let Some(entry) = positional {
                let given = entry.value().to_string();
                let given = entry.value().as_string().unwrap_or(&given);
                if !set.contains(&given) {
                    schema.arg_say.raise(given, here, src, issues);
                }
            }
        }
    }

    let single = matches!(
        schema.arg,
        Arg::Str | Arg::MaybeStr | Arg::Bool | Arg::Int | Arg::One(_) | Arg::MaybeOne(_)
    );
    if let Some(second) = node
        .entries()
        .iter()
        .filter(|entry| single && entry.name().is_none())
        .nth(1)
    {
        issues.push(
            Issue::new(format!("`{about}` takes one value"), src)
                .at(second.span(), "a second value")
                .help("nodes on one line are separated by `;`"),
        );
    }

    for entry in node.entries() {
        let Some(key) = entry.name().map(|n| n.value()) else {
            continue;
        };
        match schema.props.iter().find(|p| p.name == key) {
            Some(prop) => {
                let ok = match prop.kind {
                    Kind::Str => entry.value().as_string().is_some(),
                    Kind::Bool => entry.value().as_bool().is_some(),
                    Kind::Int(low, high) => entry
                        .value()
                        .as_integer()
                        .is_some_and(|v| (low..=high).contains(&v)),
                    Kind::One(set) => entry.value().as_string().is_some_and(|v| set.contains(&v)),
                };
                if !ok {
                    let about = match prop.kind {
                        Kind::One(_) => entry.value().as_string().unwrap_or(key),
                        Kind::Str | Kind::Bool | Kind::Int(..) => key,
                    };
                    prop.say.raise(about, entry.span(), src, issues);
                }
            }
            None => schema.prop_say.raise(key, entry.span(), src, issues),
        }
    }

    for prop in schema.props {
        if prop.missing.silent()
            || node
                .entries()
                .iter()
                .any(|e| e.name().map(|n| n.value()) == Some(prop.name))
        {
            continue;
        }
        prop.missing.raise(node.name().value(), here, src, issues);
    }

    walk(kids(node), schema, here, src, issues);
}

fn names_fit(
    node: &KdlNode,
    about: &str,
    schema: &Node,
    here: Span,
    src: &Source,
    issues: &mut Issues,
) -> bool {
    let positional: Vec<_> = node
        .entries()
        .iter()
        .filter(|e| e.name().is_none())
        .collect();
    for entry in positional
        .iter()
        .filter(|e| e.value().as_string().is_none())
    {
        issues.push(
            Issue::new(format!("a `{about}` name has to be a string"), src)
                .at(entry.span(), "not a string")
                .help(format!("quote it: `{about} \"{}\"`", entry.value())),
        );
    }
    let line = positional.len();
    let per_name = schema
        .children
        .iter()
        .any(|entry| entry.name.is_empty() && !entry.props.is_empty());
    let props: Vec<_> = node
        .entries()
        .iter()
        .filter(|e| per_name && e.name().is_some())
        .collect();
    match (line, kids(node).is_empty()) {
        (0, true) => {
            schema.arg_say.raise(about, here, src, issues);
            false
        }
        (0, false) => {
            for entry in &props {
                let key = entry.name().map_or("", |n| n.value());
                issues.push(
                    Issue::new(
                        format!("`{key}` describes one name of the `{about}` block"),
                        src,
                    )
                    .at(entry.span(), "on the block")
                    .help(format!(
                        "move `{key}=` onto the name it describes, inside the block"
                    )),
                );
            }
            props.is_empty()
        }
        (_, false) => {
            issues.push(
                Issue::new(format!("`{about}` writes names on its line and a block"), src)
                    .at(here, "both forms")
                    .help(format!(
                        "write `{about} \"a\" \"b\"`, or `{about} {{ \"a\"; \"b\" }}` with one name on each line"
                    )),
            );
            false
        }
        (1, true) => true,
        (several, true) => {
            for entry in &props {
                let key = entry.name().map_or("", |n| n.value());
                issues.push(
                    Issue::new(
                        format!("`{key}` describes one name, and this `{about}` writes {several}"),
                        src,
                    )
                    .at(entry.span(), "several names")
                    .help(format!(
                        "write the names as a block, with `{key}=` on the name it describes"
                    )),
                );
            }
            true
        }
    }
}

fn walk(children: &[KdlNode], schema: &Node, here: Span, src: &Source, issues: &mut Issues) {
    if children.is_empty() {
        schema.empty.raise(schema.name, here, src, issues);
    }
    visit(children, schema, src, issues);
    for sub in schema.children {
        if sub.missing.silent() || children.iter().any(|c| c.name().value() == sub.name) {
            continue;
        }
        sub.missing.raise(sub.name, here, src, issues);
    }
}

fn visit(children: &[KdlNode], schema: &Node, src: &Source, issues: &mut Issues) {
    let mut seen: Vec<(&str, &str, Span)> = Vec::new();
    for child in children {
        let name = child.name().value();
        let span: Span = child.name().span().into();
        let Some(sub) = schema
            .children
            .iter()
            .find(|c| c.name == name)
            .or_else(|| schema.children.iter().find(|c| c.name.is_empty()))
        else {
            schema.child_say.raise(name, span, src, issues);
            continue;
        };
        let key = match sub.once {
            true => Some(name),
            false => match sub.unique.silent() {
                true => None,
                false if sub.name.is_empty() => (!string_args(child).is_empty()).then_some(name),
                false => string_arg(child),
            },
        };
        if let Some(key) = key {
            if let Some((_, _, first)) = seen.iter().find(|(n, k, _)| *n == sub.name && *k == key) {
                match sub.once {
                    true => {
                        let issue = Issue::new(format!("`{name}` is declared twice"), src)
                            .at(*first, "first here")
                            .at(span, "and again here");
                        issues.push(match sub.dup_help.is_empty() {
                            true => issue,
                            false => issue.help(sub.dup_help),
                        });
                    }
                    false => sub.unique.raise(key, span, src, issues),
                }
                continue;
            }
            seen.push((sub.name, key, span));
        }
        check(child, sub, src, issues);
    }
}

#[cfg(test)]
mod tests {
    use super::check_text;
    use crate::parse::component::COMPONENT;

    #[test]
    fn a_second_value_on_a_single_value_node_names_the_semicolon() {
        let said = check_text(
            "description \"Apps\" packages \"htop\"\n",
            &COMPONENT,
            false,
        )
        .expect("the text is KDL")
        .plain();
        assert!(said.contains("`description` takes one value"), "{said}");
        assert!(said.contains("separated by `;`"), "{said}");
        let said = check_text(
            "description \"Apps\"; packages \"htop\"\nvariant \"v\" { set \"fonts\" \"a\" \"b\"; }\n",
            &COMPONENT,
            false,
        )
        .expect("the text is KDL")
        .plain();
        assert!(!said.contains("takes one value"), "{said}");
    }
}
