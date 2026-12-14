use crate::diag::{Issue, Issues, Source, Span};
use crate::model::image::is_name;
use crate::parse::schema::{check_doc, Arg, Kind, Node, Prop, Say, FILE_SCHEMA_VERSION};
use crate::parse::{child, kids, prop, prop_span, string_arg, string_args, syntax_issue};
use crate::pipeline::{Include, Pipeline, Step, Trigger, Wanted, When};
use kdl::{KdlDocument, KdlNode};
use std::path::Path;

const BARE: Say = Say::new(
    "a permission takes no value",
    "unexpected value",
    "write the permission alone, as `registry-write`",
);

#[rustfmt::skip]
const FREQUENCY: Prop = Prop { name: "frequency", kind: Kind::One(&["daily", "weekly"]),
    desc: "How often the schedule runs. `weekly` runs on Monday.",
    say: Say::new("`{}` is not a frequency", "not daily or weekly",
        "`frequency=\"weekly\"` to run on Monday or `frequency=\"daily\"`"),
    missing: Say::NONE };

#[rustfmt::skip]
const TIME: Prop = Prop { name: "time", kind: Kind::Str,
    desc: "The hour and minute in UTC that the schedule runs at.",
    say: Say::new("`{}` needs an hour and minute", "not a string", "`time=\"04:00\"`, in UTC"),
    missing: Say::NONE };

const EVENT: Say = Say::new(
    "an event takes no value",
    "unexpected value",
    "write the event alone, as `push`, and its settings as properties",
);

#[rustfmt::skip]
const PATTERN: Prop = Prop { name: "pattern", kind: Kind::Str,
    desc: "A glob over git tag names. `v*` starts the pipeline for `v1.2.0`.",
    say: Say::new("`{}` needs a tag pattern", "not a string", "`pattern=\"v*\"`"),
    missing: Say::new("this `{}` names no `pattern`", "no pattern",
        "name the tags that start the pipeline, as `tag pattern=\"v*\"`") };

#[rustfmt::skip]
const TRIGGER: Node = Node::new("trigger", "The events that start the pipeline.")
    .about("A pipeline runs on its own triggers unless `buildc.kdl` writes a `trigger` block under \
        its node. The written block replaces the pipeline's own. A written `schedule` takes a \
        property that it leaves out from the pipeline's own schedule. A fragment declares no trigger.")
    .example("")
    .arg(Arg::None, Say::new("`trigger` holds its events in a block", "not a block",
        "write `trigger { push }`, with one event on each line"))
    .once("one block holds every event that starts the pipeline")
    .empty(Say::new("`trigger` has no events in it", "empty block",
        "name an event, as `push`, or omit the block"))
    .children(&[
        Node::new("push", "A push to `main`.").arg(Arg::None, EVENT).once(""),
        Node::new("pr", "A pull request to `main`.").arg(Arg::None, EVENT).once(""),
        Node::new("schedule", "A run at a set time.")
            .example("frequency=\"daily\" time=\"04:00\"")
            .arg(Arg::None, EVENT)
            .props(&[FREQUENCY, TIME], Say::new("unknown schedule property `{}`", "not part of the schema",
                "a `schedule` accepts `frequency` and `time`"))
            .once(""),
        Node::new("tag", "A git tag whose name matches a pattern.")
            .example("pattern=\"v*\"")
            .arg(Arg::None, EVENT)
            .props(&[PATTERN], Say::new("unknown tag property `{}`", "not part of the schema",
                "a `tag` accepts `pattern`"))
            .once(""),
        Node::new("manual", "A run that the user starts by hand.").arg(Arg::None, EVENT).once(""),
    ], Say::new("`{}` is not a trigger", "not an event",
        "a trigger is `push`, `pr`, `schedule`, `tag` or `manual`"));

#[rustfmt::skip]
const CAPABILITIES: Say = Say::new("`{}` needs a capability name", "nothing named", "`requires \"built\"`");

