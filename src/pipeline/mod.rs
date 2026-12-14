pub mod set;

use crate::diag::{Issue, Issues, Source, Span};
use crate::layout;
use crate::model::image::List;
use crate::resolve::library::Libraries;
use std::path::Path;

pub struct Pipeline {
    pub src: Source,
    pub description: String,
    pub triggers: Vec<(Trigger, Span)>,
    pub requires: Vec<(String, Span)>,
    pub provides: Vec<(String, Span)>,
    pub after: Vec<(String, Span)>,
    pub includes: Vec<Include>,
    pub steps: Vec<Step>,
}

#[derive(Clone)]
pub struct Include {
    pub path: String,
    pub library: Option<String>,
    pub span: Span,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Trigger {
    Push,
    Pr,
    Schedule {
        frequency: Option<String>,
        time: Option<String>,
    },
    Tag(String),
    Manual,
}

impl Trigger {
    pub fn word(&self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Pr => "pr",
            Self::Schedule { .. } => "schedule",
            Self::Tag(_) => "tag",
            Self::Manual => "manual",
        }
    }
}

pub struct Step {
    pub name: String,
    pub span: Span,
    pub run: Vec<String>,
    pub requires: Vec<String>,
    pub provides: Vec<String>,
    pub after: Vec<String>,
    pub when: Option<When>,
    pub permissions: Vec<String>,
    pub secrets: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When {
    Publish,
    Pr,
}

impl When {
    pub fn word(self) -> &'static str {
        match self {
            Self::Publish => "publish",
            Self::Pr => "pr",
        }
    }
}

impl Step {
    pub fn per_build(&self) -> bool {
        self.run.iter().any(|word| word.contains("{build}"))
    }
}

pub struct Wanted {
    pub path: String,
    pub library: Option<String>,
    pub span: Span,
    pub triggers: Vec<(Trigger, Span)>,
    pub builds: Option<(Vec<String>, Span)>,
    pub fragments: Vec<Wanted>,
}

pub struct Resolved {
    pub name: String,
    pub triggers: Vec<Trigger>,
    pub builds: Vec<String>,
    pub steps: Vec<Ordered>,
}

pub struct Ordered {
    pub step: Step,
    pub after: Vec<String>,
}

pub fn resolve(list: &List, root: &Path, issues: &mut Issues) -> Vec<Resolved> {
    let plugins: Vec<&str> = list
        .plugins
        .iter()
        .flat_map(crate::plugin::Enabled::provides)
        .collect();
    let src = &list.repo_src;
    let mut out: Vec<(Resolved, Span)> = Vec::new();
    for want in &list.wanted_pipelines {
        let Some(resolved) = one(want, list, root, &plugins, issues) else {
            continue;
        };
        if let Some((_, first)) = out.iter().find(|(held, _)| held.name == resolved.name) {
            issues.push(
                Issue::new(format!("two pipelines are named `{}`", resolved.name), src)
                    .at(*first, "first here")
                    .at(want.span, "and again here")
                    .help("a pipeline's name keys it in plan.json and names the rendered workflow; rename one root file"),
            );
            continue;
        }
        out.push((resolved, want.span));
    }
    out.into_iter().map(|(resolved, _)| resolved).collect()
}

