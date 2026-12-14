use crate::emit::{Part, Table};
use crate::model::component::Component;
use crate::model::image::{Image, List};
use crate::provenance::Evidence;
use common::json::{field, items, strings, text, Json};
use std::fmt::Write as _;

pub struct Fetch {
    pub name: String,
    pub locator: Option<String>,
    pub selector: Option<String>,
    pub verifier: Option<String>,
    pub tracker: String,
}

impl Fetch {
    fn of(name: &str, pin: &Evidence) -> Self {
        Self {
            name: name.to_string(),
            locator: pin.url.clone(),
            selector: pin.version.clone(),
            verifier: pin.sha256.clone(),
            tracker: pin.tracker.as_str().to_string(),
        }
    }

    fn json(&self) -> Json {
        Json::object([
            ("name", Json::string(&self.name)),
            ("locator", Json::optional(self.locator.clone())),
            ("selector", Json::optional(self.selector.clone())),
            ("verifier", Json::optional(self.verifier.clone())),
            ("tracker", Json::string(&self.tracker)),
        ])
    }
}

fn batches(declared: &[(Vec<String>, Option<String>)]) -> Json {
    Json::array(declared.iter().map(|(names, repo)| {
        Json::object([
            ("names", Json::strings(names.clone())),
            ("enablerepo", Json::optional(repo.clone())),
        ])
    }))
}

#[derive(Default)]
pub struct Why {
    pub path: String,
    pub description: String,
    pub images: Vec<String>,
    pub imported_by: Vec<Imported>,
    pub provides: Vec<(String, Vec<String>)>,
    pub requires: Vec<(String, Option<String>)>,
    pub prefers: Vec<(String, String)>,
    pub packages: Vec<(Vec<String>, Option<String>)>,
    pub groups: Vec<(Vec<String>, Option<String>)>,
    pub satisfies: Vec<(String, Vec<String>)>,
    pub gates: Vec<GateRow>,
    pub content: Option<String>,
    pub imported: Option<crate::provenance::origins::Origin>,
    pub modified: bool,
    pub built: Option<String>,
    pub fetches: Vec<Fetch>,
    pub repo: Option<Vec<String>>,
    pub repo_scripts: Vec<String>,
    pub repo_read: bool,
    pub skipped: Vec<(String, Vec<crate::model::image::Provided>)>,
    pub base_of: Vec<String>,
    pub scope: Scope,
    pub source: Option<(String, String)>,
    pub library: Option<String>,
    pub settings: Vec<Set>,
    pub variants: Vec<VariantSet>,
    pub image_fields: Vec<ImageFields>,
}

pub struct GateRow {
    pub image: String,
    pub gate: crate::model::component::Gate,
    pub provider: Option<String>,
}

impl GateRow {
    fn json(&self, image: bool) -> Json {
        let mut fields = Vec::new();
        if image {
            fields.push(("image", Json::string(&self.image)));
        }
        fields.extend([
            ("names", Json::strings(self.gate.names.clone())),
            ("absent", Json::Bool(self.gate.absent)),
            ("included", Json::Bool(self.gate.included)),
            ("provider", Json::optional(self.provider.clone())),
        ]);
        Json::object(fields)
    }
}

pub fn gate_rows(image: &Image, path: &str, component: &Component) -> Vec<GateRow> {
    component
        .gates
        .iter()
        .map(|gate| GateRow {
            image: image.id.clone(),
            gate: gate.clone(),
            provider: image.settled_by(path, gate),
        })
        .collect()
}

pub fn gates_json(rows: &[GateRow]) -> Json {
    Json::array(rows.iter().map(|row| row.json(false)))
}

pub struct VariantSet {
    pub image: String,
    pub name: String,
    pub default: bool,
}

pub struct ImageFields {
    pub image: String,
    pub fields: Vec<ImageField>,
}

pub struct ImageField {
    pub name: &'static str,
    pub component: Option<String>,
    pub value: String,
}

fn image_fields(image: &Image) -> ImageFields {
    ImageFields {
        image: image.id.clone(),
        fields: field_values(|name| match name {
            "description" => image.description.clone(),
            "keywords" => image.keywords.join(", "),
            "logo-url" => image.logo_url.clone(),
            "conforms" => image.conforms.clone(),
            _ => String::new(),
        })
        .into_iter()
        .map(|(name, value)| ImageField {
            name,
            component: image.source_of(name).map(str::to_string),
            value,
        })
        .collect(),
    }
}

fn manifest_fields(image: &Json) -> ImageFields {
    let sources: Vec<(String, String)> = items(image, "fields")
        .iter()
        .filter_map(|one| Some((text(one, "field")?, text(one, "component")?)))
        .collect();
    ImageFields {
        image: text(image, "id").unwrap_or_default(),
        fields: field_values(|name| match name {
            "description" => text(image, "description").unwrap_or_default(),
            "keywords" => strings(image, "keywords").join(", "),
            "logo-url" => text(image, "logo_url").unwrap_or_default(),
            "conforms" => text(image, "conforms").unwrap_or_default(),
            _ => String::new(),
        })
        .into_iter()
        .map(|(name, value)| ImageField {
            name,
            component: sources
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, component)| component.clone()),
            value,
        })
        .collect(),
    }
}

fn field_values(value: impl Fn(&str) -> String) -> Vec<(&'static str, String)> {
    crate::model::image::FIELDS
        .iter()
        .map(|name| (*name, value(name)))
        .collect()
}

fn field_label(name: &str) -> String {
    match name {
        "keywords" => "oci-labels { keywords }".to_string(),
        "logo-url" => "oci-labels { logo-url }".to_string(),
        other => other.to_string(),
    }
}

pub struct Set {
    pub image: String,
    pub change: crate::model::options::Change,
}

#[derive(Debug, PartialEq)]
pub struct Imported {
    pub image: String,
    pub by: String,
}

impl Imported {
    fn sentence(&self) -> String {
        format!("`{}` imports it into `{}`.", self.by, self.image)
    }
}

