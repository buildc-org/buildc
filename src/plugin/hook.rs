use crate::diag::{Issue, Issues, Source, Span};
use crate::init::Scratch;
use crate::layout;
use crate::plugin::container::{call, Launch, PLAN};
use crate::plugin::{Enabled, Hook, Plugin};
use common::json::{self, Json};
use std::path::{Path, PathBuf};

impl Hook {
    fn word(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Generate => "generate",
        }
    }
}

fn answering(plugins: &[Enabled], hook: Hook) -> Vec<(&Enabled, String, &Plugin)> {
    plugins
        .iter()
        .flat_map(|enabled| {
            let parent = &enabled.plugin.name;
            enabled.interfaces().map(move |plugin| {
                let name = match std::ptr::eq(plugin, &enabled.plugin) {
                    true => parent.clone(),
                    false => format!("{parent}/{}", plugin.name),
                };
                (enabled, name, plugin)
            })
        })
        .filter(|(_, _, plugin)| plugin.hooks.contains(&hook))
        .collect()
}

pub fn wanted(plugins: &[Enabled], hook: Hook) -> bool {
    !answering(plugins, hook).is_empty()
}

/// A hook reads the plan that this run computed. `generated/plan.json` still holds the plan of the last generate.
fn plan_file(plan: &str) -> Result<Scratch, String> {
    crate::plugin::container::private_file("buildc-plan", "plan.json", plan.as_bytes())
}

fn ask(
    enabled: &Enabled,
    name: &str,
    plugin: &Plugin,
    hook: Hook,
    root: &Path,
    plan: &Path,
) -> Result<Json, String> {
    let document = Json::object([
        ("v", Json::number(1)),
        ("hook", Json::string(hook.word())),
        ("plugin", Json::string(name)),
        (
            "enabled",
            Json::strings(
                enabled
                    .plugin
                    .children
                    .iter()
                    .map(|child| child.name.clone()),
            ),
        ),
        ("plan", Json::string(PLAN)),
    ])
    .render();
    let launch = Launch {
        plugin,
        env: &enabled.env,
        repo: root,
        args: Vec::new(),
        plan: Some(plan),
        image: None,
        exec: None,
        handoff: None,
        // A hook returns its files in its answer so that buildc checks each path before it writes the file.
        writable: false,
        stdin: true,
        terminal: false,
        files: &[],
        unconfined: false,
        typed_secrets: &[],
    };
    let (status, out) = call(&launch, Some(document.as_bytes()))?;
    let hook = hook.word();
    if !status.success() {
        return Err(format!(
            "plugin `{name}` failed its `{hook}` hook with {status}"
        ));
    }
    let text = String::from_utf8(out).map_err(|_| {
        format!("plugin `{name}` answered its `{hook}` hook with text that is not UTF-8")
    })?;
    let answer = Json::parse(&text).map_err(|err| {
        format!("plugin `{name}` answered its `{hook}` hook with JSON that does not parse: {err}")
    })?;
    match json::number(&answer, "v") {
        Some(1) => Ok(answer),
        _ => Err(format!(
            "plugin `{name}` answered its `{hook}` hook without `\"v\": 1` and buildc reads only that answer version"
        )),
    }
}

fn failed(plugin: &Plugin, why: String) -> Issue {
    let manifest = plugin.dir.join(layout::PLUGIN_FILE);
    Issue::new(why, &Source::new(manifest.display().to_string(), "")).help(
        "the author of the plugin fixes the failure; any error output of the plugin shows above",
    )
}

pub fn check(plugins: &[Enabled], root: &Path, plan: &str, issues: &mut Issues) {
    let asked = answering(plugins, Hook::Check);
    if asked.is_empty() {
        return;
    }
    let held = match plan_file(plan) {
        Ok(held) => held,
        Err(why) => return issues.push(Issue::new(why, &Source::new(layout::REPO_FILE, ""))),
    };
    let plan = held.0.join("plan.json");
    for (enabled, name, plugin) in asked {
        if let Err(issue) = enabled.agreed() {
            issues.push(issue);
            continue;
        }
        match ask(enabled, &name, plugin, Hook::Check, root, &plan) {
            Ok(answer) => findings(&name, &answer, root, issues),
            Err(why) => issues.push(failed(plugin, why)),
        }
    }
}

fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}

