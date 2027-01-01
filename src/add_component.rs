use crate::error::Error;
use crate::layout;
use crate::model::image::{Image, List, Provided};
use crate::parse::component::Summary;
use crate::parse::declaration::{append, append_inside};
use crate::parse::local::{Listed, Place};
use common::prompt::Prompt;
use common::ui::tree::{Change, Item};
use common::ui::{Answer, Choice};
use std::path::{Path, PathBuf};

pub struct Request {
    pub paths: Vec<String>,
    pub inside: Vec<String>,
    pub library: Option<String>,
    pub pin: Option<String>,
    pub dependencies: bool,
    pub providers: Vec<String>,
}

struct Offer {
    /// `None` is this repository's own components folder.
    library: Option<String>,
    path: String,
    declares: Summary,
}

impl Offer {
    fn shown(&self) -> String {
        match &self.library {
            Some(library) => format!("{library}/{}", self.path),
            None => self.path.clone(),
        }
    }
}

struct Target {
    listed: Listed,
    images: Vec<usize>,
}

struct Reference {
    target: String,
    path: String,
    library: Option<String>,
    written: Option<String>,
    pin: Option<String>,
    description: String,
}

struct Owed {
    target: usize,
    by: usize,
    want: String,
    prefer: Option<String>,
    candidates: Vec<usize>,
}

struct Unlisted {
    file: PathBuf,
    name: String,
    listed_above: Vec<String>,
}

pub struct Add {
    references: Vec<Reference>,
    unlisted: Vec<Unlisted>,
    skipped: Vec<String>,
}

fn loaded(root: &Path) -> Result<crate::Loaded, String> {
    let mut loaded = crate::load(root);
    let blocking = std::mem::take(&mut loaded.issues).blocking_edits();
    match blocking.is_empty() {
        true => Ok(loaded),
        false => Err(blocking.plain()),
    }
}

