use crate::diag::Span;
use crate::layout;
use crate::model::image::{Entry, Held, Revision};
use crate::model::remote::{At, Collection};
use crate::parse::disk::Disk;
use crate::provenance::repo_lock::Lock;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Libraries {
    root: PathBuf,
    local: Option<PathBuf>,
    root_library: Option<String>,
    lock: Lock,
    pub(crate) follow: Follow,
    declared: Vec<Shelf>,
    default: Option<Option<String>>,
    root_files: Vec<(String, PathBuf)>,
    pub collectors: BTreeMap<String, Collector>,
    pub unfetched: Vec<(Span, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Follow {
    Nothing,
    Everything { held_back: Vec<String> },
    Component(String),
    Plugin(String),
}

impl Follow {
    fn component(&self, path: &str) -> bool {
        match self {
            Self::Everything { .. } => true,
            Self::Component(followed) => followed == path,
            Self::Nothing | Self::Plugin(_) => false,
        }
    }

    pub(crate) fn plugin(&self, name: &str) -> bool {
        // The lock names a backend from another library by its path under the plugin.
        let under = |plugin: &str| {
            name.strip_prefix(plugin)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        match self {
            Self::Everything { held_back } => !held_back.iter().any(|held| under(held)),
            Self::Plugin(followed) => under(followed),
            Self::Nothing | Self::Component(_) => false,
        }
    }
}

pub struct Collector {
    pub path: String,
    pub home: PathBuf,
}

#[derive(Clone, Default)]
pub struct Reader {
    /// The own library of the repository reads as None.
    pub library: Option<String>,
    /// The folder whose `buildc.kdl` declares the library names that the file uses.
    /// If it is absent, then the file uses the library names of this repository.
    names_from: Option<PathBuf>,
}

struct Shelf {
    name: String,
    source: Option<String>,
    base_url: Option<String>,
    main: Option<PathBuf>,
    components: Option<Reach>,
    plugins: Option<Reach>,
    pipelines: Option<Reach>,
    pinned: bool,
}

impl Shelf {
    fn of(root: &Path, library: &Collection, lock: &Lock) -> Result<Self, String> {
        let Some(tree) = tree(root, library, lock)? else {
            return Ok(Self::empty(library));
        };
        let reach = |kind| Reach::of(root, library, &tree, kind, lock);
        let empty = Self::empty(library);
        let https_source = empty.source.as_deref().is_some_and(is_address);
        Ok(Self {
            // A library fetched from an `https://` source can be a fork that keeps the `base-url` of the library it copies.
            base_url: base_url(&tree).filter(|_| !https_source),
            components: reach(Kind::Components)?,
            plugins: reach(Kind::Plugins)?,
            pipelines: reach(Kind::Pipelines)?,
            main: Some(tree.clone()),
            ..empty
        })
    }

    fn empty(library: &Collection) -> Self {
        Self {
            name: library.name.clone(),
            source: match &library.at {
                At::Git(remote) => remote.url.clone(),
                At::Dir(_) => None,
            },
            base_url: None,
            main: None,
            components: None,
            plugins: None,
            pipelines: None,
            pinned: library.pin().is_some(),
        }
    }
}

struct Item {
    reach: fn(&Shelf) -> Option<&Reach>,
    folder: fn(&Path) -> PathBuf,
    file: &'static str,
    accepts: fn(&str) -> bool,
}

const PLUGIN: Item = Item {
    reach: |shelf| shelf.plugins.as_ref(),
    folder: layout::plugins,
    file: layout::PLUGIN_FILE,
    accepts: |path| {
        path.split('/').count() <= 2 && path.split('/').all(crate::model::image::is_name)
    },
};

const PIPELINE: Item = Item {
    reach: |shelf| shelf.pipelines.as_ref(),
    folder: layout::pipelines,
    file: layout::PIPELINE_FILE,
    accepts: |path| path.split('/').all(crate::model::image::is_name),
};

#[derive(Clone, Copy)]
enum Kind {
    Components,
    Plugins,
    Pipelines,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Components => layout::COMPONENTS,
            Self::Plugins => layout::PLUGINS,
            Self::Pipelines => layout::PIPELINES,
        }
    }
}

struct Reach {
    kind: Kind,
    own_repository: bool,
    tree: PathBuf,
    folder: PathBuf,
    remote: Option<Remote>,
}

impl Reach {
    fn of(
        root: &Path,
        library: &Collection,
        tree: &Path,
        kind: Kind,
        lock: &Lock,
    ) -> Result<Option<Self>, String> {
        let selector = crate::collection::selector(library);
        let remote = library.pin().and_then(|pin| {
            Some(Remote {
                url: pin.url.clone()?,
                selector: selector.to_string(),
            })
        });
        let Some(url) = layout::named_repository(tree, kind.name()) else {
            return Ok(Some(Self::at(kind, false, tree.to_path_buf(), remote)));
        };
        if let Some(commit) = lock.library_commit(&library.name, &url) {
            crate::collection::follow_lock(root, &url, selector, commit);
        }
        let named = match crate::collection::cached_tree(root, &url, selector) {
            Some(named) => named,
            None => match lock.most_recorded_commit(&library.name, &url) {
                Some(commit) => crate::collection::at_commit(root, &url, commit)?,
                None => return Ok(None),
            },
        };
        Ok(Some(Self::at(
            kind,
            true,
            named,
            Some(Remote {
                url,
                selector: selector.to_string(),
            }),
        )))
    }

    fn at(kind: Kind, own_repository: bool, tree: PathBuf, remote: Option<Remote>) -> Self {
        Self {
            folder: folder_in(&tree, kind, own_repository),
            kind,
            own_repository,
            tree,
            remote,
        }
    }

    fn folder_in(&self, tree: &Path) -> PathBuf {
        folder_in(tree, self.kind, self.own_repository)
    }
}

fn folder_in(tree: &Path, kind: Kind, own_repository: bool) -> PathBuf {
    match (own_repository, kind) {
        (true, _) => layout::named_folder(tree, kind.name()),
        (false, Kind::Components) => layout::library_components(tree),
        (false, Kind::Plugins) => layout::plugins(tree),
        (false, Kind::Pipelines) => layout::pipelines(tree),
    }
}

struct Remote {
    url: String,
    selector: String,
}

pub enum Unresolved {
    Undeclared {
        library: String,
        within: Option<String>,
    },
    Absent {
        library: Option<String>,
        elsewhere: Vec<Option<String>>,
        /// The libraries that were not searched because this machine holds no folder or cached tree of them.
        unread: Vec<String>,
    },
    Ambiguous(Vec<Option<String>>),
}

impl Unresolved {
    pub fn said<'a>(
        &'a self,
        kind: &str,
        file: &str,
        name: &str,
        own: Option<&'a str>,
    ) -> (String, &'static str, String) {
        match self {
            Self::Undeclared { library, .. } => (
                format!("{kind} `{name}` reads from `{library}` and `libraries` declares no such library"),
                "no such library",
                format!("declare `{library}` in `libraries` in buildc.kdl or drop `library=\"{library}\"`"),
            ),
            Self::Absent {
                library, unread, ..
            } => {
                let problem = match library {
                    Some(library) => format!("library `{library}` holds no {kind} `{name}`"),
                    None => format!("no library holds {kind} `{name}`"),
                };
                let unread: Vec<String> = unread.iter().map(|name| format!("`{name}`")).collect();
                let help = match unread.is_empty() {
                    true => format!("a {kind} is a directory in the {kind}s folder of a library that holds `{file}`"),
                    false => format!(
                        "buildc cannot read {} until `buildc generate` fills the cache that each remote library is read from",
                        crate::said(&unread)
                    ),
                };
                (problem, "not found", help)
            }
            Self::Ambiguous(holders) => {
                let named = |library: &'a Option<String>| library.as_deref().or(own);
                let held: Vec<String> = holders
                    .iter()
                    .map(|library| named(library).map_or_else(|| shown(None), |name| format!("`{name}`")))
                    .collect();
                let fixes: Vec<String> = holders
                    .iter()
                    .filter_map(named)
                    .map(|library| format!("`library=\"{library}\"`"))
                    .collect();
                (
                    format!("{kind} `{name}` is held by {}", crate::said(&held)),
                    "more than one library",
                    format!("{} chooses the library and `libraries default=` settles every such name", fixes.join(" or ")),
                )
            }
        }
    }
}