#[rustfmt::skip]
const STEP: Node = Node::new("step", "One `buildc` command that the pipeline runs.")
    .about("A step runs after every step that provides what it requires. A step whose `run` \
        names `{build}` runs once for each build.")
    .example("\"build\"")
    .arg(Arg::Str, Say::new("`step` needs a name", "no name given", "`step \"build\"`"))
    .unique(Say::new("step `{}` is declared twice", "already declared above", ""))
    .props(&[Prop { name: "when", kind: Kind::One(&["publish", "pr"]),
        desc: "Runs the step only in a run that publishes or only in a pull request.",
        say: Say::new("`{}` is not a condition", "not publish or pr", "`when=\"publish\"`"),
        missing: Say::NONE }], Say::new("unknown step property `{}`", "not part of the schema",
        "a step carries `when`"))
    .children(&[
        Node::new("run", "The `buildc` command and its arguments, without `buildc` itself.")
            .about("A plugin's command runs as any other command. `{build}` stands for the build \
                that one run of the step takes.")
            .example("\"build\" \"{build}\"")
            .arg(Arg::Strs, Say::new("`run` needs a command", "nothing to run", "`run \"check\"`"))
            .once("")
            .missing(Say::new("this step declares no `{}`", "nothing to run", "`run \"<command>\"`")),
        Node::new("requires", "Capabilities that a step before this one provides.")
            .about("A `plugin:` name is met by an enabled plugin and adds no order.")
            .example("\"built\"")
            .arg(Arg::Strs, CAPABILITIES),
        Node::new("provides", "Capabilities that this step provides to the steps after it.")
            .example("\"built\"")
            .arg(Arg::Strs, CAPABILITIES),
        Node::new("after", "Capabilities whose steps run before this one, if any step provides them.")
            .about("`after` adds order and asks for nothing. If no step provides the capability, \
                then it adds no order.")
            .example("\"gate\"")
            .arg(Arg::Strs, CAPABILITIES),
        Node::new("permissions", "What the step needs from the executor.")
            .once("")
            .children(&[
                Node::new("id-token", "An identity token for keyless signing.").arg(Arg::None, BARE).once(""),
                Node::new("registry-write", "Writes to the image registry.").arg(Arg::None, BARE).once(""),
                Node::new("repo-write", "Writes to the repository.").arg(Arg::None, BARE).once(""),
            ], Say::new("unknown permission `{}`", "not part of the schema",
                "`permissions` holds `id-token`, `registry-write` and `repo-write`")),
        Node::new("secret", "The secrets that the step reads, by name.")
            .example("\"REGISTRY_TOKEN\"")
            .arg(Arg::Strs, Say::new("`secret` needs a name", "nothing listed", "")),
    ], Say::new("unknown node `{}` in a step", "not part of the schema",
        "a step holds `run`, `requires`, `provides`, `after`, `permissions` and `secret`"));

#[rustfmt::skip]
const INCLUDE: Node = Node::new("", "Another pipeline, named by its directory, whose steps join this one.")
    .about("All the steps order by one capability graph. The triggers of this file replace the \
        triggers of the included pipeline. If this file has none, then the included pipeline's \
        triggers start it. A pipeline that two includes reach adds its steps once.")
    .example("image-build")
    .arg(Arg::None, Say::new("an included pipeline is named by its node and takes no value",
        "unexpected value", "write the pipeline's directory as the node, as `image-build`"))
    .props(&[Prop { name: "library", kind: Kind::Str,
        desc: "The library that holds the pipeline. If it is absent, then the pipeline resolves \
            from the one library that holds it, or from the default library when several do.",
        say: Say::new("`{}` must be a library name", "not a string", ""),
        missing: Say::NONE }], Say::new("unknown pipeline property `{}`", "not part of the schema",
        "an included pipeline takes `library`"));

#[rustfmt::skip]
pub const PIPELINE: Node = Node::new("pipeline",
    "A pipeline is one run that a trigger starts, as a set of ordered `buildc` commands.")
    .about("A pipeline is a directory in the pipelines folder of a library, and `pipeline.kdl` is \
        its manifest. A directory below it that holds its own `pipeline.kdl` is a fragment. A \
        fragment adds steps to the pipeline when `buildc.kdl` names the fragment. A fragment in another \
        library sits at the same path under the pipelines folder of that library. An executor \
        plugin translates the ordered steps from `plan.json`.")
    .scaffolds(&["schema-version", "description"])
    // Every node outside the schema names an included pipeline.
    .children(&[
        FILE_SCHEMA_VERSION,
        Node::new("description", "One line that names the pipeline when `buildc set pipelines` lists it.")
            .example("\"Check, build, publish and promote each build\"")
            .arg(Arg::Str, Say::new("`description` needs a string", "no description given", ""))
            .once(""),
        TRIGGER,
        Node::new("requires", "Capabilities that the pipeline or the fragment needs as a whole.")
            .about("A fragment requires the `plugin:` name of the plugin that runs its steps. An \
                included pipeline requires what the pipeline that includes it must provide.")
            .example("\"plugin:sbom\"")
            .arg(Arg::Strs, CAPABILITIES),
        Node::new("provides", "Capabilities that every step of this file provides.")
            .example("\"gate\"")
            .arg(Arg::Strs, CAPABILITIES),
        Node::new("after", "Capabilities whose steps run before every step of this file. A capability that no step provides adds no order.")
            .example("\"built\"")
            .arg(Arg::Strs, CAPABILITIES),
        STEP,
        INCLUDE,
    ], Say::NONE);