#[derive(Default, PartialEq)]
pub enum Scope {
    #[default]
    Repository,
    Built(String),
    EveryTarget,
}

pub(crate) use crate::resolve::name::matching;

pub fn markdown(parts: &[Part]) -> String {
    let mut out = String::new();
    for (at, part) in parts.iter().enumerate() {
        match part {
            Part::Heading(text) => {
                let _ = writeln!(out, "{} {text}\n", if at == 0 { "#" } else { "##" });
            }
            Part::Text(text) => {
                let _ = writeln!(out, "{text}\n");
            }
            Part::Table(table) => {
                if !table.title.is_empty() {
                    let _ = writeln!(out, "**{}**\n", table.title);
                }
                let _ = writeln!(out, "| {} |", table.header.join(" | "));
                let _ = writeln!(out, "| {} |", vec!["---"; table.header.len()].join(" | "));
                for (cells, _) in &table.rows {
                    let cells: Vec<String> = cells
                        .iter()
                        .map(|text| crate::emit::summary::cell(text))
                        .collect();
                    let _ = writeln!(out, "| {} |", cells.join(" | "));
                }
                out.push('\n');
            }
        }
    }
    out
}

pub fn display(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            let name = path.rsplit('/').next().unwrap_or(path);
            match paths
                .iter()
                .filter(|other| other.rsplit('/').next() == Some(name))
                .count()
            {
                1 => name.to_string(),
                _ => path.clone(),
            }
        })
        .collect()
}

pub fn of(list: &List, path: &str) -> Option<Why> {
    let entry = list
        .images
        .iter()
        .flat_map(|image| image.listed())
        .find(|entry| entry.component.as_ref().is_some_and(|m| m.path == path))?;
    let component = entry.component.as_ref()?;

    let mut why = Why {
        path: component.path.clone(),
        description: component.description.clone(),
        library: entry.library().map(str::to_string),
        content: component.content.clone(),
        modified: matches!((&component.imported, &component.content),
            (Some(copy), Some(content)) if copy.hash != *content),
        imported: component.imported.clone(),
        repo: component.repo.then(|| repo_urls(component)),
        repo_scripts: component
            .paths(crate::model::component::Phase::Repo)
            .filter(|file| component.home.join(file).is_file())
            .map(|file| format!("`components/{}/{file}`", component.path))
            .collect(),
        repo_read: true,
        ..Why::default()
    };

    for asset in &component.assets {
        why.fetches.push(Fetch::of(&asset.name, &asset.pin));
    }
    for coverage in &component.satisfies {
        why.satisfies
            .push((coverage.benchmark.clone(), coverage.rules.clone()));
    }

    for image in &list.images {
        let mut listed = false;
        for entry in &image.entries {
            if entry.path != path {
                continue;
            }
            listed = true;
            let built = image.id.clone();
            if let Some(component) = &entry.component {
                why.gates.extend(gate_rows(image, path, component));
                if let Some(variant) = &component.variant {
                    let set = VariantSet {
                        image: built.clone(),
                        name: variant.clone(),
                        default: component.variant_default,
                    };
                    if !why
                        .variants
                        .iter()
                        .any(|held| held.image == set.image && held.name == set.name)
                    {
                        why.variants.push(set);
                    }
                }
            }
            for change in entry
                .component
                .iter()
                .flat_map(|component| &component.changes)
            {
                why.settings.push(Set {
                    image: built.clone(),
                    change: change.clone(),
                });
            }
            if let Some(by) = &entry.imported_by {
                why.imported_by.push(Imported {
                    image: built.clone(),
                    by: by.clone(),
                });
            }
            why.images.push(built);
        }
        if image.component == path {
            why.image_fields.push(image_fields(image));
        }
        if listed && image.is_base(path) {
            why.base_of.push(image.id.clone());
        }
        let skipped = image
            .skipped
            .iter()
            .find(|skipped| skipped.entry.path == path);
        if let Some(skipped) = skipped {
            why.skipped.push((image.id.clone(), skipped.by.clone()));
        }
        if listed || skipped.is_some() {
            for (into, batches) in [
                (&mut why.packages, &component.packages),
                (&mut why.groups, &component.groups),
            ] {
                for batch in batches {
                    let declared = (batch.packages.clone(), batch.enablerepo.clone());
                    if !into.contains(&declared) {
                        into.push(declared);
                    }
                }
            }
        }
    }

    let peers: Vec<&Component> = list.images.iter().flat_map(Image::components).collect();
    for decl in &component.provides {
        let wanted: Vec<String> = peers
            .iter()
            .filter(|other| other.path != path)
            .filter(|other| {
                other
                    .requires
                    .iter()
                    .any(|r| crate::resolve::meets(&decl.name, &r.name))
            })
            .map(|other| other.path.clone())
            .collect();
        why.provides.push((decl.name.clone(), wanted));
    }
    for decl in &component.requires {
        let from = peers
            .iter()
            .find(|other| other.answers(&decl.name))
            .map(|other| other.path.clone())
            .or_else(|| {
                list.images
                    .iter()
                    .filter_map(|i| i.base.as_ref())
                    .any(|base| base.answers(&decl.name))
                    .then(|| "base".to_string())
            });
        why.requires.push((decl.name.clone(), from));
        if let Some(prefer) = &decl.prefer {
            why.prefers.push((decl.name.clone(), prefer.clone()));
        }
    }

    Some(why)
}

