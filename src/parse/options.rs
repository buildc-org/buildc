use crate::diag::{Issue, Issues, Source};
use crate::model::options::{
    check_values, is_null, Opt, OptType, Setting, Value, Variant, VersionTracker,
};
use crate::parse::schema::{Arg, Kind, Node, Prop, Say};
use crate::parse::{child, flag, kids, prop, prop_span, string_arg};
use kdl::{KdlNode, KdlValue};

#[rustfmt::skip]
pub(crate) const OPTIONAL: Prop = Prop { name: "optional", kind: Kind::Bool,
    desc: "The option holds no value unless a setting or a flag gives one. An optional option \
        declares no `default`. A `bool` option is never optional.",
    say: Say::new("`{}` must be #true or #false", "not a boolean", "`optional=#true`"),
    missing: Say::NONE };

#[rustfmt::skip]
pub const OPTION: Node = Node::new("option",
    "One value that an image can set on this component.")
    .about("The type decides the value the layer reads, and `buildc check` refuses a default that \
        does not match it. A string value may hold none of `\"`, `\\`, `$`, a backtick or a \
        newline, and a list value may hold no whitespace, because values reach the layer through \
        a `RUN` env prefix.")
    .example("\"version\" type=\"string\"")
    .arg(Arg::Str, Say::new("`option` needs a name", "no name given",
        "`option \"fonts\" type=\"list\" { ... }`"))
    .unique(Say::new("option `{}` is declared twice", "already declared above", ""))
    .props(&[
        Prop { name: "type", kind: Kind::One(&["string", "bool", "list"]),
            desc: "The type of the value. A `string` arrives verbatim, a `bool` arrives as `1` or \
                `0`, and a `list` arrives as a bash array of its strings.",
            say: Say::new("unknown option type `{}`", "not a type", "string, bool or list"),
            missing: Say::new("this `{}` declares no `type`", "type= is required",
                "string, bool or list; an untyped option cannot be checked") },
        OPTIONAL,
    ], Say::new("unknown option property `{}`", "not part of the schema",
        "an option carries `type` and `optional` and holds every other field as a child node"))
    .children(&[
        Node::new("description", "What the option does.").example("\"The Firefox release to install\"")
            .arg(Arg::Str, Say::NONE).once(""),
        Node::new("default", "The value that the component builds with if no image sets one. A string default may read `{image-id}` alone. `buildc generate` writes the id in place of the `{image-id}` reference.").example("\"128.0\"")
            .arg(Arg::Strs, Say::NONE)
            .once("")
            .pick(),
        Node::new("choices", "The values that the option accepts.")
            .about("`buildc check` refuses a default, a variant's value or an image's value outside \
                the list. A `list` option checks each of its values. A `bool` option takes no \
                `choices`.")
            .example("\"stable\" \"beta\"")
            .arg(Arg::Strs, Say::new("`choices` needs at least one value", "nothing listed",
                "`choices \"stable\" \"beta\"`"))
            .once(""),
        Node::new("renovate", "What keeps the value of a `version` option current.")
            .about("The block names the Renovate datasource and the dependency name that the \
                datasource knows. Only an option named `version` of type `string` may carry it, \
                because that is the value Renovate rewrites.")
            .example("datasource=\"repology\" depName=\"fedora_rawhide/firefox\"")
            .arg(Arg::None, Say::new("`renovate` takes no arguments", "unexpected value",
                "`renovate datasource=\"repology\" depName=\"fedora_rawhide/firefox\"`"))
            .once("")
            .props(&[
                Prop { name: "datasource", kind: Kind::Str,
                    desc: "The Renovate datasource that publishes the versions.",
                    say: Say::new("`{}` must be a string", "not a string", ""),
                    missing: Say::new("`{}` declares no datasource", "datasource= is required",
                        "a Renovate datasource, such as `repology` or `github-releases`") },
                Prop { name: "depName", kind: Kind::Str,
                    desc: "The name that the datasource knows the software by.",
                    say: Say::new("`{}` must be a string", "not a string", ""),
                    missing: Say::new("`{}` declares no depName", "depName= is required",
                        "the package as the datasource names it") },
                Prop { name: "extractVersion", kind: Kind::Str,
                    desc: "The pattern that extracts the version from what the datasource reports.",
                    say: Say::new("`{}` must be a string", "not a string", ""),
                    missing: Say::NONE },
            ], Say::new("unknown renovate property `{}`", "not part of the schema",
                "datasource, depName and extractVersion, spelled as Renovate spells them")),
    ], Say::new("unknown node `{}` in an option", "not part of the schema",
        "an option holds `description`, `default`, `choices` and `renovate`"))
    .notes(&[
        "Every declared option with a value reaches the layer of its component as `OPT_<NAME>`. \
         `<NAME>` is the option name in upper case, and each dash becomes an underscore. A `finalize.sh` hook \
         reads only its own component's options.",
        "A default reaches the layer too. `component.sh` reads an option with a default \
         without testing whether it is set.",
        "An option without a value reaches the layer as no variable. The layer runs under `set -u` \
         and a bare read of a missing variable stops the build. `component.sh` tests the variable \
         with `[[ -v OPT_<NAME> ]]` or reads it as `${OPT_<NAME>-}`.",
        "A `string` option's value fills each `{<name>}` that names it in a `packages` or \
         `package-groups` argument, as `packages \"firefox={version}\"` does. \
         A `{<name>}` that names a `bool` or a `list` option, or no option, fails `buildc check`. \
         So does a `{<name>}` that reads an option without a value.",
    ]);

