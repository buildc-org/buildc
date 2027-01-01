use crate::diag::{Issue, Issues};
use crate::model::component::Component;
use crate::model::image::{Entry, Image, Provided, Skipped};
use crate::model::version::Version;
use crate::provider::Index;
use std::collections::BTreeMap;
use std::path::Path;

pub fn skip(image: &mut Image) {
    let (_, yielded) = walk(image, &in_order(image), &[]);
    let mut kept: Vec<Entry> = Vec::new();
    for (at, entry) in std::mem::take(&mut image.entries).into_iter().enumerate() {
        match yielded.iter().find(|(skipped, _)| *skipped == at) {
            Some((_, by)) => image.skipped.push(Skipped {
                entry,
                by: by.clone(),
            }),
            None => kept.push(entry),
        }
    }
    image.entries = kept;
}

pub fn replaced(image: &Image) -> Vec<String> {
    let mut lines = Vec::new();
    for skipped in &image.skipped {
        let fallback = &skipped.entry;
        for held in &skipped.by {
            let Some(other) = image
                .entries
                .iter()
                .find(|entry| entry.path == held.provider && !image.is_base(&entry.path))
            else {
                continue;
            };
            for setter in &fallback.setters {
                let file = setter.src.name();
                let lists =
                    |entry: &Entry| entry.setters.iter().any(|setter| setter.src.name() == file);
                let nests = image.entries.iter().any(|entry| {
                    crate::parse::tree::below(&fallback.path, &entry.path).is_some() && lists(entry)
                });
                if lists(other) && !nests {
                    lines.push(format!(
                        "`{file}` lists `{}` and `{}`. `{}` is a fallback for `{}` and does not build",
                        fallback.path, other.path, fallback.path, held.capability
                    ));
                }
            }
        }
    }
    lines.dedup();
    lines
}

pub type Yielded = Vec<(usize, Vec<Provided>)>;

fn in_order(image: &Image) -> Vec<usize> {
    (0..image.entries.len()).collect()
}

pub fn aside(image: &Image, joining: &[Provided]) -> Vec<String> {
    let (_, yielded) = walk(image, &in_order(image), joining);
    yielded
        .into_iter()
        .map(|(at, _)| image.entries[at].path.clone())
        .collect()
}

pub fn walk(
    image: &Image,
    order: &[usize],
    joining: &[Provided],
) -> (BTreeMap<String, Vec<Provided>>, Yielded) {
    let mut held = image.base_held();
    let mut presence = BTreeMap::new();
    let mut yielded = Vec::new();
    for (place, &at) in order.iter().enumerate() {
        let entry = &image.entries[at];
        // The base and the components it imports are present for every component, including the component that lists the base.
        let in_base = |provider: &str| {
            image.base.as_ref().is_some_and(|base| {
                base.path == provider
                    || crate::resolve::imports::adds(&image.entries, &base.path, provider)
            })
        };
        let added = |provider: &str| {
            !in_base(provider)
                && crate::resolve::imports::adds(&image.entries, &entry.path, provider)
        };
        // A gate never reads a provider that the gated component brings in through its own imports.
        presence.insert(
            entry.path.clone(),
            held.iter()
                .filter(|held| !added(&held.provider))
                .cloned()
                .collect(),
        );
        let Some(component) = &entry.component else {
            continue;
        };
        // If the build file writes its own base, then the file lists every component of the image.
        // Those components are not part of the base.
        let own = |provider: &str| {
            (image.is_base(&image.component) || !in_base(provider))
                && crate::resolve::imports::adds(&image.entries, &entry.path, provider)
        };
        // Only a later component that is no fallback takes this fallback's place because a later fallback can itself step aside.
        let later = |name: &str| {
            order[place + 1..]
                .iter()
                .filter_map(|&at| image.entries[at].component.as_ref())
                .filter(|other| other.fallback.is_empty() && !own(&other.path))
                .find(|other| {
                    other
                        .provides
                        .iter()
                        .any(|decl| crate::resolve::meets(&decl.name, name))
                })
                .map(|other| other.path.clone())
                .or_else(|| {
                    joining
                        .iter()
                        .find(|held| crate::resolve::meets(&held.capability, name))
                        .map(|held| held.provider.clone())
                })
        };
        let providers: Option<Vec<Provided>> = match component.fallback.is_empty() {
            true => None,
            false => component
                .fallback
                .iter()
                .map(|name| {
                    let provider = held
                        .iter()
                        .filter(|held| !own(&held.provider))
                        .find(|held| crate::resolve::meets(&held.capability, name))
                        .map(|held| held.provider.clone())
                        .or_else(|| later(name))?;
                    Some(Provided {
                        capability: name.clone(),
                        provider,
                    })
                })
                .collect(),
        };
        match providers {
            Some(by) => yielded.push((at, by)),
            None => {
                held.retain(|held| !component.withdraws(&held.capability));
                held.extend(component.provides.iter().map(|decl| Provided {
                    capability: decl.name.clone(),
                    provider: component.path.clone(),
                }));
            }
        }
    }
    (presence, yielded)
}

