use crate::emit::{Part, Table};
use crate::layout;
use crate::model::component::Component;
use crate::model::image::Image;
use common::json::Json;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

const BASE: &str = "base";

#[derive(Default)]
struct Cap {
    file: bool,
    build_only: bool,
    provider: Option<usize>,
    required_by: Vec<usize>,
    after: Vec<usize>,
}

struct Node {
    id: String,
    name: String,
    label: String,
}

pub struct Graph<'a> {
    image: &'a Image,
    nodes: Vec<Node>,
    caps: BTreeMap<&'a str, Cap>,
    overrides: Vec<(&'a str, &'a str)>,
    imports: Vec<(&'a str, &'a str)>,
    skipped: Vec<(&'a str, &'a [crate::model::image::Provided])>,
}

pub fn of(image: &Image) -> Graph<'_> {
    let mut graph = Graph {
        image,
        nodes: Vec::new(),
        caps: BTreeMap::new(),
        overrides: Vec::new(),
        imports: Vec::new(),
        skipped: Vec::new(),
    };

    if let Some(base) = &image.base {
        graph.nodes.push(Node {
            id: BASE.to_string(),
            name: BASE.to_string(),
            label: base.image.clone(),
        });
        for decl in base.shipped() {
            graph.cap(&decl.name).provider.get_or_insert(0);
        }
    }

    for component in image.components() {
        let node = graph.node(component);
        for decl in &component.provides {
            let located = component.files.iter().find(|f| f.name == decl.name);
            let cap = graph.cap(&decl.name);
            if cap.provider.is_none() {
                cap.provider = Some(node);
                cap.file = located.is_some();
                cap.build_only = located.is_some_and(|f| f.build_only);
            }
        }
        for decl in &component.requires {
            graph.cap(&decl.name).required_by.push(node);
        }
        let after = component
            .after
            .iter()
            .map(|decl| decl.name.as_str())
            .chain(component.policies.iter().copied());
        for name in after {
            let held = &mut graph.cap(name).after;
            if !held.contains(&node) {
                held.push(node);
            }
        }
        for decl in &component.overrides {
            graph.overrides.push((&component.path, &decl.name));
        }
    }

    let unmet: Vec<&str> = graph
        .caps
        .iter()
        .filter(|(_, cap)| cap.provider.is_none())
        .map(|(name, _)| *name)
        .collect();
    for name in unmet {
        let provider = match image.base_answers(name) {
            true => Some(0),
            false => image.components().find(|m| m.answers(name)).and_then(|m| {
                graph
                    .nodes
                    .iter()
                    .position(|node| node.id != BASE && node.name == m.path)
            }),
        };
        graph.cap(name).provider = provider;
    }

    for (by, imports) in image.components().map(|m| (m.path.as_str(), &m.imports)) {
        for import in imports {
            let edge = (import.path.as_str(), by);
            let built = image.entries.iter().any(|entry| entry.path == import.path);
            if built && !graph.imports.contains(&edge) {
                graph.imports.push(edge);
            }
        }
    }

    for skipped in &image.skipped {
        graph
            .skipped
            .push((skipped.entry.path.as_str(), skipped.by.as_slice()));
    }

    graph
}

pub fn files(image: &Image) -> Vec<(PathBuf, String)> {
    let graph = of(image);
    vec![
        (path(image, "md"), graph.markdown()),
        (path(image, "json"), graph.json().render()),
    ]
}

pub fn path(image: &Image, format: &str) -> PathBuf {
    layout::generated_image(&image.id).join(format!("graph.{format}"))
}

impl<'a> Graph<'a> {
    fn cap(&mut self, name: &'a str) -> &mut Cap {
        self.caps.entry(name).or_default()
    }

    fn node(&mut self, component: &'a Component) -> usize {
        if let Some(index) = self.at(&component.path) {
            return index;
        }
        self.nodes.push(Node {
            id: format!(
                "m{}",
                self.nodes.len() - usize::from(self.image.base.is_some())
            ),
            name: component.path.clone(),
            label: component.path.clone(),
        });
        self.nodes.len() - 1
    }

