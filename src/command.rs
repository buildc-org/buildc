use crate::emit::schema_md::Area;
use clap::{ArgMatches, ColorChoice, CommandFactory, Parser, Subcommand};
use common::ui::Choice;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

mod help;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Update,
    UpdateComponent,
    UpdatePlugin,
    UpdateBuildc,
    CreateRepo,
    CreateGit,
    CreateImage,
    CreateModule,
    CreateKey,
    CreateScripts,
    AddPackage,
    AddComponent,
    AddPlugin,
    CopyComponent,
    CopyPlugin,
    SetWorkflows,
    SetPipelines,
    SetLibrary,
    SetConforms,
    SetClaims,
    SetKey,
    Check,
    Generate,
    Build,
    Push,
    Promote,
    VmBuild,
    VmRun,
    VmSpawn,
    MediaBuild,
    MediaRun,
    Section,
    Graph,
    Why,
    Coverage,
    Plan,
    Verify,
    Summary,
    Sbom,
    Scap,
    ScapContent,
    ScapRules,
    ScapTailoring,
    RegistryNamespace,
    RegistryRef,
    Recipe,
    BuildRecord,
    Fetch,
    ValidateImage,
    Validate,
    Attribute,
}

impl Verb {
    pub fn schema(self) -> Option<(&'static str, Area, &'static str)> {
        match self {
            Self::CreateRepo => Some(("repository&nbsp;layout", Area::Repository, "")),
            Self::CreateImage => Some(("`<name>.kdl`", Area::Component, "")),
            Self::CreateModule | Self::AddComponent => {
                Some(("`component.kdl`", Area::Component, ""))
            }
            Self::AddPackage => Some((
                "`component.kdl`&nbsp;›&nbsp;`packages`",
                Area::Component,
                "packages",
            )),
            Self::CreateKey | Self::SetKey => {
                Some(("`component.kdl`&nbsp;›&nbsp;`key`", Area::Component, "key"))
            }
            Self::CreateScripts => Some(("`scripts/`", Area::Repository, "")),
            Self::CopyComponent => Some(("`origins.kdl`", Area::Origins, "")),
            Self::AddPlugin | Self::CopyPlugin => {
                Some(("`buildc.kdl`&nbsp;›&nbsp;`plugins`", Area::Repo, "plugins"))
            }
            Self::SetWorkflows => Some(("`buildc.kdl`&nbsp;›&nbsp;`github`", Area::Repo, "github")),
            Self::SetPipelines => Some((
                "`buildc.kdl`&nbsp;›&nbsp;`pipelines`",
                Area::Repo,
                "pipelines",
            )),
            Self::SetLibrary => Some((
                "`buildc.kdl`&nbsp;›&nbsp;`libraries`",
                Area::Repo,
                "libraries",
            )),
            Self::SetConforms | Self::Coverage => Some((
                "`<name>.kdl`&nbsp;›&nbsp;`conforms`",
                Area::Component,
                "conforms",
            )),
            Self::SetClaims => Some((
                "`component.kdl`&nbsp;›&nbsp;`satisfies`",
                Area::Component,
                "satisfies",
            )),
            Self::Generate => Some(("`generated/`", Area::Repository, "")),
            Self::Fetch => Some((
                "`component.kdl`&nbsp;›&nbsp;`asset`",
                Area::Component,
                "asset",
            )),
            Self::ValidateImage => Some((
                "`component.kdl`&nbsp;›&nbsp;`allow-verify`",
                Area::Component,
                "allow-verify",
            )),
            Self::Update
            | Self::UpdateComponent
            | Self::UpdatePlugin
            | Self::UpdateBuildc
            | Self::Check
            | Self::Build
            | Self::Push
            | Self::Promote
            | Self::VmBuild
            | Self::VmRun
            | Self::VmSpawn
            | Self::MediaBuild
            | Self::MediaRun
            | Self::Section
            | Self::Graph
            | Self::Why
            | Self::Plan
            | Self::Verify
            | Self::Summary
            | Self::Sbom
            | Self::Scap
            | Self::ScapContent
            | Self::ScapRules
            | Self::ScapTailoring
            | Self::RegistryNamespace
            | Self::RegistryRef
            | Self::Recipe
            | Self::BuildRecord
            | Self::Validate
            | Self::Attribute
            | Self::CreateGit => None,
        }
    }
}

pub const ALL: &[Verb] = &[
    Verb::Update,
    Verb::UpdateComponent,
    Verb::UpdatePlugin,
    Verb::UpdateBuildc,
    Verb::CreateRepo,
    Verb::CreateGit,
    Verb::CreateImage,
    Verb::CreateModule,
    Verb::CreateKey,
    Verb::CreateScripts,
    Verb::AddPackage,
    Verb::AddComponent,
    Verb::AddPlugin,
    Verb::CopyComponent,
    Verb::CopyPlugin,
    Verb::SetWorkflows,
    Verb::SetPipelines,
    Verb::SetLibrary,
    Verb::SetConforms,
    Verb::SetClaims,
    Verb::SetKey,
    Verb::Check,
    Verb::Generate,
    Verb::Build,
    Verb::Push,
    Verb::Promote,
    Verb::VmBuild,
    Verb::VmRun,
    Verb::VmSpawn,
    Verb::MediaBuild,
    Verb::MediaRun,
    Verb::Section,
    Verb::Graph,
    Verb::Why,
    Verb::Coverage,
    Verb::Plan,
    Verb::Verify,
    Verb::Summary,
    Verb::Sbom,
    Verb::Scap,
    Verb::ScapContent,
    Verb::ScapRules,
    Verb::ScapTailoring,
    Verb::RegistryNamespace,
    Verb::RegistryRef,
    Verb::Recipe,
    Verb::BuildRecord,
    Verb::Fetch,
    Verb::ValidateImage,
    Verb::Validate,
    Verb::Attribute,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    Anywhere,
    Repo,
    /// The verb also runs in `Context::Host`.
    RepoOrImage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    Tool,
    Repository,
    Image,
    Components,
    Keys,
    Check,
    Build,
    Ci,
    Inspect,
    Audit,
    Layer,
}

pub const TOPICS: [Topic; 11] = [
    Topic::Repository,
    Topic::Image,
    Topic::Components,
    Topic::Keys,
    Topic::Check,
    Topic::Build,
    Topic::Ci,
    Topic::Inspect,
    Topic::Audit,
    Topic::Layer,
    Topic::Tool,
];

impl Topic {
    pub fn heading(self) -> &'static str {
        match self {
            Self::Tool => "CLI tool",
            Self::Repository => "Repository",
            Self::Image => "Image",
            Self::Components => "Components",
            Self::Keys => "Keys",
            Self::Check => "Check and generate",
            Self::Build => "Build and boot",
            Self::Ci => "CI",
            Self::Inspect => "Inspect",
            Self::Audit => "Audit",
            Self::Layer => "Inside a build",
        }
    }
}

struct Place {
    words: &'static str,
    verb: Verb,
    runs: Runs,
    listed: bool,
    topic: Topic,
}