impl Add {
    pub fn collect(
        request: Request,
        root: &Path,
        prompt: &Prompt,
        say: crate::report::Say<'_>,
    ) -> Result<Self, Error> {
        let loaded = loaded(root)?;
        let list = &loaded.list;
        if request.pin.is_some() && request.paths.len() > 1 {
            return Err(Error::Operation(
                "`--pin` fixes one component at one commit; name one path with it".to_string(),
            ));
        }
        let local = crate::parse::local::all(root, list);
        let targets = targets(list, &local, &request.inside, prompt)?;
        let offers = offers(root, list, &local)?;
        let picked = match request.paths.is_empty() {
            true => chosen(&offers, list, &targets, prompt)?,
            false => request
                .paths
                .iter()
                .map(|path| named(&offers, path, request.library.as_deref(), prompt))
                .collect::<Result<_, _>>()?,
        };
        let mut placed: Vec<(usize, usize)> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for &at in &picked {
            let offer = &offers[at];
            let refused: Vec<(&Target, String)> = targets
                .iter()
                .filter_map(|target| Some((target, unfit_in(list, target, &offers, at)?)))
                .collect();
            if refused.len() == targets.len() {
                let (target, why) = &refused[0];
                return Err(Error::Operation(format!(
                    "`{}` cannot go into `{}`: it {why}",
                    offer.shown(),
                    target.listed.path
                )));
            }
            if let Some(pin) = &request.pin {
                pinned(list, offer, pin)?;
            }
            for (into, target) in targets.iter().enumerate() {
                if let Some((_, why)) = refused
                    .iter()
                    .find(|(held, _)| held.listed.path == target.listed.path)
                {
                    skipped.push(format!(
                        "`{}` is not added to `{}`, because it {why}",
                        offer.shown(),
                        target.listed.path
                    ));
                    continue;
                }
                refuse_listed(list, target, &offer.path)?;
                for at in unlisted_parents(list, target, &offers, at)
                    .into_iter()
                    .chain([at])
                {
                    if !placed.contains(&(into, at)) {
                        placed.push((into, at));
                    }
                }
            }
        }
        let owed = owed(list, &targets, &offers, &placed);
        let brought = settle(
            &owed,
            &offers,
            &targets,
            (request.dependencies, &request.providers),
            prompt,
            say,
        )?;
        // Each provider goes above the component that requires it because the order of a component tree is its build order.
        let mut order: Vec<(usize, usize)> = Vec::new();
        for (into, from) in brought {
            for from in unlisted_parents(list, &targets[into], &offers, from)
                .into_iter()
                .chain([from])
            {
                if !placed.contains(&(into, from)) && !order.contains(&(into, from)) {
                    order.push((into, from));
                }
            }
        }
        order.extend(placed);
        let unlisted = clashes(list, &targets, &offers, &order, prompt)?;
        let references = order
            .iter()
            .map(|&(into, from)| {
                let offer = &offers[from];
                Ok(Reference {
                    target: targets[into].listed.path.clone(),
                    path: offer.path.clone(),
                    library: offer.library.clone(),
                    written: written(list, &targets[into].listed, offer)?,
                    pin: match &request.pin {
                        Some(pin) if picked.contains(&from) => Some(pinned(list, offer, pin)?),
                        _ => None,
                    },
                    description: offer.declares.description.clone(),
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            references,
            unlisted,
            skipped,
        })
    }

    pub(crate) fn into_component(
        root: &Path,
        target: &str,
        wanted: &[(Option<String>, String, Option<String>)],
    ) -> Result<Self, Error> {
        let loaded = loaded(root)?;
        let list = &loaded.list;
        let local = crate::parse::local::all(root, list);
        let listed = crate::parse::local::named(&local, target)?.clone();
        let target = Target {
            images: reaching(list, &listed),
            listed,
        };
        let mut references: Vec<Reference> = Vec::new();
        for (library, path, pin) in wanted {
            refuse_listed(list, &target, path)?;
            let offer = Offer {
                library: library.clone(),
                path: path.clone(),
                declares: Summary::default(),
            };
            references.push(Reference {
                target: target.listed.path.clone(),
                path: path.clone(),
                library: library.clone(),
                written: written(list, &target.listed, &offer)?,
                pin: pin.clone(),
                description: list
                    .resolver
                    .components_folder(library.as_deref())
                    .map(|components| layout::manifest_at(&components.join(path)))
                    .map(|file| crate::parse::component::summary(&file, path).description)
                    .unwrap_or_default(),
            });
        }
        Ok(Self {
            references,
            unlisted: Vec::new(),
            skipped: Vec::new(),
        })
    }

    pub fn apply(&self, root: &Path) -> Result<Vec<(PathBuf, Change)>, String> {
        self.applied(root).map(|(wrote, _)| wrote)
    }

    pub fn applied(
        &self,
        root: &Path,
    ) -> Result<(Vec<(PathBuf, Change)>, crate::init::Kept), String> {
        let mut kept: Vec<(PathBuf, String)> = Vec::new();
        let done = self
            .write(root, &mut kept)
            .and_then(|wrote| self.verify(root).map(|()| wrote));
        let kept: crate::init::Kept = kept
            .into_iter()
            .map(|(file, text)| (file, Some(text)))
            .collect();
        let done = done
            .map(|wrote| (wrote, kept.clone()))
            .map_err(|err| crate::init::undone(err, &crate::init::restore(&kept)));
        for line in &self.skipped {
            println!("{line}");
        }
        done
    }

    fn write(
        &self,
        root: &Path,
        kept: &mut Vec<(PathBuf, String)>,
    ) -> Result<Vec<(PathBuf, Change)>, String> {
        let mut wrote: Vec<(PathBuf, Change)> = Vec::new();
        for gone in &self.unlisted {
            let text = std::fs::read_to_string(&gone.file)
                .map_err(|err| format!("{}: {err}", gone.file.display()))?;
            if !kept.iter().any(|(held, _)| *held == gone.file) {
                kept.push((gone.file.clone(), text.clone()));
            }
            let out = crate::parse::declaration::unlisting(
                &gone.file,
                &text,
                &gone.name,
                &gone.listed_above,
            )?;
            std::fs::write(&gone.file, out)
                .map_err(|err| format!("{}: {err}", gone.file.display()))?;
            list_in(
                &mut wrote,
                layout::under(root, &gone.file),
                Item {
                    path: crate::parse::image::segments(&gone.name)
                        .into_iter()
                        .map(str::to_string)
                        .collect(),
                    description: String::new(),
                    removed: true,
                },
            );
        }
        for reference in &self.references {
            // Each reference reloads the repository because the reference before it moved the spans in the target file.
            let list =
                crate::model::image::List::editable(root).map_err(|issues| issues.plain())?;
            let target = crate::parse::local::all(root, &list)
                .into_iter()
                .find(|listed| listed.path == reference.target)
                .ok_or_else(|| format!("`{}` is no longer a local component", reference.target))?;
            let file = target.place.file().to_path_buf();
            if !kept.iter().any(|(held, _)| *held == file) {
                let text = std::fs::read_to_string(&file)
                    .map_err(|err| format!("{}: {err}", file.display()))?;
                kept.push((file.clone(), text));
            }
            let reader = list.resolver.reader_of(&file);
            let below = relative(&list, &target, reference.library.as_ref(), &reference.path);
            let (mut chain, leaf_name) = chain_to(&target, &reference.path, below);
            let chain_refs: Vec<&str> = chain.iter().map(String::as_str).collect();
            let inside = match &target.place {
                Place::Directory { .. } => None,
                Place::Inline { node, .. } => Some(*node),
            };
            let (held, inherited) = crate::parse::declaration::held(&file, inside, &chain_refs)?;
            let context = match below {
                Some(_) => target.context.as_str(),
                None => "",
            };
            let parent_library =
                parent_library(&list, context, reference, &reader, &chain_refs, held)?;
            let mut props = String::new();
            let library = match parent_library {
                Some(_) => None,
                None => leaf_library(&list, reference, &reader, inherited)?,
            };
            if let Some(library) = library {
                props.push_str(&format!(" library=\"{library}\""));
            }
            if let Some(pin) = &reference.pin {
                props.push_str(&format!(" pin=\"{pin}\""));
            }
            for link in chain.iter_mut().skip(held) {
                *link = quoted(link);
            }
            let leaf = format!("{}{props}", quoted(&leaf_name));
            if let Some((at, library)) = parent_library {
                chain[at] = format!("{} library=\"{library}\"", chain[at]);
            }
            let chain: Vec<&str> = chain.iter().map(String::as_str).collect();
            match inside {
                None => append(&file, &chain, &leaf)?,
                Some(node) => append_inside(&file, node, &chain, &leaf)?,
            }
            let shown = layout::under(root, &file);
            let item = Item {
                path: target
                    .inline_segments()
                    .into_iter()
                    .chain(crate::parse::image::segments(
                        below.unwrap_or(&reference.path),
                    ))
                    .map(str::to_string)
                    .collect(),
                description: reference.description.clone(),
                removed: false,
            };
            list_in(&mut wrote, shown, item);
        }
        Ok(wrote)
    }

    /// Library resolution can read a written reference from another library than the request named.
    /// An enclosing `pin=` also reaches the new reference.
    fn verify(&self, root: &Path) -> Result<(), String> {
        let loaded = loaded(root)
            .map_err(|blocking| format!("nothing is added, because the references leave a file that buildc cannot edit:\n\n{blocking}"))?;
        let list = &loaded.list;
        let local = crate::parse::local::all(root, list);
        for reference in &self.references {
            let Some(target) = local.iter().find(|listed| listed.path == reference.target) else {
                continue;
            };
            let file = target.place.file();
            for image in &list.images {
                let read = image.entries.iter().find(|entry| {
                    entry.path == reference.path
                        && entry
                            .setters
                            .iter()
                            .any(|setter| Path::new(setter.src.name()) == file)
                });
                let Some(entry) = read else {
                    let reaches = image.component == reference.target
                        || image
                            .entries
                            .iter()
                            .any(|entry| entry.path == reference.target);
                    if reaches {
                        return Err(format!(
                            "nothing is added, because `{}` reads `{}` from no library; `buildc check` names the problem",
                            image.id, reference.path
                        ));
                    }
                    continue;
                };
                let library = entry
                    .library()
                    .filter(|name| Some(*name) != list.root_library.as_deref());
                if library != reference.library.as_deref() {
                    return Err(format!(
                        "nothing is added, because `{}` reads `{}` from {} and not from {}",
                        image.id,
                        reference.path,
                        crate::resolve::library::shown(library),
                        crate::resolve::library::shown(reference.library.as_deref())
                    ));
                }
                if entry.pin != reference.pin {
                    return Err(format!(
                        "nothing is added because `{}` would read `{}` at {} and not at {}",
                        image.id,
                        reference.path,
                        at_pin(entry.pin.as_deref()),
                        at_pin(reference.pin.as_deref())
                    ));
                }
            }
        }
        Ok(())
    }
}

fn is_build_component(list: &List, listed: &Listed) -> bool {
    matches!(listed.place, Place::Directory { .. })
        && list.builds.iter().any(|build| build.path() == listed.path)
}

fn targets(
    list: &List,
    local: &[Listed],
    inside: &[String],
    prompt: &Prompt,
) -> Result<Vec<Target>, Error> {
    let chosen: Vec<&Listed> = match inside {
        [] => {
            // The build components are the default targets because a user adds a feature to an image.
            let builds: Vec<&Listed> = local
                .iter()
                .filter(|listed| is_build_component(list, listed))
                .collect();
            match builds.as_slice() {
                [only] => vec![*only],
                _ if !prompt.asks() => {
                    return Err(Error::Operation(
                        "no single build component takes the components; `--in <component>` names each component that lists them"
                            .to_string(),
                    ))
                }
                _ => {
                    let options: Vec<Choice> = local
                        .iter()
                        .map(|listed| {
                            let choice = Choice::new(listed.path.as_str(), "");
                            match is_build_component(list, listed) {
                                true => choice,
                                false => choice.hidden_as(crate::copy::SHOW_ALL_COMPONENTS),
                            }
                        })
                        .collect();
                    match prompt.choose_many(crate::copy::ADD_TO, &options, &[])? {
                        Answer::Chosen(at) if !at.is_empty() => {
                            at.into_iter().map(|at| &local[at]).collect()
                        }
                        _ => {
                            return Err(Error::Operation(
                                "no component chosen to take the reference; `--in <component>` names one"
                                    .to_string(),
                            ))
                        }
                    }
                }
            }
        }
        named => named
            .iter()
            .map(|path| crate::parse::local::named(local, path).map_err(Error::Operation))
            .collect::<Result<_, _>>()?,
    };
    Ok(chosen
        .into_iter()
        .map(|listed| Target {
            images: reaching(list, listed),
            listed: listed.clone(),
        })
        .collect())
}

fn reaching(list: &List, listed: &Listed) -> Vec<usize> {
    list.images
        .iter()
        .enumerate()
        .filter(|(_, image)| {
            image
                .component
                .strip_prefix("./")
                .unwrap_or(&image.component)
                == listed.path
                || image
                    .entries
                    .iter()
                    .any(|entry| entry.path == listed.path && entry.held.is_none())
        })
        .map(|(at, _)| at)
        .collect()
}

fn offers(root: &Path, list: &List, local: &[Listed]) -> Result<Vec<Offer>, Error> {
    let home = list
        .resolver
        .home()
        .ok()
        .filter(|home| *home != layout::components(root));
    let mut out: Vec<Offer> = local
        .iter()
        .filter(|listed| {
            matches!(listed.place, Place::Directory { .. }) && !is_build_component(list, listed)
        })
        .map(|listed| Offer {
            library: home
                .as_ref()
                .filter(|home| listed.place.file().starts_with(home))
                .and(list.default_library.as_ref().map(|(name, _)| name.clone())),
            path: listed.path.clone(),
            declares: crate::parse::component::summary(listed.place.file(), &listed.path),
        })
        .collect();
    for library in &list.libraries {
        let tree = match crate::collection::cached(root, library) {
            Some(tree) => tree,
            // This command moves no cached library to a newer commit.
            // It fetches a library only when the cache holds no tree of it.
            None => crate::collection::tree(root, library)?,
        };
        let components = layout::library_components(&tree);
        for relative in layout::held_components(&components) {
            let path = relative.to_string_lossy().replace('\\', "/");
            if !crate::model::image::is_local_path(&path) {
                continue;
            }
            out.push(Offer {
                declares: crate::parse::component::summary(
                    &layout::manifest_at(&components.join(&path)),
                    &path,
                ),
                library: Some(library.name.clone()),
                path,
            });
        }
    }
    if out.is_empty() {
        return Err(Error::Operation(
            "no library offers a component; `buildc set library` declares one".to_string(),
        ));
    }
    out.sort_by(|a, b| (&a.path, &a.library).cmp(&(&b.path, &b.library)));
    out.dedup_by(|a, b| a.path == b.path && a.library == b.library);
    Ok(out)
}

fn at_pin(pin: Option<&str>) -> String {
    pin.map_or("the library version".to_string(), |pin| {
        format!("pin `{pin}`")
    })
}

fn unfit(image: &Image, declares: &Summary) -> Option<String> {
    if declares
        .provides
        .iter()
        .any(|name| name == crate::parse::component::BASE_IMAGE)
    {
        return Some(crate::copy::IS_BASE.to_string());
    }
    image.base.as_ref()?;
    let present: Vec<&str> = image.capabilities().collect();
    (!crate::resolve::targets(&declares.targets, &present))
        .then(|| crate::copy::unsupported(&declares.targets))
}

fn unfit_in(list: &List, target: &Target, offers: &[Offer], at: usize) -> Option<String> {
    let refused = |at: usize| {
        target
            .images
            .iter()
            .find_map(|image| unfit(&list.images[*image], &offers[at].declares))
    };
    refused(at).or_else(|| {
        unlisted_parents(list, target, offers, at)
            .into_iter()
            .find_map(|parent| {
                let why = refused(parent)?;
                Some(format!(
                    "needs its parent `{}` and that parent {why}",
                    offers[parent].path
                ))
            })
    })
}

fn unlisted_parents(list: &List, target: &Target, offers: &[Offer], at: usize) -> Vec<usize> {
    let offer = &offers[at];
    let below = |path| relative(list, &target.listed, offer.library.as_ref(), path).is_some();
    let in_receiver = below(&offer.path);
    let mut above: Vec<usize> = offers
        .iter()
        .enumerate()
        .filter(|(_, parent)| {
            parent.library == offer.library
                && crate::parse::tree::below(&parent.path, &offer.path).is_some()
                && (!in_receiver || below(&parent.path))
        })
        .map(|(at, _)| at)
        .collect();
    above.sort_by_key(|at| offers[*at].path.len());
    let listed = above
        .iter()
        .rposition(|at| lists_outside_gates(list, target, &offers[*at]));
    above.split_off(listed.map_or(0, |at| at + 1))
}

fn lists_outside_gates(list: &List, target: &Target, offer: &Offer) -> bool {
    let below = relative(list, &target.listed, offer.library.as_ref(), &offer.path);
    let (mut blocks, leaf) = chain_to(&target.listed, &offer.path, below);
    blocks.push(leaf);
    let chain: Vec<&str> = target
        .listed
        .inline_segments()
        .into_iter()
        .chain(blocks.iter().map(String::as_str))
        .collect();
    listing(list, target, &offer.path)
        .is_some_and(|src| crate::parse::image::lists(src.text(), &chain))
}

fn relative<'a>(
    list: &List,
    target: &Listed,
    library: Option<&String>,
    path: &'a str,
) -> Option<&'a str> {
    crate::parse::tree::below(&target.context, path).filter(|_| {
        list.resolver
            .reader_of(target.place.file())
            .library
            .as_ref()
            == library
    })
}