#[rustfmt::skip]
pub const VARIANT: Node = Node::new("variant",
    "A named set of option values that an image selects with `variant=`.")
    .about("An image selects the variant by name with `variant=` on the component entry. Every \
        option that a `set` child names must be declared in the same manifest, and a variant \
        name may appear once.")
    .example("\"wine-only\"")
    .arg(Arg::Str, Say::new("`variant` needs a name", "no name given", ""))
    .unique(Say::new("variant `{}` is declared twice", "already declared above", ""))
    .props(&[], Say::new("unknown variant property `{}`", "not part of the schema",
        "a variant carries its name, and everything else as child nodes"))
    .children(&[
        Node::new("description", "What the variant is for.").example("\"Skip the metadata and .NET payloads\"")
            .arg(Arg::Str, Say::NONE).once(""),
        Node::new("set", "One option that this variant sets, where the option value follows the option name. A string value may read `{image-id}` alone.").example("\"dotnet\" #false")
            .arg(Arg::Keyed("option name", "its value"), Say::new("`set` needs an option name", "no option named", "")),
    ], Say::new("unknown node `{}` in a variant", "not part of the schema",
        "a variant holds `description` and `set`"))
    .notes(&[
        "An image can still set an option on an entry that selects a variant. The option that \
         the image sets wins.",
    ]);

#[rustfmt::skip]
pub const DEFAULT_VARIANT: Node = Node::new("default-variant",
    "The variant that an entry takes when it selects none.")
    .about("A component that declares variants names exactly one default. An entry that writes \
        no `variant=` takes it, and the name must be a declared variant.")
    .example("\"lean\"")
    .arg(Arg::Str, Say::new("`default-variant` needs a variant name", "no name given",
        "`default-variant \"lean\"`"))
    .once("")
    .props(&[], Say::new("unknown `default-variant` property `{}`", "not part of the schema",
        "`default-variant` takes its name and nothing else"))
    .children(&[], Say::new("`default-variant` holds no `{}`", "not part of the schema",
        "a default variant is a component field, so it holds no child nodes"));

impl From<&KdlValue> for Value {
    fn from(value: &KdlValue) -> Self {
        match value {
            KdlValue::String(s) => Self::String(s.clone()),
            KdlValue::Bool(b) => Self::Bool(*b),
            KdlValue::Integer(i) => Self::Integer(*i),
            KdlValue::Float(f) => Self::Float(*f),
            KdlValue::Null => Self::Null,
        }
    }
}

pub fn args(node: &KdlNode) -> Vec<Value> {
    node.entries()
        .iter()
        .filter(|e| e.name().is_none())
        .map(|e| Value::from(e.value()))
        .collect()
}

pub(crate) const REMOVE: &str = "remove";

fn removes(kid: &KdlNode) -> bool {
    kid.name().value() == REMOVE && !args(kid).is_empty()
}