const SURFACE: &[Place] = &[
    Place {
        words: "update buildc",
        verb: Verb::UpdateBuildc,
        runs: Runs::Anywhere,
        listed: true,
        topic: Topic::Tool,
    },
    Place {
        words: "create repo",
        verb: Verb::CreateRepo,
        runs: Runs::Anywhere,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "create git",
        verb: Verb::CreateGit,
        runs: Runs::Anywhere,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "create image",
        verb: Verb::CreateImage,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Image,
    },
    Place {
        words: "create component",
        verb: Verb::CreateModule,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Components,
    },
    Place {
        words: "create key",
        verb: Verb::CreateKey,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Keys,
    },
    Place {
        words: "create scripts",
        verb: Verb::CreateScripts,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "add package",
        verb: Verb::AddPackage,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Components,
    },
    Place {
        words: "add component",
        verb: Verb::AddComponent,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Components,
    },
    Place {
        words: "add plugin",
        verb: Verb::AddPlugin,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "copy component",
        verb: Verb::CopyComponent,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Components,
    },
    Place {
        words: "copy plugin",
        verb: Verb::CopyPlugin,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "set workflows",
        verb: Verb::SetWorkflows,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Ci,
    },
    Place {
        words: "set pipelines",
        verb: Verb::SetPipelines,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Ci,
    },
    Place {
        words: "set library",
        verb: Verb::SetLibrary,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "update",
        verb: Verb::Update,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "update component",
        verb: Verb::UpdateComponent,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "update plugin",
        verb: Verb::UpdatePlugin,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Repository,
    },
    Place {
        words: "set conforms",
        verb: Verb::SetConforms,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Audit,
    },
    Place {
        words: "set claims",
        verb: Verb::SetClaims,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Audit,
    },
    Place {
        words: "set key",
        verb: Verb::SetKey,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Keys,
    },
    Place {
        words: "check",
        verb: Verb::Check,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Check,
    },
    Place {
        words: "generate",
        verb: Verb::Generate,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Check,
    },
    Place {
        words: "build",
        verb: Verb::Build,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "push",
        verb: Verb::Push,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "promote",
        verb: Verb::Promote,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "vm build",
        verb: Verb::VmBuild,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "vm run",
        verb: Verb::VmRun,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "vm spawn",
        verb: Verb::VmSpawn,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "media build",
        verb: Verb::MediaBuild,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "media run",
        verb: Verb::MediaRun,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "section",
        verb: Verb::Section,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Inspect,
    },
    Place {
        words: "graph",
        verb: Verb::Graph,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Inspect,
    },
    Place {
        words: "why",
        verb: Verb::Why,
        runs: Runs::RepoOrImage,
        listed: true,
        topic: Topic::Inspect,
    },
    Place {
        words: "coverage",
        verb: Verb::Coverage,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Audit,
    },
    Place {
        words: "plan",
        verb: Verb::Plan,
        runs: Runs::RepoOrImage,
        listed: false,
        topic: Topic::Inspect,
    },
    Place {
        words: "verify",
        verb: Verb::Verify,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Check,
    },
    Place {
        words: "summary",
        verb: Verb::Summary,
        runs: Runs::RepoOrImage,
        listed: false,
        topic: Topic::Inspect,
    },
    Place {
        words: "sbom",
        verb: Verb::Sbom,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Inspect,
    },
    Place {
        words: "scap content",
        verb: Verb::ScapContent,
        runs: Runs::RepoOrImage,
        listed: false,
        topic: Topic::Audit,
    },
    Place {
        words: "scap rules",
        verb: Verb::ScapRules,
        runs: Runs::RepoOrImage,
        listed: false,
        topic: Topic::Audit,
    },
    Place {
        words: "scap tailoring",
        verb: Verb::ScapTailoring,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Audit,
    },
    Place {
        words: "scap",
        verb: Verb::Scap,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Audit,
    },
    Place {
        words: "registry namespace",
        verb: Verb::RegistryNamespace,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Inspect,
    },
    Place {
        words: "registry ref",
        verb: Verb::RegistryRef,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Inspect,
    },
    Place {
        words: "recipe",
        verb: Verb::Recipe,
        runs: Runs::Repo,
        listed: false,
        topic: Topic::Inspect,
    },
    Place {
        words: "build-record",
        verb: Verb::BuildRecord,
        runs: Runs::Anywhere,
        listed: false,
        topic: Topic::Layer,
    },
    Place {
        words: "fetch",
        verb: Verb::Fetch,
        runs: Runs::Anywhere,
        listed: false,
        topic: Topic::Layer,
    },
    Place {
        words: "validate-image",
        verb: Verb::ValidateImage,
        runs: Runs::Anywhere,
        listed: false,
        topic: Topic::Layer,
    },
    Place {
        words: "validate",
        verb: Verb::Validate,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
    Place {
        words: "attribute",
        verb: Verb::Attribute,
        runs: Runs::Repo,
        listed: true,
        topic: Topic::Build,
    },
];

#[derive(Parser)]
#[command(
    name = "buildc",
    about = "manage a repository of bootc images",
    long_about = "buildc manages a bootc image repository. With no command, it opens a picker \
                  of the commands that run where it is typed. If no terminal is watching, then it \
                  lists those commands instead.",
    after_long_help = help::ROOT_NOTES,
    disable_help_subcommand = true,
    disable_version_flag = true,
    color = ColorChoice::Never,
    next_display_order = 100
)]
pub struct Cli {
    /// the repository root; the nearest `buildc.kdl` at or above the working directory if absent
    #[arg(long, global = true, value_name = "dir")]
    pub root: Option<PathBuf>,
    /// ask no questions; use flags and defaults, and fail when an answer has no default
    #[arg(long = "no-tui", global = true)]
    pub no_tui: bool,
    #[command(subcommand)]
    pub verb: Option<Surface>,
}