fn same_key(capability: &str, providers: &[&Component]) -> bool {
    let Some(kind) = capability.strip_suffix("-key") else {
        return false;
    };
    let [provider, ..] = providers else {
        return false;
    };
    let Some(first) = provider.keys.iter().find(|key| key.kind == kind) else {
        return false;
    };
    providers.iter().all(|component| {
        component.keys.iter().any(|key| {
            key.kind == first.kind
                && key.generator == first.generator
                && key.profile == first.profile
                && key.bits == first.bits
                && key.public == first.public
                && key.format == first.format
                && key.private == first.private
        })
    })
}

fn nowhere(index: &Index, capability: &str, image: &Image) -> String {
    let next = match index.sourced() {
        true => "`buildc add component` lists what the declared libraries provide",
        false => "buildc.kdl declares no `libraries`, so there is no library to add one from",
    };
    let base = match &image.base {
        Some(base) => format!("the base `{}`", base.path),
        None => "a base".to_string(),
    };
    format!(
        "no component in the repository declares `provides {capability:?}`, and neither does {base}. {next}"
    )
}

fn satisfied_by(index: &Index, image: &Image, name: &str) -> String {
    let aside = image.skipped.iter().find(|skipped| {
        let component = skipped.entry.component.as_ref();
        component.is_some_and(|component| component.answers(name))
    });
    if let Some(skipped) = aside {
        let by: Vec<String> = skipped
            .by
            .iter()
            .map(|held| format!("`{}` provides `{}`", held.provider, held.capability))
            .collect();
        return format!(
            "`{}` would satisfy it. That component is a fallback and does not build because {}",
            skipped.entry.path,
            crate::said(&by)
        );
    }
    let present: Vec<&str> = image.capabilities().collect();
    let fits = index.fitting(name, &present);
    let named = |candidates: &[&crate::provider::Provider]| -> Vec<String> {
        candidates
            .iter()
            .map(|p| format!("`{}`", p.qualified()))
            .collect()
    };
    if fits.len() > 1 {
        return format!(
            "{} each provide it; list one of them in this image",
            crate::said(&named(&fits))
        );
    }
    if let Some(first) = fits.first() {
        return format!(
            "{} would satisfy it; add it to this image",
            named(&[first])[0]
        );
    }
    let unfit = index.of(name);
    match unfit.is_empty() {
        true => nowhere(index, name, image),
        false => format!(
            "{} would satisfy it but this image provides none of their targets",
            crate::said(&named(&unfit))
        ),
    }
}

fn check_removes(image: &Image, issues: &mut Issues) {
    for component in image.components() {
        for decl in &component.removes {
            let supplied = image.base_answers(&decl.name)
                || image
                    .components()
                    .any(|other| !std::ptr::eq(other, component) && other.answers(&decl.name));
            if supplied {
                continue;
            }
            issues.push(
                Issue::new(
                    format!(
                        "`{}` removes `{}`, which nothing in the image provides",
                        component.path, decl.name
                    ),
                    &component.src,
                )
                .at(decl.span, "nothing to remove")
                .help("a `removes` withdraws what the base or another component provides; drop it, so it cannot outlive its reason"),
            );
        }
    }
}

fn importer<'a>(image: &'a Image, path: &str) -> Option<&'a str> {
    image
        .entries
        .iter()
        .find(|entry| entry.path == path)
        .and_then(|entry| entry.imported_by.as_deref())
}

fn answering<'m>(image: &'m Image, required: &str) -> Vec<&'m Component> {
    image
        .components()
        .filter(|component| component.answers(required))
        .collect()
}

fn clashing<'m>(
    providers: &[&'m Component],
    declares: &impl Fn(&&Component) -> bool,
) -> Vec<&'m Component> {
    match providers.len() > 1 && providers.iter().any(declares) {
        true => providers.to_vec(),
        false => Vec::new(),
    }
}