fn chosen(
    offers: &[Offer],
    list: &List,
    targets: &[Target],
    prompt: &Prompt,
) -> Result<Vec<usize>, Error> {
    if !prompt.asks() {
        return Err(Error::Operation(
            "no component named; `buildc add component <path>` names one".to_string(),
        ));
    }
    let mut kept: Vec<usize> = Vec::new();
    let mut options: Vec<Choice> = Vec::new();
    for (at, offer) in offers.iter().enumerate() {
        let refused: Vec<&str> = targets
            .iter()
            .filter(|target| unfit_in(list, target, offers, at).is_some())
            .map(|target| target.listed.path.as_str())
            .collect();
        let listed = targets
            .iter()
            .all(|target| refuse_listed(list, target, &offer.path).is_err());
        if refused.len() == targets.len() || listed {
            continue;
        }
        let mut about = vec![offer.declares.description.clone()];
        if !offer.declares.requires.is_empty() {
            about.push(format!("(requires {})", offer.declares.requires.join(", ")));
        }
        if !refused.is_empty() {
            about.push(format!("(does not support: {})", refused.join(", ")));
        }
        let about = about.join(" ").trim_start().to_string();
        let group = offer.path.split_once('/').map_or("", |(group, _)| group);
        let choice = Choice::new(offer.shown(), about).within(group);
        options.push(match offer.declares.hidden {
            true => choice.hidden(),
            false => choice,
        });
        kept.push(at);
    }
    match prompt.choose_many(crate::copy::WHICH_COMPONENTS, &options, &[])? {
        Answer::Chosen(at) if !at.is_empty() => Ok(at.into_iter().map(|at| kept[at]).collect()),
        _ => Err(Error::Operation(
            "no component chosen; `buildc add component <path>` names one".to_string(),
        )),
    }
}

fn named(
    offers: &[Offer],
    path: &str,
    library: Option<&str>,
    prompt: &Prompt,
) -> Result<usize, Error> {
    let holders: Vec<usize> = offers
        .iter()
        .enumerate()
        .filter(|(_, offer)| offer.path == path)
        .filter(|(_, offer)| library.is_none_or(|name| offer.library.as_deref() == Some(name)))
        .map(|(at, _)| at)
        .collect();
    let shown = |at: &usize| crate::resolve::library::shown(offers[*at].library.as_deref());
    match holders.as_slice() {
        [only] => Ok(*only),
        [] => Err(Error::Operation(match library {
            Some(name) => format!("library `{name}` holds no component `{path}`"),
            None => format!("no library holds `{path}`"),
        })),
        many => {
            let options: Vec<Choice> = many
                .iter()
                .map(|at| Choice::new(offers[*at].shown(), ""))
                .collect();
            let names: Vec<String> = many.iter().map(shown).collect();
            let at = prompt
                .choose(&crate::copy::which_library(path), &options)?
                .ok_or_else(|| {
                    format!(
                        "{} each hold `{path}`; `--library <name>` names one",
                        crate::said(&names)
                    )
                })?;
            Ok(many[at])
        }
    }
}

fn pinned(list: &List, offer: &Offer, pin: &str) -> Result<String, Error> {
    let remote = offer.library.as_deref().is_some_and(|name| {
        list.libraries
            .iter()
            .any(|library| library.name == name && library.pin().is_some())
    });
    if !remote {
        return Err(Error::Operation(format!(
            "`{}` is in a local library, which is read in place and takes no pin",
            offer.shown()
        )));
    }
    Ok(crate::parse::declaration::quotable(pin)?.to_string())
}

fn listing<'a>(list: &'a List, target: &Target, path: &str) -> Option<&'a crate::diag::Source> {
    let file = target.listed.place.file();
    list.images
        .iter()
        .flat_map(|image| &image.entries)
        .filter(|entry| entry.path == path)
        .flat_map(|entry| &entry.setters)
        .map(|setter| &setter.src)
        .find(|src| Path::new(src.name()) == file)
}

fn refuse_listed(list: &List, target: &Target, path: &str) -> Result<(), Error> {
    match listing(list, target, path).is_some() {
        true => Err(Error::Operation(format!(
            "`{}` already lists `{path}`",
            target.listed.path
        ))),
        false => Ok(()),
    }
}

fn written(list: &List, target: &Listed, offer: &Offer) -> Result<Option<String>, Error> {
    let reader = list.resolver.reader_of(target.place.file());
    if reader.library == offer.library {
        return Ok(None);
    }
    list.resolver
        .spelled(offer.library.as_deref(), &reader)
        .map(Some)
        .map_err(|why| Error::Operation(format!("`{}` needs `library=`: {why}", offer.path)))
}

fn quoted(name: &str) -> String {
    match name.contains('/') {
        true => format!("\"{name}\""),
        false => name.to_string(),
    }
}

fn chain_to(target: &Listed, path: &str, below: Option<&str>) -> (Vec<String>, String) {
    let mut chain: Vec<String> = crate::parse::image::segments(below.unwrap_or(path))
        .into_iter()
        .map(str::to_string)
        .collect();
    if below.is_none() && !target.context.is_empty() {
        chain[0].insert(0, '/');
    }
    let leaf = chain.pop().unwrap_or_default();
    (chain, leaf)
}

fn parent_library(
    list: &List,
    context: &str,
    reference: &Reference,
    reader: &crate::resolve::library::Reader,
    chain: &[&str],
    held: usize,
) -> Result<Option<(usize, String)>, String> {
    let mut path = context.to_string();
    for (at, link) in chain.iter().enumerate() {
        let link = link.trim_start_matches('/');
        path = crate::parse::tree::join(&path, link);
        if at < held {
            continue;
        }
        let settled = match list.resolver.resolve(&path, None, reader) {
            Ok(held) => held.map(|held| held.library) == reference.library,
            // An absent path carries no library because it is an organising segment.
            Err(crate::resolve::library::Unresolved::Absent { elsewhere, .. }) => {
                list.resolver.organises_bare(&path, reader, &elsewhere)
            }
            Err(
                crate::resolve::library::Unresolved::Undeclared { .. }
                | crate::resolve::library::Unresolved::Ambiguous(_),
            ) => false,
        };
        if settled {
            continue;
        }
        let library = list
            .resolver
            .spelled(reference.library.as_deref(), reader)
            .map_err(|why| format!("`{path}` needs `library=`: {why}"))?;
        return Ok(Some((at, library)));
    }
    Ok(None)
}