// No code reads a field of the subcommand enums below. Each field name is the argument id that `flag` and `flag_all` look up. A renamed field makes the lookup return nothing without an error.
#[derive(Subcommand)]
pub enum Surface {
    /// move the remote components and plugins to their latest commits, or replace buildc
    #[command(long_about = help::UPDATE, after_long_help = help::UPDATE_NOTES)]
    Update {
        #[command(subcommand)]
        what: Option<UpdateWhat>,
        /// every remote component and plugin of the repository
        #[arg(long)]
        all: bool,
        /// agree without a terminal to the access that a moved plugin asks for
        #[arg(long)]
        agree: bool,
    },
    /// write a repository and add images, components, keys or scripts to it
    Create {
        #[command(subcommand)]
        what: Option<CreateWhat>,
    },
    /// add to a component that already exists
    Add {
        #[command(subcommand)]
        what: Option<AddWhat>,
    },
    /// copy a component from a declared library into the repository
    Copy {
        #[command(subcommand)]
        what: Option<CopyWhat>,
    },
    /// change a repository setting or record an existing key
    Set {
        #[command(subcommand)]
        what: Option<SetWhat>,
    },
    /// check every manifest and report each problem at its line
    #[command(long_about = help::CHECK, after_long_help = help::CHECK_NOTES)]
    Check {
        /// SCAP content to count each profile's unclaimed rules against
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
    },
    /// write the build files and list what was written
    #[command(long_about = help::GENERATE, after_long_help = help::GENERATE_NOTES)]
    Generate,
    /// build one target with the container backend
    #[command(long_about = help::BUILD, after_long_help = help::BUILD_NOTES)]
    Build {
        /// the target
        #[arg(value_name = "target")]
        target_arg: Option<String>,
        /// the target, as an alternative to the positional argument
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// an extra tag for the built image
        #[arg(long, value_name = "tag")]
        tag: Vec<String>,
        /// the kernel version to install
        #[arg(long, value_name = "name")]
        kernel: Option<String>,
        /// the container backend: `buildx` or `buildah`
        #[arg(long, value_name = "name")]
        backend: Option<String>,
        /// write an OCI archive instead of loading the image; needs `--backend buildx`
        #[arg(long = "oci-output", value_name = "path")]
        oci_output: Option<String>,
        /// a build secret as `<id>=<path>`
        #[arg(long, value_name = "id=path")]
        secret: Vec<String>,
        /// export the layer cache to the registry
        #[arg(long = "cache-to")]
        cache_to: bool,
        /// build without importing the registry layer cache
        #[arg(long = "no-cache-from")]
        no_cache_from: bool,
    },
    /// publish one built target to its registry
    #[command(long_about = help::PUSH, after_long_help = help::PUSH_NOTES)]
    Push {
        /// the target
        #[arg(value_name = "target")]
        target_arg: Option<String>,
        /// the target, as an alternative to the positional argument
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// a tag that the build applied
        #[arg(long, value_name = "tag")]
        tag: Vec<String>,
        /// publish to the `unverified` tag and record the digest
        #[arg(long)]
        stage: bool,
    },
    /// move a staged digest to the public tags
    #[command(long_about = help::PROMOTE, after_long_help = help::PROMOTE_NOTES)]
    Promote {
        /// the target
        #[arg(value_name = "target")]
        target_arg: Option<String>,
        /// the target, as an alternative to the positional argument
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// a tag that the build applied
        #[arg(long, value_name = "tag")]
        tag: Vec<String>,
    },
    /// turn the built image into a disk and boot it
    #[command(long_about = help::VM, after_long_help = help::VM_NOTES)]
    Vm {
        #[command(subcommand)]
        what: Option<VmWhat>,
    },
    /// assemble the installer media and boot it
    #[command(long_about = help::MEDIA, after_long_help = help::MEDIA_NOTES)]
    Media {
        #[command(subcommand)]
        what: Option<MediaWhat>,
    },
    /// print one image's generated Containerfile section
    #[command(long_about = help::SECTION)]
    Section {
        /// the image; the default image if absent
        #[arg(value_name = "image")]
        image: Option<String>,
    },
    /// print the capability graph and what the base already carries
    #[command(long_about = help::GRAPH)]
    Graph {
        /// `markdown` with a mermaid diagram, or `json`; `markdown` is the default
        #[arg(long, value_name = "md|json")]
        format: Option<String>,
    },
    /// print the provenance and contents of one component or plugin
    #[command(long_about = help::WHY, after_long_help = help::WHY_NOTES)]
    Why {
        /// the component to explain, or `plugin:<name>` for an enabled plugin
        #[arg(value_name = "component")]
        component: Option<String>,
        /// `markdown` or `json`; `markdown` is the default
        #[arg(long, value_name = "md|json")]
        format: Option<String>,
    },
    /// print which component claims each rule of the image's profile
    #[command(long_about = help::COVERAGE, after_long_help = help::COVERAGE_NOTES)]
    Coverage {
        /// the image; the default image if absent, or a picker in a terminal
        #[arg(value_name = "image")]
        image: Option<String>,
        /// `markdown` or `json`; `markdown` is the default
        #[arg(long, value_name = "md|json")]
        format: Option<String>,
        /// SCAP content to read the profile from
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
    },
    /// print every fact the repository derives as JSON
    #[command(long_about = help::PLAN)]
    Plan {
        /// no effect; `plan` always prints JSON
        #[arg(long)]
        json: bool,
    },
    /// compare every build file byte for byte with the one buildc writes
    #[command(long_about = help::VERIFY)]
    Verify,
    /// check one built image with the tool that built it
    #[command(long_about = help::VALIDATE, after_long_help = help::VALIDATE_NOTES)]
    Validate {
        /// the built image reference or id
        #[arg(value_name = "image", required = true)]
        image: Option<String>,
        /// the target; the default target if absent
        #[arg(long, value_name = "target")]
        target: Option<String>,
    },
    /// map each layer of a built image to its component
    #[command(long_about = help::ATTRIBUTE, after_long_help = help::ATTRIBUTE_NOTES)]
    Attribute {
        /// the built image reference or id
        #[arg(value_name = "image", required = true)]
        image: Option<String>,
        /// the target whose plan maps each layer to its paths
        #[arg(long, value_name = "target")]
        target: Option<String>,
    },
    /// print a table of what one target is made of
    #[command(long_about = help::SUMMARY)]
    Summary {
        /// the target
        #[arg(value_name = "target")]
        target: Option<String>,
    },
    /// print one target's pinned payloads as SPDX packages
    #[command(long_about = help::SBOM)]
    Sbom {
        /// the target
        #[arg(value_name = "target")]
        target: Option<String>,
    },
    /// print the findings of one scan for the target
    #[command(long_about = help::SCAP, after_long_help = help::SCAP_NOTES)]
    Scap {
        #[command(subcommand)]
        sub: Option<ScapWhat>,
        /// the ARF report the scan wrote
        #[arg(value_name = "arf.xml")]
        arf: Option<String>,
        /// the target; the image's own target if absent
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// SCAP content; the file `scap content` names by default
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
        /// the file that holds the previous scan's pass set
        #[arg(long, value_name = "file")]
        baseline: Option<PathBuf>,
        /// a scan of the bare base to compare against
        #[arg(long = "base-scan", value_name = "file")]
        base_scan: Option<PathBuf>,
    },
    /// download one payload, verify it and place it
    #[command(long_about = help::FETCH)]
    Fetch {
        /// the payload kind: `file`, `tree`, `bin`, `rpm` or `deb`
        #[arg(value_name = "what", required = true)]
        what: Option<String>,
        /// the URL to download
        #[arg(value_name = "url", required = true)]
        url: Option<String>,
        /// the expected SHA-256 of the download
        #[arg(value_name = "sha256", required = true)]
        sha256: Option<String>,
        /// the destination that the payload kind writes to
        #[arg(value_name = "target")]
        target: Option<String>,
        /// extra arguments for the payload kind
        #[arg(num_args(0..), value_name = "extra")]
        extra: Vec<String>,
    },
    /// print the registry namespace or a full image reference
    Registry {
        #[command(subcommand)]
        what: Option<RegistryWhat>,
    },
    /// print the install recipe that the repository answers
    #[command(long_about = help::RECIPE, after_long_help = help::RECIPE_NOTES)]
    Recipe {
        /// the target; the image's own target if absent
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// the tag the reference publishes under
        #[arg(long, value_name = "tag")]
        tag: Vec<String>,
        /// the local image to install in place of the published reference
        #[arg(long, value_name = "ref")]
        image: Vec<String>,
    },
    /// write the build record that an image carries
    #[command(long_about = help::BUILD_RECORD)]
    BuildRecord,
    /// run every check that a built image must pass
    #[command(long_about = help::VALIDATE_IMAGE)]
    ValidateImage,
}

