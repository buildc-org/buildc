use crate::diag::{Issues, Source};
use crate::parse::schema::{check_doc, Arg, Node, Say};
use crate::parse::{string_arg, syntax_issue};
use crate::plugin::container::Tool;
use kdl::KdlDocument;
use std::path::Path;

#[rustfmt::skip]
pub const CONFIG: Node = Node::new("config", "The user's own settings for buildc on this machine.")
    .about("The file holds what belongs to the machine and not to a repository. Every repository \
        on the machine reads it.")
    .scaffolds(&["container"])
    .children(&[
        Node::new("container", "The container tool that runs plugins.")
            .about("If the file names none, then buildc runs plugins with podman if podman is on \
                `PATH` and with docker otherwise. `BUILDC_CONTAINER` overrides the file for one call.")
            .example("\"docker\"")
            .arg(Arg::One(&["podman", "docker"]), Say::new("`{}` is not a container tool",
                "not podman or docker", "`container` takes `podman` or `docker`"))
            .once(""),
    ], Say::new("unknown node `{}` in config.kdl", "not part of the schema",
        "config.kdl holds `container`"));

pub fn container(file: &Path) -> Result<Option<Tool>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("cannot read {}: {err}", file.display())),
    };
    let shown = file.display().to_string();
    let src = Source::new(&shown, text.clone());
    let mut issues = Issues::default();
    match text.parse::<KdlDocument>() {
        Ok(doc) => {
            check_doc(&doc, &CONFIG, &src, &mut issues);
            if issues.is_empty() {
                return Ok(doc
                    .nodes()
                    .iter()
                    .find(|node| node.name().value() == "container")
                    .and_then(string_arg)
                    .and_then(Tool::named));
            }
        }
        Err(err) => issues.push(syntax_issue(&err, &shown, &src)),
    }
    Err(issues.plain())
}