fn one(
    want: &Wanted,
    list: &List,
    root: &Path,
    plugins: &[&str],
    issues: &mut Issues,
) -> Option<Resolved> {
    let (libraries, schema_version, src) = (&list.resolver, list.schema_version, &list.repo_src);
    let builds: Vec<String> = list.builds.iter().map(|build| build.name.clone()).collect();
    let (name, file) = match want.path.strip_prefix("./") {
        Some(path) => {
            let name = crate::model::image::root_name(path);
            let name = name.rsplit('/').next().unwrap_or(name);
            (name.to_string(), root.join(format!("{path}.kdl")))
        }
        None => {
            let dir = located(
                &want.path,
                want.library.as_deref(),
                want.span,
                libraries,
                src,
                issues,
            )?;
            (want.path.clone(), dir.join(layout::PIPELINE_FILE))
        }
    };
    let top = crate::parse::pipeline::load(&file, schema_version, src, issues)?;
    let mut parts = vec![top];
    // A root pipeline file has no fragment folder. Its fragments resolve in the libraries under the pipeline name.
    let base = want
        .path
        .strip_prefix("./")
        .map_or(want.path.as_str(), |_| name.as_str());
    fragments(
        &want.fragments,
        base,
        libraries,
        schema_version,
        src,
        issues,
        &mut parts,
    );
    for part in &parts[1..] {
        if let Some((_, span)) = part.triggers.first() {
            issues.push(
                Issue::new("a fragment declares a `trigger` block", &part.src)
                    .at(*span, "in a fragment")
                    .help("a fragment runs inside the pipeline that includes it; set triggers in the pipeline or under its node in `pipelines`"),
            );
        }
    }

    let included = included(&parts, &name, libraries, schema_version, src, issues);
    let mut defaults = parts[0].triggers.clone();
    if defaults.is_empty() {
        for (trigger, span) in included.iter().flat_map(|part| &part.triggers) {
            if !defaults
                .iter()
                .any(|(held, _)| held.word() == trigger.word())
            {
                defaults.push((trigger.clone(), *span));
            }
        }
    }
    parts.extend(included);
    let triggers = match want.triggers.is_empty() {
        true => defaults.into_iter().map(|(trigger, _)| trigger).collect(),
        false => replaced(&want.triggers, &defaults),
    };
    let selected = match &want.builds {
        Some((named, span)) => {
            for build in named.iter().filter(|build| !builds.contains(build)) {
                issues.push(
                    Issue::new(format!("pipeline `{name}` names build `{build}` and `builds` declares no such build"), src)
                        .at(*span, "not a build")
                        .help(format!("name a build that `builds` declares: {}", builds.join(", "))),
                );
            }
            named.clone()
        }
        None => builds,
    };
    let steps = order(&name, parts, plugins, issues)?;
    Some(Resolved {
        name,
        triggers,
        builds: selected,
        steps,
    })
}

fn located(
    path: &str,
    library: Option<&str>,
    span: Span,
    libraries: &Libraries,
    src: &Source,
    issues: &mut Issues,
) -> Option<std::path::PathBuf> {
    match libraries.pipeline(path, library) {
        Ok((_, dir)) => Some(dir),
        Err(why) => {
            let (problem, label, help) = why.said("pipeline", layout::PIPELINE_FILE, path, None);
            issues.push(Issue::new(problem, src).at(span, label).help(help));
            None
        }
    }
}

fn fragments(
    wanted: &[Wanted],
    parent: &str,
    libraries: &Libraries,
    schema_version: Option<u32>,
    src: &Source,
    issues: &mut Issues,
    parts: &mut Vec<Pipeline>,
) {
    for want in wanted {
        let path = format!("{parent}/{}", want.path);
        let Some(dir) = located(
            &path,
            want.library.as_deref(),
            want.span,
            libraries,
            src,
            issues,
        ) else {
            continue;
        };
        if let Some(part) = crate::parse::pipeline::load(
            &dir.join(layout::PIPELINE_FILE),
            schema_version,
            src,
            issues,
        ) {
            parts.push(part);
        }
        fragments(
            &want.fragments,
            &path,
            libraries,
            schema_version,
            src,
            issues,
            parts,
        );
    }
}

fn included(
    parts: &[Pipeline],
    name: &str,
    libraries: &Libraries,
    schema_version: Option<u32>,
    repo_src: &Source,
    issues: &mut Issues,
) -> Vec<Pipeline> {
    let mut queue: Vec<(Include, Source, Vec<String>)> = parts
        .iter()
        .flat_map(|part| {
            part.includes
                .iter()
                .map(|include| (include.clone(), part.src.clone(), vec![name.to_string()]))
        })
        .collect();
    let mut seen = vec![name.to_string()];
    let mut out: Vec<Pipeline> = Vec::new();
    let mut at = 0;
    while let Some((include, from, chain)) = queue.get(at).cloned() {
        at += 1;
        // A pipeline in a cycle is already in the seen list. The cycle check runs first so that the cycle is reported.
        if chain.contains(&include.path) {
            issues.push(
                Issue::new(
                    format!(
                        "pipelines include each other in a cycle: {} includes {}",
                        chain.join(" includes "),
                        include.path
                    ),
                    &from,
                )
                .at(include.span, "in a cycle")
                .help("drop one include from the cycle"),
            );
            continue;
        }
        if seen.contains(&include.path) {
            continue;
        }
        seen.push(include.path.clone());
        let Some(dir) = located(
            &include.path,
            include.library.as_deref(),
            include.span,
            libraries,
            &from,
            issues,
        ) else {
            continue;
        };
        let Some(part) = crate::parse::pipeline::load(
            &dir.join(layout::PIPELINE_FILE),
            schema_version,
            repo_src,
            issues,
        ) else {
            continue;
        };
        let mut below = chain;
        below.push(include.path);
        queue.extend(
            part.includes
                .iter()
                .map(|next| (next.clone(), part.src.clone(), below.clone())),
        );
        out.push(part);
    }
    out
}