pub fn check_graph(image: &Image, index: &Index, issues: &mut Issues) {
    check_helpers(image, issues);
    check_installs(image, issues);
    check_exclusive(image, issues);
    check_removes(image, issues);
    check_requires(image, index, issues);
    check_versions(image, issues);
}

fn check_helpers(image: &Image, issues: &mut Issues) {
    let shipped = crate::emit::library_names();
    let mut helpers: BTreeMap<&str, &Component> = BTreeMap::new();
    for component in image.components() {
        for helper in &component.helpers {
            let name = Path::new(&helper.name)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if shipped.contains(&name) {
                issues.push(
                    Issue::new(
                        format!("helper `{name}` has the name of a file that buildc ships"),
                        &component.src,
                    )
                    .at(helper.span, "hides buildc's file in every layer")
                    .help(
                        "rename the helper; every component layer mounts it by basename over \
                         `/ctx/lib`, where buildc's file of that name sits",
                    ),
                );
                continue;
            }
            if let Some(first) = helpers.insert(name, component) {
                issues.push(
                    Issue::new(
                        format!("two enabled components declare helper `{name}`"),
                        &component.src,
                    )
                    .at(helper.span, "mounted to the same path")
                    .help(format!(
                        "also declared by `{}`; helper basenames must be unique across an image",
                        first.path
                    )),
                );
            }
        }
    }
}

fn check_installs(image: &Image, issues: &mut Issues) {
    let mut installs = false;
    for component in image.components() {
        let batches = || component.packages.iter().chain(&component.groups);
        if batches().next().is_none() {
            continue;
        }
        installs = true;
        let features = [
            (!component.groups.is_empty(), "package-groups"),
            (
                batches().any(|batch| batch.enablerepo.is_some()),
                "enablerepo",
            ),
        ];
        for (_, node) in features.iter().filter(|(declared, _)| *declared) {
            let capability = format!("build-environment/{node}");
            if answering(image, &capability).is_empty() {
                issues.push(
                    Issue::new(
                        format!(
                            "`{}` declares `{node}` and no enabled component provides `{capability}`",
                            component.path
                        ),
                        &component.src,
                    )
                    .help(format!(
                        "the build environment provides `{capability}` where it supports `{node}`"
                    )),
                );
            }
        }
    }
    if installs && answering(image, "build-environment").is_empty() {
        issues.push(
            Issue::new(
                format!(
                    "image `{}` installs packages, but no enabled component provides `build-environment`",
                    image.id
                ),
                &image.src,
            )
            .at(image.span, "no build environment"),
        );
    }
    for component in image.components() {
        let present = image.present_before(&component.path);
        if super::targets(&component.targets, &present) {
            continue;
        }
        let imported = importer(image, &component.path)
            .map(|by| format!("; `{by}` imports it"))
            .unwrap_or_default();
        let title = match component
            .targets
            .iter()
            .find(|target| image.provides(target))
        {
            Some(target) => format!(
                "`{}` builds before the component that provides `{target}`",
                component.path
            ),
            None => format!(
                "`{}` targets nothing that is present before it",
                component.path
            ),
        };
        issues.push(Issue::new(title, &component.src).help(format!(
            "it targets {}{imported}",
            component.targets.join(", ")
        )));
    }
}

fn check_exclusive(image: &Image, issues: &mut Issues) {
    let mut offered: BTreeMap<&str, Vec<&Component>> = BTreeMap::new();
    for component in image.components() {
        for decl in &component.provides {
            offered
                .entry(decl.name.as_str())
                .or_default()
                .push(component);
        }
    }
    for (capability, providers) in &offered {
        let keyed = capability.strip_suffix("-key").is_some_and(|kind| {
            providers
                .iter()
                .any(|component| component.keys.iter().any(|key| key.kind == kind))
        });
        let declares =
            |component: &&Component| component.exclusive.iter().any(|name| name == capability);
        let found = match keyed {
            true => (providers.len() > 1 && !same_key(capability, providers)).then(|| {
                (
                    "Enable one provider, so that the image holds one key of this kind".to_string(),
                    providers.clone(),
                )
            }),
            false => {
                let clashing = clashing(providers, &declares);
                (!clashing.is_empty()).then(|| {
                    let holder = clashing
                        .iter()
                        .find(|component| declares(component))
                        .map_or("", |m| m.path.as_str());
                    (
                        format!("`{holder}` declares it `exclusive`, so enable one provider"),
                        clashing,
                    )
                })
            }
        };
        if let Some((why, clashing)) = found {
            let names: Vec<&str> = clashing.iter().map(|m| m.path.as_str()).collect();
            let first = clashing[0];
            issues.push(
                Issue::new(
                    format!("`{capability}` is provided by more than one enabled component"),
                    &first.src,
                )
                .at(
                    first
                        .provides
                        .iter()
                        .find(|d| d.name == **capability)
                        .map(|d| d.span)
                        .unwrap_or_default(),
                    "also provided elsewhere",
                )
                .help(format!("provided by: {}. {why}", names.join(", "))),
            );
        }
    }
}