impl Libraries {
    pub fn read(
        root: &Path,
        libraries: &[Collection],
        root_library: Option<&str>,
        default: Option<&str>,
        root_files: Vec<(String, PathBuf)>,
    ) -> Self {
        let root_library = root_library.map(str::to_string);
        let local = reads_own(libraries, root_library.as_deref()).then(|| layout::components(root));
        let locals: Vec<&str> = root_library
            .as_deref()
            .into_iter()
            .chain(
                libraries
                    .iter()
                    .filter(|library| library.pin().is_none())
                    .map(|library| library.name.as_str()),
            )
            .collect();
        let default = match (default, locals.as_slice()) {
            (Some(name), _) => Some(name),
            (None, [only]) => Some(*only),
            (None, _) => None,
        };
        let default = match default {
            Some(name) if Some(name) == root_library.as_deref() => Some(None),
            Some(name) => Some(Some(name.to_string())),
            None if locals.is_empty() => Some(None),
            None => None,
        };
        let lock = Lock::read(root);
        let mut unfetched = Vec::new();
        let declared: Vec<Shelf> = libraries
            .iter()
            .map(|library| {
                Shelf::of(root, library, &lock).unwrap_or_else(|why| {
                    unfetched.push((
                        library.span,
                        format!("library `{}` cannot be fetched: {why}", library.name),
                    ));
                    Shelf::empty(library)
                })
            })
            .collect();
        let mut collectors = BTreeMap::new();
        for components in local.iter().chain(
            declared
                .iter()
                .filter_map(|shelf| Some(&shelf.components.as_ref()?.folder)),
        ) {
            for (file, collector) in Disk::scan_at(components, &[]).collectors {
                collectors.entry(file).or_insert_with(|| Collector {
                    home: components.join(&collector),
                    path: collector,
                });
            }
        }
        Self {
            root: root.to_path_buf(),
            local,
            lock,
            follow: Follow::Nothing,
            declared,
            default,
            root_library,
            root_files,
            collectors,
            unfetched,
        }
    }

    pub fn root_file(&self, path: &str) -> Option<PathBuf> {
        self.root_files
            .iter()
            .find(|(name, _)| name == path)
            .map(|(_, home)| home.clone())
    }

    pub fn collector_names(&self) -> Vec<String> {
        self.collectors.keys().cloned().collect()
    }

    pub fn home(&self) -> Result<PathBuf, String> {
        let name = match &self.default {
            Some(Some(name)) => name,
            Some(None) => return Ok(layout::components(&self.root)),
            None if self.root_library.is_some() => return Ok(layout::components(&self.root)),
            None => {
                return Err(
                    "`libraries` declares several local libraries and names no `default=`; \
                     set `default=` to the library that takes new components"
                        .to_string(),
                )
            }
        };
        let shelf = self
            .declared
            .iter()
            .find(|shelf| &shelf.name == name)
            .ok_or_else(|| format!("`libraries default=\"{name}\"` names no declared library"))?;
        if shelf.pinned {
            return Err(format!(
                "`libraries default=\"{name}\"` names a remote library, and buildc writes no \
                 component into a remote library; set `default=` to a local library"
            ));
        }
        shelf
            .components
            .as_ref()
            .map(|reach| reach.folder.clone())
            .ok_or_else(|| format!("the default library `{name}` has no folder on this machine"))
    }