fn leaf_library(
    list: &List,
    reference: &Reference,
    reader: &crate::resolve::library::Reader,
    inherited: Option<String>,
) -> Result<Option<String>, String> {
    let Some(inherited) = inherited else {
        return Ok(reference.written.clone());
    };
    let reads = Some(inherited).filter(|name| Some(name) != list.root_library.as_ref());
    if reads == reference.library {
        return Ok(None);
    }
    list.resolver
        .spelled(reference.library.as_deref(), reader)
        .map(Some)
        .map_err(|why| format!("`{}` needs `library=`: {why}", reference.path))
}

fn provides(offer: &Offer, want: &str) -> bool {
    crate::resolve::answers(
        &offer.path,
        offer.declares.provides.iter().map(String::as_str),
        want,
    )
}

/// A component under a gate does not count because the gate can be off in the receiving image.
/// A component of another library does not count because its path can name a different component here.
fn brings(list: &List, target: &Target, offers: &[Offer], from: usize, want: &str) -> bool {
    let mut brought = vec![from];
    let mut next = 0;
    while let Some(&at) = brought.get(next) {
        next += 1;
        if provides(&offers[at], want) {
            return true;
        }
        for path in &offers[at].declares.own_imports {
            let child = offers
                .iter()
                .position(|offer| offer.path == *path && offer.library == offers[at].library);
            brought.extend(child.filter(|child| {
                !brought.contains(child)
                    && target.images.iter().all(|image| {
                        unfit(&list.images[*image], &offers[*child].declares).is_none()
                    })
            }));
        }
    }
    false
}

fn owed(list: &List, targets: &[Target], offers: &[Offer], placed: &[(usize, usize)]) -> Vec<Owed> {
    let mut out: Vec<Owed> = Vec::new();
    for &(into, by) in placed {
        let images = &targets[into].images;
        for want in &offers[by].declares.requires {
            let met = placed.iter().any(|&(held, from)| {
                held == into && brings(list, &targets[into], offers, from, want)
            });
            if met
                || images.is_empty()
                || images.iter().all(|at| list.images[*at].answers(want))
                || out
                    .iter()
                    .any(|owed| owed.target == into && owed.want == *want)
            {
                continue;
            }
            let fits: Vec<usize> = offers
                .iter()
                .enumerate()
                .filter(|(at, offer)| {
                    provides(offer, want) && unfit_in(list, &targets[into], offers, *at).is_none()
                })
                .map(|(at, _)| at)
                .collect();
            // A provider that this repository holds wins because the user wrote it for this repository.
            let own: Vec<usize> = fits
                .iter()
                .copied()
                .filter(|at| offers[*at].library.is_none())
                .collect();
            let candidates = match own.is_empty() {
                true => fits,
                false => own,
            };
            if !candidates.is_empty() {
                out.push(Owed {
                    target: into,
                    by,
                    want: want.clone(),
                    prefer: offers[by].declares.prefers.get(want).cloned(),
                    candidates,
                });
            }
        }
    }
    out
}

fn missing(owed: &[Owed], offers: &[Offer], targets: &[Target], reason: &str) -> Error {
    let needs: Vec<String> = owed
        .iter()
        .map(|owed| {
            format!(
                "`{}` requires `{}` in `{}`",
                offers[owed.by].shown(),
                owed.want,
                targets[owed.target].listed.path
            )
        })
        .collect();
    Error::Operation(format!("{reason}: {}", needs.join(", ")))
}

fn settle(
    owed: &[Owed],
    offers: &[Offer],
    targets: &[Target],
    (dependencies, preferred): (bool, &[String]),
    prompt: &Prompt,
    say: crate::report::Say<'_>,
) -> Result<Vec<(usize, usize)>, Error> {
    let mut used = vec![false; preferred.len()];
    let named = |owed: &Owed, name: &str| {
        owed.candidates
            .iter()
            .copied()
            .find(|candidate| offers[*candidate].shown() == name)
            .or_else(|| {
                owed.candidates
                    .iter()
                    .copied()
                    .find(|candidate| offers[*candidate].path == name)
            })
    };
    let mut chosen: Vec<Option<usize>> = Vec::with_capacity(owed.len());
    let mut start: Vec<Option<usize>> = Vec::with_capacity(owed.len());
    for owed in owed {
        let explicit = preferred.iter().enumerate().find_map(|(at, name)| {
            let found = named(owed, name)?;
            Some((at, found))
        });
        let manifest = owed.prefer.as_deref().and_then(|name| named(owed, name));
        // A manifest preference settles a run with no prompt and only positions the picker when a prompt asks.
        let choice = match (explicit, manifest, owed.candidates.as_slice()) {
            (Some((at, found)), _, _) => {
                used[at] = true;
                Some(found)
            }
            (None, Some(found), _) if !prompt.asks() => Some(found),
            (None, _, [only]) => Some(*only),
            _ => None,
        };
        chosen.push(choice);
        start.push(manifest);
    }
    if let Some(at) = used.iter().position(|used| !used) {
        return Err(Error::Operation(format!(
            "`{}` provides no requirement of the chosen components that a build lacks",
            preferred[at]
        )));
    }
    if owed.is_empty() {
        return Ok(Vec::new());
    }
    if !dependencies && !prompt.asks() {
        return Err(missing(
            owed,
            offers,
            targets,
            "Pass `--dependencies` to add them",
        ));
    }
    if !dependencies {
        say(&format!("{}\n", crate::copy::REQUIRED));
        for ((owed, chosen), start) in owed.iter().zip(&chosen).zip(&start) {
            let provider = match chosen.or(*start) {
                Some(at) => offers[at].shown(),
                None => {
                    let many: Vec<String> = owed
                        .candidates
                        .iter()
                        .map(|at| offers[*at].shown())
                        .collect();
                    format!("one of {}", many.join(", "))
                }
            };
            say(&format!(
                "\n  {} > {}\n    requires: {}\n    provider component: {provider}\n",
                offers[owed.by].shown(),
                targets[owed.target].listed.path,
                owed.want
            ));
        }
        say("\n");
        if !prompt.confirm(
            crate::copy::BRING_REQUIRED,
            crate::copy::YES,
            crate::copy::NO,
        )? {
            return Err(missing(
                owed,
                offers,
                targets,
                "nothing is added, because the required components were declined",
            ));
        }
    }
    for (at, owed) in owed.iter().enumerate() {
        if chosen[at].is_some() {
            continue;
        }
        let names: Vec<String> = owed
            .candidates
            .iter()
            .map(|at| format!("`{}`", offers[*at].shown()))
            .collect();
        if !prompt.asks() {
            return Err(Error::Operation(format!(
                "`{}` requires `{}`, and {} each provide it; `--dependencies <provider>` names one",
                offers[owed.by].shown(),
                owed.want,
                crate::said(&names)
            )));
        }
        let options: Vec<Choice> = owed
            .candidates
            .iter()
            .map(|at| {
                let choice = Choice::new(
                    offers[*at].shown(),
                    offers[*at].declares.description.as_str(),
                );
                match offers[*at].declares.hidden {
                    true => choice.hidden(),
                    false => choice,
                }
            })
            .collect();
        let question = crate::copy::which_provider(&offers[owed.by].shown(), &owed.want);
        let picked =
            match start[at].and_then(|found| owed.candidates.iter().position(|at| *at == found)) {
                Some(current) => prompt.choose_current(&question, &options, current)?,
                None => prompt.choose(&question, &options)?,
            };
        chosen[at] = picked.map(|at| owed.candidates[at]);
    }
    Ok(owed
        .iter()
        .zip(chosen)
        .filter_map(|(owed, chosen)| Some((owed.target, chosen?)))
        .collect())
}