    fn edges(&self) -> BTreeMap<(usize, usize, bool), Vec<&'a str>> {
        let mut edges: BTreeMap<(usize, usize, bool), Vec<&str>> = BTreeMap::new();
        for (name, cap) in &self.caps {
            let Some(provider) = cap.provider else {
                continue;
            };
            let hard = cap.required_by.iter().map(|to| (to, false));
            for (&to, soft) in hard.chain(cap.after.iter().map(|to| (to, true))) {
                if to != provider {
                    edges.entry((provider, to, soft)).or_default().push(name);
                }
            }
        }
        edges
    }

    pub fn json(&self) -> Json {
        Json::object([
            ("image", Json::string(&self.image.id)),
            (
                "capabilities",
                Json::array(self.caps.iter().map(|(name, cap)| {
                    Json::object([
                        ("name", Json::string(*name)),
                        (
                            "kind",
                            Json::string(if cap.file { "file" } else { "capability" }),
                        ),
                        ("build_only", Json::Bool(cap.build_only)),
                        (
                            "provider",
                            Json::optional(cap.provider.map(|node| self.nodes[node].name.as_str())),
                        ),
                        ("required_by", self.names(&cap.required_by)),
                        ("after", self.names(&cap.after)),
                    ])
                })),
            ),
            (
                "overrides",
                Json::array(self.overrides.iter().map(|(component, path)| {
                    Json::object([
                        ("component", Json::string(*component)),
                        ("path", Json::string(*path)),
                    ])
                })),
            ),
            (
                "imports",
                Json::array(self.imports.iter().map(|(component, by)| {
                    Json::object([
                        ("component", Json::string(*component)),
                        ("by", Json::string(*by)),
                        ("how", Json::string(self.how(by))),
                    ])
                })),
            ),
            (
                "skipped",
                Json::array(self.skipped.iter().map(|(component, by)| {
                    Json::object([
                        ("component", Json::string(*component)),
                        ("by", crate::emit::plan::present_from(by)),
                    ])
                })),
            ),
        ])
    }

    fn names(&self, nodes: &[usize]) -> Json {
        Json::strings(nodes.iter().map(|&node| self.nodes[node].name.as_str()))
    }

    pub fn parts(&self) -> Vec<Part> {
        let mut tables = Vec::new();
        if !self.caps.is_empty() {
            tables.push(Part::Table(Table {
                title: "Capabilities".to_string(),
                header: &["Name", "Kind", "Provided by", "Required by", "After"],
                rows: self
                    .caps
                    .iter()
                    .map(|(name, cap)| {
                        (
                            vec![
                                (*name).to_string(),
                                kind(cap).to_string(),
                                cap.provider
                                    .map(|node| self.nodes[node].name.clone())
                                    .unwrap_or_default(),
                                self.plain(&cap.required_by),
                                self.plain(&cap.after),
                            ],
                            cap.provider.is_none() && !cap.required_by.is_empty(),
                        )
                    })
                    .collect(),
            }));
        }
        if !self.imports.is_empty() {
            tables.push(Part::Table(Table {
                title: "Imports".to_string(),
                header: &["Component", "By", "How"],
                rows: self
                    .imports
                    .iter()
                    .map(|(component, by)| {
                        (
                            vec![
                                (*component).to_string(),
                                (*by).to_string(),
                                self.how(by).to_string(),
                            ],
                            false,
                        )
                    })
                    .collect(),
            }));
        }
        if !self.skipped.is_empty() {
            tables.push(Part::Table(Table {
                title: "Skipped".to_string(),
                header: &["Component", "Present from"],
                rows: self
                    .skipped
                    .iter()
                    .map(|(component, by)| {
                        (
                            vec![
                                (*component).to_string(),
                                present(by, |name| name.to_string()),
                            ],
                            false,
                        )
                    })
                    .collect(),
            }));
        }
        if !self.overrides.is_empty() {
            tables.push(Part::Table(Table {
                title: "Overrides".to_string(),
                header: &["Component", "Path"],
                rows: self
                    .overrides
                    .iter()
                    .map(|(component, path)| {
                        (vec![(*component).to_string(), (*path).to_string()], false)
                    })
                    .collect(),
            }));
        }
        tables
    }

    pub fn markdown(&self) -> String {
        let imports = match self.imports.is_empty() {
            true => "",
            false => "A thick arrow points from a component to what it lists or imports.\n",
        };
        let mut out = format!(
            "# `{}` capability graph\n\n\
             GENERATED FILE, do not edit.\n\n\
             An arrow points from a provider to what needs it, dotted for `after`,\n\
             which orders the build without requiring anything. Layers build left to\n\
             right.\n{imports}\n\
             ```mermaid\ngraph LR\n",
            self.image.id
        );
        for node in &self.nodes {
            let _ = writeln!(out, "    {}[\"{}\"]", node.id, node.label);
        }
        for ((from, to, soft), caps) in self.edges() {
            let _ = writeln!(
                out,
                "    {} {}|\"{}\"| {}",
                self.nodes[from].id,
                if soft { "-.->" } else { "-->" },
                caps.join(", "),
                self.nodes[to].id
            );
        }
        for (component, by) in &self.imports {
            let (Some(from), Some(to)) = (self.at(by), self.at(component)) else {
                continue;
            };
            let _ = writeln!(
                out,
                "    {} ==>|\"{}\"| {}",
                self.nodes[from].id,
                self.how(by),
                self.nodes[to].id
            );
        }
        out.push_str("```\n");

        if !self.caps.is_empty() {
            out.push_str(
                "\n## Capabilities\n\n\
                 | Name | Kind | Provided by | Required by | After |\n\
                 |---|---|---|---|---|\n",
            );
            for (name, cap) in &self.caps {
                let _ = writeln!(
                    out,
                    "| `{name}` | {} | {} | {} | {} |",
                    kind(cap),
                    cap.provider
                        .map(|node| code(&self.nodes[node].name))
                        .unwrap_or_default(),
                    self.list(&cap.required_by),
                    self.list(&cap.after),
                );
            }
        }

        if !self.skipped.is_empty() {
            out.push_str(
                "\n## Skipped\n\n\
                 Each of these components is a fallback. The base or another component provides\n\
                 every capability that the component marks `role=\"fallback\"`. The build leaves\n\
                 out a skipped component.\n\n\
                 | Component | Present from |\n|---|---|\n",
            );
            for (component, by) in &self.skipped {
                let _ = writeln!(out, "| {} | {} |", code(component), present(by, code));
            }
        }

        if !self.imports.is_empty() {
            out.push_str("\n## Imports\n\n| Component | By | How |\n|---|---|---|\n");
            for (component, by) in &self.imports {
                let _ = writeln!(
                    out,
                    "| {} | {} | {} |",
                    code(component),
                    code(by),
                    self.how(by)
                );
            }
        }

        if !self.overrides.is_empty() {
            out.push_str("\n## Overrides\n\n| Component | Path |\n|---|---|\n");
            for (component, path) in &self.overrides {
                let _ = writeln!(out, "| {} | {} |", code(component), code(path));
            }
        }

        out
    }

    // The build's own component lists the components the build holds. Every other component imports what it reads.
    fn how(&self, by: &str) -> &'static str {
        match by == self.image.component {
            true => "lists",
            false => "imports",
        }
    }

    fn at(&self, path: &str) -> Option<usize> {
        if self
            .image
            .base
            .as_ref()
            .is_some_and(|base| base.path == path)
        {
            return Some(0);
        }
        self.nodes
            .iter()
            .position(|node| node.id != BASE && node.name == path)
    }

    fn plain(&self, nodes: &[usize]) -> String {
        nodes
            .iter()
            .map(|&node| self.nodes[node].name.as_str())
            .collect::<Vec<&str>>()
            .join(", ")
    }

    fn list(&self, nodes: &[usize]) -> String {
        nodes
            .iter()
            .map(|&node| code(&self.nodes[node].name))
            .collect::<Vec<String>>()
            .join(", ")
    }
}

fn kind(cap: &Cap) -> &'static str {
    match (cap.file, cap.build_only) {
        (false, _) => "capability",
        (true, false) => "file",
        (true, true) => "file, build only",
    }
}

fn code(text: &str) -> String {
    format!("`{text}`")
}

fn present(by: &[crate::model::image::Provided], show: impl Fn(&str) -> String) -> String {
    by.iter()
        .map(|held| format!("{} from {}", show(&held.capability), show(&held.provider)))
        .collect::<Vec<_>>()
        .join(", ")
}