    pub fn reads_own(&self) -> bool {
        self.local.is_some()
    }

    /// The components folder of a declared library, or this repository's own.
    pub fn components_folder(&self, library: Option<&str>) -> Option<PathBuf> {
        match library {
            None => Some(
                self.local
                    .clone()
                    .unwrap_or_else(|| crate::layout::components(&self.root)),
            ),
            Some(name) => self
                .declared
                .iter()
                .find(|shelf| shelf.name == name)
                .and_then(|shelf| Some(shelf.components.as_ref()?.folder.clone())),
        }
    }

    pub fn plugins_folder(&self, library: Option<&str>) -> Option<PathBuf> {
        match library {
            None => Some(layout::plugins(&self.root)),
            Some(name) => self
                .declared
                .iter()
                .find(|shelf| shelf.name == name)
                .and_then(|shelf| Some(shelf.plugins.as_ref()?.folder.clone())),
        }
    }

    pub fn dir(&self, entry: &Entry) -> PathBuf {
        match &entry.held {
            Some(held) => held.components.join(&entry.path),
            None => layout::component(&self.root, &entry.path),
        }
    }

    pub fn reader(&self, entry: &Entry) -> Reader {
        match &entry.held {
            Some(held) => self.reader_in(&held.library, &held.tree),
            None if entry.home.is_some() => self.outside(),
            None => self.own(),
        }
    }

    fn reader_in(&self, library: &str, tree: &Path) -> Reader {
        let main = self
            .declared
            .iter()
            .find(|shelf| shelf.name == library)
            .and_then(|shelf| shelf.main.as_deref());
        Reader {
            library: Some(library.to_string()),
            names_from: [Some(tree), main]
                .into_iter()
                .flatten()
                .find(|tree| tree.join(layout::REPO_FILE).is_file())
                .map(Path::to_path_buf),
        }
    }

    pub fn outside(&self) -> Reader {
        match &self.default {
            Some(library) => Reader {
                library: library.clone(),
                names_from: None,
            },
            None => Reader::default(),
        }
    }

    fn own(&self) -> Reader {
        match self.local {
            Some(_) => Reader::default(),
            None => self.outside(),
        }
    }

    pub fn reader_of(&self, file: &Path) -> Reader {
        let shelf = self
            .declared
            .iter()
            .filter(|shelf| !shelf.pinned)
            .filter_map(|shelf| Some((&shelf.name, shelf.components.as_ref()?)))
            .find(|(_, reach)| file.starts_with(&reach.folder));
        match shelf {
            Some((name, reach)) => self.reader_in(name, &reach.tree),
            None if file.starts_with(layout::components(&self.root)) => self.own(),
            None => self.outside(),
        }
    }

    pub fn resolve(
        &self,
        path: &str,
        written: Option<&str>,
        reader: &Reader,
    ) -> Result<Option<Held>, Unresolved> {
        let library = match written {
            Some(name) => self.meant(name, reader)?,
            None => reader.library.clone(),
        };
        let library = library.as_deref();
        self.within(library, path).or_else(|why| match why {
            Unresolved::Absent {
                library: absent,
                unread,
                ..
            } => match library.and_then(|library| self.held_at_locked_commit(path, library)) {
                Some(held) => Ok(Some(held)),
                None if written.is_some() => Err(Unresolved::Absent {
                    library: absent,
                    elsewhere: Vec::new(),
                    unread,
                }),
                None => Err(Unresolved::Absent {
                    library: absent,
                    elsewhere: self.elsewhere(path, library),
                    unread: match unread.is_empty() {
                        true => self.unread(),
                        false => unread,
                    },
                }),
            },
            Unresolved::Undeclared { .. } | Unresolved::Ambiguous(_) => Err(why),
        })
    }

    fn meant(&self, written: &str, reader: &Reader) -> Result<Option<String>, Unresolved> {
        if is_address(written) {
            return self.at_address(written);
        }
        let Some(tree) = &reader.names_from else {
            return Ok(self.written(written).map(str::to_string));
        };
        let named = std::fs::read_to_string(tree.join(layout::REPO_FILE))
            .ok()
            .and_then(|text| crate::parse::repo::library_source(&text, written));
        match named {
            Some(source) if is_address(&source) => self.at_address(&source),
            Some(source) if source == "." => Ok(reader.library.clone()),
            _ => Err(Unresolved::Undeclared {
                library: written.to_string(),
                within: reader.library.clone(),
            }),
        }
    }

    fn at_address(&self, address: &str) -> Result<Option<String>, Unresolved> {
        let same = |source: Option<&str>| {
            source.is_some_and(|source| address_key(source) == address_key(address))
        };
        let holders = |of: fn(&Shelf) -> Option<&str>| -> Vec<Option<String>> {
            self.declared
                .iter()
                .filter(|shelf| same(of(shelf)))
                .map(|shelf| Some(shelf.name.clone()))
                .collect()
        };
        let mut found = holders(|shelf| shelf.source.as_deref());
        if found.is_empty() {
            found = holders(|shelf| shelf.base_url.as_deref());
            if self.local.is_some() && same(base_url(&self.root).as_deref()) {
                found.push(None);
            }
        }
        match self.serving(&found, Option::as_deref) {
            Some(at) => Ok(found.swap_remove(at)),
            None if found.is_empty() => Err(Unresolved::Undeclared {
                library: address.to_string(),
                within: None,
            }),
            None => Err(Unresolved::Ambiguous(found)),
        }
    }