#[rustfmt::skip]
const NAMED: Node = Node::new("", "One pipeline, named by its directory, or a root pipeline file as `\"./<path>\"`.")
    .about("A child node that names a fragment includes the fragment and its own child nodes. A \
        `trigger` block replaces the pipeline's own triggers, as `trigger` in `pipeline.kdl` \
        describes. `builds` names the builds that the pipeline runs for.")
    .example("image-build")
    .props(&[Prop { name: "library", kind: Kind::Str,
        desc: "The library that holds the pipeline. If it is absent, then the pipeline resolves \
            from the one library that holds it, or from the default library when several do.",
        say: Say::new("`{}` must be a library name", "not a string", ""),
        missing: Say::NONE }], Say::new("unknown pipeline property `{}`", "not part of the schema",
        "a pipeline takes `library`"));

#[rustfmt::skip]
pub const PIPELINES: Node = Node::new("pipelines", "The pipelines that run for this repository.")
    .about("A pipeline runs only when this block names it. The tree follows the pipeline \
        directories, as a build's tree follows the component directories. A pipeline runs for \
        every build unless `builds` names some.")
    .example("")
    .once("a second block would split one set of pipelines in two")
    .empty(Say::new("`pipelines` has no pipelines in it", "empty block",
        "omit the block entirely; a repository that runs no pipeline declares nothing here"))
    .children(&[NAMED], Say::NONE)
    .notes(&[
        "`buildc generate` writes each pipeline into `plan.json` under `pipelines`, with each \
         step and the steps it runs after.",
        "A root pipeline file's name ends at the first dot of its file name. \
         `\"./nightly.pipeline\"` reads `nightly.pipeline.kdl` as the pipeline `nightly`.",
    ]);

pub fn load(
    file: &Path,
    schema_version: Option<u32>,
    repo_src: &Source,
    issues: &mut Issues,
) -> Option<Pipeline> {
    let shown = file.display().to_string();
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) => {
            issues.push(Issue::new(
                format!("cannot read {shown}: {err}"),
                &Source::new(&shown, ""),
            ));
            return None;
        }
    };
    let src = Source::new(&shown, text.clone());
    let doc: KdlDocument = match text.parse() {
        Ok(doc) => doc,
        Err(err) => {
            issues.push(syntax_issue(&err, &shown, &src));
            return None;
        }
    };
    check_doc(&doc, &PIPELINE, &src, issues);
    crate::parse::check_file_version(&doc, schema_version, repo_src, &src, issues);
    let nodes = |name: &'static str| {
        doc.nodes()
            .iter()
            .filter(move |node| node.name().value() == name)
    };
    let triggers = nodes("trigger")
        .flat_map(|node| triggers(node, &src, issues))
        .collect();
    let capabilities = |field: &'static str| -> Vec<(String, Span)> {
        nodes(field)
            .flat_map(|node| {
                string_args(node)
                    .into_iter()
                    .map(|name| (name.to_string(), node.name().span().into()))
            })
            .collect()
    };
    let requires = capabilities("requires");
    let provides = capabilities("provides");
    let after = capabilities("after");
    let includes = doc
        .nodes()
        .iter()
        .filter(|node| {
            !PIPELINE
                .children
                .iter()
                .any(|known| known.name == node.name().value())
        })
        .filter_map(|node| include(node, &src, issues))
        .collect();
    let steps = nodes("step").filter_map(step).collect();
    let description = nodes("description")
        .next()
        .and_then(string_arg)
        .filter(|text| !text.chars().any(char::is_control))
        .unwrap_or_default()
        .to_string();
    Some(Pipeline {
        src,
        description,
        triggers,
        requires,
        provides,
        after,
        includes,
        steps,
    })
}