#[derive(Subcommand)]
pub enum CreateWhat {
    /// write a repository and its first image
    #[command(long_about = help::CREATE_REPO, after_long_help = help::CREATE_REPO_NOTES)]
    Repo {
        /// the repository directory name
        #[arg(value_name = "name")]
        name: Option<String>,
        /// the repository host; `github.com` by default, and with `--owner` it forms `base-url`
        #[arg(long, value_name = "domain")]
        host: Option<String>,
        /// the account or organisation that owns the repository; with `--host` it forms `base-url`
        #[arg(long, value_name = "name")]
        owner: Option<String>,
        /// also write a first image with this name
        #[arg(long, value_name = "name")]
        image: Vec<String>,
        /// the base image reference for the first image
        #[arg(long, value_name = "ref")]
        base: Option<String>,
    },
    /// put a directory under git control
    #[command(long_about = help::CREATE_GIT, after_long_help = help::CREATE_GIT_NOTES)]
    Git,
    /// add an image and choose its base
    #[command(long_about = help::CREATE_IMAGE, after_long_help = help::CREATE_IMAGE_NOTES)]
    Image {
        /// the image name
        #[arg(value_name = "name")]
        name: Option<String>,
        /// the account or organisation for the seeded home URL; ignored when buildc.kdl declares base-url
        #[arg(long, value_name = "name")]
        owner: Option<String>,
        /// a bootc image reference, catalogued or not; skips the base picker
        #[arg(long, value_name = "ref")]
        base: Option<String>,
    },
    /// write a new component in components/ or inline in a component's body
    #[command(long_about = help::CREATE_COMPONENT, after_long_help = help::CREATE_COMPONENT_NOTES)]
    Component {
        /// the component name or path
        #[arg(value_name = "name")]
        name: Option<String>,
        /// a build whose component lists the component; repeatable
        #[arg(long, value_name = "name")]
        build: Vec<String>,
        /// a local component whose body holds an inline definition
        #[arg(long = "in", value_name = "component")]
        inside: Option<String>,
        /// one more manifest line, such as `provides=browser`; repeatable
        #[arg(long, value_name = "verb=value")]
        with: Vec<String>,
        /// write the component as a block inside another component's body
        #[arg(long)]
        inline: bool,
    },
    /// generate a key that a component declares
    #[command(long_about = help::CREATE_KEY, after_long_help = help::CREATE_KEY_NOTES)]
    Key {
        /// the kind of key that a component declares
        #[arg(value_name = "kind")]
        kind: Option<String>,
        /// the component that declares the key
        #[arg(long, value_name = "name")]
        component: Option<String>,
        /// the common name of a generated certificate
        #[arg(long, value_name = "name")]
        cn: Option<String>,
    },
    /// copy the scripts that buildc supplies into scripts/
    #[command(long_about = help::CREATE_SCRIPTS, after_long_help = help::CREATE_SCRIPTS_NOTES)]
    Scripts {
        /// the scripts to keep
        #[arg(value_name = "name")]
        names: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum UpdateWhat {
    /// move one remote component to the latest commit of its library
    #[command(long_about = help::UPDATE_COMPONENT)]
    Component {
        /// the component's path; asked for when none is given
        #[arg(value_name = "path")]
        path: Option<String>,
    },
    /// move one enabled plugin to the latest commit of its library, with its image digests
    #[command(long_about = help::UPDATE_PLUGIN, after_long_help = help::UPDATE_PLUGIN_NOTES)]
    Plugin {
        /// the plugin's name; asked for when none is given
        #[arg(value_name = "name")]
        name: Option<String>,
        /// agree without a terminal to the access that the moved plugin asks for
        #[arg(long)]
        agree: bool,
    },
    /// replace this buildc and its assets with the latest release
    #[command(long_about = help::UPDATE_BUILDC, after_long_help = help::UPDATE_BUILDC_NOTES)]
    Buildc,
}

#[derive(Subcommand)]
pub enum AddWhat {
    /// add package names to a component, or write a new package group
    #[command(
        long_about = help::ADD_PACKAGE,
        after_long_help = help::ADD_PACKAGE_NOTES
    )]
    Package {
        /// the package names to add; asked for when none is given
        #[arg(value_name = "name")]
        names: Vec<String>,
        /// the group path that receives the names; a new path writes a group
        #[arg(long, value_name = "path")]
        component: Option<String>,
        /// a build whose component gets an inline copy; repeatable
        #[arg(long, value_name = "name")]
        build: Vec<String>,
    },
    /// add a reference to a library component to local components
    #[command(
        long_about = help::ADD_COMPONENT,
        after_long_help = help::ADD_COMPONENT_NOTES
    )]
    Component {
        /// the component path; repeatable
        #[arg(value_name = "path")]
        paths: Vec<String>,
        /// a local component that lists the reference; repeatable
        #[arg(long = "in", value_name = "component")]
        inside: Vec<String>,
        /// the library to read the component from
        #[arg(long, value_name = "name")]
        library: Option<String>,
        /// a tag or commit that fixes the component; one path only
        #[arg(long, value_name = "pin")]
        pin: Option<String>,
        /// add the providers that the components require, preferring the named one; repeatable
        #[arg(long, value_name = "provider", num_args = 0..=1, default_missing_value = "")]
        dependencies: Vec<String>,
    },
    /// enable a plugin from a declared library
    #[command(long_about = help::ADD_PLUGIN, after_long_help = help::ADD_PLUGIN_NOTES)]
    Plugin {
        /// the plugin's name; asked for when none is given
        #[arg(value_name = "name")]
        name: Option<String>,
        /// the library to read the plugin from
        #[arg(long, value_name = "name")]
        library: Option<String>,
        /// agree to the plugin's access without a terminal
        #[arg(long)]
        agree: bool,
    },
}