    fn elsewhere(&self, path: &str, library: Option<&str>) -> Vec<Option<String>> {
        std::iter::once(None)
            .chain(self.declared.iter().map(|shelf| Some(shelf.name.clone())))
            .filter(|other| other.as_deref() != library)
            .filter(|other| {
                self.within(other.as_deref(), path).is_ok()
                    || other
                        .as_deref()
                        .is_some_and(|other| self.held_at_locked_commit(path, other).is_some())
            })
            .collect()
    }

    fn unread(&self) -> Vec<String> {
        self.declared
            .iter()
            .filter(|shelf| shelf.components.is_none())
            .map(|shelf| shelf.name.clone())
            .collect()
    }

    pub fn organises_bare(
        &self,
        path: &str,
        reader: &Reader,
        elsewhere: &[Option<String>],
    ) -> bool {
        elsewhere.is_empty()
            || self
                .components_folder(reader.library.as_deref())
                .is_some_and(|components| components.join(path).is_dir())
    }

    pub fn spelled(&self, library: Option<&str>, reader: &Reader) -> Result<String, String> {
        if reader.names_from.is_none() {
            return library
                .map(str::to_string)
                .or_else(|| self.root_library.clone())
                .ok_or_else(|| {
                    "this repository's own library has no name; `buildc set library` declares it under `local`"
                        .to_string()
                });
        }
        let shelf = library.and_then(|name| self.declared.iter().find(|shelf| shelf.name == name));
        let (source, base) = match library {
            Some(_) => shelf
                .map(|shelf| (shelf.source.clone(), shelf.base_url.clone()))
                .unwrap_or_default(),
            None => (None, base_url(&self.root)),
        };
        [source, base]
            .into_iter()
            .flatten()
            .find(|address| is_address(address))
            .ok_or_else(|| {
                let bare = shelf
                    .and_then(|shelf| shelf.main.as_deref())
                    .is_some_and(|main| !main.join(layout::REPO_FILE).is_file());
                let library = shown(library);
                let fix = match bare {
                    true => format!(
                        "add a `buildc.kdl` to {library} that sets `base-url` and `library {{ components \".\" }}`"
                    ),
                    false => format!("set `base-url` in the `buildc.kdl` of {library}"),
                };
                format!(
                    "a file in library {} names another library by its `https://` source and {library} has no `https://` source of its own; {fix}",
                    shown(reader.library.as_deref()),
                )
            })
    }

    fn held_at_locked_commit(&self, path: &str, library: &str) -> Option<Held> {
        if self.follow.component(path) {
            return None;
        }
        let shelf = self.declared.iter().find(|shelf| shelf.name == library)?;
        let reach = shelf.components.as_ref()?;
        let url = &reach.remote.as_ref()?.url;
        self.lock
            .components()
            .any(|held| held.path == path && held.library == library && held.source == *url)
            .then(|| Held {
                library: shelf.name.clone(),
                tree: reach.tree.clone(),
                components: reach.folder.clone(),
                remote: None,
            })
    }

    fn chosen(
        &self,
        holds: impl Fn(Option<&str>) -> bool,
        unread: impl Fn(&Shelf) -> bool,
    ) -> Result<Option<&str>, Unresolved> {
        let holders: Vec<Option<&str>> = self
            .local
            .iter()
            .map(|_| None)
            .chain(self.declared.iter().map(|shelf| Some(shelf.name.as_str())))
            .filter(|library| holds(*library))
            .collect();
        match (
            holders.as_slice(),
            self.serving(&holders, |library| *library),
        ) {
            ([], _) => Err(Unresolved::Absent {
                library: None,
                elsewhere: Vec::new(),
                unread: self
                    .declared
                    .iter()
                    .filter(|shelf| unread(shelf))
                    .map(|shelf| shelf.name.clone())
                    .collect(),
            }),
            (_, Some(at)) => Ok(holders[at]),
            (many, None) => Err(Unresolved::Ambiguous(
                many.iter()
                    .map(|library| library.map(str::to_string))
                    .collect(),
            )),
        }
    }

    pub fn plugin(
        &self,
        name: &str,
        written: Option<&str>,
    ) -> Result<(Option<String>, PathBuf), Unresolved> {
        let library = match written {
            Some(library) => self.written(library).map(str::to_string),
            None => self.outside().library,
        };
        self.item_in(&PLUGIN, name, library.as_deref())
            .or_else(|why| match why {
                Unresolved::Absent {
                    library: absent,
                    unread,
                    ..
                } => match self.plugin_at_locked_commit(name, library.as_deref()) {
                    Some(found) => Ok(found),
                    None if written.is_some() => Err(Unresolved::Absent {
                        library: absent.or_else(|| written.map(str::to_string)),
                        elsewhere: Vec::new(),
                        unread,
                    }),
                    None => Err(Unresolved::Absent {
                        library: absent,
                        elsewhere: self
                            .folders(&PLUGIN)
                            .into_iter()
                            .map(|(holder, _)| holder)
                            .filter(|holder| {
                                self.item_dir(&PLUGIN, holder.as_deref(), name).is_some()
                            })
                            .collect(),
                        unread: self
                            .declared
                            .iter()
                            .filter(|shelf| shelf.plugins.is_none())
                            .map(|shelf| shelf.name.clone())
                            .collect(),
                    }),
                },
                Unresolved::Undeclared { .. } | Unresolved::Ambiguous(_) => Err(why),
            })
    }

    pub fn plugin_in_any(
        &self,
        name: &str,
        written: Option<&str>,
    ) -> Result<(Option<String>, PathBuf), Unresolved> {
        self.item(&PLUGIN, name, written)
    }