fn clashes(
    list: &List,
    targets: &[Target],
    offers: &[Offer],
    placed: &[(usize, usize)],
    prompt: &Prompt,
) -> Result<Vec<Unlisted>, Error> {
    let mut out: Vec<Unlisted> = Vec::new();
    for &(into, from) in placed {
        let offer = &offers[from];
        let joining: Vec<Provided> = placed
            .iter()
            .filter(|(at, _)| *at == into)
            .map(|(_, from)| &offers[*from])
            .filter(|offer| offer.declares.fallback.is_empty())
            .flat_map(|offer| {
                offer.declares.provides.iter().map(|name| Provided {
                    capability: name.clone(),
                    provider: offer.path.clone(),
                })
            })
            .collect();
        let receiver = &targets[into].listed.path;
        for image in targets[into].images.iter().map(|at| &list.images[*at]) {
            let aside: Vec<String> = crate::resolve::graph::aside(image, &joining)
                .into_iter()
                .filter(|path| {
                    path != receiver
                        && !crate::resolve::imports::adds(&image.entries, path, receiver)
                })
                .collect();
            let skipped = !offer.declares.fallback.is_empty()
                && offer
                    .declares
                    .fallback
                    .iter()
                    .all(|name| image.provides(name));
            if skipped {
                continue;
            }
            for capability in &offer.declares.provides {
                let exclusive = offer.declares.exclusive.contains(capability);
                let held: Vec<&str> = image
                    .entries
                    .iter()
                    .filter(|entry| {
                        entry.path != offer.path
                            && !out.iter().any(|gone| gone.name == entry.path)
                            && !aside.contains(&entry.path)
                            && entry.component.as_ref().is_some_and(|component| {
                                component
                                    .provides
                                    .iter()
                                    .any(|decl| decl.name == *capability)
                                    && (exclusive || component.exclusive.contains(capability))
                            })
                    })
                    .map(|entry| entry.path.as_str())
                    .collect();
                if held.is_empty() {
                    continue;
                }
                let named: Vec<String> = held.iter().map(ToString::to_string).collect();
                let holder = crate::said(&named);
                let options = [
                    Choice::new(crate::copy::REPLACE, ""),
                    Choice::new(crate::copy::CANCEL, ""),
                ];
                let answer = match prompt.asks() {
                    true => prompt.choose(&crate::copy::already_in(&held, &image.id), &options)?,
                    false => None,
                };
                match answer {
                    Some(0) => out.extend(held.into_iter().map(|name| Unlisted {
                        file: PathBuf::from(image.src.name()),
                        name: name.to_string(),
                        listed_above: listed_above(image, name),
                    })),
                    Some(_) => {
                        return Err(Error::Operation(format!(
                            "nothing added: `{capability}` is exclusive to `{holder}` in `{}`",
                            image.id
                        )))
                    }
                    None => {
                        return Err(Error::Operation(format!(
                            "`{capability}` is exclusive, and `{holder}` already provides it in `{}`; run `buildc add component` in a terminal to replace it",
                            image.id
                        )))
                    }
                }
            }
        }
    }
    Ok(out)
}

fn list_in(wrote: &mut Vec<(PathBuf, Change)>, file: PathBuf, item: Item) {
    match wrote.iter_mut().find(|(path, _)| *path == file) {
        Some((_, Change::Listed(items))) => items.push(item),
        _ => wrote.push((file, Change::Listed(vec![item]))),
    }
}