/// A node with only `remove` children sets a list option and is no path segment.
pub(crate) fn is_setting(kid: &KdlNode) -> bool {
    !args(kid).is_empty() || (!kids(kid).is_empty() && kids(kid).iter().all(removes))
}

pub(crate) fn setting(kid: &KdlNode, src: &Source, issues: &mut Issues) -> Setting {
    let name = kid.name().value().to_string();
    let mut removed = Vec::new();
    for held in kids(kid) {
        match removes(held) {
            true => removed.extend(args(held)),
            false => issues.push(
                Issue::new(format!("`{}` is not a `remove` of `{name}`", held.name().value()), src)
                    .at(held.name().span(), "not a value to remove")
                    .help(format!(
                        "an option value holds `remove \"<value>\"` nodes alone, as `{name} \"a\" {{ remove \"b\" }}`"
                    )),
            ),
        }
    }
    Setting {
        name,
        values: args(kid),
        removes: removed,
        backend_library: None,
        span: kid.name().span().into(),
    }
}

pub fn parse_option(node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<Opt> {
    let name = string_arg(node)?.to_string();

    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        || name.is_empty()
    {
        issues.push(
            Issue::new(format!("invalid option name `{name}`"), src)
                .at(node.name().span(), "lowercase, digits and dashes only")
                .help("the name becomes an env var, uppercased with dashes as underscores and prefixed OPT_"),
        );
    }

    if name == "pin" {
        issues.push(
            Issue::new("`pin` is not usable as an option name", src)
                .at(node.name().span(), "reserved")
                .help("an image refuses a `pin` child of a list entry, so this option could never be set"),
        );
    }

    if name == REMOVE {
        issues.push(
            Issue::new("`remove` is not usable as an option name", src)
                .at(node.name().span(), "reserved")
                .help("a `remove` node in an option value takes a value out of a list"),
        );
    }

    if crate::parse::image::is_manifest_node(&name) {
        issues.push(
            Issue::new(format!("`{name}` is not usable as an option name"), src)
                .at(node.name().span(), "a manifest node")
                .help(format!(
                    "a component file reads a `{name}` child of a path segment as the manifest node. \
                     This option could never be set; give the option another name"
                )),
        );
    }

    let description = child(node, "description")
        .and_then(string_arg)
        .map(str::to_string)
        .unwrap_or_default();

    let ty = prop(node, "type").and_then(OptType::parse)?;

    // `[Value::Null]` marks an optional option.
    // A backend option may declare no `default` because its parent's selection node passes the value.
    let default = match flag(node, "optional") {
        true => vec![Value::Null],
        false => child(node, "default").map(args).unwrap_or_default(),
    };
    if let Some(at) = prop_span(node, "optional").filter(|_| flag(node, "optional")) {
        if ty == OptType::Bool {
            issues.push(
                Issue::new(
                    format!("option `{name}` is never optional because it is a bool"),
                    src,
                )
                .at(at, "not usable on a bool")
                .help("give it `default #false` because a bool always holds #true or #false"),
            );
        }
        if let Some(held) = child(node, "default") {
            issues.push(
                Issue::new(
                    format!("optional option `{name}` declares a `default`"),
                    src,
                )
                .at(held.name().span(), "an optional option holds no default")
                .help("keep the `default` or `optional=#true`, never both"),
            );
        }
    }
    let null_default = child(node, "default").filter(|held| is_null(&args(held)));
    if let Some(held) = null_default {
        issues.push(
            Issue::new(format!("the `default` of option `{name}` is #null"), src)
                .at(held.name().span(), "a default holds a value")
                .help("an option without a value declares `optional=#true` and no `default`"),
        );
    }

    let choices: Vec<String> = child(node, "choices")
        .map(|choices| {
            args(choices)
                .iter()
                .filter_map(Value::as_string)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if ty == OptType::Bool && !choices.is_empty() {
        let at = child(node, "choices").map_or(node.name().span(), |choices| choices.name().span());
        issues.push(
            Issue::new(
                format!("option `{name}` is a bool and a bool takes no `choices`"),
                src,
            )
            .at(at, "not usable on a bool")
            .help("a bool already accepts only #true and #false"),
        );
    }

    if child(node, "default").is_some() && !flag(node, "optional") && null_default.is_none() {
        check_values(
            &name,
            ty,
            &choices,
            &default,
            src,
            node.name().span().into(),
            issues,
        );
    }

    let renovate = child(node, "renovate").and_then(|tracker| {
        if name != "version" || ty != OptType::String {
            issues.push(
                Issue::new("`renovate` tracks a `version` option alone", src)
                    .at(
                        tracker.name().span(),
                        "not a `version` option of type `string`",
                    )
                    .help(
                        "the software version is the value that changes, so the option is \
                         `option \"version\" type=\"string\"`",
                    ),
            );
        }
        Some(VersionTracker {
            datasource: prop(tracker, "datasource")?.to_string(),
            dep_name: prop(tracker, "depName")?.to_string(),
            extract_version: prop(tracker, "extractVersion").map(str::to_string),
        })
    });

    Some(Opt {
        name,
        ty,
        description,
        default,
        choices,
        span: node.name().span().into(),
        renovate,
        needs: child(node, "needs")
            .and_then(string_arg)
            .map(str::to_string),
        group: None,
    })
}

pub fn parse_variant(node: &KdlNode) -> Option<Variant> {
    let sets = kids(node)
        .iter()
        .filter(|c| c.name().value() == "set")
        .filter_map(|c| {
            let values = args(c);
            let opt = values.first()?.as_string()?.to_string();
            Some((opt, values[1..].to_vec(), c.name().span().into()))
        })
        .collect();

    Some(Variant {
        name: string_arg(node)?.to_string(),
        sets,
        span: node.name().span().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::OPTION;
    use crate::diag::{Issues, Source};
    use crate::parse::schema::check_text;

    fn parsed(text: &str) -> (Option<crate::model::options::Opt>, String) {
        let doc: kdl::KdlDocument = text.parse().expect("the text is KDL");
        let mut issues = Issues::default();
        let opt = super::parse_option(
            &doc.nodes()[0],
            &Source::new("component.kdl", text),
            &mut issues,
        );
        (opt, issues.plain())
    }

    #[test]
    fn a_version_option_carries_its_tracker() {
        let (opt, said) = parsed(
            "option \"version\" type=\"string\" {\n    default \"1\"\n    renovate datasource=\"repology\" depName=\"fedora_rawhide/firefox\"\n}\n",
        );
        assert!(said.is_empty(), "{said}");
        let tracker = opt
            .and_then(|opt| opt.renovate)
            .expect("the tracker is read");
        assert_eq!(tracker.datasource, "repology");
        assert_eq!(tracker.dep_name, "fedora_rawhide/firefox");
        assert_eq!(tracker.extract_version, None);
    }

    #[test]
    fn an_option_named_after_a_manifest_node_is_refused() {
        let (_, said) = parsed("option \"mode\" type=\"string\" {\n    default \"1\"\n}\n");
        assert!(
            said.contains("`mode` is not usable as an option name"),
            "{said}"
        );
    }

    #[test]
    fn a_tracker_on_another_option_is_refused() {
        for text in [
            "option \"fonts\" type=\"string\" {\n    default \"1\"\n    renovate datasource=\"a\" depName=\"b\"\n}\n",
            "option \"version\" type=\"list\" {\n    default \"1\"\n    renovate datasource=\"a\" depName=\"b\"\n}\n",
        ] {
            let (_, said) = parsed(text);
            assert!(said.contains("tracks a `version` option alone"), "{text}: {said}");
        }
    }

    #[test]
    fn an_option_without_type_is_refused() {
        let issues = check_text(
            "option \"fonts\" {\n    description \"d\"\n}\n",
            &OPTION,
            true,
        )
        .expect("the text is KDL")
        .plain();
        assert!(
            issues.contains("this `option` declares no `type`"),
            "{issues}"
        );
    }

    #[test]
    fn an_option_of_an_unknown_type_is_refused() {
        let issues = check_text(
            "option \"fonts\" type=\"number\" {\n    default \"1\"\n}\n",
            &OPTION,
            true,
        )
        .expect("the text is KDL")
        .plain();
        assert!(issues.contains("unknown option type `number`"), "{issues}");
    }
}