    fn plugin_at_locked_commit(
        &self,
        name: &str,
        library: Option<&str>,
    ) -> Option<(Option<String>, PathBuf)> {
        if self.follow.plugin(name) {
            return None;
        }
        self.lock
            .plugins
            .iter()
            .filter(|held| held.name == name)
            .filter(|held| held.library.as_deref() == library)
            .find_map(|held| {
                let shelf = self
                    .declared
                    .iter()
                    .find(|shelf| Some(&shelf.name) == held.library.as_ref())?;
                let reach = shelf.plugins.as_ref()?;
                (reach.remote.as_ref()?.url == held.remote.as_ref()?.source)
                    .then(|| (Some(shelf.name.clone()), reach.folder.join(name)))
            })
    }

    pub fn own_library(&self) -> &str {
        own_library(self.root_library.as_deref())
    }

    /// One holder serves. Of several holders the default library serves. If no holder is the default library, none serves.
    pub(crate) fn serving<T>(
        &self,
        holders: &[T],
        library: impl Fn(&T) -> Option<&str>,
    ) -> Option<usize> {
        let default = self.default.as_ref().map(Option::as_deref);
        match holders {
            [_] => Some(0),
            _ => holders
                .iter()
                .position(|holder| default == Some(library(holder))),
        }
    }