fn include(node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<Include> {
    let path = node.name().value();
    let span: Span = node.name().span().into();
    if !is_name(path) {
        issues.push(
            Issue::new(format!("`{path}` is not a pipeline name"), src)
                .at(span, "not a name")
                .help("an included pipeline is named by its directory: lowercase letters, digits and dashes, starting with a letter"),
        );
        return None;
    }
    Some(Include {
        path: path.to_string(),
        library: prop(node, "library").map(str::to_string),
        span,
    })
}

fn triggers(block: &KdlNode, src: &Source, issues: &mut Issues) -> Vec<(Trigger, Span)> {
    kids(block)
        .iter()
        .filter_map(|kid| Some((event(kid, src, issues)?, kid.name().span().into())))
        .collect()
}

fn event(node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<Trigger> {
    Some(match node.name().value() {
        "push" => Trigger::Push,
        "pr" => Trigger::Pr,
        "manual" => Trigger::Manual,
        "schedule" => {
            let time = prop(node, "time").map(str::to_string);
            if let (Some(text), Some(at)) = (&time, prop_span(node, "time")) {
                if crate::parse::repo::time(text).is_none() {
                    issues.push(
                        Issue::new(format!("`{text}` is not a time of day"), src)
                            .at(at, "not `HH:MM`")
                            .help("`time=\"04:00\"`, the hour and minute in UTC"),
                    );
                }
            }
            Trigger::Schedule {
                frequency: prop(node, "frequency").map(str::to_string),
                time,
            }
        }
        "tag" => Trigger::Tag(prop(node, "pattern")?.to_string()),
        _ => return None,
    })
}

fn step(node: &KdlNode) -> Option<Step> {
    let names = |field: &str| -> Vec<String> {
        kids(node)
            .iter()
            .filter(|kid| kid.name().value() == field)
            .flat_map(|kid| string_args(kid).into_iter().map(str::to_string))
            .collect()
    };
    Some(Step {
        name: string_arg(node)?.to_string(),
        span: node.name().span().into(),
        run: names("run"),
        requires: names("requires"),
        provides: names("provides"),
        after: names("after"),
        when: match prop(node, "when") {
            Some("publish") => Some(When::Publish),
            Some("pr") => Some(When::Pr),
            _ => None,
        },
        permissions: child(node, "permissions")
            .map(|block| {
                kids(block)
                    .iter()
                    .map(|kid| kid.name().value().to_string())
                    .collect()
            })
            .unwrap_or_default(),
        secrets: names("secret"),
    })
}

pub(crate) fn is_setting(name: &str) -> bool {
    matches!(name, "builds" | "trigger")
}

pub fn wanted(block: &KdlNode, src: &Source, issues: &mut Issues) -> Vec<Wanted> {
    kids(block)
        .iter()
        .filter_map(|node| named(node, true, src, issues))
        .collect()
}

fn named(node: &KdlNode, top: bool, src: &Source, issues: &mut Issues) -> Option<Wanted> {
    let path = node.name().value().to_string();
    let span: Span = node.name().span().into();
    let valid = match path.strip_prefix("./") {
        Some(file) => top && crate::model::image::is_root_path(file),
        None => is_name(&path),
    };
    if !valid {
        let help = match top {
            true => "a pipeline is named by its directory, or by a root file as `\"./nightly.pipeline\"`",
            false => "a fragment is named by its directory: lowercase letters, digits and dashes, starting with a letter",
        };
        issues.push(
            Issue::new(format!("`{path}` is not a pipeline name"), src)
                .at(span, "not a name")
                .help(help),
        );
        return None;
    }
    let mut wanted = Wanted {
        library: prop(node, "library").map(str::to_string),
        path,
        span,
        triggers: Vec::new(),
        builds: None,
        fragments: Vec::new(),
    };
    if wanted.library.is_some() && wanted.path.starts_with("./") {
        issues.push(
            Issue::new(
                format!("`{}` is a root file and takes no `library=`", wanted.path),
                src,
            )
            .at(span, "in no library")
            .help("a root pipeline file lives in this repository; drop `library=`"),
        );
    }
    let mut written: Option<Span> = None;
    for kid in kids(node) {
        let word = kid.name().value();
        let at: Span = kid.name().span().into();
        if is_setting(word) {
            if !top {
                issues.push(
                    Issue::new(format!("`{word}` is set on fragment `{}`", wanted.path), src)
                        .at(at, "on a fragment")
                        .help("a fragment runs inside its pipeline; set triggers and `builds` on the pipeline's node"),
                );
                continue;
            }
            if word == "builds" {
                wanted.builds = Some((
                    string_args(kid).into_iter().map(str::to_string).collect(),
                    at,
                ));
                continue;
            }
            if let Some(first) = written {
                issues.push(
                    Issue::new(
                        format!("pipeline `{}` writes `trigger` twice", wanted.path),
                        src,
                    )
                    .at(first, "first here")
                    .at(at, "and again here")
                    .help("one `trigger` block holds every event that starts the pipeline"),
                );
                continue;
            }
            written = Some(at);
            crate::parse::schema::check(kid, &TRIGGER, src, issues);
            wanted.triggers = triggers(kid, src, issues);
            continue;
        }
        wanted.fragments.extend(named(kid, false, src, issues));
    }
    Some(wanted)
}