/// The file may not exist yet. Its nearest existing folder decides where the file lands.
/// A link as the last part could point anywhere on the host.
fn resolved_inside(root: &Path, path: &str) -> bool {
    let Ok(home) = root.canonicalize() else {
        return false;
    };
    let target = root.join(path);
    let Some(existing) = target.ancestors().skip(1).find(|dir| dir.exists()) else {
        return false;
    };
    let Ok(real) = existing.canonicalize() else {
        return false;
    };
    let below = real
        .strip_prefix(&home)
        .is_ok_and(|rest| rest.components().all(|part| part.as_os_str() != ".git"));
    let is_link =
        std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.file_type().is_symlink());
    !is_link && below
}

fn findings(name: &str, answer: &Json, root: &Path, issues: &mut Issues) {
    for finding in json::items(answer, "findings") {
        let Some(message) = json::text(finding, "message") else {
            issues.push(
                Issue::new(
                    format!("plugin `{name}` gave a finding with no `message`"),
                    &Source::new(layout::REPO_FILE, ""),
                )
                .help("each finding carries `message` and may carry `file`, `line`, `label` and `help`"),
            );
            continue;
        };
        let message = format!("plugin `{name}`: {}", printable(&message));
        let label = json::text(finding, "label")
            .map_or_else(|| "here".to_string(), |label| printable(&label));
        // A finding never shows the text of a file outside the repository.
        let file = json::text(finding, "file")
            .filter(|file| crate::parse::plugin::inside(file) && resolved_inside(root, file));
        let issue = match file {
            Some(file) => {
                let text = std::fs::read_to_string(root.join(&file)).unwrap_or_default();
                let span = json::number(finding, "line").and_then(|line| line_span(&text, line));
                let issue = Issue::new(message, &Source::new(&file, text));
                match span {
                    Some(span) => issue.at(span, label),
                    None => issue,
                }
            }
            None => Issue::new(message, &Source::new(format!("plugin `{name}`"), "")),
        };
        issues.push(match json::text(finding, "help") {
            Some(help) => issue.help(printable(&help)),
            None => issue,
        });
    }
}

fn line_span(text: &str, line: u32) -> Option<Span> {
    let at = usize::try_from(line).ok()?.checked_sub(1)?;
    let mut offset = 0;
    for (index, held) in text.split('\n').enumerate() {
        if index == at {
            return Some(Span {
                offset,
                len: held.len(),
            });
        }
        offset += held.len() + 1;
    }
    None
}

pub struct Generated {
    pub files: Vec<(PathBuf, String)>,
    pub record: Vec<(String, Vec<String>)>,
}

pub fn generate(
    plugins: &[Enabled],
    root: &Path,
    plan: &str,
    taken: &[(PathBuf, String)],
    issues: &mut Issues,
) -> Generated {
    let mut written: Vec<(PathBuf, String)> = Vec::new();
    let mut record: Vec<(String, Vec<String>)> = Vec::new();
    let asked = answering(plugins, Hook::Generate);
    if asked.is_empty() {
        return Generated {
            files: written,
            record,
        };
    }
    let held = match plan_file(plan) {
        Ok(held) => held,
        Err(why) => {
            issues.push(Issue::new(why, &Source::new(layout::REPO_FILE, "")));
            return Generated {
                files: written,
                record,
            };
        }
    };
    let plan = held.0.join("plan.json");
    for (enabled, name, plugin) in asked {
        if let Err(issue) = enabled.agreed() {
            issues.push(issue);
            continue;
        }
        let answer = match ask(enabled, &name, plugin, Hook::Generate, root, &plan) {
            Ok(answer) => answer,
            Err(why) => {
                issues.push(failed(plugin, why));
                continue;
            }
        };
        let mut paths: Vec<String> = Vec::new();
        for file in json::items(&answer, "files") {
            let (Some(path), Some(content)) =
                (json::text(file, "path"), json::text(file, "content"))
            else {
                issues.push(failed(
                    plugin,
                    format!("plugin `{name}` returned a file without `path` and `content`"),
                ));
                continue;
            };
            if let Err(why) = placed(root, plugin, &path, taken, &written) {
                issues.push(failed(
                    plugin,
                    format!("plugin `{name}` returned `{}` {why}", printable(&path)),
                ));
                continue;
            }
            written.push((PathBuf::from(&path), content));
            paths.push(path);
        }
        if !paths.is_empty() {
            record.push((name, paths));
        }
    }
    Generated {
        files: written,
        record,
    }
}