    /// The own library of the repository reads as None.
    pub fn written<'a>(&self, library: &'a str) -> Option<&'a str> {
        let own = match &self.root_library {
            Some(root) => library == root,
            None => {
                library == layout::ROOT_LIBRARY
                    && self.local.is_some()
                    && !self.declared.iter().any(|shelf| shelf.name == library)
            }
        };
        (!own).then_some(library)
    }

    pub fn pipeline(
        &self,
        path: &str,
        written: Option<&str>,
    ) -> Result<(Option<String>, PathBuf), Unresolved> {
        self.item(&PIPELINE, path, written)
    }

    fn item(
        &self,
        kind: &Item,
        path: &str,
        written: Option<&str>,
    ) -> Result<(Option<String>, PathBuf), Unresolved> {
        let library = match written {
            Some(library) => self.written(library),
            None => self.chosen(
                |library| self.item_dir(kind, library, path).is_some(),
                |shelf| (kind.reach)(shelf).is_none(),
            )?,
        };
        self.item_in(kind, path, library)
    }

    fn item_in(
        &self,
        kind: &Item,
        path: &str,
        library: Option<&str>,
    ) -> Result<(Option<String>, PathBuf), Unresolved> {
        if let Some(found) = self.item_dir(kind, library, path) {
            return Ok((library.map(str::to_string), found));
        }
        let Some(library) = library else {
            return Err(Unresolved::Absent {
                library: None,
                elsewhere: Vec::new(),
                unread: Vec::new(),
            });
        };
        let shelf = self
            .declared
            .iter()
            .find(|shelf| shelf.name == library)
            .ok_or_else(|| Unresolved::Undeclared {
                library: library.to_string(),
                within: None,
            })?;
        Err(Unresolved::Absent {
            library: Some(shelf.name.clone()),
            elsewhere: Vec::new(),
            unread: (kind.reach)(shelf)
                .is_none()
                .then(|| shelf.name.clone())
                .into_iter()
                .collect(),
        })
    }

    pub fn lock(&self) -> &Lock {
        &self.lock
    }

    fn shelf_commit(&self, library: &str, remote: &Remote) -> Result<String, String> {
        let url = remote.url.as_str();
        match crate::collection::cached_tree(&self.root, url, &remote.selector) {
            Some(_) => crate::collection::cached_commit(&self.root, url, &remote.selector),
            None => self
                .lock
                .most_recorded_commit(library, url)
                .map(str::to_string),
        }
        .ok_or_else(|| {
            format!("the cache records no commit for {url}; `buildc generate` fetches it")
        })
    }

    pub fn revise_plugin(
        &self,
        library: Option<&str>,
        name: &str,
        dir: PathBuf,
    ) -> Result<(PathBuf, Option<Revision>), String> {
        let Some((library, reach, remote)) = library.and_then(|library| {
            let reach = self
                .declared
                .iter()
                .find(|shelf| shelf.name == library)?
                .plugins
                .as_ref()?;
            Some((library, reach, reach.remote.as_ref()?))
        }) else {
            return Ok((dir, None));
        };
        let url = remote.url.as_str();
        let Some(locked) = self
            .lock
            .plugin(Some(library), name)
            .and_then(|held| held.remote.as_ref())
            .filter(|_| !self.follow.plugin(name))
        else {
            let commit = self.shelf_commit(library, remote)?;
            let source = url.to_string();
            return Ok((dir, Some(Revision { source, commit })));
        };
        let tree = crate::collection::at_commit(&self.root, url, &locked.commit)
            .map_err(|err| format!("plugin `{name}` is locked at {}: {err}", locked.commit))?;
        let dir = reach.folder_in(&tree).join(name);
        let found = crate::provenance::repo_lock::content(&dir);
        if found.as_deref() != Some(locked.content.as_str()) {
            let said = match found {
                Some(found) => format!("its content is {found}"),
                None => "its content cannot be hashed".to_string(),
            };
            return Err(format!(
                "plugin `{name}` is locked from `{library}` at {} with content {} and {said}. \
                 The cached tree of {url} at that commit differs from the lock. \
                 Remove `{}` and run the command again to fetch the tree.",
                locked.commit,
                locked.content,
                layout::SOURCES_CACHE
            ));
        }
        let source = url.to_string();
        let commit = locked.commit.clone();
        Ok((dir, Some(Revision { source, commit })))
    }

    pub fn pipelines(&self) -> Vec<(Option<String>, String)> {
        let mut out = Vec::new();
        for (library, folder) in self.folders(&PIPELINE) {
            let mut found = Vec::new();
            nested(&folder, "", &mut found);
            found.retain(|path| self.item_dir(&PIPELINE, library.as_deref(), path).is_some());
            out.extend(found.into_iter().map(|path| (library.clone(), path)));
        }
        out
    }

    fn folders(&self, kind: &Item) -> Vec<(Option<String>, PathBuf)> {
        self.local
            .iter()
            .map(|_| (None, (kind.folder)(&self.root)))
            .chain(self.declared.iter().filter_map(|shelf| {
                Some((
                    Some(shelf.name.clone()),
                    (kind.reach)(shelf)?.folder.clone(),
                ))
            }))
            .collect()
    }

    pub fn plugin_children(&self, parent: &str) -> Vec<(Option<String>, String, PathBuf)> {
        let mut out = Vec::new();
        for (library, folder) in self.folders(&PLUGIN) {
            let Ok(entries) = std::fs::read_dir(folder.join(parent)) else {
                continue;
            };
            let mut found: Vec<(String, PathBuf)> = entries
                .flatten()
                .filter(|entry| entry.path().join(layout::PLUGIN_FILE).is_file())
                .map(|entry| {
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        entry.path(),
                    )
                })
                .collect();
            found.sort();
            out.extend(
                found
                    .into_iter()
                    .map(|(name, dir)| (library.clone(), name, dir)),
            );
        }
        out
    }

    pub fn plugin_manifests(
        &self,
        schema_version: Option<u32>,
        src: &crate::diag::Source,
    ) -> Vec<(Option<String>, crate::plugin::Plugin)> {
        let mut ignored = crate::diag::Issues::default();
        self.plugins()
            .into_iter()
            .filter_map(|(library, dir)| {
                let plugin = crate::parse::plugin::load(&dir, schema_version, src, &mut ignored)?;
                Some((library, plugin))
            })
            .collect()
    }

    pub fn plugins(&self) -> Vec<(Option<String>, PathBuf)> {
        let mut out = Vec::new();
        for (library, folder) in self.folders(&PLUGIN) {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| self.item_dir(&PLUGIN, library.as_deref(), name).is_some())
                .collect();
            names.sort();
            out.extend(
                names
                    .into_iter()
                    .map(|name| (library.clone(), folder.join(name))),
            );
        }
        out
    }

    fn item_dir(&self, kind: &Item, library: Option<&str>, path: &str) -> Option<PathBuf> {
        let folder = match library {
            None => self.local.as_ref().map(|_| (kind.folder)(&self.root)),
            Some(library) => self
                .declared
                .iter()
                .find(|shelf| shelf.name == library)
                .and_then(|shelf| Some((kind.reach)(shelf)?.folder.clone())),
        }?;
        let dir = folder.join(path);
        ((kind.accepts)(path) && dir.join(kind.file).is_file()).then_some(dir)
    }

    fn within(&self, library: Option<&str>, path: &str) -> Result<Option<Held>, Unresolved> {
        let Some(name) = library else {
            return match self
                .local
                .as_ref()
                .is_some_and(|local| self.holds(local, path))
            {
                true => Ok(None),
                false => Err(Unresolved::Absent {
                    library: None,
                    elsewhere: Vec::new(),
                    unread: Vec::new(),
                }),
            };
        };
        let shelf = self
            .declared
            .iter()
            .find(|shelf| shelf.name == name)
            .ok_or_else(|| Unresolved::Undeclared {
                library: name.to_string(),
                within: None,
            })?;
        match &shelf.components {
            Some(reach) if self.holds(&reach.folder, path) => Ok(Some(Held {
                library: shelf.name.clone(),
                tree: reach.tree.clone(),
                components: reach.folder.clone(),
                remote: None,
            })),
            Some(_) => Err(Unresolved::Absent {
                library: Some(shelf.name.clone()),
                elsewhere: Vec::new(),
                unread: Vec::new(),
            }),
            _ => Err(Unresolved::Absent {
                library: Some(shelf.name.clone()),
                elsewhere: Vec::new(),
                unread: vec![shelf.name.clone()],
            }),
        }
    }

    pub fn revise(&self, entry: &mut Entry, build: &str) -> Result<(), String> {
        let path = entry.path.clone();
        let pin = entry.pin.clone();
        let has_folder = entry.inline.is_none();
        let remote = entry.held.as_ref().and_then(|held| {
            self.declared
                .iter()
                .find(|shelf| shelf.name == held.library)
                .and_then(|shelf| shelf.components.as_ref())
                .and_then(|reach| Some((reach.remote.as_ref()?, reach)))
        });
        let Some(((remote, reach), held)) = remote.zip(entry.held.as_mut()) else {
            return match pin {
                Some(pin) => Err(format!(
                    "`{path}` is in {}, which the user edits in place, so `pin=\"{pin}\"` has no \
                     revision to read",
                    shown(entry.held.as_ref().map(|held| held.library.as_str()))
                )),
                None => Ok(()),
            };
        };
        let locked = self.lock.find(build, &held.library, &path, pin.as_deref());
        let url = remote.url.as_str();
        let (commit, tree) = match (&pin, locked.filter(|_| !self.follow.component(&path))) {
            (Some(pin), _) if crate::collection::is_commit(pin) => (
                pin.clone(),
                crate::collection::at_commit(&self.root, url, pin)
                    .map_err(|err| format!("`{path}` pins {pin}: {err}"))?,
            ),
            (_, Some(locked)) => {
                let commit = locked.commit.clone();
                let tree = crate::collection::at_commit(&self.root, url, &commit)
                    .map_err(|err| format!("`{path}` is locked at {commit}: {err}"))?;
                (commit, tree)
            }
            (Some(pin), None) => {
                crate::collection::at_tag(&self.root, url, pin, self.follow.component(&path)).map_err(|err| {
                    format!(
                        "`{path}` pins `{pin}`. buildc could not read `{pin}` as a tag of {url}; a pin is a tag or a \
                     full 40-character commit: {err}"
                    )
                })?
            }
            (None, None) => {
                if has_folder && !self.holds(&reach.folder, &path) {
                    return Err(format!(
                        "the cached commit of library `{}` does not hold `{path}`; `buildc update component {path}` fetches the library again",
                        held.library
                    ));
                }
                let commit = self.shelf_commit(&held.library, remote)?;
                held.tree = reach.tree.clone();
                held.components = reach.folder.clone();
                held.remote = Some(Revision {
                    source: url.to_string(),
                    commit,
                });
                return Ok(());
            }
        };
        held.components = reach.folder_in(&tree);
        held.tree = tree;
        held.remote = Some(Revision {
            source: url.to_string(),
            commit: commit.clone(),
        });
        let Some(locked) = locked.filter(|locked| locked.commit == commit) else {
            return Ok(());
        };
        let found = crate::provenance::repo_lock::content(&held.components.join(&path));
        if found.as_deref() == Some(locked.content.as_str()) {
            return Ok(());
        }
        Err(crate::provenance::repo_lock::mismatch(
            build,
            locked,
            found.as_deref(),
        ))
    }

    fn holds(&self, components: &Path, path: &str) -> bool {
        if !crate::model::image::is_local_path(path) {
            return false;
        }
        let dir = components.join(path);
        layout::is_component(&dir) || self.collectors.keys().any(|file| dir.join(file).is_file())
    }
}