fn replaced(written: &[(Trigger, Span)], defaults: &[(Trigger, Span)]) -> Vec<Trigger> {
    written
        .iter()
        .map(|(trigger, _)| match trigger {
            Trigger::Schedule { frequency, time } => {
                let shipped = defaults.iter().find_map(|(held, _)| match held {
                    Trigger::Schedule { frequency, time } => Some((frequency, time)),
                    _ => None,
                });
                Trigger::Schedule {
                    frequency: frequency
                        .clone()
                        .or_else(|| shipped.and_then(|(held, _)| held.clone())),
                    time: time
                        .clone()
                        .or_else(|| shipped.and_then(|(_, held)| held.clone())),
                }
            }
            other => other.clone(),
        })
        .collect()
}

fn order(
    name: &str,
    parts: Vec<Pipeline>,
    plugins: &[&str],
    issues: &mut Issues,
) -> Option<Vec<Ordered>> {
    let mut steps: Vec<(Step, Source)> = Vec::new();
    let mut requires: Vec<(String, Span, Source)> = Vec::new();
    for part in parts {
        for (capability, span) in part.requires {
            requires.push((capability, span, part.src.clone()));
        }
        for mut step in part.steps {
            step.provides.extend(
                part.provides
                    .iter()
                    .map(|(capability, _)| capability.clone()),
            );
            step.after
                .extend(part.after.iter().map(|(capability, _)| capability.clone()));
            if steps.iter().any(|(held, _)| held.name == step.name) {
                issues.push(
                    Issue::new(
                        format!("pipeline `{name}` holds two steps named `{}`", step.name),
                        &part.src,
                    )
                    .at(step.span, "the second step")
                    .help("a step name is unique in its pipeline; rename one step"),
                );
                continue;
            }
            steps.push((step, part.src.clone()));
        }
    }
    let providers = |capability: &str| -> Vec<usize> {
        steps
            .iter()
            .enumerate()
            .filter(|(_, (step, _))| step.provides.iter().any(|held| held == capability))
            .map(|(at, _)| at)
            .collect()
    };
    let met = |capability: &str| plugins.contains(&capability) || !providers(capability).is_empty();
    let mut failed = false;
    for (capability, span, src) in &requires {
        if !met(capability) {
            failed = true;
            issues.push(unmet(name, capability, *span, src));
        }
    }
    let mut edges: Vec<Vec<usize>> = Vec::new();
    for (at, (step, src)) in steps.iter().enumerate() {
        let mut before: Vec<usize> = Vec::new();
        for capability in &step.requires {
            if !met(capability) {
                failed = true;
                issues.push(unmet(name, capability, step.span, src));
            }
            before.extend(providers(capability));
        }
        for capability in &step.after {
            before.extend(providers(capability));
        }
        before.retain(|held| *held != at);
        before.sort_unstable();
        before.dedup();
        edges.push(before);
    }
    if failed {
        return None;
    }
    let mut placed: Vec<usize> = Vec::new();
    // Each round takes the first ready step so the plan keeps the written order wherever the requirements allow.
    while placed.len() < steps.len() {
        let Some(next) = (0..steps.len())
            .find(|at| !placed.contains(at) && edges[*at].iter().all(|held| placed.contains(held)))
        else {
            let stuck: Vec<&str> = (0..steps.len())
                .filter(|at| !placed.contains(at))
                .map(|at| steps[at].0.name.as_str())
                .collect();
            let (first, src) = &steps[(0..steps.len()).find(|at| !placed.contains(at))?];
            issues.push(
                Issue::new(format!("the steps of pipeline `{name}` wait on each other: {}", stuck.join(", ")), src)
                    .at(first.span, "in the cycle")
                    .help("a step runs after the steps that provide what it requires; drop one `requires` or `after` from the cycle"),
            );
            return None;
        };
        placed.push(next);
    }
    let names: Vec<String> = steps.iter().map(|(step, _)| step.name.clone()).collect();
    let mut taken: Vec<Option<Step>> = steps.into_iter().map(|(step, _)| Some(step)).collect();
    Some(
        placed
            .into_iter()
            .filter_map(|at| {
                Some(Ordered {
                    after: edges[at].iter().map(|held| names[*held].clone()).collect(),
                    step: taken[at].take()?,
                })
            })
            .collect(),
    )
}