fn listed_above(image: &Image, name: &str) -> Vec<String> {
    image
        .entries
        .iter()
        .filter(|entry| {
            crate::parse::tree::below(&entry.path, name).is_some()
                && entry
                    .setters
                    .iter()
                    .any(|setter| setter.src.name() == image.src.name())
        })
        .map(|entry| entry.path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(case: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("buildc-add-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "buildc.kdl",
                "schema-version 1\n\nlibraries default=\"me\" {\n    local {\n        me { source \".\" }\n        shelf { source \"shelf\" }\n    }\n}\n\nbuilds default=\"ws\" {\n    ws\n}\n",
            ),
            (
                "components/ws.kdl",
                "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\n",
            ),
            ("components/desktop/component.kdl", "schema-version 1\n"),
            ("shelf/desktop/extras/component.kdl", "schema-version 1\n"),
            ("shelf/hardware/nvidia/component.kdl", "schema-version 1\n"),
            ("shelf/hardware/nvidia/cuda/component.kdl", "schema-version 1\n"),
            (
                "shelf/apps/store/component.kdl",
                "schema-version 1\nrequires \"flatpak\"\n",
            ),
            ("shelf/flat/a/component.kdl", "schema-version 1\nprovides \"flatpak\"\n"),
            ("shelf/flat/b/component.kdl", "schema-version 1\nprovides \"flatpak\"\n"),
        ];
        for (path, text) in files {
            crate::init::put(&root.join(path), text).unwrap();
        }
        root
    }

    fn add(root: &Path, path: &str, inside: &[&str], pin: Option<&str>) -> Result<(), Error> {
        let request = Request {
            paths: vec![path.to_string()],
            inside: inside.iter().map(ToString::to_string).collect(),
            library: None,
            pin: pin.map(str::to_string),
            dependencies: false,
            providers: Vec::new(),
        };
        Add::collect(request, root, &Prompt::silent(), &mut |_| {})?.apply(root)?;
        Ok(())
    }

    #[test]
    fn a_component_of_a_local_default_library_is_offered_once() {
        let root = repo("default-shelf");
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\n\nlibraries default=\"shelf\" {\n    local {\n        me { source \".\" }\n        shelf { source \"shelf\" }\n    }\n}\n\nbuilds default=\"ws\" {\n    ws\n}\n",
        )
        .unwrap();
        add(&root, "hardware/nvidia", &[], None).unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\n\nhardware {\n    nvidia library=\"shelf\"\n}\n"
        );
    }

    #[test]
    fn a_component_path_does_not_stand_in_for_a_capability_it_yields() {
        let root = repo("yield-path");
        crate::init::put(
            &root.join("components/ws.kdl"),
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\npodman\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("components/podman/component.kdl"),
            "schema-version 1\nprovides \"runtime\" role=\"exclusive\"\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("shelf/runtime/podman/component.kdl"),
            "schema-version 1\nprovides \"podman\" role=\"fallback\"\nprovides \"runtime\" role=\"exclusive\"\n",
        )
        .unwrap();
        let added = add(&root, "runtime/podman", &[], None);
        std::fs::remove_dir_all(&root).unwrap();
        let Err(err) = added else {
            panic!("the exclusive clash was skipped");
        };
        assert!(
            err.message().contains("`runtime` is exclusive"),
            "{}",
            err.message()
        );
    }

    fn shelved(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = repo(name);
        for (path, text) in files {
            crate::init::put(&root.join(path), &format!("schema-version 1\n{text}\n")).unwrap();
        }
        root
    }

    #[test]
    fn a_fallback_that_lists_a_provider_itself_still_clashes() {
        let root = shelved(
            "fallback-own-part",
            &[
                ("components/ws.kdl", "base \"quay.io/fedora/fedora-bootc:44\"\n\nfree"),
                (
                    "components/free/component.kdl",
                    "provides \"source\" role=\"fallback\"\nprovides \"codec\" role=\"exclusive\"\n\"/part\"",
                ),
                ("components/part/component.kdl", "provides \"source\""),
                ("shelf/other/component.kdl", "provides \"codec\""),
            ],
        );
        let added = add(&root, "other", &[], None);
        std::fs::remove_dir_all(&root).unwrap();
        let Err(err) = added else {
            panic!("the exclusive clash was skipped");
        };
        assert!(
            err.message()
                .contains("`codec` is exclusive, and `free` already provides it"),
            "{}",
            err.message()
        );
    }

    #[test]
    fn a_component_added_inside_a_fallback_never_takes_its_place() {
        let root = shelved(
            "fallback-inside",
            &[
                (
                    "components/ws.kdl",
                    "base \"quay.io/fedora/fedora-bootc:44\"\n\nfree",
                ),
                (
                    "components/free/component.kdl",
                    "provides \"source\" role=\"fallback\"\nprovides \"codec\" role=\"exclusive\"",
                ),
                (
                    "shelf/other/component.kdl",
                    "provides \"source\"\nprovides \"codec\"",
                ),
            ],
        );
        let added = add(&root, "other", &["free"], None);
        std::fs::remove_dir_all(&root).unwrap();
        let Err(err) = added else {
            panic!("the exclusive clash was skipped");
        };
        assert!(
            err.message()
                .contains("`codec` is exclusive, and `free` already provides it"),
            "{}",
            err.message()
        );
    }

    #[test]
    fn a_replaced_component_leaves_the_parent_that_its_dotted_name_lists() {
        let root = shelved(
            "replace-dotted",
            &[
                (
                    "components/ws.kdl",
                    "base \"quay.io/fedora/fedora-bootc:44\"\n\nmedia.fast",
                ),
                ("components/media/component.kdl", ""),
                (
                    "components/media/fast/component.kdl",
                    "provides \"codec\" role=\"exclusive\"",
                ),
                ("shelf/other/component.kdl", "provides \"codec\""),
            ],
        );
        let prompt = Prompt::scripted(vec!["1".to_string()]);
        let added = Add::collect(silent("other", false), &root, &prompt, &mut |_| {})
            .map(|add| add.apply(&root).unwrap());
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            added.is_ok(),
            "{:?}",
            added.err().map(|err| err.message().to_string())
        );
        assert!(
            text.ends_with("\nmedia\nother library=\"shelf\"\n"),
            "{text}"
        );
    }

    #[test]
    fn one_answer_replaces_every_provider_of_an_exclusive_capability() {
        let root = shelved(
            "replace-two",
            &[
                (
                    "components/ws.kdl",
                    "base \"quay.io/fedora/fedora-bootc:44\"\n\nmedia.fast\nslow",
                ),
                ("components/media/component.kdl", ""),
                ("components/media/fast/component.kdl", "provides \"codec\""),
                ("components/slow/component.kdl", "provides \"codec\""),
                (
                    "shelf/other/component.kdl",
                    "provides \"codec\" role=\"exclusive\"",
                ),
            ],
        );
        let prompt = Prompt::scripted(vec!["1".to_string()]);
        let wrote = Add::collect(silent("other", false), &root, &prompt, &mut |_| {})
            .map(|add| add.apply(&root).unwrap());
        std::fs::remove_dir_all(&root).unwrap();
        let wrote = wrote.map_err(|err| err.message().to_string()).unwrap();
        let [(_, Change::Listed(items))] = &wrote[..] else {
            panic!("one file lists every change");
        };
        let shown: Vec<(String, bool)> = items
            .iter()
            .map(|item| (item.path.join("/"), item.removed))
            .collect();
        assert_eq!(
            shown,
            [
                ("media/fast".to_string(), true),
                ("slow".to_string(), true),
                ("other".to_string(), false)
            ]
        );
    }

    #[test]
    fn a_provider_whose_parent_the_build_cannot_use_is_not_offered() {
        let root = shelved(
            "provider-parent-unfit",
            &[
                ("shelf/apt/component.kdl", "targets \"distro/debian\""),
                ("shelf/apt/extra/component.kdl", "provides \"extra\""),
                ("shelf/tool/component.kdl", "requires \"extra\""),
            ],
        );
        let listed = listed_by(&root, silent("tool", true));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            listed.map_err(|err| err.message().to_string()).unwrap(),
            [("tool".to_string(), String::new())]
        );
    }

    #[test]
    fn a_parent_that_only_a_gate_lists_is_added_with_its_child() {
        let root = shelved(
            "gated-parent",
            &[
                (
                    "components/ws.kdl",
                    "base \"quay.io/fedora/fedora-bootc:44\" {\n    provides \"distro/fedora\"\n}\n\non \"distro/fedora\" {\n    media library=\"shelf\"\n}",
                ),
                ("shelf/media/component.kdl", "description \"Codecs\""),
                ("shelf/media/fast/component.kdl", "description \"Fast codecs\""),
            ],
        );
        let listed = listed_by(&root, silent("media/fast", false));
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let item = |path: &str, about: &str| (path.to_string(), about.to_string());
        assert_eq!(
            listed.map_err(|err| err.message().to_string()).unwrap(),
            [item("media", "Codecs"), item("media/fast", "Fast codecs")]
        );
        assert!(
            text.ends_with("media library=\"shelf\" {\n    fast\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn a_listed_fallback_steps_aside_for_an_added_component_without_a_question() {
        let root = repo("fallback-aside");
        for (path, text) in [
            (
                "components/ws.kdl",
                "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\nfree\n",
            ),
            (
                "components/free/component.kdl",
                "schema-version 1\nprovides \"source\" role=\"fallback\"\n",
            ),
            (
                "shelf/fast/component.kdl",
                "schema-version 1\nprovides \"source\" role=\"exclusive\"\n",
            ),
        ] {
            crate::init::put(&root.join(path), text).unwrap();
        }
        let added = add(&root, "fast", &[], None);
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            added.is_ok(),
            "{:?}",
            added.err().map(|err| err.message().to_string())
        );
        assert!(text.ends_with("\nfree\nfast library=\"shelf\"\n"), "{text}");
    }

    #[test]
    fn a_component_whose_targets_the_build_lacks_is_refused() {
        let root = repo("unsupported");
        crate::init::put(
            &root.join("shelf/apps/apt-only/component.kdl"),
            "schema-version 1\ntargets \"distro/debian\"\n",
        )
        .unwrap();
        let refused = add(&root, "apps/apt-only", &[], None);
        std::fs::remove_dir_all(&root).unwrap();
        let Err(err) = refused else {
            panic!("a component whose targets the build lacks was added");
        };
        assert!(
            err.message()
                .contains("targets distro/debian and this image provides none of them"),
            "{}",
            err.message()
        );
    }

    #[test]
    fn the_only_build_takes_a_nested_path_inside_its_rooted_block() {
        let root = repo("nested");
        add(&root, "hardware/nvidia/cuda", &[], None).unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\n\nhardware {\n    nvidia library=\"shelf\" {\n        cuda\n    }\n}\n"
        );
    }

    fn two_tools(case: &str, ws: &str) -> PathBuf {
        let root = repo(case);
        let files = [
            (
                "buildc.kdl",
                "schema-version 1\n\nlibraries default=\"me\" {\n    local {\n        me { source \".\" }\n        shelf { source \"shelf\" }\n        up { source \"up\" }\n    }\n}\n\nbuilds default=\"ws\" {\n    ws\n}\n",
            ),
            ("components/ws.kdl", ws),
            ("shelf/tools/component.kdl", "schema-version 1\n"),
            ("shelf/tools/podman/component.kdl", "schema-version 1\n"),
            ("up/tools/component.kdl", "schema-version 1\n"),
            ("up/tools/podman/component.kdl", "schema-version 1\n"),
        ];
        for (path, text) in files {
            crate::init::put(&root.join(path), text).unwrap();
        }
        root
    }

    fn add_from(root: &Path, path: &str, library: &str) -> Result<(), Error> {
        let request = Request {
            paths: vec![path.to_string()],
            inside: Vec::new(),
            library: Some(library.to_string()),
            pin: None,
            dependencies: false,
            providers: Vec::new(),
        };
        Add::collect(request, root, &Prompt::silent(), &mut |_| {})?.apply(root)?;
        Ok(())
    }

    #[test]
    fn a_library_with_its_own_buildc_kdl_names_another_library_by_its_source() {
        let root = two_tools("by-source", "schema-version 1\nflat.a library=\"shelf\"\n");
        for (path, text) in [
            (
                "buildc.kdl",
                "schema-version 1\n\nlibraries default=\"shelf\" {\n    local {\n        me { source \".\" }\n        shelf { source \"shelf\" }\n        up { source \"up\" }\n    }\n}\n\nbuilds default=\"ws\" {\n    ws\n}\n",
            ),
            (
                "shelf/buildc.kdl",
                "schema-version 1\nlibrary { components \".\" }\n",
            ),
            (
                "up/buildc.kdl",
                "schema-version 1\nbase-url \"https://example.invalid/up\"\nlibrary { components \".\" }\n",
            ),
        ] {
            crate::init::put(&root.join(path), text).unwrap();
        }
        let request = Request {
            paths: vec!["tools/podman".to_string()],
            inside: vec!["flat/a".to_string()],
            library: Some("up".to_string()),
            pin: None,
            dependencies: false,
            providers: Vec::new(),
        };
        Add::collect(request, &root, &Prompt::silent(), &mut |_| {})
            .unwrap()
            .apply(&root)
            .unwrap();
        let text = std::fs::read_to_string(root.join("shelf/flat/a/component.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            text.contains("library=\"https://example.invalid/up\""),
            "{text}"
        );
    }

    #[test]
    fn a_new_parent_segment_takes_the_library_of_the_chosen_component() {
        let root = two_tools(
            "parent-new",
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\n",
        );
        add_from(&root, "tools/podman", "up").unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\ntools library=\"up\" {\n    podman\n}\n"
        );
    }

    #[test]
    fn a_listed_parent_segment_keeps_its_library_and_takes_the_child() {
        let root = two_tools(
            "parent-listed",
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\ntools library=\"shelf\"\n",
        );
        add_from(&root, "tools/podman", "up").unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\ntools library=\"shelf\" {\n    podman library=\"up\"\n}\n"
        );
    }

    #[test]
    fn a_child_below_a_listed_parent_names_the_library_the_parent_does_not() {
        let root = two_tools(
            "parent-inherited",
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\ntools library=\"up\"\n",
        );
        // Only `shelf` now holds `tools/podman` and the parent segment still names `up`.
        std::fs::remove_dir_all(root.join("up/tools/podman")).unwrap();
        add(&root, "tools/podman", &[], None).unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\ntools library=\"up\" {\n    podman library=\"shelf\"\n}\n"
        );
    }

    #[test]
    fn a_library_directory_that_is_no_component_path_is_not_offered() {
        let root = repo("unpathed");
        // The folder name holds KDL property syntax.
        // A path made from it would write `library="y"` into the target file.
        crate::init::put(
            &root.join("shelf/x library=\"y\"/component.kdl"),
            "schema-version 1\n",
        )
        .unwrap();
        let loaded = loaded(&root).unwrap();
        let local = crate::parse::local::all(&root, &loaded.list);
        let offered: Vec<String> = offers(&root, &loaded.list, &local)
            .unwrap()
            .into_iter()
            .map(|offer| offer.path)
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            offered.contains(&"hardware/nvidia".to_string()),
            "{offered:?}"
        );
        assert!(
            !offered.iter().any(|path| path.contains("library")),
            "{offered:?}"
        );
    }

    #[test]
    fn a_listed_dotted_name_takes_the_child_in_its_block() {
        let root = repo("dotted-listed");
        crate::init::put(
            &root.join("components/ws.kdl"),
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\nhardware.nvidia library=\"shelf\"\n",
        )
        .unwrap();
        add(&root, "hardware/nvidia/cuda", &[], None).unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        let loaded = loaded(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            text.ends_with("\nhardware.nvidia library=\"shelf\" {\n    cuda\n}\n"),
            "{text}"
        );
        assert!(loaded.is_ok(), "{:?}", loaded.err());
    }

    fn listed_by(root: &Path, request: Request) -> Result<Vec<(String, String)>, Error> {
        let wrote = Add::collect(request, root, &Prompt::silent(), &mut |_| {})?.apply(root)?;
        Ok(wrote
            .into_iter()
            .filter_map(|(_, change)| match change {
                Change::Listed(items) => Some(items),
                Change::Created | Change::Updated(_) => None,
            })
            .flatten()
            .map(|item| (item.path.join("/"), item.description))
            .collect())
    }

    fn silent(path: &str, dependencies: bool) -> Request {
        Request {
            paths: vec![path.to_string()],
            inside: Vec::new(),
            library: None,
            pin: None,
            dependencies,
            providers: Vec::new(),
        }
    }

    #[test]
    fn a_child_brings_its_parent_and_the_providers_that_the_parent_requires() {
        let root = repo("brings-parent");
        for (path, text) in [
            (
                "shelf/media/component.kdl",
                "schema-version 1\ndescription \"Codecs\"\nprovides \"media\"\nrequires \"repos\"\n",
            ),
            (
                "shelf/media/fast/component.kdl",
                "schema-version 1\ndescription \"Fast codecs\"\nrequires \"media\"\n",
            ),
            (
                "shelf/repos/component.kdl",
                "schema-version 1\ndescription \"Repositories\"\n",
            ),
        ] {
            crate::init::put(&root.join(path), text).unwrap();
        }
        let refused = listed_by(&root, silent("media/fast", false));
        let listed = listed_by(&root, silent("media/fast", true));
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let Err(refused) = refused else {
            panic!("the parent's requirement is owed");
        };
        assert!(
            refused.message().contains("`shelf/media` requires `repos`")
                && !refused.message().contains("requires `media`"),
            "{}",
            refused.message()
        );
        let item = |path: &str, about: &str| (path.to_string(), about.to_string());
        assert_eq!(
            listed.map_err(|err| err.message().to_string()).unwrap(),
            [
                item("repos", "Repositories"),
                item("media", "Codecs"),
                item("media/fast", "Fast codecs"),
            ]
        );
        assert!(
            text.ends_with("repos library=\"shelf\"\nmedia library=\"shelf\" {\n    fast\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn a_listed_parent_is_not_added_again() {
        let root = two_tools(
            "parent-item",
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ntools library=\"up\"\n",
        );
        let request = Request {
            library: Some("up".to_string()),
            ..silent("tools/podman", false)
        };
        let listed = listed_by(&root, request);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            listed.map_err(|err| err.message().to_string()).unwrap(),
            [("tools/podman".to_string(), String::new())]
        );
    }

    #[test]
    fn a_child_added_to_an_inline_component_goes_in_the_block_of_its_parent() {
        let head = "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\napps {\n    description \"Apps\"\n";
        for (case, listed, added) in [
            (
                "inline-parent-listed",
                "    \"/hardware\" {\n        nvidia library=\"shelf\"\n    }\n",
                &["apps/hardware/nvidia/cuda"][..],
            ),
            (
                "inline-parent-new",
                "",
                &["apps/hardware/nvidia", "apps/hardware/nvidia/cuda"],
            ),
        ] {
            let root = repo(case);
            crate::init::put(
                &root.join("components/ws.kdl"),
                &format!("{head}{listed}}}\n"),
            )
            .unwrap();
            let request = Request {
                inside: vec!["apps".to_string()],
                ..silent("hardware/nvidia/cuda", false)
            };
            let items = listed_by(&root, request).map_err(|err| err.message().to_string());
            let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
            std::fs::remove_dir_all(&root).unwrap();
            let shown: Vec<String> = items.unwrap().into_iter().map(|(path, _)| path).collect();
            assert_eq!(shown, added, "{case}");
            assert_eq!(
                text,
                format!("{head}    \"/hardware\" {{\n        nvidia library=\"shelf\" {{\n            cuda\n        }}\n    }}\n}}\n"),
                "{case}"
            );
        }
    }

    #[test]
    fn a_child_of_a_quoted_path_goes_in_its_block_without_the_parent_above_it() {
        let root = two_tools(
            "quoted-parent",
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\n\"/tools/podman\" library=\"up\"\n",
        );
        crate::init::put(
            &root.join("up/tools/podman/compose/component.kdl"),
            "schema-version 1\n",
        )
        .unwrap();
        let request = Request {
            library: Some("up".to_string()),
            ..silent("tools/podman/compose", false)
        };
        let listed = listed_by(&root, request);
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            listed.map_err(|err| err.message().to_string()).unwrap(),
            [("tools/podman/compose".to_string(), String::new())]
        );
        assert!(
            text.ends_with("\n\"/tools/podman\" library=\"up\" {\n    compose\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn a_child_whose_parent_the_build_cannot_use_is_refused() {
        let root = repo("parent-unfit");
        crate::init::put(
            &root.join("shelf/apt/component.kdl"),
            "schema-version 1\ntargets \"distro/debian\"\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("shelf/apt/extra/component.kdl"),
            "schema-version 1\n",
        )
        .unwrap();
        let refused = listed_by(&root, silent("apt/extra", false));
        std::fs::remove_dir_all(&root).unwrap();
        let Err(refused) = refused else {
            panic!("the parent does not fit the build");
        };
        assert!(
            refused
                .message()
                .contains("it needs its parent `apt` and that parent targets distro/debian"),
            "{}",
            refused.message()
        );
    }

    #[test]
    fn a_reference_in_a_component_reads_from_the_root_of_the_library_it_names() {
        let root = repo("below");
        add(&root, "desktop/extras", &["desktop"], None).unwrap();
        add(&root, "flat/a", &["desktop"], None).unwrap();
        let text = std::fs::read_to_string(root.join("components/desktop/component.kdl")).unwrap();
        let loaded = loaded(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\n\n\"/desktop\" library=\"shelf\" {\n    extras\n}\n\n\"/flat\" {\n    a library=\"shelf\"\n}\n"
        );
        assert!(loaded.is_ok(), "{:?}", loaded.err());
    }

    #[test]
    fn a_root_image_file_lists_a_component_of_the_default_library_by_its_bare_name() {
        let root = repo("root-image-default");
        let repo = std::fs::read_to_string(root.join("buildc.kdl")).unwrap();
        crate::init::put(
            &root.join("buildc.kdl"),
            &repo
                .replace("default=\"me\"", "default=\"shelf\"")
                .replace("    ws\n", "    ws \"./ws\"\n"),
        )
        .unwrap();
        std::fs::rename(root.join("components/ws.kdl"), root.join("ws.kdl")).unwrap();
        crate::init::put(
            &root.join("ws.kdl"),
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n",
        )
        .unwrap();
        add(&root, "hardware/nvidia", &[], None).unwrap();
        add(&root, "desktop", &[], None).unwrap();
        let text = std::fs::read_to_string(root.join("ws.kdl")).unwrap();
        let loaded = loaded(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            text,
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\nhardware {\n    nvidia\n}\ndesktop library=\"me\"\n"
        );
        assert!(loaded.is_ok(), "{:?}", loaded.err());
    }

    #[test]
    fn a_reference_below_a_component_of_its_own_library_is_a_bare_child() {
        let root = repo("below-own");
        crate::init::put(
            &root.join("components/desktop/panel/component.kdl"),
            "schema-version 1\n",
        )
        .unwrap();
        add(&root, "desktop/panel", &["desktop"], None).unwrap();
        let text = std::fs::read_to_string(root.join("components/desktop/component.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(text, "schema-version 1\npanel\n");
    }

    #[test]
    fn a_library_file_refuses_a_reference_to_a_library_without_an_address() {
        let ws = "schema-version 1\nflat.a library=\"shelf\"\n";
        let root = two_tools("no-address", ws);
        let repo = std::fs::read_to_string(root.join("buildc.kdl")).unwrap();
        for (path, text) in [
            (
                "buildc.kdl",
                repo.replace("default=\"me\"", "default=\"shelf\""),
            ),
            (
                "shelf/buildc.kdl",
                "schema-version 1\nlibrary { components \".\" }\n".to_string(),
            ),
        ] {
            crate::init::put(&root.join(path), &text).unwrap();
        }
        let request = Request {
            paths: vec!["tools/podman".to_string()],
            inside: vec!["flat/a".to_string()],
            library: Some("up".to_string()),
            pin: None,
            dependencies: false,
            providers: Vec::new(),
        };
        let refused = Add::collect(request, &root, &Prompt::silent(), &mut |_| {})
            .and_then(|add| Ok(add.apply(&root).map(|_| ())?));
        let text = std::fs::read_to_string(root.join("shelf/flat/a/component.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let Err(Error::Operation(said)) = refused else {
            panic!("the reference is refused");
        };
        assert!(
            said.contains("add a `buildc.kdl` to `up` that sets `base-url`"),
            "{said}"
        );
        assert_eq!(text, "schema-version 1\nprovides \"flatpak\"\n");
    }

    #[test]
    fn a_group_that_is_a_component_of_a_third_library_takes_the_library_of_the_added_one() {
        let root = two_tools(
            "parent-third",
            "schema-version 1\nbase \"quay.io/fedora/fedora-bootc:44\"\n\ndesktop\n",
        );
        std::fs::remove_file(root.join("up/tools/component.kdl")).unwrap();
        add_from(&root, "tools/podman", "up").unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            text.ends_with("\ntools library=\"up\" {\n    podman\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn a_pin_on_a_local_library_is_refused_and_nothing_is_written() {
        let root = repo("pin");
        let refused = add(&root, "hardware/nvidia", &[], Some("v1"));
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(refused.is_err());
        assert!(!text.contains("nvidia"));
    }

    #[test]
    fn a_preferred_provider_settles_two_candidates_without_a_terminal() {
        let root = repo("prefer");
        let request = |providers: &[&str]| Request {
            paths: vec!["apps/store".to_string()],
            inside: Vec::new(),
            library: None,
            pin: None,
            dependencies: true,
            providers: providers.iter().map(ToString::to_string).collect(),
        };
        let silent = Prompt::silent();
        let refused = Add::collect(request(&[]), &root, &silent, &mut |_| {}).is_err();
        Add::collect(request(&["flat/b"]), &root, &silent, &mut |_| {})
            .unwrap()
            .apply(&root)
            .unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(refused);
        assert!(
            text.contains("flat {\n    b library=\"shelf\"\n}\n"),
            "{text}"
        );
        assert!(!text.contains("        a\n"), "{text}");
    }

    #[test]
    fn a_manifest_preference_settles_two_candidates_without_a_terminal() {
        let root = repo("prefer-manifest");
        crate::init::put(
            &root.join("shelf/apps/store/component.kdl"),
            "schema-version 1\nrequires \"flatpak\" prefer=\"flat/b\"\n",
        )
        .unwrap();
        let request = Request {
            paths: vec!["apps/store".to_string()],
            inside: Vec::new(),
            library: None,
            pin: None,
            dependencies: true,
            providers: Vec::new(),
        };
        Add::collect(request, &root, &Prompt::silent(), &mut |_| {})
            .unwrap()
            .apply(&root)
            .unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            text.contains("flat {\n    b library=\"shelf\"\n}\n"),
            "{text}"
        );
        assert!(!text.contains("        a\n"), "{text}");
    }

    #[test]
    fn a_provider_that_meets_two_requirements_is_added_once() {
        let root = repo("provider-once");
        crate::init::put(
            &root.join("shelf/apps/store/component.kdl"),
            "schema-version 1\nrequires \"flatpak\" \"flat/b\"\n",
        )
        .unwrap();
        let request = Request {
            paths: vec!["apps/store".to_string()],
            inside: Vec::new(),
            library: None,
            pin: None,
            dependencies: true,
            providers: vec!["flat/b".to_string()],
        };
        Add::collect(request, &root, &Prompt::silent(), &mut |_| {})
            .unwrap()
            .apply(&root)
            .unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            text.contains("flat {\n    b library=\"shelf\"\n}\n"),
            "{text}"
        );
    }

    fn add_codecs(name: &str, codecs: &str, free: &str) -> (Result<(), Error>, String) {
        let root = shelved(
            name,
            &[
                ("shelf/codecs/component.kdl", codecs),
                (
                    "shelf/codecs/free/component.kdl",
                    &format!("{free}\nprovides \"codec-source\" role=\"fallback\""),
                ),
                (
                    "shelf/codecs/other/component.kdl",
                    "provides \"codec-source\" role=\"exclusive\"",
                ),
            ],
        );
        let request = Request {
            paths: vec!["codecs".to_string()],
            inside: Vec::new(),
            library: None,
            pin: None,
            dependencies: true,
            providers: Vec::new(),
        };
        let added = Add::collect(request, &root, &Prompt::silent(), &mut |_| {})
            .and_then(|add| Ok(add.apply(&root).map(|_| ())?));
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        (added, text)
    }

    #[test]
    fn a_component_that_lists_its_own_provider_asks_for_no_other() {
        let (added, text) = add_codecs("own-provider", "free\nrequires \"codec-source\"", "");
        added.unwrap();
        assert!(text.ends_with("codecs library=\"shelf\"\n"), "{text}");
    }

    #[test]
    fn a_listed_provider_that_the_build_cannot_use_does_not_meet_a_requirement() {
        let (added, text) = add_codecs(
            "unfit-provider",
            "free\nrequires \"codec-source\"",
            "targets \"distro/debian\"",
        );
        added.unwrap();
        assert!(
            text.contains("codecs library=\"shelf\" {\n    other\n}\n"),
            "{text}"
        );
    }

    #[test]
    fn a_listed_component_of_another_library_does_not_meet_a_requirement() {
        for codecs in ["free library=\"me\"", "codecs { free library=\"me\" }"] {
            let (added, _) = add_codecs(
                "other-library",
                &format!("{codecs}\nrequires \"codec-source\""),
                "",
            );
            let Err(err) = added else {
                panic!("the other library's component met the requirement");
            };
            assert!(
                err.message().contains("each provide it"),
                "{}",
                err.message()
            );
        }
    }

    #[test]
    fn a_provider_that_a_gate_lists_does_not_meet_a_requirement() {
        let (added, _) = add_codecs(
            "gated-provider",
            "on \"distro/debian\" { free }\nrequires \"codec-source\"",
            "",
        );
        let Err(err) = added else {
            panic!("the gated provider met the requirement");
        };
        assert!(
            err.message().contains("each provide it"),
            "{}",
            err.message()
        );
    }

    #[test]
    fn the_picker_starts_on_the_manifest_preference() {
        let root = repo("prefer-start");
        crate::init::put(
            &root.join("shelf/apps/store/component.kdl"),
            "schema-version 1\nrequires \"flatpak\" prefer=\"flat/b\"\n",
        )
        .unwrap();
        let request = Request {
            paths: vec!["apps/store".to_string()],
            inside: Vec::new(),
            library: None,
            pin: None,
            dependencies: true,
            providers: Vec::new(),
        };
        // An empty answer accepts the row the picker starts on. That row is the preference.
        let prompt = Prompt::scripted(vec![String::new()]);
        Add::collect(request, &root, &prompt, &mut |_| {})
            .unwrap()
            .apply(&root)
            .unwrap();
        let text = std::fs::read_to_string(root.join("components/ws.kdl")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            text.contains("flat {\n    b library=\"shelf\"\n}\n"),
            "{text}"
        );
        assert!(!text.contains("        a\n"), "{text}");
    }
}