fn placed(
    root: &Path,
    plugin: &Plugin,
    path: &str,
    taken: &[(PathBuf, String)],
    written: &[(PathBuf, String)],
) -> Result<(), String> {
    if !crate::parse::plugin::inside(path) || !resolved_inside(root, path) {
        return Err("outside the repository or inside `.git`".to_string());
    }
    let granted = plugin
        .access
        .writes
        .iter()
        .any(|write| Path::new(path).starts_with(write.trim_end_matches('/')));
    if !granted {
        return Err("outside the paths that its `writes` grants".to_string());
    }
    let path = Path::new(path);
    if path == crate::emit::snapshot::path()
        || taken.iter().chain(written).any(|(held, _)| held == path)
    {
        return Err("that another generator already writes".to_string());
    }
    Ok(())
}

pub fn orphans(root: &Path, files: &[(PathBuf, String)]) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(root.join(crate::emit::snapshot::path())) else {
        return Vec::new();
    };
    let Ok(snapshot) = Json::parse(&text) else {
        return Vec::new();
    };
    let Some(record @ Json::Object(entries)) = json::field(&snapshot, "plugins") else {
        return Vec::new();
    };
    entries
        .iter()
        .flat_map(|(name, _)| json::strings(record, name))
        .filter(|path| crate::parse::plugin::inside(path) && resolved_inside(root, path))
        .map(PathBuf::from)
        .filter(|path| root.join(path).is_file())
        .filter(|path| !files.iter().any(|(written, _)| written == path))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{check, findings, generate, line_span, orphans, placed};
    use crate::diag::Issues;
    use crate::plugin::{probe, Access, Enabled};
    use common::json::Json;
    use std::path::{Path, PathBuf};

    fn repo(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("buildc-hook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nbuilds {\n    one \"./one\"\n}\n",
        )
        .unwrap();
        root
    }

    fn writer(writes: &[&str]) -> crate::plugin::Plugin {
        probe(
            Access {
                writes: writes.iter().map(|path| path.to_string()).collect(),
                ..Access::default()
            },
            false,
        )
    }

    #[test]
    fn a_finding_renders_at_its_line_without_control_characters() {
        let root = repo("finding");
        let answer = Json::parse(
            r#"{"v":1,"findings":[{"message":"builds one image\u001b[2J","file":"buildc.kdl","line":3,"label":"this build","help":"add a second"}]}"#,
        )
        .unwrap();
        let mut issues = Issues::default();
        findings("lint", &answer, &root, &mut issues);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(said.contains("plugin `lint`: builds one image"), "{said}");
        assert!(!said.contains('\u{1b}'), "{said}");
        assert!(said.contains("one \"./one\""), "{said}");
        assert!(said.contains("this build"), "{said}");
        assert!(said.contains("add a second"), "{said}");
    }

    #[test]
    fn a_finding_in_a_file_through_a_link_shows_none_of_its_text() {
        let root = repo("finding-link");
        let away = root.with_extension("key");
        crate::init::put(&away, "PRIVATE KEY\n").unwrap();
        std::os::unix::fs::symlink(&away, root.join("key")).unwrap();
        let answer =
            Json::parse(r#"{"v":1,"findings":[{"message":"look","file":"key","line":1}]}"#)
                .unwrap();
        let mut issues = Issues::default();
        findings("lint", &answer, &root, &mut issues);
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_file(&away).unwrap();
        let said = issues.plain();
        assert!(said.contains("plugin `lint`: look"), "{said}");
        assert!(!said.contains("PRIVATE KEY"), "{said}");
    }

    #[test]
    fn a_generated_file_outside_writes_or_already_written_is_refused() {
        let root = repo("placed");
        let plugin = writer(&[".github/workflows/"]);
        let taken = [(
            PathBuf::from(".github/workflows/image-build.yml"),
            String::new(),
        )];
        let refused = |path: &str| placed(&root, &plugin, path, &taken, &[]).unwrap_err();
        assert!(refused("out/x.yml").contains("outside the paths"));
        assert!(refused(".github/workflows/image-build.yml").contains("already writes"));
        assert!(refused("../x.yml").contains("outside the repository"));
        assert!(placed(&root, &plugin, ".github/workflows/lint.yml", &taken, &[]).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_generated_file_into_a_git_entry_below_the_root_is_refused() {
        let root = repo("gitlink");
        std::fs::create_dir_all(root.join("vendor/nested/.git/hooks")).unwrap();
        // The link `vendor/hooks` reaches a `.git` folder through a name that holds no `.git`.
        std::os::unix::fs::symlink("nested/.git", root.join("vendor/hooks")).unwrap();
        let plugin = writer(&["vendor/"]);
        let gitlink = placed(&root, &plugin, "vendor/tool/.git", &[], &[]).unwrap_err();
        let linked =
            placed(&root, &plugin, "vendor/hooks/hooks/post-checkout", &[], &[]).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(gitlink.contains("outside the repository"), "{gitlink}");
        assert!(linked.contains("outside the repository"), "{linked}");
    }

    #[test]
    fn a_finding_file_with_a_control_character_is_never_printed() {
        let root = repo("finding-escape");
        crate::init::put(&root.join("out\u{1b}]0;owned\u{7}.kdl"), "one\n").unwrap();
        let answer = Json::parse(
            r#"{"v":1,"findings":[{"message":"look","file":"out\u001b]0;owned\u0007.kdl","line":1}]}"#,
        )
        .unwrap();
        let mut issues = Issues::default();
        findings("lint", &answer, &root, &mut issues);
        std::fs::remove_dir_all(&root).unwrap();
        let said = issues.plain();
        assert!(said.contains("plugin `lint`: look"), "{said}");
        assert!(!said.contains('\u{1b}'), "{said}");
    }

    #[test]
    fn a_generated_file_through_a_link_out_of_the_repository_is_refused() {
        let root = repo("link");
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::os::unix::fs::symlink("/tmp", root.join("out/away")).unwrap();
        let plugin = writer(&["out/"]);
        let said = placed(&root, &plugin, "out/away/x", &[], &[]).unwrap_err();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.contains("outside the repository"), "{said}");
    }

    #[test]
    fn a_file_that_a_plugin_stopped_writing_is_an_orphan() {
        let root = repo("orphan");
        crate::init::put(&root.join(".github/workflows/old.yml"), "").unwrap();
        crate::init::put(&root.join(".github/workflows/kept.yml"), "").unwrap();
        crate::init::put(
            &root.join(crate::emit::snapshot::path()),
            r#"{"root":"","files":1,"plugins":{"github":[".github/workflows/old.yml",".github/workflows/kept.yml"]}}"#,
        )
        .unwrap();
        let files = [(PathBuf::from(".github/workflows/kept.yml"), String::new())];
        let found = orphans(&root, &files);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [PathBuf::from(".github/workflows/old.yml")]);
    }

    #[test]
    fn a_recorded_path_through_a_link_out_of_the_repository_is_no_orphan() {
        let root = repo("record-link");
        let away = root.with_extension("away");
        crate::init::put(&away.join("keep"), "").unwrap();
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::os::unix::fs::symlink(&away, root.join("out/away")).unwrap();
        crate::init::put(
            &root.join(crate::emit::snapshot::path()),
            r#"{"plugins":{"github":["out/away/keep"]}}"#,
        )
        .unwrap();
        let found = orphans(&root, &[]);
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&away).unwrap();
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    #[ignore = "runs a rootless podman container; run it with `cargo nextest run --run-ignored all hook`"]
    fn a_running_generate_hook_returns_its_files_and_the_record() {
        let root = repo("live");
        crate::init::put(
            &root.join("hook.sh"),
            "#!/bin/sh\ndocument=$(cat)\ncase \"$document\" in *generate*) ;; *) exit 3 ;; esac\n\
             test -r /plan/plan.json || exit 4\n\
             printf '{\"v\":1,\"files\":[{\"path\":\"out/hello.txt\",\"content\":\"%s\"}]}' \"$OPT_GREETING\"\n",
        )
        .unwrap();
        std::fs::set_permissions(
            root.join("hook.sh"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        let mut plugin = probe(
            Access {
                reads: vec!["hook.sh".into()],
                writes: vec!["out/".into()],
                ..Access::default()
            },
            false,
        );
        plugin.hooks = vec![crate::plugin::Hook::Generate];
        plugin.run.as_mut().unwrap().exec = Some("/repo/hook.sh".into());
        assert_eq!(crate::plugin::resolve(&mut plugin), Vec::<String>::new());
        let enabled = [Enabled {
            plugin,
            library: None,
            pin: None,
            revision: None,
            env: vec![("OPT_GREETING".into(), "hello".into())],
            options: Vec::new(),
            parent_on: true,
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: Vec::new(),
        }];
        let mut issues = Issues::default();
        let written = super::generate(&enabled, &root, "{}", &[], &mut issues);
        let untouched = !root.join("out/hello.txt").exists();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(
            written.files,
            [(PathBuf::from("out/hello.txt"), "hello".to_string())]
        );
        assert_eq!(
            written.record,
            [("probe".to_string(), vec!["out/hello.txt".to_string()])]
        );
        assert!(untouched, "the hook wrote to the repository itself");
    }

    #[test]
    #[ignore = "runs a rootless podman container; run it with `cargo nextest run --run-ignored all hook`"]
    fn an_executor_writes_one_file_for_each_pipeline_in_the_plan() {
        let root = repo("executor");
        crate::init::put(
            &root.join("render.sh"),
            "#!/bin/sh\ncat >/dev/null\n\
             names=$(sed -n '/^  \"pipelines\": {/,/^  }/s/^    \"\\([a-z0-9-]*\\)\": {.*/\\1/p' /plan/plan.json)\n\
             printf '{\"v\":1,\"files\":['\nsep=''\n\
             for name in $names; do\n\
             printf '%s{\"path\":\"out/%s.yml\",\"content\":\"%s\"}' \"$sep\" \"$name\" \"$name\"\nsep=','\ndone\n\
             printf ']}'\n",
        )
        .unwrap();
        std::fs::set_permissions(
            root.join("render.sh"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        let mut plugin = probe(
            Access {
                reads: vec!["render.sh".into()],
                writes: vec!["out/".into()],
                ..Access::default()
            },
            false,
        );
        plugin.hooks = vec![crate::plugin::Hook::Generate];
        plugin.run.as_mut().unwrap().exec = Some("/repo/render.sh".into());
        assert_eq!(crate::plugin::resolve(&mut plugin), Vec::<String>::new());
        let enabled = [Enabled {
            plugin,
            library: None,
            pin: None,
            revision: None,
            env: Vec::new(),
            options: Vec::new(),
            parent_on: true,
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: Vec::new(),
        }];
        let plan = "{\n  \"pipelines\": {\n    \"image-build\": {\n      \"steps\": []\n    },\n    \"nightly\": {\n      \"steps\": []\n    }\n  }\n}\n";
        let mut issues = Issues::default();
        let written = super::generate(&enabled, &root, plan, &[], &mut issues);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        let paths: Vec<&Path> = written
            .files
            .iter()
            .map(|(path, _)| path.as_path())
            .collect();
        assert_eq!(
            paths,
            [
                Path::new("out/image-build.yml"),
                Path::new("out/nightly.yml")
            ]
        );
    }

    fn answering(name: &str, answer: &str, exit: u8) -> PathBuf {
        let tools =
            std::env::temp_dir().join(format!("buildc-hook-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tools);
        crate::plugin::stand_in(
            &tools,
            "podman",
            &format!("cat > /dev/null\nprintf '%s' '{answer}'\nexit {exit}"),
        );
        let system = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{system}", tools.display()));
        std::env::set_var("BUILDC_CONTAINER", "podman");
        tools
    }

    fn hooked(hook: crate::plugin::Hook, writes: &[&str]) -> Enabled {
        let mut plugin = writer(writes);
        plugin.hooks = vec![hook];
        Enabled {
            plugin,
            library: None,
            pin: None,
            revision: None,
            env: Vec::new(),
            options: Vec::new(),
            parent_on: true,
            active: Vec::new(),
            child_options: Vec::new(),
            unagreed: Vec::new(),
            foreign_backends: Vec::new(),
        }
    }

    #[test]
    fn a_check_hook_answers_its_findings_and_a_failed_one_is_named() {
        let root = repo("check-hook");
        let enabled = [hooked(crate::plugin::Hook::Check, &[])];
        let tools = answering(
            "found",
            r#"{"v":1,"findings":[{"message":"one build"}]}"#,
            0,
        );
        let mut issues = Issues::default();
        check(&enabled, &root, "{}", &mut issues);
        let found = issues.plain();
        std::fs::remove_dir_all(&tools).unwrap();
        let tools = answering("failed", "", 3);
        let mut issues = Issues::default();
        check(&enabled, &root, "{}", &mut issues);
        let failed = issues.plain();
        std::fs::remove_dir_all(&tools).unwrap();
        let tools = answering("version", r#"{"v":2}"#, 0);
        let mut issues = Issues::default();
        check(&enabled, &root, "{}", &mut issues);
        let version = issues.plain();
        std::fs::remove_dir_all(&tools).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(found.contains("plugin `probe`: one build"), "{found}");
        assert!(failed.contains("failed its `check` hook"), "{failed}");
        assert!(version.contains("without `\"v\": 1`"), "{version}");
    }

    #[test]
    fn a_generate_hook_returns_its_files_and_the_record_of_them() {
        let root = repo("generate-hook");
        let enabled = [hooked(crate::plugin::Hook::Generate, &["out/"])];
        let tools = answering(
            "files",
            r#"{"v":1,"files":[{"path":"out/hello.txt","content":"hello"}]}"#,
            0,
        );
        let mut issues = Issues::default();
        let written = generate(&enabled, &root, "{}", &[], &mut issues);
        std::fs::remove_dir_all(&tools).unwrap();
        let tools = answering("none", r#"{"v":1,"files":[]}"#, 0);
        let mut quiet = Issues::default();
        let nothing = generate(&enabled, &root, "{}", &[], &mut quiet);
        std::fs::remove_dir_all(&tools).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(
            written.files,
            [(PathBuf::from("out/hello.txt"), "hello".to_string())]
        );
        assert_eq!(
            written.record,
            [("probe".to_string(), vec!["out/hello.txt".to_string()])]
        );
        assert!(quiet.is_empty(), "{}", quiet.plain());
        assert!(nothing.files.is_empty(), "{:?}", nothing.files);
        assert!(nothing.record.is_empty(), "{:?}", nothing.record);
    }

    #[test]
    fn a_line_spans_its_own_text() {
        let span = |offset, len| Some(crate::diag::Span { offset, len });
        assert_eq!(line_span("a\nbb\nccc", 1), span(0, 1));
        assert_eq!(line_span("a\nbb\nccc", 3), span(5, 3));
        assert_eq!(line_span("a\nbb\nccc", 4), None);
        assert_eq!(line_span("a", 0), None);
    }

    #[test]
    fn generate_hands_its_hooks_the_plan_that_the_run_computed() {
        let root = std::env::temp_dir().join(format!("buildc-hook-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nname \"Root\"\nbuilds {\n    one \"./one\"\n}\nplugins {\n    reader\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("one.kdl"),
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n",
        )
        .unwrap();
        // The writes entry turns label separation off. The plan then mounts as `ro` without `z`.
        crate::init::put(
            &root.join("plugins/reader/plugin.kdl"),
            &format!(
                "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
                 run {{\n    image \"example.invalid/reader@sha256:{}\"\n}}\n\
                 access {{\n    writes \"out/\"\n}}\nhooks \"generate\"\n",
                "0".repeat(64)
            ),
        )
        .unwrap();
        let tools = root.with_extension("tools");
        crate::plugin::stand_in(
            &tools,
            "podman",
            "cat > /dev/null\nkind=other\nfor arg in \"$@\"; do\n  case \"$arg\" in *:/plan/plan.json:ro) grep -q '\"pipelines\"' \"${arg%%:/plan/plan.json:ro}\" && kind=plan ;; esac\ndone\nprintf '{\"v\":1,\"files\":[{\"path\":\"out/which\",\"content\":\"%s\"}]}' \"$kind\"",
        );
        let system = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{system}", tools.display()));
        std::env::set_var("BUILDC_CONTAINER", "podman");
        let run = crate::run(crate::Command::Generate, None, &root);
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&tools).unwrap();
        assert!(
            run.problems.issues.is_empty(),
            "{}",
            run.problems.issues.plain()
        );
        let which = run
            .files
            .iter()
            .find(|(path, _)| path == Path::new("out/which"))
            .map(|(_, text)| text.as_str());
        assert_eq!(which, Some("plan"));
    }
}