fn unmet(name: &str, capability: &str, span: Span, src: &Source) -> Issue {
    let help = match capability.starts_with("plugin:") {
        true => {
            format!("enable a plugin that provides `{capability}` under `plugins` in buildc.kdl")
        }
        false => format!(
            "name a fragment that provides `{capability}` under pipeline `{name}` in `pipelines`"
        ),
    };
    Issue::new(
        format!(
            "pipeline `{name}` requires `{capability}` and no step or enabled plugin provides it"
        ),
        src,
    )
    .at(span, "unmet")
    .help(help)
}

#[cfg(test)]
mod tests {
    use super::Resolved;
    use crate::model::image::List;

    const IMAGE_BUILD: &str = "schema-version 1\ntrigger {\n    push\n    schedule frequency=\"daily\" time=\"04:00\"\n}\nstep \"check\" {\n    run \"check\"\n    provides \"checked\"\n}\nstep \"build\" {\n    run \"build\" \"{build}\"\n    requires \"checked\"\n    provides \"built\"\n}\nstep \"push\" when=\"publish\" {\n    run \"push\" \"{build}\" \"--stage\"\n    requires \"built\"\n    provides \"staged\"\n}\nstep \"promote\" when=\"publish\" {\n    run \"promote\" \"{build}\"\n    requires \"staged\"\n    after \"gate\"\n}\n";

    const GATE: &str = "schema-version 1\nstep \"scan\" {\n    run \"scan\" \"{build}\"\n    requires \"staged\"\n    provides \"gate\"\n}\n";