fn repo_urls(component: &Component) -> Vec<String> {
    let text: String = component
        .paths(crate::model::component::Phase::Repo)
        .filter_map(|file| std::fs::read_to_string(component.home.join(file)).ok())
        .collect::<Vec<_>>()
        .join("\n");
    let mut out: Vec<String> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == '"' || c == '\'') {
        let Some(at) = word.find("https://").or_else(|| word.find("http://")) else {
            continue;
        };
        let url = word[at..].trim_end_matches(['\\', ',', ';']).to_string();
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

pub fn known(list: &List) -> Vec<String> {
    let mut out: Vec<String> = list
        .images
        .iter()
        .flat_map(|image| image.listed())
        .map(|entry| entry.path.clone())
        .collect();
    out.sort();
    out.dedup();
    out
}

fn listed(names: &[String]) -> String {
    match names.is_empty() {
        true => "nothing".to_string(),
        false => names.join(", "),
    }
}

impl Why {
    #[expect(
        clippy::too_many_lines,
        reason = "the report sections are pushed in the order the user reads them"
    )]
    pub fn parts(&self, terminal: bool) -> Vec<Part> {
        let mut out = vec![Part::Heading(self.path.clone())];
        if !self.description.is_empty() {
            out.push(Part::Text(self.description.clone()));
        }

        out.push(Part::Heading("Where it is built".into()));
        out.push(Part::Text(match self.skipped.is_empty() {
            true => listed(&self.images),
            false => format!(
                "{}. {}",
                match self.images.is_empty() {
                    true => "Nowhere".to_string(),
                    false => listed(&self.images),
                },
                self.skipped
                    .iter()
                    .map(|(image, by)| {
                        let provided: Vec<String> = by
                            .iter()
                            .map(|held| {
                                format!(
                                    "`{}` already provides `{}`",
                                    held.provider, held.capability
                                )
                            })
                            .collect();
                        format!(
                            "{image} lists it and builds no layer for it because {}.",
                            provided.join(" and ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        }));
        if !self.base_of.is_empty() {
            out.push(Part::Text(format!(
                "It is the base of {}. Its layer builds first, right after the base image.",
                listed(&self.base_of)
            )));
        }
        out.extend(
            self.imported_by
                .iter()
                .map(|imported| Part::Text(imported.sentence())),
        );
        if !self.variants.is_empty() {
            out.push(Part::Heading("Which variant it builds".into()));
            for variant in &self.variants {
                let default = match variant.default {
                    true => ", the default",
                    false => "",
                };
                out.push(Part::Text(format!(
                    "`{}` builds variant `{}`{default}.",
                    variant.image, variant.name
                )));
            }
        }
        if !self.image_fields.is_empty() {
            out.push(Part::Heading("The image it builds".into()));
            for set in &self.image_fields {
                out.push(Part::Table(Table {
                    title: match self.image_fields.len() {
                        1 => String::new(),
                        _ => set.image.clone(),
                    },
                    header: &["Field", "Set by", "Value"],
                    rows: set
                        .fields
                        .iter()
                        .map(|field| {
                            (
                                vec![
                                    format!("`{}`", field_label(field.name)),
                                    match &field.component {
                                        Some(component) => format!("`{component}`"),
                                        None => "no component".to_string(),
                                    },
                                    match field.value.is_empty() {
                                        true => "not set".to_string(),
                                        false => field.value.clone(),
                                    },
                                ],
                                false,
                            )
                        })
                        .collect(),
                }));
            }
        }
        if !self.settings.is_empty() {
            out.push(Part::Heading("How its options are set".into()));
            out.push(Part::Table(Table {
                title: String::new(),
                header: &["Build", "Option", "Set by", "Value"],
                rows: self
                    .settings
                    .iter()
                    .map(|set| {
                        let change = &set.change;
                        (
                            vec![
                                format!("`{}`", set.image),
                                format!("`{}`", change.option),
                                format!("`{}`", change.by),
                                format!("{} {}", change.verb.word(), change.values.join(", ")),
                            ],
                            false,
                        )
                    })
                    .collect(),
            }));
        }
        if let Some((url, commit)) = &self.source {
            let short: String = commit.chars().take(7).collect();
            out.push(Part::Text(format!("Built from {url} at `{short}`.")));
            out.push(Part::Text(format!(
                "`git clone {url} && git -C {} checkout {commit}`",
                clone_dir(url)
            )));
        }
        if self.scope == Scope::EveryTarget {
            out.push(Part::Text(
                "The build record names no target, so this is read across every target the baked \
                 manifest holds and may describe an image other than the one running."
                    .into(),
            ));
        }

        out.push(Part::Heading("What it exchanges".into()));
        let provided = [("provides", &self.provides)];
        let required = [("requires", &self.requires)];
        let rows: Vec<_> = provided
            .into_iter()
            .flat_map(|(direction, declared)| {
                declared.iter().map(move |(name, wanted)| {
                    (
                        vec![direction.into(), format!("`{name}`"), listed(wanted)],
                        false,
                    )
                })
            })
            .chain(required.into_iter().flat_map(|(direction, declared)| {
                declared.iter().map(move |(name, from)| {
                    (
                        vec![
                            direction.into(),
                            format!("`{name}`"),
                            from.clone().unwrap_or_else(|| "nothing".into()),
                        ],
                        false,
                    )
                })
            }))
            .collect();
        match rows.is_empty() {
            true => out.push(Part::Text(
                "Nothing: it neither provides nor requires.".into(),
            )),
            false => out.push(Part::Table(Table {
                title: String::new(),
                header: &["Direction", "What", "With"],
                rows,
            })),
        }

        if !self.gates.is_empty() {
            out.push(Part::Heading("What its gates include".into()));
            out.push(Part::Table(Table {
                title: String::new(),
                header: &["Image", "Gate", "Included", "Settled by"],
                rows: self
                    .gates
                    .iter()
                    .map(|row| {
                        (
                            vec![
                                format!("`{}`", row.image),
                                format!("`{}`", row.gate.written()),
                                match row.gate.included {
                                    true => "yes".to_string(),
                                    false => "no".to_string(),
                                },
                                match &row.provider {
                                    Some(provider) => format!("`{provider}`"),
                                    None => "nothing provides it".to_string(),
                                },
                            ],
                            false,
                        )
                    })
                    .collect(),
            }));
        }

        if !self.prefers.is_empty() {
            out.push(Part::Heading("What it prefers".into()));
            out.push(Part::Table(Table {
                title: String::new(),
                header: &["Capability", "Component"],
                rows: self
                    .prefers
                    .iter()
                    .map(|(name, prefer)| (vec![format!("`{name}`"), format!("`{prefer}`")], false))
                    .collect(),
            }));
        }

        if !self.packages.is_empty() || !self.groups.is_empty() {
            out.push(Part::Heading("What it declares to install".into()));
            for (header, declared) in [
                (&["Packages", "Enabled repository"], &self.packages),
                (&["Groups", "Enabled repository"], &self.groups),
            ] {
                if declared.is_empty() {
                    continue;
                }
                out.push(Part::Table(Table {
                    title: String::new(),
                    header: header.as_slice(),
                    rows: declared
                        .iter()
                        .map(|(names, repo)| {
                            (
                                vec![
                                    names
                                        .iter()
                                        .map(|name| format!("`{name}`"))
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                    repo.as_ref().map_or_else(
                                        || "default".into(),
                                        |repo| format!("`{repo}`"),
                                    ),
                                ],
                                false,
                            )
                        })
                        .collect(),
                }));
            }
        }

        out.push(Part::Heading("What it claims".into()));
        match self.satisfies.is_empty() {
            true => out.push(Part::Text("Nothing. It declares no `satisfies`.".into())),
            false => {
                out.push(Part::Table(Table {
                    title: String::new(),
                    header: &["Benchmark", "Rules"],
                    rows: self
                        .satisfies
                        .iter()
                        .map(|(benchmark, rules)| {
                            (vec![format!("`{benchmark}`"), rules.join(", ")], false)
                        })
                        .collect(),
                }));
                out.push(Part::Text(
                    "A claim the tool records rather than certifies. The scan is what confirms it."
                        .into(),
                ));
            }
        }

        out.push(Part::Heading("Where it came from".into()));
        match (&self.content, &self.built) {
            (None, None) => out.push(Part::Text("Nothing hashed it.".into())),
            (declared, built) => {
                let mut rows = vec![(vec!["declared".into(), hash(declared.as_deref())], false)];
                if let Some(built) = built {
                    rows.push((
                        vec!["observed by the build".into(), format!("`{built}`")],
                        false,
                    ));
                }
                out.push(Part::Table(Table {
                    title: String::new(),
                    header: &["Content", "Hash"],
                    rows,
                }));
                if built.is_some() && declared != built {
                    out.push(Part::Text(
                        "**The two documents disagree**, which they cannot if both came from this build."
                            .into(),
                    ));
                }
            }
        }
        match (&self.library, &self.imported) {
            (Some(name), None) => out.push(Part::Text(format!(
                "It is read from library `{name}`. The repository that builds it holds no copy."
            ))),
            (None, None) => out.push(Part::Text(
                "It was written in this repository, so no library holds a version to compare it against."
                    .into(),
            )),
            (library, Some(copy)) => {
                let at = match &copy.pin {
                    Some(pin) => format!("at `{pin}`"),
                    None => "with no recorded commit".to_string(),
                };
                let held = match library {
                    Some(name) => format!("the copy in library `{name}`"),
                    None => "the repository's own copy".to_string(),
                };
                out.push(Part::Text(format!(
                    "It is {held} of `{}` from `{}` {at}.",
                    copy.path, copy.origin
                )));
                out.push(Part::Text(match self.modified {
                    false => "Its content still matches what was copied.".into(),
                    true => "**It has been edited since it was copied.**".into(),
                }));
            }
        }

        out.push(Part::Heading("What it pulls in".into()));
        match self.fetches.is_empty() {
            true => out.push(Part::Text("Nothing. It declares no `asset`.".into())),
            false => {
                let rows: Vec<(&str, &Fetch)> = self
                    .fetches
                    .iter()
                    .map(|pin| (pin.name.as_str(), pin))
                    .collect();
                out.extend(evidence(ASSET, &rows, terminal));
            }
        }

        out.push(Part::Heading("Third-party repositories".into()));
        match &self.repo {
            None => out.push(Part::Text("None. It ships no repository script.".into())),
            Some(urls) => {
                out.push(Part::Text(format!(
                    "It enables one or more in {}. No grammar covers a repository script. Read the script to see which repository it configures.",
                    match self.repo_scripts.is_empty() {
                        true => "a repository script".to_string(),
                        false => crate::said(&self.repo_scripts),
                    }
                )));
                match urls.is_empty() {
                    true => out.push(Part::Text(match self.repo_read {
                        true => "No URL in it.".into(),
                        false => "Not readable from here: a finished image carries the manifest, not the component tree.".into(),
                    })),
                    false => out.push(Part::Table(Table {
                        title: String::new(),
                        header: &["URL it names"],
                        rows: urls.iter().map(|url| (vec![url.clone()], false)).collect(),
                    })),
                }
            }
        }
        out
    }

    pub fn markdown(&self) -> String {
        markdown(&self.parts(false))
    }

    pub fn json(&self) -> Json {
        Json::object([
            ("component", Json::string(&self.path)),
            ("description", Json::string(&self.description)),
            ("images", Json::strings(self.images.clone())),
            (
                "skipped",
                Json::array(self.skipped.iter().map(|(image, by)| {
                    Json::object([
                        ("image", Json::string(image)),
                        ("by", crate::emit::plan::present_from(by)),
                    ])
                })),
            ),
            ("base_of", Json::strings(self.base_of.clone())),
            (
                "imported_by",
                Json::array(self.imported_by.iter().map(|imported| {
                    Json::object([
                        ("image", Json::string(&imported.image)),
                        ("by", Json::string(&imported.by)),
                    ])
                })),
            ),
            (
                "provides",
                Json::array(self.provides.iter().map(|(name, wanted)| {
                    Json::object([
                        ("capability", Json::string(name)),
                        ("required_by", Json::strings(wanted.clone())),
                    ])
                })),
            ),
            (
                "requires",
                Json::array(self.requires.iter().map(|(name, from)| {
                    Json::object([
                        ("capability", Json::string(name)),
                        ("provided_by", Json::optional(from.clone())),
                    ])
                })),
            ),
            (
                "prefers",
                Json::array(self.prefers.iter().map(|(name, prefer)| {
                    Json::object([
                        ("capability", Json::string(name)),
                        ("component", Json::string(prefer)),
                    ])
                })),
            ),
            (
                "gates",
                Json::array(self.gates.iter().map(|row| row.json(true))),
            ),
            ("packages", batches(&self.packages)),
            ("groups", batches(&self.groups)),
            (
                "satisfies",
                Json::array(self.satisfies.iter().map(|(benchmark, rules)| {
                    Json::object([
                        ("benchmark", Json::string(benchmark)),
                        ("rules", Json::strings(rules.clone())),
                    ])
                })),
            ),
            ("content", Json::optional(self.content.clone())),
            ("built", Json::optional(self.built.clone())),
            ("library", Json::optional(self.library.clone())),
            (
                "variants",
                Json::array(self.variants.iter().map(|variant| {
                    Json::object([
                        ("image", Json::string(&variant.image)),
                        ("name", Json::string(&variant.name)),
                        ("default", Json::Bool(variant.default)),
                    ])
                })),
            ),
            (
                "image_fields",
                Json::array(self.image_fields.iter().map(|set| {
                    Json::object([
                        ("image", Json::string(&set.image)),
                        (
                            "fields",
                            Json::array(set.fields.iter().map(|field| {
                                Json::object([
                                    ("field", Json::string(field.name)),
                                    ("component", Json::optional(field.component.clone())),
                                    (
                                        "value",
                                        Json::optional(
                                            (!field.value.is_empty()).then(|| field.value.clone()),
                                        ),
                                    ),
                                ])
                            })),
                        ),
                    ])
                })),
            ),
            (
                "settings",
                Json::array(self.settings.iter().map(|set| {
                    Json::object([
                        ("image", Json::string(&set.image)),
                        ("option", Json::string(&set.change.option)),
                        ("by", Json::string(&set.change.by)),
                        ("verb", Json::string(set.change.verb.word())),
                        ("values", Json::strings(set.change.values.clone())),
                    ])
                })),
            ),
            (
                "imported",
                match &self.imported {
                    None => Json::Null,
                    Some(copy) => Json::object([
                        ("origin", Json::string(&copy.origin)),
                        ("path", Json::string(&copy.path)),
                        ("pin", Json::optional(copy.pin.clone())),
                    ]),
                },
            ),
            ("modified", Json::Bool(self.modified)),
            ("fetches", Json::array(self.fetches.iter().map(Fetch::json))),
            (
                "repo",
                match &self.repo {
                    None => Json::Null,
                    Some(urls) => Json::strings(urls.clone()),
                },
            ),
        ])
    }
}

const ASSET: &[&str] = &["Asset", "Locator", "Selector", "Verifier", "Tracker"];

fn evidence(header: &'static [&'static str], pins: &[(&str, &Fetch)], terminal: bool) -> Vec<Part> {
    let say = |value: &Option<String>| value.clone().unwrap_or_else(|| "not declared".into());
    if terminal {
        return pins
            .iter()
            .map(|(name, pin)| {
                Part::Table(Table {
                    title: format!("{} {name}", header[0]),
                    header: &["Field", "Value"],
                    rows: vec![
                        (vec!["Locator".into(), say(&pin.locator)], false),
                        (vec!["Selector".into(), say(&pin.selector)], false),
                        (vec!["Verifier".into(), say(&pin.verifier)], false),
                        (vec!["Tracker".into(), pin.tracker.clone()], false),
                    ],
                })
            })
            .collect();
    }
    vec![Part::Table(Table {
        title: String::new(),
        header,
        rows: pins
            .iter()
            .map(|(name, pin)| {
                (
                    vec![
                        format!("`{name}`"),
                        say(&pin.locator),
                        say(&pin.selector),
                        say(&pin.verifier),
                        pin.tracker.clone(),
                    ],
                    false,
                )
            })
            .collect(),
    })]
}

fn clone_dir(url: &str) -> &str {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("repo")
        .trim_end_matches(".git")
}

fn hash(value: Option<&str>) -> String {
    match value {
        Some(hash) => format!("`{hash}`"),
        None => "nothing".to_string(),
    }
}

fn pin_of(value: &Json, name: &str) -> Fetch {
    Fetch {
        name: name.to_string(),
        locator: text(value, "locator"),
        selector: text(value, "selector"),
        verifier: text(value, "verifier"),
        tracker: text(value, "tracker").unwrap_or_else(|| "none".into()),
    }
}

pub(crate) fn targets(manifest: &Json) -> Vec<&Json> {
    items(manifest, "images")
        .iter()
        .flat_map(|image| items(image, "targets"))
        .collect()
}

pub fn built_as<'a>(manifest: &'a Json, record: Option<&Json>) -> (Vec<&'a Json>, Scope) {
    let every = targets(manifest);
    let at = match record.and_then(|record| text(record, "target")) {
        Some(name) => every
            .iter()
            .position(|target| text(target, "name").as_deref() == Some(name.as_str())),
        None if every.len() == 1 => Some(0),
        None => None,
    };
    match at {
        Some(at) => {
            let scope = Scope::Built(text(every[at], "name").unwrap_or_default());
            (vec![every[at]], scope)
        }
        None => (every, Scope::EveryTarget),
    }
}

pub fn image_of<'a>(manifest: &'a Json, target: &Json) -> Option<&'a Json> {
    let id = text(target, "image")?;
    items(manifest, "images")
        .iter()
        .find(|image| text(image, "id").as_deref() == Some(id.as_str()))
}

pub fn on_host(manifest: &Json, record: Option<&Json>, path: &str) -> Option<Why> {
    let (targets, scope) = built_as(manifest, record);
    let mut why = Why {
        path: path.to_string(),
        scope,
        ..Why::default()
    };
    let mut found = false;

    for target in &targets {
        let Some(component) = items(target, "components")
            .iter()
            .find(|component| text(component, "path").as_deref() == Some(path))
        else {
            continue;
        };
        found = true;
        if let Some(image) = image_of(manifest, target) {
            let built = text(image, "id").unwrap_or_default();
            if text(image, "component").as_deref() == Some(path)
                && !why.image_fields.iter().any(|held| held.image == built)
            {
                why.image_fields.push(manifest_fields(image));
            }
        }
        if let Some(name) = text(target, "published").or_else(|| text(target, "name")) {
            let origin = field(component, "origin");
            if origin.and_then(|origin| text(origin, "how")).as_deref() == Some("base")
                && !why.base_of.contains(&name)
            {
                why.base_of.push(name.clone());
            }
            if let Some(by) = origin.and_then(|origin| text(origin, "by")) {
                let imported = Imported {
                    image: name.clone(),
                    by,
                };
                if !why.imported_by.contains(&imported) {
                    why.imported_by.push(imported);
                }
            }
            if !why.images.contains(&name) {
                why.images.push(name);
            }
        }
        why.description = text(component, "description").unwrap_or_default();
        for (offers, asks, into) in [("provides", "requires", &mut why.provides)] {
            for name in strings(component, offers) {
                if into.iter().any(|(have, _)| *have == name) {
                    continue;
                }
                let wanted = items(target, "components")
                    .iter()
                    .filter(|other| text(other, "path").as_deref() != Some(path))
                    .filter(|other| {
                        strings(other, asks)
                            .iter()
                            .any(|asked| crate::resolve::meets(&name, asked))
                    })
                    .filter_map(|other| text(other, "path"))
                    .collect();
                into.push((name, wanted));
            }
        }
        for (asks, offers, into) in [("requires", "provides", &mut why.requires)] {
            for name in strings(component, asks) {
                if into.iter().any(|(have, _)| *have == name) {
                    continue;
                }
                let from = items(target, "components")
                    .iter()
                    .find(|other| {
                        text(other, "path").is_some_and(|path| {
                            crate::resolve::answers(
                                &path,
                                strings(other, offers).iter().map(String::as_str),
                                &name,
                            )
                        })
                    })
                    .and_then(|other| text(other, "path"));
                into.push((name, from));
            }
        }
        let built = text(target, "published").or_else(|| text(target, "name"));
        for gate in items(component, "gates") {
            why.gates.push(GateRow {
                image: built.clone().unwrap_or_default(),
                gate: crate::model::component::Gate {
                    names: strings(gate, "names"),
                    absent: matches!(field(gate, "absent"), Some(Json::Bool(true))),
                    included: matches!(field(gate, "included"), Some(Json::Bool(true))),
                },
                provider: text(gate, "provider"),
            });
        }
        for (into, field) in [(&mut why.packages, "packages"), (&mut why.groups, "groups")] {
            for batch in items(component, field) {
                let declared = (strings(batch, "names"), text(batch, "enablerepo"));
                if !into.contains(&declared) {
                    into.push(declared);
                }
            }
        }
        for claim in items(component, "satisfies") {
            let Some(benchmark) = text(claim, "benchmark") else {
                continue;
            };
            if !why.satisfies.iter().any(|(have, _)| *have == benchmark) {
                why.satisfies.push((benchmark, strings(claim, "rules")));
            }
        }

        if let Some(provenance) = field(component, "provenance") {
            why.content = text(provenance, "content");
            if let Some(imported) = field(provenance, "imported") {
                if let (Some(origin), Some(path), Some(hash)) = (
                    text(imported, "origin"),
                    text(imported, "path"),
                    text(imported, "content"),
                ) {
                    why.modified = Some(&hash) != why.content.as_ref();
                    why.imported = Some(crate::provenance::origins::Origin {
                        // The copy's path stands in for its name because plan.json records none.
                        name: path.clone(),
                        origin,
                        path,
                        pin: text(imported, "pin"),
                        hash,
                    });
                }
            }
            if matches!(field(provenance, "repo"), Some(Json::Bool(true))) {
                why.repo = Some(Vec::new());
            }
        }

        for asset in items(target, "assets") {
            if text(asset, "component").as_deref() != Some(path) {
                continue;
            }
            let Some(name) = text(asset, "name") else {
                continue;
            };
            if why.fetches.iter().any(|have| have.name == name) {
                continue;
            }
            let pin = field(asset, "pin").unwrap_or(&Json::Null);
            why.fetches.push(pin_of(pin, &name));
        }
    }

    if !found {
        return None;
    }

    if let ([target], Some(record)) = (targets.as_slice(), record) {
        why.source = image_of(manifest, target)
            .and_then(|image| text(image, "url"))
            .filter(|url| !url.is_empty())
            .zip(text(record, "source_commit"));
    }

    if let Some(record) = record {
        why.built = items(record, "components")
            .iter()
            .find(|component| text(component, "path").as_deref() == Some(path))
            .and_then(|component| text(component, "content"));
    }
    Some(why)
}

pub fn known_on_host(manifest: &Json, record: Option<&Json>) -> Vec<String> {
    let mut out: Vec<String> = built_as(manifest, record)
        .0
        .iter()
        .flat_map(|target| items(target, "components"))
        .filter_map(|component| text(component, "path"))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn readable(document: &Json, at: &std::path::Path, reads: u32) -> Result<(), String> {
    let tool = env!("CARGO_PKG_VERSION");
    match common::json::declared(document, "schema_version") {
        Some(Json::Number(found)) if found.as_u32() == Some(reads) => Ok(()),
        Some(Json::Number(found)) if found.as_u32().is_some() => Err(format!(
            "{}: this image was built against schema version {found}, and Buildc v{tool} reads \
             {reads}\n\nrun the release that built the image, which `buildc summary` names as the \
             tool version in the build record",
            at.display()
        )),
        Some(Json::Number(found)) => Err(format!(
            "{}: this image names schema version {found}, which is not an unsigned 32-bit integer \
             and cannot be compared against the {reads} Buildc v{tool} reads\n\nthe document is \
             malformed; rebuild the image",
            at.display()
        )),
        None => Err(format!(
            "{}: this image names no schema version, so it was built before the field existed and \
             Buildc v{tool}, which reads {reads}, cannot tell what shape it is\n\nrebuild the \
             image with this release, or read it with the one that built it",
            at.display()
        )),
        Some(_) => Err(format!(
            "{}: this image names a schema version that is not a number, so nothing can be \
             compared against the {reads} Buildc v{tool} reads\n\nthe document is malformed; \
             rebuild the image",
            at.display()
        )),
    }
}

pub fn baked(
    manifest: &std::path::Path,
    record: &std::path::Path,
) -> Result<(Json, Option<Json>), String> {
    let raw = std::fs::read_to_string(manifest).map_err(|err| {
        format!(
            "{}: {err}\n\nno buildc.kdl here and no baked manifest either, so there is nothing to \
             answer from",
            manifest.display()
        )
    })?;
    let declared = Json::parse(&raw).map_err(|err| format!("{}: {err}", manifest.display()))?;
    readable(&declared, manifest, crate::emit::plan::SCHEMA_VERSION)?;
    let resolved = match std::fs::read_to_string(record) {
        Ok(raw) => Some(Json::parse(&raw).map_err(|err| format!("{}: {err}", record.display()))?),
        Err(_) => None,
    };
    if let Some(resolved) = &resolved {
        readable(resolved, record, crate::provenance::build::SCHEMA_VERSION)?;
    }
    Ok((declared, resolved))
}

#[cfg(test)]
mod tests {
    use super::{display, known, known_on_host, on_host, Fetch, Imported, Scope, Why};
    use crate::emit::Part;
    use crate::resolve::name::matching;

    #[test]
    fn a_table_cell_that_holds_a_pipe_keeps_its_column() {
        let table = crate::emit::Table {
            title: String::new(),
            header: &["Permission"],
            rows: vec![(vec!["writes out/a|b".to_string()], false)],
        };
        let shown = super::markdown(&[crate::emit::Part::Table(table)]);
        assert!(shown.contains("| writes out/a\\|b |"), "{shown}");
    }

    #[test]
    fn a_host_answer_is_scoped_to_the_target_the_record_names() {
        let manifest = common::json::Json::parse(
            r#"{"images": [{"id": "desktop", "url": "https://example.com/os/desktop",
              "targets": [
                {"name": "desktop", "image": "desktop", "published": "desktop", "components": [
                    {"path": "apps/kde", "provides": ["desktop"]}
                ]},
                {"name": "desktop/dx", "image": "desktop", "published": "desktop-dx", "components": [
                    {"path": "apps/kde", "provides": ["desktop"]},
                    {"path": "apps/vscodium", "requires": ["desktop"]}
                ]}
            ]}]}"#,
        )
        .expect("the manifest is a document");
        let record = |target: &str| {
            common::json::Json::parse(&format!(r#"{{"target": "{target}"}}"#))
                .expect("the record is a document")
        };

        let ungated = record("desktop");
        assert_eq!(known_on_host(&manifest, Some(&ungated)), ["apps/kde"]);
        let why = on_host(&manifest, Some(&ungated), "apps/kde").expect("the image carries it");
        assert_eq!(why.images, ["desktop"]);
        assert_eq!(why.provides, [("desktop".to_string(), Vec::new())]);
        assert!(why.scope == Scope::Built("desktop".into()));
        assert!(on_host(&manifest, Some(&ungated), "apps/vscodium").is_none());

        let gated = record("desktop/dx");
        let why = on_host(&manifest, Some(&gated), "apps/kde").expect("the image carries it");
        assert_eq!(why.images, ["desktop-dx"]);
        assert_eq!(
            why.provides,
            [("desktop".to_string(), vec!["apps/vscodium".to_string()])]
        );

        let record =
            common::json::Json::parse(r#"{"target": "desktop", "source_commit": "1f2bb19aa"}"#)
                .expect("the record is a document");
        let built = on_host(&manifest, Some(&record), "apps/kde")
            .expect("the image carries it")
            .markdown();
        assert!(
            built.contains("Built from https://example.com/os/desktop at `1f2bb19`"),
            "{built}"
        );
        assert!(
            built.contains(
                "`git clone https://example.com/os/desktop && git -C desktop checkout 1f2bb19aa`"
            ),
            "{built}"
        );

        for record in [None, Some(&common::json::Json::parse("{}").unwrap())] {
            let why = on_host(&manifest, record, "apps/kde").expect("the manifest names it");
            assert_eq!(why.images, ["desktop", "desktop-dx"]);
            assert!(why.scope == Scope::EveryTarget);
            assert!(why
                .markdown()
                .contains("may describe an image other than the one running"));
        }
    }

    #[test]
    fn a_host_answer_names_the_component_that_meets_each_requirement() {
        let manifest = common::json::Json::parse(
            r#"{"images": [{"id": "desktop", "url": "https://example.com/os/desktop",
              "targets": [
                {"name": "desktop", "image": "desktop", "published": "desktop", "components": [
                    {"path": "apps/vscodium", "requires": ["desktop", "helper"]},
                    {"path": "apps/kde", "provides": ["desktop/plasma"]},
                    {"path": "helper"}
                ]}
            ]}]}"#,
        )
        .expect("the manifest is a document");

        let why = on_host(&manifest, None, "apps/vscodium").expect("the manifest names it");
        assert_eq!(
            why.requires,
            [
                ("desktop".to_string(), Some("apps/kde".to_string())),
                ("helper".to_string(), Some("helper".to_string())),
            ]
        );
    }

    #[test]
    fn a_host_answer_names_the_component_that_imported_this_one() {
        let manifest = common::json::Json::parse(
            r#"{"images": [{"id": "desktop", "targets": [
                {"name": "desktop", "image": "desktop", "published": "desktop", "components": [
                    {"path": "runtime", "origin": {"how": "imported", "by": "apps/kde"}},
                    {"path": "apps/kde", "origin": {"how": "listed"}}
                ]}
            ]}]}"#,
        )
        .expect("the manifest is a document");

        let imported = on_host(&manifest, None, "runtime").expect("the manifest names it");
        let listed = on_host(&manifest, None, "apps/kde").expect("the manifest names it");
        assert_eq!(
            imported.imported_by,
            [Imported {
                image: "desktop".to_string(),
                by: "apps/kde".to_string(),
            }]
        );
        assert!(listed.imported_by.is_empty());
    }

    #[test]
    fn a_host_answer_names_each_target_built_on_the_base_once() {
        let manifest = common::json::Json::parse(
            r#"{"images": [{"id": "desktop", "targets": [
                {"name": "desktop", "image": "desktop", "published": "desktop", "components": [
                    {"path": "base-image/fedora", "origin": {"how": "base"}}
                ]},
                {"name": "desktop/dx", "image": "desktop", "published": "desktop", "components": [
                    {"path": "base-image/fedora", "origin": {"how": "base"}}
                ]}
            ]}]}"#,
        )
        .expect("the manifest is a document");

        let why = on_host(&manifest, None, "base-image/fedora").expect("the manifest names it");
        assert_eq!(why.base_of, ["desktop"]);
    }

    #[test]
    fn display_shortens_an_unambiguous_name() {
        let paths = vec![
            "one/hardening/coredumps".to_string(),
            "two/coredumps".to_string(),
            "one/updates".to_string(),
        ];
        assert_eq!(
            display(&paths),
            ["one/hardening/coredumps", "two/coredumps", "updates"]
        );
    }

    #[test]
    fn a_hidden_component_is_marked_in_the_read_picker() {
        let root = std::env::temp_dir().join(format!("buildc-read-hidden-{}", std::process::id()));
        crate::init::put(
            &crate::layout::manifest(&root, "apps"),
            "schema-version 1\nhidden #true\n",
        )
        .unwrap();
        let known = vec!["apps".to_string()];
        let shown = display(&known);
        let options = crate::dispatch::picker_options(&root, &known, &shown);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(options[0].hidden);
    }

    #[test]
    fn picker_snapshots_repository_components() {
        use crate::screen_tests::{assert_screen, screen};

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/repos/enforced");
        let (list, _) = crate::model::image::List::load(&root);
        let components = known(&list);
        let options = crate::dispatch::picker_options(&root, &components, &display(&components));
        assert_screen(
            "why-component-picker",
            screen().picker(
                crate::copy::WHICH_COMPONENT,
                &options,
                None,
                "enter confirms",
                0,
            ),
        );
    }

    #[test]
    fn the_read_out_loads_the_path_that_was_resolved() {
        let manifest = common::json::Json::parse(
            r#"{"images": [{"targets": [{"name": "t", "components": [
                {"path": "b/a/x", "description": "the long one"},
                {"path": "a/x", "description": "the short one"}
            ]}]}]}"#,
        )
        .expect("the manifest is a document");
        let known = known_on_host(&manifest, None);

        for given in ["a/x", "b/a/x"] {
            let resolved = matching(&known, given);
            let [resolved] = resolved.as_slice() else {
                panic!("`{given}` names exactly one component");
            };
            let why = on_host(&manifest, None, resolved).expect("the manifest names it");
            assert_eq!(why.path, given);
            assert_eq!(
                why.description,
                match given {
                    "a/x" => "the short one",
                    _ => "the long one",
                }
            );
        }
    }

    #[test]
    fn terminal_evidence_runs_down_two_columns() {
        let why = Why {
            fetches: vec![Fetch {
                name: "archive".into(),
                locator: Some("https://example.com/archive".into()),
                selector: Some("v1".into()),
                verifier: Some("abc".into()),
                tracker: "renovate".into(),
            }],
            ..Why::default()
        };
        let table = why
            .parts(true)
            .into_iter()
            .find_map(|part| match part {
                Part::Table(table) if table.title == "Asset archive" => Some(table),
                _ => None,
            })
            .expect("the asset has an evidence table");

        assert_eq!(table.header, ["Field", "Value"]);
        assert_eq!(table.rows.len(), 4);
    }
    #[test]
    fn a_baked_document_this_binary_does_not_know_is_refused() {
        let dir = std::env::temp_dir().join(format!("buildc-baked.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let manifest = dir.join("plan.json");
        let record = dir.join("build.json");
        let write = |at: &std::path::Path, body: &str| crate::init::put(at, body).unwrap();
        let tool = env!("CARGO_PKG_VERSION");

        write(&manifest, r#"{"schema_version": 1, "images": []}"#);
        write(&record, r#"{"schema_version": 1, "target": "desktop"}"#);
        assert!(super::baked(&manifest, &record).is_ok());

        write(&manifest, r#"{"schema_version": 2, "images": []}"#);
        let refused = super::baked(&manifest, &record).err().expect("refused");
        assert!(refused.contains("schema version 2"), "{refused}");
        assert!(refused.contains("reads 1"), "{refused}");
        assert!(refused.contains(tool), "{refused}");

        write(&manifest, r#"{"images": []}"#);
        let refused = super::baked(&manifest, &record).err().expect("refused");
        assert!(refused.contains("names no schema version"), "{refused}");
        assert!(refused.contains("reads 1"), "{refused}");
        assert!(refused.contains(tool), "{refused}");

        write(&manifest, r#"{"schema_version": null, "images": []}"#);
        let refused = super::baked(&manifest, &record).err().expect("refused");
        assert!(refused.contains("not a number"), "{refused}");

        for version in ["-1", "1.5", "4294967296"] {
            write(
                &manifest,
                &format!(r#"{{"schema_version": {version}, "images": []}}"#),
            );
            let refused = super::baked(&manifest, &record).err().expect("refused");
            assert!(refused.contains(version), "{refused}");
            assert!(
                refused.contains("not an unsigned 32-bit integer"),
                "{refused}"
            );
        }

        write(&manifest, r#"{"schema_version": 1, "images": []}"#);
        write(&record, r#"{"schema_version": 7, "target": "desktop"}"#);
        let refused = super::baked(&manifest, &record).err().expect("refused");
        assert!(refused.contains("build.json"), "{refused}");
        assert!(refused.contains("schema version 7"), "{refused}");

        std::fs::remove_file(&record).unwrap();
        assert!(super::baked(&manifest, &record).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