fn check_requires(image: &Image, index: &Index, issues: &mut Issues) {
    for component in image.components() {
        for decl in &component.requires {
            if let Some(prefer) = &decl.prefer {
                let held = index.matching(prefer);
                match held.as_slice() {
                    [] => issues.push(
                        Issue::new(
                            format!(
                                "`{}` prefers `{prefer}` for `{}`, which no declared library that buildc read holds",
                                component.path, decl.name
                            ),
                            &component.src,
                        )
                        .at(decl.span, "not held")
                        .help(match index.unsearched() {
                            why if why.is_empty() => "a preference names a component path with an optional library prefix; `buildc add component` lists what the libraries hold".to_string(),
                            why => format!("{why}; a preference names a component path with an optional library prefix"),
                        }),
                    ),
                    [preferred] => {
                        if !preferred
                            .declares
                            .provides
                            .iter()
                            .any(|offered| crate::resolve::meets(offered, &decl.name))
                        {
                            let providers: Vec<String> = index
                                .of(&decl.name)
                                .iter()
                                .map(|provider| format!("`{}`", provider.qualified()))
                                .collect();
                            issues.push(
                                Issue::new(
                                    format!(
                                        "`{}` prefers `{prefer}` for `{}`, and `{prefer}` does not provide it",
                                        component.path, decl.name
                                    ),
                                    &component.src,
                                )
                                .at(decl.span, "does not provide it")
                                .help(match providers.is_empty() {
                                    true => format!(
                                        "nothing in the declared libraries provides `{}`",
                                        decl.name
                                    ),
                                    false => format!("providers: {}", crate::said(&providers)),
                                }),
                            );
                        }
                    }
                    many => {
                        let names: Vec<String> = many
                            .iter()
                            .map(|provider| format!("`{}`", provider.qualified()))
                            .collect();
                        issues.push(
                            Issue::new(
                                format!(
                                    "`{}` prefers `{prefer}` for `{}`, and more than one library holds that path",
                                    component.path, decl.name
                                ),
                                &component.src,
                            )
                            .at(decl.span, "ambiguous")
                            .help(format!("write the library prefix: {}", crate::said(&names))),
                        );
                    }
                }
            }
            if let Some(remover) = image.remover(&decl.name) {
                issues.push(
                    Issue::new(
                        format!(
                            "`{}` requires `{}`, which `{}` removes",
                            component.path, decl.name, remover.path
                        ),
                        &component.src,
                    )
                    .at(decl.span, "removed from this image")
                    .help(format!(
                        "an image that lists `{}` no longer has `{}`; drop one of the two components from this image",
                        remover.path, decl.name
                    )),
                );
                continue;
            }
            if image.base_meets(&decl.name) {
                continue;
            }
            let providers: Vec<&Component> = answering(image, &decl.name)
                .into_iter()
                .filter(|provider| image.component_meets(provider, &decl.name))
                .collect();
            if providers.is_empty()
                && image
                    .components()
                    .any(|declaring| declaring.refused_keys.contains(&decl.name))
            {
                continue;
            }

            if providers.is_empty() {
                issues.push(unsatisfied(
                    &component.path,
                    &decl.name,
                    &component.src,
                    decl.span,
                    match crate::plugin::is_capability(&decl.name) {
                        true => plugin_satisfied_by(index, &decl.name),
                        false => satisfied_by(index, image, &decl.name),
                    },
                ));
                continue;
            }
        }
    }
}

pub(crate) fn unsatisfied(
    owner: &str,
    required: &str,
    src: &crate::diag::Source,
    span: crate::diag::Span,
    help: String,
) -> Issue {
    Issue::new(
        format!("`{owner}` requires `{required}` and nothing enabled provides it"),
        src,
    )
    .at(span, "unsatisfied")
    .help(help)
}