#[derive(Subcommand)]
pub enum CopyWhat {
    /// copy library components into a local library and point the references at the copies
    #[command(long_about = help::COPY_COMPONENT, after_long_help = help::COPY_COMPONENT_NOTES)]
    Component {
        /// the component as `<library>/<path>`, or its path with `--from`; repeatable
        #[arg(value_name = "path")]
        paths: Vec<String>,
        /// the library to copy from
        #[arg(long, value_name = "library")]
        from: Option<String>,
        /// the build whose commit each copy reads; with no path, every remote component the build reads
        #[arg(long, value_name = "name")]
        build: Option<String>,
    },
    /// copy a plugin into a local library and point its node at the copy
    #[command(long_about = help::COPY_PLUGIN)]
    Plugin {
        /// the plugin's name; asked for when none is given
        #[arg(value_name = "name")]
        name: Option<String>,
        /// the library to copy from
        #[arg(long, value_name = "library")]
        from: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum SetWhat {
    /// choose the CI workflows the repository generates
    #[command(long_about = help::SET_WORKFLOWS, after_long_help = help::SET_WORKFLOWS_NOTES)]
    Workflows {
        /// the workflow whose triggers or builds are set; a picker over every workflow if absent
        #[arg(value_name = "workflow")]
        workflow: Option<String>,
        /// a trigger that replaces the workflow's triggers: `push`, `pr`, `schedule` or `tag=<pattern>`; repeatable
        #[arg(long, value_name = "trigger", requires = "workflow")]
        on: Vec<String>,
        /// a build the workflow runs for, in place of its builds; repeatable
        #[arg(long, value_name = "name", requires = "workflow")]
        builds: Vec<String>,
    },
    /// choose the pipelines and fragments the repository runs
    #[command(long_about = help::SET_PIPELINES, after_long_help = help::SET_PIPELINES_NOTES)]
    Pipelines,
    /// add a component library to the repository
    #[command(long_about = help::SET_LIBRARY, after_long_help = help::SET_LIBRARY_NOTES)]
    Library {
        /// a default library to add, or the name of the library at `--source`
        #[arg(value_name = "name")]
        name: Option<String>,
        /// a library's HTTPS Git URL or path
        #[arg(long, value_name = "url or path")]
        source: Option<String>,
    },
    /// choose the benchmark profile an image is measured against
    #[command(long_about = help::SET_CONFORMS, after_long_help = help::SET_CONFORMS_NOTES)]
    Conforms {
        /// the image; the only image if absent, otherwise a picker
        #[arg(value_name = "image")]
        image: Option<String>,
        /// The SCAP content to choose the profile from. By default the command reads the installed copy of the content that the base names.
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
    },
    /// choose the benchmark rules that a component claims
    #[command(long_about = help::SET_CLAIMS, after_long_help = help::SET_CLAIMS_NOTES)]
    Claims {
        /// the component whose claims are written
        #[arg(value_name = "component")]
        component: Option<String>,
        /// The SCAP content to read the rules from. By default the command reads the installed copy of the content that the base names in each build that builds the component. The option is required when no build builds the component or the builds name different content.
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
    },
    /// record an existing key instead of generating one
    #[command(long_about = help::SET_KEY, after_long_help = help::SET_KEY_NOTES)]
    Key {
        /// the kind of key that a component declares
        #[arg(value_name = "kind")]
        kind: Option<String>,
        /// the component that declares the key
        #[arg(long, value_name = "name")]
        component: Option<String>,
        /// the file that holds the public half
        #[arg(long, value_name = "path")]
        from: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum VmWhat {
    /// make the disk for the target
    Build {
        /// the disk type: `qcow2`, `raw` or `iso`
        #[arg(value_name = "type")]
        kind: Option<String>,
        #[command(flatten)]
        disk: Disk,
    },
    /// boot that disk under qemu and build it if missing
    Run {
        /// the disk type: `qcow2`, `raw` or `iso`
        #[arg(value_name = "type")]
        kind: Option<String>,
        #[command(flatten)]
        disk: Disk,
    },
    /// boot the disk with systemd-vmspawn
    Spawn {
        /// the disk type: `qcow2` or `raw`
        #[arg(value_name = "type")]
        kind: Option<String>,
        #[command(flatten)]
        disk: Disk,
    },
}

#[derive(Subcommand)]
pub enum MediaWhat {
    /// assemble the installer media for the target
    Build {
        #[command(flatten)]
        disk: Disk,
    },
    /// boot that media under qemu and build it if missing
    Run {
        #[command(flatten)]
        disk: Disk,
    },
}

#[derive(clap::Args)]
pub struct Disk {
    #[arg(long, value_name = "target")]
    target: Option<String>,
    #[arg(long, value_name = "ref")]
    image: Vec<String>,
    #[arg(long, value_name = "tag")]
    tag: Vec<String>,
    #[arg(long, value_name = "size")]
    ram: Option<String>,
    #[arg(long)]
    rebuild: bool,
}

#[derive(Subcommand)]
pub enum ScapWhat {
    /// print the datastream that the target is measured with
    #[command(long_about = help::SCAP_CONTENT)]
    Content {
        /// the target; the image's own target if absent
        #[arg(long, value_name = "target")]
        target: Option<String>,
    },
    /// print the XCCDF tailoring that a scan runs
    #[command(long_about = help::SCAP_TAILORING, after_long_help = help::SCAP_TAILORING_NOTES)]
    Tailoring {
        /// the target; the image's own target if absent
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// SCAP content; the file `scap content` names by default
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
    },
    /// print the rule name for each benchmark number
    Rules {
        /// SCAP content; the file `scap content` names by default
        #[arg(long, value_name = "file")]
        datastream: Option<PathBuf>,
        /// a benchmark rule number
        #[arg(num_args(0..), value_name = "number")]
        number: Vec<String>,
    },
}

#[derive(Subcommand)]
pub enum RegistryWhat {
    /// print the registry namespace that images publish to
    #[command(long_about = help::REGISTRY_NAMESPACE)]
    Namespace,
    /// print the full reference that one target publishes under
    #[command(long_about = help::REGISTRY_REF)]
    Ref {
        /// the target; the image's own target if absent
        #[arg(long, value_name = "target")]
        target: Option<String>,
        /// the tag the reference publishes under
        #[arg(long, value_name = "tag")]
        tag: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub struct Row {
    pub verb: Verb,
    pub path: String,
    pub label: String,
    pub about: String,
}

fn surface(path: &str) -> Option<&'static Place> {
    SURFACE.iter().find(|place| place.words == path)
}

fn place(path: &str) -> &'static Place {
    surface(path).unwrap_or_else(|| panic!("`{path}` has no place row"))
}

pub fn is_word(word: &str) -> bool {
    SURFACE
        .iter()
        .any(|place| place.words.split(' ').next() == Some(word))
}

pub fn verb(path: &str) -> Option<Verb> {
    surface(path).map(|place| place.verb)
}

pub fn on_host(verb: Verb) -> bool {
    SURFACE
        .iter()
        .find(|place| place.verb == verb)
        .is_some_and(|place| place.runs == Runs::RepoOrImage)
}

fn levels(matches: &ArgMatches) -> Vec<&ArgMatches> {
    let mut levels = vec![matches];
    let mut at = matches;
    while let Some((_, sub)) = at.subcommand() {
        levels.push(sub);
        at = sub;
    }
    levels
}

/// A flag that the user gave to a parent command reaches the noun below that command.
/// If the noun parsed the flag as well, then the noun's value wins.
pub fn flag<T: Clone + Send + Sync + 'static>(matches: &ArgMatches, id: &str) -> Option<T> {
    levels(matches)
        .into_iter()
        .rev()
        .find_map(|at| at.try_get_one::<T>(id).ok().flatten().cloned())
}

pub fn flag_all<T: Clone + Send + Sync + 'static>(matches: &ArgMatches, id: &str) -> Vec<T> {
    levels(matches)
        .into_iter()
        .rev()
        .find_map(|at| {
            at.try_get_many::<T>(id)
                .ok()
                .flatten()
                .map(|values| values.cloned().collect())
        })
        .unwrap_or_default()
}

pub fn ignored(matches: &ArgMatches) -> Vec<String> {
    let tree = Cli::command();
    let mut commands: Vec<&clap::Command> = vec![&tree];
    let mut at = matches;
    while let Some((name, sub)) = at.subcommand() {
        let Some(next) = commands
            .last()
            .expect("a command was just pushed")
            .get_subcommands()
            .find(|command| command.get_name() == name)
        else {
            break;
        };
        commands.push(next);
        at = sub;
    }
    let levels = levels(matches);
    let Some((leaf, above)) = commands.split_last() else {
        return Vec::new();
    };
    let mut ignored = Vec::new();
    for (command, at) in above.iter().zip(levels.iter()) {
        for arg in command.get_arguments() {
            if arg.is_global_set() {
                continue;
            }
            let id = arg.get_id().as_str();
            if leaf.get_arguments().any(|own| own.get_id().as_str() == id) {
                continue;
            }
            // clap reports the default of a flag as a present value. Only a value from the command line was typed by the user.
            if at.value_source(id) == Some(clap::parser::ValueSource::CommandLine) {
                ignored.push(id.replace('_', "-"));
            }
        }
    }
    ignored
}

fn placeholder(arg: &clap::Arg) -> String {
    let name = arg
        .get_value_names()
        .and_then(|names| names.first())
        .map_or_else(
            || arg.get_id().to_string(),
            |name| name.to_string().to_lowercase(),
        );
    let many = arg
        .get_num_args()
        .is_some_and(|range| range.max_values() > 1);
    let shaped = match arg.is_required_set() {
        true => format!("<{name}>"),
        false => format!("[{name}]"),
    };
    format!("{shaped}{}", if many { "..." } else { "" })
}

fn label(path: &str, command: &clap::Command) -> String {
    let mut label = path.to_string();
    for arg in command.get_positionals() {
        label.push(' ');
        label.push_str(&placeholder(arg));
    }
    label
}

fn collect(command: &clap::Command, prefix: &str, rows: &mut Vec<Row>) {
    for sub in command.get_subcommands() {
        let path = match prefix.is_empty() {
            true => sub.get_name().to_string(),
            false => format!("{prefix} {}", sub.get_name()),
        };
        let nested = sub.has_subcommands();
        if nested {
            collect(sub, &path, rows);
        }
        // A parent with arguments of its own also runs alone, as update --all does.
        if !nested || sub.get_arguments().any(|arg| !arg.is_global_set()) {
            rows.push(Row {
                verb: place(&path).verb,
                label: label(&path, sub),
                about: sub
                    .get_about()
                    .map(|about| about.to_string())
                    .unwrap_or_default(),
                path,
            });
        }
    }
}

fn leaves() -> Vec<Row> {
    let mut rows = Vec::new();
    collect(&Cli::command(), "", &mut rows);
    rows
}

pub fn rows(word: Option<&str>) -> Vec<Row> {
    let leaves = leaves();
    match word {
        Some(word) => {
            let prefix = format!("{word} ");
            leaves
                .into_iter()
                .filter(|row| row.path.starts_with(&prefix))
                .collect()
        }
        None => leaves.into_iter().filter(|row| shown(&row.path)).collect(),
    }
}

pub fn runs_in(path: &str, here: &Context) -> bool {
    matches!(
        (runs(path), here),
        (Runs::Anywhere, _) | (_, Context::Repo(_)) | (Runs::RepoOrImage, Context::Host)
    )
}

/// A heading holds `None` in the row list so that an index picks the same entry in both lists.
pub fn choices(rows: &[Row], here: &Context) -> (Vec<Option<Row>>, Vec<Choice>) {
    let runs: Vec<Row> = rows
        .iter()
        .filter(|row| runs_in(&row.path, here))
        .cloned()
        .collect();
    let groups = grouped(&runs);
    let headed = groups.len() > 1;
    let mut kept = Vec::new();
    let mut drawn = Vec::new();
    for (topic, rows) in groups {
        if headed {
            kept.push(None);
            drawn.push(Choice::new(topic.heading(), "").heading());
        }
        for row in rows {
            kept.push(Some(row.clone()));
            drawn.push(Choice::new(row.label.clone(), row.about.clone()));
        }
    }
    (kept, drawn)
}

const INTRO: &str = "\
# The `buildc` CLI

`buildc` is the one tool that manages a bootc image repository. The user describes each image \
in KDL files, and `buildc` turns those files into the Containerfiles and the CI workflows that \
build the image. `buildc` works out the component order, the options, the names and the tags in \
one place, so the build scripts hold no logic of their own and the user can see what goes \
into each image.

## Where it runs

`buildc` runs in three places:

- On the user's machine, it scaffolds the repository and its images, components and keys. It \
checks the KDL files, writes the build files, and builds and boots an image.
- In CI, the generated workflows call it to write the build files, build and publish each \
image, and scan it.
- Inside a build, the generated Containerfile calls it to write the image identity, record \
what the build resolved and check the finished image. A component script can call `buildc fetch` \
to download a payload and check it against its hash.

";

fn link(verb: Verb) -> Option<String> {
    verb.schema().map(|(label, area, at)| match at {
        "" => format!("[{label}](schema/{})", area.file()),
        at => format!("[{label}](schema/{}#{at})", area.file()),
    })
}

pub fn schema_links() -> Vec<(String, String)> {
    leaves()
        .into_iter()
        .filter_map(|row| link(row.verb).map(|link| (row.path, link)))
        .collect()
}

pub fn overview() -> String {
    let mut out = String::from(INTRO);
    globals(&mut out);
    out.push_str("## Commands\n\n");
    for (topic, rows) in grouped(&leaves()) {
        let _ = write!(
            out,
            "### {}\n\n| Command | Description | Schema |\n| --- | --- | --- |\n",
            topic.heading()
        );
        if topic == Topic::Tool {
            out.push_str(
                "| [`buildc`](#buildc) | open a picker of the commands that run here, or list them \
                 where no terminal is watching |  |\n",
            );
        }
        for row in rows {
            let anchor = format!("buildc-{}", row.path.replace(' ', "-"));
            let schema = link(row.verb).unwrap_or_default();
            let _ = writeln!(
                out,
                "| [`buildc {}`](#{anchor}) | {} | {schema} |",
                row.label, row.about
            );
        }
        out.push('\n');
    }
    out
}

fn globals(out: &mut String) {
    out.push_str(
        "## Global options\n\nEvery command takes these options, before or after its own \
         words. [`buildc`](#buildc) says how a command asks for an answer, and what `--no-tui` \
         changes.\n\n| Option | Description |\n| --- | --- |\n",
    );
    for arg in Cli::command()
        .get_arguments()
        .filter(|arg| arg.is_global_set())
    {
        let long = arg.get_long().expect("a global flag has a long name");
        let value = match (arg.get_action().takes_values(), arg.get_value_names()) {
            (true, Some(names)) => format!(" <{}>", names.join("> <")),
            _ => String::new(),
        };
        let help = arg.get_help().map(ToString::to_string).unwrap_or_default();
        let _ = writeln!(out, "| `--{long}{value}` | {help} |");
    }
    out.push('\n');
}

pub fn takes(word: &str) -> String {
    let tree = Cli::command();
    let Some(command) = tree
        .get_subcommands()
        .find(|command| command.get_name() == word)
    else {
        return String::new();
    };
    let quoted: Vec<String> = command
        .get_subcommands()
        .map(|sub| format!("`{}`", label(sub.get_name(), sub)))
        .collect();
    join_or(&quoted)
}

fn join_or(quoted: &[String]) -> String {
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

pub fn host_labels() -> Vec<String> {
    leaves()
        .into_iter()
        .filter(|row| on_host(row.verb))
        .map(|row| row.label)
        .collect()
}

#[derive(Debug, PartialEq)]
pub enum Context {
    Repo(PathBuf),
    /// The user gave no `--root`.
    /// No buildc.kdl is in the working directory or above it.
    /// The baked build manifest is present.
    Host,
    Loose,
}

impl Context {
    pub fn of(root: Option<&Path>) -> Self {
        if let Some(root) = root {
            return Self::Repo(root.to_path_buf());
        }
        let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        if let Some(found) = crate::find_root(&here) {
            let up = here.strip_prefix(&found).map(|d| d.components().count());
            return Self::Repo(match up {
                Ok(0) => PathBuf::from("."),
                Ok(up) => (0..up).map(|_| "..").collect(),
                Err(_) => found,
            });
        }
        match Path::new(crate::provenance::build::MANIFEST).is_file() {
            true => Self::Host,
            false => Self::Loose,
        }
    }
}

const HEAD: &str = "usage: buildc [--root <dir>] <command>\n";

const RULE: &str = "\
Every answer a command may ask for has a matching flag. What no flag gave is
asked for, and `--no-tui` asks nothing. An unattended question uses its default
or fails and names the flag when it has no default.

docs/cli.md is the reference. Data goes to stdout and diagnostics to
stderr; exit 1 is the invocation, exit 2 the repository.
";

fn runs(path: &str) -> Runs {
    place(path).runs
}

pub fn topic(path: &str) -> Topic {
    place(path).topic
}

pub fn grouped(rows: &[Row]) -> Vec<(Topic, Vec<&Row>)> {
    TOPICS
        .iter()
        .map(|&at| {
            (
                at,
                rows.iter()
                    .filter(|row| topic(&row.path) == at)
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect()
}

fn shown(path: &str) -> bool {
    place(path).listed
}

fn plugins(root: &Path) -> String {
    let (list, _) = crate::model::image::List::load(root);
    let rows = crate::plugin::command::listed(&list.plugins);
    let width = rows.iter().map(|(label, _)| label.len()).max().unwrap_or(0);
    match rows.is_empty() {
        true => String::new(),
        false => format!(
            "commands of the enabled plugins:\n{}\n",
            rows.iter()
                .map(|(label, about)| format!("  {label:width$}  {about}\n"))
                .collect::<String>()
        ),
    }
}

pub fn usage(here: &Context) -> String {
    let rows = leaves();
    let kept: Vec<&Row> = rows.iter().filter(|row| shown(&row.path)).collect();
    let width = kept.iter().map(|row| row.label.len()).max().unwrap_or(0);
    let block = |keep: &dyn Fn(&str) -> bool| -> String {
        let rows: Vec<Row> = kept
            .iter()
            .filter(|row| keep(&row.path))
            .map(|row| (*row).clone())
            .collect();
        grouped(&rows)
            .iter()
            .map(|(topic, rows)| {
                let lines: String = rows
                    .iter()
                    .map(|row| format!("  {:width$}  {}\n", row.label, row.about))
                    .collect();
                format!("{}:\n{lines}", topic.heading().to_lowercase())
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let anywhere = block(&|path| runs(path) == Runs::Anywhere);
    let repo = |host: bool| {
        block(&move |path| runs(path) == if host { Runs::RepoOrImage } else { Runs::Repo })
    };
    match here {
        Context::Repo(root) => format!("{HEAD}\n{}\n{}{RULE}", block(&|_| true), plugins(root)),
        Context::Host => format!(
            "{HEAD}\n{anywhere}\nthis is a buildc image, and it answers these about itself:\n\n\
             {}\nthese read the source tree, and there is none here:\n\n{}\n{RULE}",
            repo(true),
            repo(false),
        ),
        Context::Loose => format!(
            "{HEAD}\n{anywhere}\nthese need a repository, and there is none here or above:\n\n\
             {}\n{RULE}",
            block(&|path| runs(path) != Runs::Anywhere)
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Plan,
    Check,
    Generate,
    Verify,
    Section,
    Graph,
    GraphJson,
    Summary,
    Sbom,
    Why,
    WhyJson,
    Coverage,
    CoverageJson,
}

pub enum Arg {
    Image,
    Target,
    Component,
}

impl Command {
    pub fn arg(self) -> Option<Arg> {
        match self {
            Self::Plan
            | Self::Check
            | Self::Generate
            | Self::Verify
            | Self::Graph
            | Self::GraphJson => None,
            Self::Section | Self::Coverage | Self::CoverageJson => Some(Arg::Image),
            Self::Summary | Self::Sbom => Some(Arg::Target),
            Self::Why | Self::WhyJson => Some(Arg::Component),
        }
    }
}

impl Verb {
    pub fn reads(self) -> Option<Command> {
        Some(match self {
            Self::Plan => Command::Plan,
            Self::Check => Command::Check,
            Self::Generate => Command::Generate,
            Self::Verify => Command::Verify,
            Self::Section => Command::Section,
            Self::Graph => Command::Graph,
            Self::Summary => Command::Summary,
            Self::Sbom => Command::Sbom,
            Self::Why => Command::Why,
            Self::Coverage => Command::Coverage,
            Self::Update
            | Self::UpdateComponent
            | Self::UpdatePlugin
            | Self::UpdateBuildc
            | Self::CreateRepo
            | Self::CreateGit
            | Self::CreateImage
            | Self::CreateModule
            | Self::CreateKey
            | Self::CreateScripts
            | Self::AddPackage
            | Self::AddComponent
            | Self::AddPlugin
            | Self::CopyComponent
            | Self::CopyPlugin
            | Self::SetWorkflows
            | Self::SetPipelines
            | Self::SetLibrary
            | Self::SetConforms
            | Self::SetClaims
            | Self::SetKey
            | Self::Build
            | Self::Push
            | Self::Promote
            | Self::VmBuild
            | Self::VmRun
            | Self::VmSpawn
            | Self::MediaBuild
            | Self::MediaRun
            | Self::Scap
            | Self::ScapContent
            | Self::ScapRules
            | Self::ScapTailoring
            | Self::RegistryNamespace
            | Self::RegistryRef
            | Self::Recipe
            | Self::BuildRecord
            | Self::Fetch
            | Self::ValidateImage
            | Self::Validate
            | Self::Attribute => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    fn paths() -> Vec<String> {
        leaves().into_iter().map(|row| row.path).collect()
    }

    #[test]
    fn every_command_path_has_one_row_and_every_row_names_a_leaf() {
        let tree = paths();
        let mut rows: Vec<&str> = SURFACE.iter().map(|place| place.words).collect();
        rows.sort_unstable();
        rows.dedup();
        assert_eq!(rows.len(), SURFACE.len(), "a path has two rows");
        let mut sorted = tree.clone();
        sorted.sort();
        assert_eq!(sorted, rows, "the tree and the place table disagree");
        assert_eq!(tree.len(), ALL.len(), "a verb has no path or two");
        for verb in ALL {
            assert_eq!(
                SURFACE.iter().filter(|place| place.verb == *verb).count(),
                1,
                "{verb:?} has no one row"
            );
        }
    }

    #[test]
    fn a_word_whose_forms_all_take_a_noun_has_no_verb_of_its_own() {
        for word in ["create", "copy", "registry", "set", "vm", "media"] {
            assert!(verb(word).is_none(), "{word}");
        }
        for word in ["scap", "fetch", "check", "build"] {
            assert!(verb(word).is_some(), "{word}");
        }
    }

    #[test]
    fn a_parent_flag_reaches_its_noun_at_either_spelling() {
        let matches = Cli::command()
            .try_get_matches_from(["buildc", "scap", "--target", "foo", "content"])
            .expect("a flag before the noun parses");
        assert_eq!(flag::<String>(&matches, "target").as_deref(), Some("foo"));

        let matches = Cli::command()
            .try_get_matches_from(["buildc", "scap", "rules", "--datastream", "x.xml", "1"])
            .expect("a noun takes its own flag");
        assert_eq!(
            flag::<PathBuf>(&matches, "datastream"),
            Some(PathBuf::from("x.xml"))
        );
    }

    #[test]
    fn a_flag_the_leaf_does_not_take_is_refused() {
        let matches = Cli::command()
            .try_get_matches_from(["buildc", "scap", "--datastream", "x.xml", "content"])
            .expect("the parent parses the flag");
        assert_eq!(ignored(&matches), ["datastream"]);

        let matches = Cli::command()
            .try_get_matches_from(["buildc", "scap", "--target", "foo", "content"])
            .expect("the leaf takes the flag");
        assert!(ignored(&matches).is_empty());
    }

    #[test]
    fn a_switch_reaches_only_the_command_that_reads_it() {
        Cli::command()
            .try_get_matches_from(["buildc", "build", "--cache-to"])
            .expect("build reads the cache switches");
        Cli::command()
            .try_get_matches_from(["buildc", "vm", "run", "--rebuild"])
            .expect("the vm nouns read the rebuild switch");
        let error = Cli::command()
            .try_get_matches_from(["buildc", "check", "--cache-to"])
            .expect_err("check does not read the cache switches");
        assert_eq!(error.kind(), ErrorKind::UnknownArgument);
    }

    #[test]
    fn add_component_reads_a_dependencies_value_on_either_side_of_the_path() {
        let parse = |words: &[&str]| {
            let matches = Cli::command()
                .try_get_matches_from(["buildc", "add", "component"].iter().chain(words))
                .expect("add component parses");
            let paths: Vec<String> = flag_all(&matches, "paths");
            let providers: Vec<String> = flag_all(&matches, "dependencies");
            (paths, providers)
        };
        let after = parse(&["desktop/kde", "--dependencies", "containers/podman"]);
        let before = parse(&["--dependencies", "containers/podman", "desktop/kde"]);
        let bare = parse(&["desktop/kde", "--dependencies"]);
        assert_eq!(
            after,
            (vec!["desktop/kde".into()], vec!["containers/podman".into()])
        );
        assert_eq!(before, after);
        assert_eq!(bare, (vec!["desktop/kde".into()], vec![String::new()]));
    }

    #[test]
    fn copy_component_takes_several_paths_a_library_and_a_build() {
        let matches = Cli::command()
            .try_get_matches_from([
                "buildc",
                "copy",
                "component",
                "browser",
                "editor",
                "--from",
                "stable",
                "--build",
                "ws",
            ])
            .expect("copy component parses");
        let paths: Vec<String> = flag_all(&matches, "paths");
        assert_eq!(paths, ["browser", "editor"]);
        assert_eq!(flag::<String>(&matches, "from").as_deref(), Some("stable"));
        assert_eq!(flag::<String>(&matches, "build").as_deref(), Some("ws"));
    }

    #[test]
    fn fetch_takes_its_three_positionals() {
        let matches = Cli::command()
            .try_get_matches_from(["buildc", "fetch", "file", "https://host/f", "abc", "/usr/f"])
            .expect("the in-build form parses");
        let fetch = matches
            .subcommand_matches("fetch")
            .expect("fetch is the word");
        assert_eq!(
            fetch.get_one::<String>("what").map(String::as_str),
            Some("file")
        );
        assert_eq!(
            fetch.get_one::<String>("target").map(String::as_str),
            Some("/usr/f")
        );
        let error = Cli::command()
            .try_get_matches_from(["buildc", "fetch", "file"])
            .expect_err("the bare form needs its url and sha256");
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn build_and_recipe_take_their_target_as_a_flag() {
        let matches = Cli::command()
            .try_get_matches_from(["buildc", "build", "--target", "foo"])
            .expect("the flag parses");
        assert_eq!(flag::<String>(&matches, "target").as_deref(), Some("foo"));

        let matches = Cli::command()
            .try_get_matches_from(["buildc", "build", "foo"])
            .expect("the argument parses");
        let (_, build) = matches.subcommand().expect("build was given");
        assert_eq!(
            build.get_one::<String>("target_arg").map(String::as_str),
            Some("foo")
        );

        Cli::command()
            .try_get_matches_from(["buildc", "recipe", "--target", "foo"])
            .expect("recipe takes the flag");
    }

    #[test]
    fn a_parent_flag_is_refused_on_a_noun_only_when_the_user_types_it() {
        let parsed = |words: &[&str]| {
            let matches = Cli::command()
                .try_get_matches_from(std::iter::once("buildc").chain(words.iter().copied()))
                .expect("the words parse");
            ignored(&matches)
        };
        assert_eq!(
            parsed(&["update", "component", "podman"]),
            Vec::<String>::new()
        );
        assert_eq!(parsed(&["update", "--all", "component", "podman"]), ["all"]);
        assert_eq!(
            parsed(&["update", "--agree", "plugin", "disk"]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_place_decides_what_runs_and_the_help_groups_by_it() {
        let repo = Context::Repo(".".into());
        for path in ["why", "check", "update", "update buildc"] {
            assert!(runs_in(path, &repo), "{path}");
        }
        assert!(runs_in("why", &Context::Host) && !runs_in("check", &Context::Host));
        assert!(runs_in("update buildc", &Context::Loose) && !runs_in("update", &Context::Loose));

        let (kept, drawn) = choices(&rows(None), &Context::Loose);
        assert!(kept
            .iter()
            .flatten()
            .all(|row| surface(&row.path).is_some_and(|place| place.runs == Runs::Anywhere)));
        assert_eq!(kept.len(), drawn.len());
        let (kept, _) = choices(&rows(None), &Context::Host);
        let verbs: Vec<Verb> = kept.iter().flatten().map(|row| row.verb).collect();
        assert!(verbs.contains(&Verb::Why) && !verbs.contains(&Verb::Check));

        let host = usage(&Context::Host);
        let (answers, rest) = host
            .split_once("these read the source tree")
            .expect("the host help groups what it can answer");
        assert!(answers.contains("  why [component]"), "{host}");
        assert!(!answers.contains("  check "), "{host}");
        assert!(rest.contains("  check "), "{host}");
        for row in rows(None) {
            for here in [Context::Repo(".".into()), Context::Host, Context::Loose] {
                assert!(usage(&here).contains(&row.label), "{}", row.label);
            }
        }
    }

    #[test]
    fn a_refusal_lists_the_tails_a_word_wanted() {
        assert_eq!(takes("registry"), "`namespace` or `ref`");
        assert_eq!(takes("copy"), "`component [path]...` or `plugin [name]`");
        assert!(takes("create").starts_with("`repo [name]`"));
    }

    #[test]
    fn every_schema_link_lands_on_an_anchor_its_page_holds() {
        for verb in ALL {
            let Some((label, area, at)) = verb.schema() else {
                continue;
            };
            let page = crate::emit::schema_md::page(area);
            assert!(
                at.is_empty() || page.contains(&format!("<a id=\"{at}\"></a>")),
                "{verb:?} links {label} to `{at}`, which {} does not hold",
                area.file()
            );
        }
    }

    #[test]
    fn the_picker_heads_each_topic_only_where_rows_span_several() {
        let repo = Context::Repo(".".into());
        let (_, drawn) = choices(&rows(None), &repo);
        let headings: Vec<&str> = drawn
            .iter()
            .filter(|choice| choice.heading)
            .map(|choice| choice.label.as_str())
            .collect();
        assert_eq!(headings.last(), Some(&"CLI tool"), "{headings:?}");
        assert!(headings.contains(&"Components"), "{headings:?}");
        let (_, drawn) = choices(&rows(Some("vm")), &repo);
        assert!(drawn.iter().all(|choice| !choice.heading));
    }

    #[test]
    fn the_picker_and_prompt_rows_come_from_the_tree() {
        let repo = Context::Repo(".".into());
        let (kept, drawn) = choices(&rows(Some("create")), &repo);
        assert_eq!(kept.len(), drawn.len());
        assert!(kept
            .iter()
            .flatten()
            .all(|row| row.path.starts_with("create ")));
        for (row, choice) in kept.iter().zip(&drawn) {
            assert_eq!(row.is_none(), choice.heading, "{}", choice.label);
            assert!(
                row.is_none() || !choice.detail.is_empty(),
                "{}",
                choice.label
            );
        }
        assert_eq!(
            host_labels(),
            [
                "why [component]",
                "plan",
                "summary [target]",
                "scap content",
                "scap rules [number]..."
            ]
        );
    }

    #[test]
    fn the_usage_in_a_repository_lists_the_commands_of_its_enabled_plugins() {
        let root =
            std::env::temp_dir().join(format!("buildc-usage-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        crate::init::put(
            &root.join("buildc.kdl"),
            "schema-version 1\nplugins {\n    disk\n}\n",
        )
        .unwrap();
        crate::init::put(
            &root.join("plugins/disk/plugin.kdl"),
            "schema-version 1\ndescription \"A\"\nversion \"0.1.0\"\nlicence \"MIT\"\n\
             commands {\n    command \"disk\" {\n        description \"Builds a disk\"\n    }\n}\n",
        )
        .unwrap();
        let said = usage(&Context::Repo(root.clone()));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(
            said.contains("commands of the enabled plugins:\n  disk  Builds a disk\n"),
            "{said}"
        );
    }
}