    pub(super) fn repo(name: &str, pipelines: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("buildc-steps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a temp root");
        std::fs::write(
            root.join("buildc.kdl"),
            format!("schema-version 1\nname \"Root\"\nbuilds {{\n    one \"./one\"\n    two \"./two\"\n}}\npipelines {{\n{pipelines}\n}}\n"),
        )
        .expect("buildc.kdl");
        for build in ["one", "two"] {
            std::fs::write(root.join(format!("{build}.kdl")), "schema-version 1\n")
                .expect("an image file");
        }
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
            std::fs::write(file, text).expect("a pipeline file");
        }
        root
    }

    fn load(name: &str, pipelines: &str, files: &[(&str, &str)]) -> (List, String) {
        let root = repo(name, pipelines, files);
        let (list, issues) = List::load(&root);
        let _ = std::fs::remove_dir_all(&root);
        (list, issues.plain())
    }

    fn steps(pipeline: &Resolved) -> Vec<(&str, Vec<&str>)> {
        pipeline
            .steps
            .iter()
            .map(|ordered| {
                (
                    ordered.step.name.as_str(),
                    ordered.after.iter().map(String::as_str).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_root_pipeline_file_is_named_up_to_its_first_dot() {
        let (list, issues) = load(
            "root-name",
            "    \"./nightly.pipeline\"",
            &[(
                "nightly.pipeline.kdl",
                "schema-version 1\nstep \"check\" {\n    run \"check\"\n}\n",
            )],
        );
        assert!(!issues.contains("nothing reads"), "{issues}");
        assert_eq!(list.pipelines[0].name, "nightly");
    }

    #[test]
    fn two_pipelines_of_one_name_are_refused() {
        let check = "schema-version 1\nstep \"check\" {\n    run \"check\"\n}\n";
        let (_, issues) = load(
            "two-names",
            "    \"./nightly.pipeline\"\n    \"./nightly.ci\"",
            &[("nightly.pipeline.kdl", check), ("nightly.ci.kdl", check)],
        );
        assert!(
            issues.contains("two pipelines are named `nightly`"),
            "{issues}"
        );
    }

    #[test]
    fn steps_run_after_the_steps_that_provide_what_they_require() {
        let (list, issues) = load(
            "order",
            "    image-build {\n        gate\n    }",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                ("pipelines/image-build/gate/pipeline.kdl", GATE),
            ],
        );
        assert!(!issues.contains("pipeline"), "{issues}");
        assert_eq!(
            steps(&list.pipelines[0]),
            [
                ("check", vec![]),
                ("build", vec!["check"]),
                ("push", vec!["build"]),
                ("scan", vec!["push"]),
                ("promote", vec!["push", "scan"]),
            ]
        );
    }

    #[test]
    fn after_adds_no_order_when_no_step_provides_it() {
        let (list, _) = load(
            "after",
            "    image-build",
            &[("pipelines/image-build/pipeline.kdl", IMAGE_BUILD)],
        );
        let promote = steps(&list.pipelines[0]).pop().expect("a step");
        assert_eq!(promote, ("promote", vec!["push"]));
    }

    #[test]
    fn a_trigger_in_a_fragment_is_refused() {
        let (_, issues) = load(
            "fragment-trigger",
            "    image-build {\n        gate\n    }",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                (
                    "pipelines/image-build/gate/pipeline.kdl",
                    &format!("{GATE}trigger {{\n    push\n}}\n"),
                ),
            ],
        );
        assert!(
            issues.contains("a fragment declares a `trigger` block"),
            "{issues}"
        );
    }

    #[test]
    fn a_fragment_named_alone_is_refused_for_what_its_pipeline_provides() {
        let (_, issues) = load(
            "unmet",
            "    gate",
            &[("pipelines/gate/pipeline.kdl", GATE)],
        );
        assert!(
            issues.contains("pipeline `gate` requires `staged` and no step"),
            "{issues}"
        );
    }

    #[test]
    fn a_plugin_requirement_is_met_only_by_an_enabled_plugin() {
        let fragment = "schema-version 1\nrequires \"plugin:sbom\"\nstep \"sbom\" {\n    run \"sbom\" \"{build}\"\n    requires \"built\"\n}\n";
        let (_, issues) = load(
            "plugin",
            "    image-build {\n        sbom\n    }",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                ("pipelines/image-build/sbom/pipeline.kdl", fragment),
            ],
        );
        assert!(
            issues.contains("pipeline `image-build` requires `plugin:sbom` and no step"),
            "{issues}"
        );
    }

    #[test]
    fn a_cycle_of_steps_is_refused() {
        let cycle = "schema-version 1\nstep \"a\" {\n    run \"a\"\n    requires \"b\"\n    provides \"a\"\n}\nstep \"b\" {\n    run \"b\"\n    requires \"a\"\n    provides \"b\"\n}\n";
        let (_, issues) = load(
            "cycle",
            "    loop",
            &[("pipelines/loop/pipeline.kdl", cycle)],
        );
        assert!(
            issues.contains("the steps of pipeline `loop` wait on each other: a, b"),
            "{issues}"
        );
    }

    #[test]
    fn two_steps_of_one_name_are_refused() {
        let twice = "schema-version 1\nstep \"check\" {\n    run \"check\"\n}\n";
        let (_, issues) = load(
            "two-steps",
            "    image-build {\n        again\n    }",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                ("pipelines/image-build/again/pipeline.kdl", twice),
            ],
        );
        assert!(
            issues.contains("pipeline `image-build` holds two steps named `check`"),
            "{issues}"
        );
    }

    #[test]
    fn a_step_that_names_the_build_runs_for_each_build() {
        let (list, _) = load(
            "per-build",
            "    image-build",
            &[("pipelines/image-build/pipeline.kdl", IMAGE_BUILD)],
        );
        let per_build: Vec<bool> = list.pipelines[0]
            .steps
            .iter()
            .map(|ordered| ordered.step.per_build())
            .collect();
        assert_eq!(per_build, [false, true, true, true]);
        assert_eq!(list.pipelines[0].builds, ["one", "two"]);
    }

    #[test]
    fn written_triggers_replace_the_pipelines_own() {
        let (list, issues) = load(
            "triggers",
            "    image-build {\n        trigger {\n            pr\n            schedule time=\"12:30\"\n        }\n    }",
            &[("pipelines/image-build/pipeline.kdl", IMAGE_BUILD)],
        );
        assert!(!issues.contains("pipeline"), "{issues}");
        assert_eq!(
            list.pipelines[0].triggers,
            [
                super::Trigger::Pr,
                super::Trigger::Schedule {
                    frequency: Some("daily".to_string()),
                    time: Some("12:30".to_string()),
                },
            ]
        );
    }

    #[test]
    fn a_pipeline_reads_its_triggers_its_conditions_and_only_a_printable_description() {
        let text = "schema-version 1\ndescription \"Nightly\\u{1b}[2J\"\ntrigger {\n    manual\n    tag pattern=\"v*\"\n}\nstep \"ship\" when=\"publish\" {\n    run \"check\"\n}\n\
                    step \"review\" when=\"pr\" {\n    run \"check\"\n}\n";
        let (list, issues) = load(
            "conditions",
            "    nightly",
            &[("pipelines/nightly/pipeline.kdl", text)],
        );
        assert!(!issues.contains("pipeline `nightly`"), "{issues}");
        let nightly = &list.pipelines[0];
        let file =
            std::env::temp_dir().join(format!("buildc-steps-printable-{}.kdl", std::process::id()));
        std::fs::write(&file, text).unwrap();
        let parsed = crate::parse::pipeline::load(
            &file,
            Some(1),
            &crate::diag::Source::new("buildc.kdl", ""),
            &mut crate::diag::Issues::default(),
        );
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            parsed.map(|pipeline| pipeline.description),
            Some(String::new())
        );
        assert_eq!(
            nightly.triggers,
            [super::Trigger::Manual, super::Trigger::Tag("v*".into())]
        );
        let rendered = crate::emit::plan::pipeline_plan(&list).render();
        assert!(rendered.contains("\"when\": \"publish\""), "{rendered}");
        assert!(rendered.contains("\"when\": \"pr\""), "{rendered}");
    }

    #[test]
    fn only_a_root_pipeline_file_at_the_top_is_named_by_its_path_and_it_takes_no_library() {
        let lint = "schema-version 1\nstep \"check\" {\n    run \"check\"\n}\n";
        let (_, issues) = load(
            "root-library",
            "    \"./nightly.pipeline\" library=\"stable\"\n    \"./other.pipeline\"\n    image-build {\n        \"./extra\"\n    }",
            &[
                ("nightly.pipeline.kdl", lint),
                ("other.pipeline.kdl", lint),
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
            ],
        );
        assert!(
            issues.contains("`./nightly.pipeline` is a root file and takes no `library=`"),
            "{issues}"
        );
        assert!(
            !issues.contains("`./other.pipeline` is a root file"),
            "{issues}"
        );
        assert!(
            issues.contains("`./extra` is not a pipeline name"),
            "{issues}"
        );
    }

    #[test]
    fn a_trigger_block_holds_known_events_and_a_tag_names_its_pattern() {
        let (_, issues) = load(
            "trigger-block",
            "    image-build {\n        trigger {\n            tag\n            nightly\n        }\n        trigger {\n            push\n        }\n    }",
            &[(
                "pipelines/image-build/pipeline.kdl",
                &IMAGE_BUILD.replacen("trigger {", "trigger \"push\"\ntrigger {", 1),
            )],
        );
        for refusal in [
            "this `tag` names no `pattern`",
            "`nightly` is not a trigger",
            "pipeline `image-build` writes `trigger` twice",
            "`trigger` holds its events in a block",
        ] {
            assert!(issues.contains(refusal), "{refusal} in {issues}");
        }
    }

    #[test]
    fn an_included_pipeline_joins_its_steps_and_lends_its_triggers() {
        let secure = "schema-version 1\nimage-build\nstep \"scan\" {\n    run \"scan\" \"{build}\"\n    requires \"built\"\n    provides \"gate\"\n}\n";
        let (list, issues) = load(
            "include",
            "    build-secure",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                ("pipelines/build-secure/pipeline.kdl", secure),
            ],
        );
        assert!(!issues.contains("pipeline"), "{issues}");
        assert_eq!(
            steps(&list.pipelines[0]),
            [
                ("check", vec![]),
                ("build", vec!["check"]),
                ("scan", vec!["build"]),
                ("push", vec!["build"]),
                ("promote", vec!["scan", "push"]),
            ]
        );
        assert_eq!(
            list.pipelines[0].triggers,
            [
                super::Trigger::Push,
                super::Trigger::Schedule {
                    frequency: Some("daily".to_string()),
                    time: Some("04:00".to_string()),
                },
            ]
        );
    }

    #[test]
    fn a_files_own_provides_and_after_apply_to_each_of_its_steps() {
        let gate = "schema-version 1\nprovides \"gate\"\nafter \"built\"\nstep \"scan\" {\n    run \"scan\" \"{build}\"\n}\n";
        let (list, issues) = load(
            "part-capabilities",
            "    image-build {\n        gate\n    }",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                ("pipelines/image-build/gate/pipeline.kdl", gate),
            ],
        );
        assert!(!issues.contains("pipeline"), "{issues}");
        let ordered = steps(&list.pipelines[0]);
        assert!(ordered.contains(&("scan", vec!["build"])), "{ordered:?}");
        assert!(
            ordered.contains(&("promote", vec!["push", "scan"])),
            "{ordered:?}"
        );
    }

    #[test]
    fn an_include_cycle_is_refused_and_a_pipeline_reached_twice_joins_once() {
        let lint = "schema-version 1\nstep \"lint\" {\n    run \"check\"\n}\n";
        let (list, issues) = load(
            "include-diamond",
            "    outer\n    loop-a",
            &[
                (
                    "pipelines/outer/pipeline.kdl",
                    "schema-version 1\nleft\nright\n",
                ),
                ("pipelines/left/pipeline.kdl", "schema-version 1\nshared\n"),
                ("pipelines/right/pipeline.kdl", "schema-version 1\nshared\n"),
                ("pipelines/shared/pipeline.kdl", lint),
                (
                    "pipelines/loop-a/pipeline.kdl",
                    "schema-version 1\nloop-b\n",
                ),
                ("pipelines/loop-b/pipeline.kdl", &format!("loop-a\n{lint}")),
            ],
        );
        assert!(
            issues.contains("pipelines include each other in a cycle"),
            "{issues}"
        );
        assert!(
            issues.contains("loop-a includes loop-b includes"),
            "{issues}"
        );
        assert!(!issues.contains("two steps"), "{issues}");
        assert_eq!(steps(&list.pipelines[0]), [("lint", vec![])]);
    }

    #[test]
    fn a_written_schedule_of_no_known_frequency_is_refused() {
        let (_, issues) = load(
            "frequency",
            "    image-build {\n        trigger {\n            schedule frequency=\"hourly\"\n        }\n    }",
            &[("pipelines/image-build/pipeline.kdl", IMAGE_BUILD)],
        );
        assert!(issues.contains("`hourly` is not a frequency"), "{issues}");
    }

    #[test]
    fn builds_narrows_the_pipeline_and_refuses_an_undeclared_build() {
        let (list, issues) = load(
            "builds",
            "    image-build {\n        builds \"two\" \"three\"\n    }",
            &[("pipelines/image-build/pipeline.kdl", IMAGE_BUILD)],
        );
        assert!(
            issues.contains("pipeline `image-build` names build `three`"),
            "{issues}"
        );
        assert_eq!(list.pipelines[0].builds, ["two", "three"]);
    }

    #[test]
    fn a_fragment_includes_the_fragments_named_below_it() {
        let nested = "schema-version 1\nstep \"attest\" {\n    run \"attest\" \"{build}\"\n    requires \"gate\"\n}\n";
        let (list, issues) = load(
            "nested",
            "    image-build {\n        gate {\n            attest\n        }\n    }",
            &[
                ("pipelines/image-build/pipeline.kdl", IMAGE_BUILD),
                ("pipelines/image-build/gate/pipeline.kdl", GATE),
                ("pipelines/image-build/gate/attest/pipeline.kdl", nested),
            ],
        );
        assert!(!issues.contains("pipeline"), "{issues}");
        assert!(steps(&list.pipelines[0]).contains(&("attest", vec!["scan"])));
    }
}