fn nested(folder: &Path, at: &str, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(folder.join(at)) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let path = crate::parse::tree::join(at, &name);
        found.push(path.clone());
        nested(folder, &path, found);
    }
}

pub fn split_root(
    root: &Path,
    mut libraries: Vec<Collection>,
) -> (Vec<Collection>, Option<String>) {
    let canonical = std::fs::canonicalize(root).ok();
    let is_root = |dir: &str| {
        Path::new(dir)
            .components()
            .all(|part| part == std::path::Component::CurDir)
            || canonical.is_some() && std::fs::canonicalize(root.join(dir)).ok() == canonical
    };
    let own = libraries.iter().position(|library| match &library.at {
        At::Dir(dir) => is_root(dir),
        At::Git(_) => false,
    });
    let name = own.map(|at| libraries.remove(at).name);
    (libraries, name)
}

pub fn unread_folders(
    root: &Path,
    libraries: &[Collection],
    root_library: Option<&str>,
) -> Option<String> {
    if reads_own(libraries, root_library) {
        return None;
    }
    let folders: Vec<String> = [
        layout::components(root),
        layout::plugins(root),
        layout::pipelines(root),
    ]
    .iter()
    // A `library` node may name the repository root as a folder.
    .filter(|folder| folder.is_dir() && folder.as_path() != root)
    .map(|folder| format!("`{}/`", layout::under(root, folder).display()))
    .collect();
    if folders.is_empty() {
        return None;
    }
    Some(format!(
        "{} {} in no declared library; declare the library that holds {} under `local` in \
         `libraries`, as `{} {{ source \".\" }}` does for the repository root",
        crate::said(&folders),
        if folders.len() == 1 { "is" } else { "are" },
        if folders.len() == 1 { "it" } else { "them" },
        layout::ROOT_LIBRARY,
    ))
}

pub fn reads_own(libraries: &[Collection], root_library: Option<&str>) -> bool {
    root_library.is_some() || libraries.is_empty()
}

fn tree(root: &Path, library: &Collection, lock: &Lock) -> Result<Option<PathBuf>, String> {
    let url = match &library.at {
        At::Dir(dir) => return Ok(Some(root.join(dir)).filter(|dir| dir.is_dir())),
        At::Git(remote) => remote.url.as_deref(),
    };
    if let Some((url, commit)) =
        url.and_then(|url| Some((url, lock.library_commit(&library.name, url)?)))
    {
        let selector = crate::collection::selector(library);
        crate::collection::follow_lock(root, url, selector, commit);
    }
    if let Some(tree) = crate::collection::cached(root, library) {
        return Ok(Some(tree));
    }
    if let Some((url, commit)) =
        url.and_then(|url| Some((url, lock.most_recorded_commit(&library.name, url)?)))
    {
        return crate::collection::at_commit(root, url, commit).map(Some);
    }
    // If the library keeps its components and plugins in other repositories, then the lock records no commit of its own source.
    if !lock.names_library(&library.name) {
        return Ok(None);
    }
    crate::collection::fetch(root, std::slice::from_ref(library))?;
    Ok(crate::collection::cached(root, library))
}

fn base_url(tree: &Path) -> Option<String> {
    crate::parse::repo::base_url(&std::fs::read_to_string(tree.join(layout::REPO_FILE)).ok()?)
}

pub fn is_address(text: &str) -> bool {
    text.starts_with("https://")
}

fn address_key(address: &str) -> &str {
    let address = address.trim_end_matches('/');
    address.strip_suffix(".git").unwrap_or(address)
}

pub fn own_library(root_library: Option<&str>) -> &str {
    root_library.unwrap_or(crate::layout::ROOT_LIBRARY)
}

pub fn plugin_source(library: Option<&str>, root_library: Option<&str>) -> String {
    format!("`{}`", library.unwrap_or(own_library(root_library)))
}