pub(crate) fn plugin_satisfied_by(index: &Index, required: &str) -> String {
    let found = index.plugins_of(required);
    let named = |held: &crate::provider::Provider| {
        format!(
            "`{}` from {}",
            held.name,
            crate::resolve::library::shown(held.owner.as_deref())
        )
    };
    match found.as_slice() {
        [] => format!(
            "no declared library holds a plugin that provides `{required}`; enable one under `plugins` in buildc.kdl"
        ),
        [one] => format!(
            "plugin {} provides it; `buildc add plugin {}` enables it",
            named(one),
            one.name
        ),
        many => format!(
            "plugins {} each provide it; `buildc add plugin <name>` enables one",
            crate::said(&many.iter().map(|held| named(held)).collect::<Vec<_>>())
        ),
    }
}

fn check_versions(image: &Image, issues: &mut Issues) {
    let Some(base) = &image.base else {
        return;
    };
    let pinned = base.image.contains('@');
    let requirements = image.components().flat_map(|component| {
        component
            .requires
            .iter()
            .map(move |requirement| (component, requirement))
    });
    for (component, requirement) in requirements {
        let (owner, src) = (&component.path, &component.src);
        let Some(min) = &requirement.min else {
            continue;
        };
        let base_offers = base.answers(&requirement.name);
        let providers: Vec<&Component> = image
            .layered()
            .filter(|component| component.answers(&requirement.name))
            .collect();
        let mut known: Vec<(&str, &Version)> = Vec::new();
        let mut measurable = false;
        if base_offers {
            for decl in base
                .provides
                .iter()
                .filter(|decl| crate::resolve::meets(&decl.name, &requirement.name))
            {
                if pinned {
                    if let Some(version) = &decl.version {
                        known.push((&base.path, version));
                    }
                } else if decl.package.is_some() {
                    measurable = true;
                }
            }
        }
        for component in &providers {
            for decl in component
                .provides
                .iter()
                .filter(|decl| crate::resolve::meets(&decl.name, &requirement.name))
            {
                if !component.builds_only(&decl.name) && decl.package.is_some() {
                    measurable = true;
                }
            }
        }
        let all_build_only = !providers.is_empty()
            && providers.iter().all(|component| {
                component
                    .provides
                    .iter()
                    .filter(|decl| crate::resolve::meets(&decl.name, &requirement.name))
                    .all(|decl| component.builds_only(&decl.name))
            });
        if measurable || known.iter().any(|(_, version)| *version >= min) {
            continue;
        }
        if let Some((provider, version)) = known.iter().max_by(|one, other| one.1.cmp(other.1)) {
            issues.push(
                Issue::new(
                    format!(
                        "`{owner}` requires `{}` at or above `{min}`. `{provider}` carries `{version}`",
                        requirement.name
                    ),
                    src,
                )
                .at(requirement.span, "below the minimum")
                .help(
                    "pin a newer base that carries the minimum",
                ),
            );
        } else if pinned && base_offers {
            issues.push(
                Issue::new(
                    format!(
                        "`{owner}` requires `{}` at or above `{min}`. The pinned base records no version",
                        requirement.name
                    ),
                    src,
                )
                .at(requirement.span, "no measured version")
                .help(
                    "The base probe records the version of a capability beside its digest. A \
                     pinned base without one cannot be checked.",
                ),
            );
        } else if !base_offers && all_build_only {
            issues.push(
                Issue::new(
                    format!(
                        "`{owner}` requires `{}` at or above `{min}`. Every provider declares it `build-only`",
                        requirement.name
                    ),
                    src,
                )
                .at(requirement.span, "gone from the final image")
                .help(
                    "The capability exists only while the build runs. Its version is not in \
                     the finished image. Drop the floor. Otherwise, provide the capability \
                     from a package that the final image keeps.",
                ),
            );
        } else if base_offers || !providers.is_empty() {
            issues.push(
                Issue::new(
                    format!(
                        "`{owner}` requires `{}` at or above `{min}`. No provider that keeps it in the final image names a package to measure",
                        requirement.name
                    ),
                    src,
                )
                .at(requirement.span, "no package named")
                .help(
                    "A versioned requirement needs a provider that keeps the capability in the \
                     finished image and names the package whose version measures it. A \
                     build-only provider cannot be measured.",
                ),
            );
        }
    }
}