pub fn shown(library: Option<&str>) -> String {
    match library {
        Some(name) => format!("`{name}`"),
        None => "this repository".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_follows_each_component_and_each_plugin_that_it_does_not_hold() {
        let follow = Follow::Everything {
            held_back: vec!["disk".into()],
        };
        assert!(follow.component("podman"));
        assert!(follow.plugin("vm"));
        assert!(!follow.plugin("disk"));
    }

    fn local(name: &str, dir: &str) -> Collection {
        Collection {
            name: name.to_string(),
            at: At::Dir(dir.to_string()),
            span: crate::diag::Span::default(),
        }
    }

    #[test]
    fn a_default_folder_outside_every_library_is_named_with_the_entry_to_add() {
        let root = std::env::temp_dir().join(format!("buildc-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(&root.join(layout::REPO_FILE), "name \"Example\"\n").unwrap();
        std::fs::create_dir_all(root.join("components")).unwrap();
        let tools = [local("tools", "tools")];
        assert_eq!(unread_folders(&root, &[], None), None);
        assert_eq!(unread_folders(&root, &[], Some("example-library")), None);
        let said = unread_folders(&root, &tools, None).expect("the root folder is unread");
        assert!(
            said.starts_with("`components/` is in no declared library"),
            "{said}"
        );
        assert!(
            said.ends_with("as `local-library { source \".\" }` does for the repository root"),
            "{said}"
        );
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        let said = unread_folders(&root, &tools, None).unwrap();
        assert!(
            said.starts_with("`components/` and `plugins/` are in no declared library"),
            "{said}"
        );
        std::fs::remove_dir_all(root.join("components")).unwrap();
        std::fs::remove_dir_all(root.join("plugins")).unwrap();
        assert_eq!(unread_folders(&root, &tools, None), None);
        crate::init::put(
            &root.join(layout::REPO_FILE),
            "name \"Example\"\nlibrary {\n    components \"desktop\"\n}\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("desktop")).unwrap();
        let said = unread_folders(&root, &tools, None).unwrap();
        assert!(
            said.starts_with("`desktop/` is in no declared library"),
            "{said}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_printed_name_of_the_own_library_reads_as_the_own_library() {
        let root = std::env::temp_dir().join(format!("buildc-written-{}", std::process::id()));
        let read = |libraries: &[Collection], own: Option<&str>| {
            Libraries::read(&root, libraries, own, None, Vec::new())
        };
        assert_eq!(read(&[], None).written(layout::ROOT_LIBRARY), None);
        let unread = read(&[local("tools", "tools")], None);
        assert_eq!(
            unread.written(layout::ROOT_LIBRARY),
            Some(layout::ROOT_LIBRARY)
        );
        assert_eq!(unread.written("tools"), Some("tools"));
        let declared = read(&[local(layout::ROOT_LIBRARY, "elsewhere")], None);
        assert_eq!(
            declared.written(layout::ROOT_LIBRARY),
            Some(layout::ROOT_LIBRARY)
        );
        let named = read(&[local("tools", "tools")], Some("mine"));
        assert_eq!(named.written("mine"), None);
        assert_eq!(
            named.written(layout::ROOT_LIBRARY),
            Some(layout::ROOT_LIBRARY)
        );
        assert_eq!(named.own_library(), "mine");
    }

    #[test]
    fn the_root_library_is_found_by_its_text_or_by_its_folder() {
        let absent =
            std::env::temp_dir().join(format!("buildc-split-absent-{}", std::process::id()));
        // The absent root has no canonical path.
        // Only the text `.` can match it.
        let (rest, own) = split_root(&absent, vec![local("mine", "."), local("tools", "tools")]);
        assert_eq!(own.as_deref(), Some("mine"));
        assert_eq!(rest.len(), 1);

        let root = std::env::temp_dir().join(format!("buildc-split-root-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (rest, own) = split_root(&root, vec![local("mine", &root.display().to_string())]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(own.as_deref(), Some("mine"));
        assert!(rest.is_empty());
    }

    #[test]
    fn an_unresolved_item_names_what_the_user_does_next() {
        let absent = |library: Option<&str>, unread: &[&str]| Unresolved::Absent {
            library: library.map(str::to_string),
            elsewhere: Vec::new(),
            unread: unread.iter().map(|name| name.to_string()).collect(),
        };
        let (problem, _, help) =
            absent(None, &["stable"]).said("plugin", "plugin.kdl", "disk", None);
        assert_eq!(problem, "no library holds plugin `disk`");
        assert!(
            help.contains("cannot read `stable` until `buildc generate`"),
            "{help}"
        );
        let (problem, _, help) =
            absent(Some("tools"), &[]).said("pipeline", "pipeline.kdl", "ci", None);
        assert_eq!(problem, "library `tools` holds no pipeline `ci`");
        assert!(help.contains("that holds `pipeline.kdl`"), "{help}");
        let (problem, _, _) = Unresolved::Undeclared {
            library: "x".into(),
            within: None,
        }
        .said("plugin", "plugin.kdl", "disk", None);
        assert!(problem.contains("declares no such library"), "{problem}");
        let (_, _, help) = Unresolved::Ambiguous(vec![Some("a".into()), Some("b".into())]).said(
            "plugin",
            "plugin.kdl",
            "disk",
            None,
        );
        assert!(
            help.starts_with(r#"`library="a"` or `library="b"`"#),
            "{help}"
        );
        let (problem, _, help) = Unresolved::Ambiguous(vec![None, Some("stable".into())]).said(
            "plugin",
            "plugin.kdl",
            "disk",
            Some("mine"),
        );
        assert_eq!(problem, "plugin `disk` is held by `mine` and `stable`");
        assert!(
            help.starts_with(r#"`library="mine"` or `library="stable"`"#),
            "{help}"
        );
    }
}
