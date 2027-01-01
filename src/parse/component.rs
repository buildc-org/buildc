use crate::diag::{Issue, Issues, Source, Span};
use crate::layout;
use crate::model::component::{
    Access, BaseFacts, Capability, Collect, Component, Contribution, Coverage, Decl, Declared,
    FileMode, Gate, Import, Key, Located, PackageGroup, Phase, Position, Refusal, Requirement,
    VerifyException,
};
use crate::model::image::{Entry, Image, List};
use crate::model::options::{Opt, OptType};
use crate::model::version::Version;
use crate::parse::disk::Disk;
use crate::parse::prop_span;
use crate::parse::schema::{check_doc, Arg, Kind, Node, Prop, Say, FILE_SCHEMA_VERSION};
use crate::parse::tree::{is_explicit_path, Props};
use crate::parse::{asset, boolean, check_capability, check_path, child, flag, int_prop, kids};
use crate::parse::{bool_arg, string_arg, string_args, syntax_issue};
use crate::parse::{names, options, prop, text, variable};
use crate::resolve::options as resolve_options;
use crate::runtime::{class_names, VERIFY_CLASSES};
use kdl::{KdlDocument, KdlNode};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const TOKEN_HELP: &str = "package names and repo IDs are emitted straight into the RUN line, so they are limited to letters, digits and . _ + : -, and a package name takes one = before its version; anything else belongs in component.sh, where it can be quoted deliberately";

/// A component secret reaches the image build as the file `/run/secrets/<id>` and never as an environment variable.
/// Its id may hold `.` and `-` because no process reads it as a variable name.
/// A leading `.` is refused because an id of `.` or `..` would turn `/run/secrets/<id>` into `/run/secrets` or `/run` itself.
fn secret_id(name: &str, node: &KdlNode, src: &Source, issues: &mut Issues) -> bool {
    let valid = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !valid {
        issues.push(
            Issue::new(format!("`{name}` is not a secret id"), src)
                .at(node.name().span(), "not a secret id")
                .help("a secret id holds letters, digits and `. _ -` and does not start with `.`"),
        );
    }
    valid
}

/// A plain path holds no character that a shell or a `--mount` option reads as syntax.
fn plain_path(path: &str) -> bool {
    path.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '+'))
}

fn bad_token(value: &str) -> Option<&'static str> {
    if value.is_empty() {
        return Some("is empty");
    }
    if value.starts_with('-') {
        return Some("starts with a dash");
    }
    if !value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._+:-".contains(c))
    {
        return Some("has a character that is not allowed");
    }
    None
}

pub(crate) fn bad_package(value: &str) -> Option<&'static str> {
    match value.split_once('=') {
        Some((_, "")) => Some("has no version after its `=`"),
        Some((name, version)) => bad_token(name).or_else(|| bad_token(version)),
        None => bad_token(value),
    }
}

fn version_prop(node: &KdlNode, name: &str, src: &Source, issues: &mut Issues) -> Option<Version> {
    let text = prop(node, name)?;
    match Version::parse(text) {
        Some(version) => Some(version),
        None => {
            issues.push(
                Issue::new(format!("`{text}` is not a dotted version"), src)
                    .at(prop_span(node, name).unwrap_or_default(), "not a version")
                    .help("write the version as numbers separated by dots, such as `2025.3`"),
            );
            None
        }
    }
}

fn package_prop(node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<String> {
    let text = prop(node, "package")?;
    match bad_token(text) {
        None => Some(text.to_string()),
        Some(why) => {
            issues.push(
                Issue::new(
                    format!("`{text}` is not a package name because it {why}"),
                    src,
                )
                .at(
                    prop_span(node, "package").unwrap_or_default(),
                    "not a package name",
                )
                .help("a package name takes letters, digits and . _ + : -. It does not start with a dash and holds no spaces."),
            );
            None
        }
    }
}

pub const BASE_IMAGE: &str = "base-image";

const GENERATORS: [&str; 3] = ["cosign", "openssl", "ssh-keygen"];

const BITS: u32 = 4096;

const KEY_SIZES: (i128, i128) = (2048, 16384);

const PRIORITIES: (i128, i128) = (0, 9999);

const NEEDED: Say = Say::new("a `key` needs `{}`", "incomplete", "");

const PRIORITY: Say = Say::new(
    "`priority` is a number from 0 to 9999",
    "not a priority",
    "it becomes the NNNN in the staged filename, so four digits is the whole range there is",
);

#[rustfmt::skip]
const KEY: Node = Node::new("key",
    "A key that `buildc create key` generates for this component.").about("A complete block provides the `<kind>-key` capability and ships the public half as a witness. The public file must exist under `keys/public/` at the path that `public` names.").example("\"secureboot\"")
    .arg(Arg::Str, Say::new("`key` needs a kind", "no kind given",
        "`key \"cosign\" { ... }`, the kind being what `buildc create key` names"))
    .unique(Say::new("key `{}` is declared twice", "already declared above", ""))
    .props(&[], Say::new("unknown key property `{}`", "not part of the schema",
        "a key carries its kind, and everything else as child nodes"))
    .children(&[
        Node::new("generator", "The generator that writes this key.").about("`openssl` needs a `profile`, and `bits` is its RSA key size. `cosign` and `ssh-keygen` take no profile.").example("\"openssl\" profile=\"module-signing\"")
            .arg(Arg::One(&GENERATORS), Say::new("`{}` is not a generator the tool has",
                "not a generator",
                "the generators are `cosign`, `openssl` and `ssh-keygen`; a manifest picks one \
                 of them by name"))
            .once("")
            .missing(NEEDED)
            .props(&[
                Prop { name: "profile", kind: Kind::One(&["module-signing", "pcr-signing", "tls-ca"]),
                    desc: "The purpose that the generator serves, if the generator has more than one purpose.",
                    say: Say::new("`profile` must be \"module-signing\", \"pcr-signing\" or \"tls-ca\"", "not a profile", ""),
                    missing: Say::NONE },
                Prop { name: "bits", kind: Kind::Int(KEY_SIZES.0, KEY_SIZES.1),
                    desc: "The RSA key size, which is 4096 by default.",
                    say: Say::new("`bits` is a number from 2048 to 16384", "not a key size", ""),
                    missing: Say::NONE },
            ], Say::new("unknown `generator` property `{}`", "not part of the schema",
                "`generator` accepts `profile` and `bits`")),
        Node::new("public",
            "Where the public half ships, which witnesses the `<kind>-key` capability of this \
             component.").about("The path is absolute and holds no `..` segment. The public file must exist under `keys/public/`, and a `pcr-signing` key takes PEM alone.").example("\"/usr/share/secureboot/sb_cert.der\" format=\"der\"")
            .arg(Arg::Str, Say::new("`public` needs an absolute path", "no path given", ""))
            .once("")
            .missing(NEEDED)
            .props(&[
                Prop { name: "format", kind: Kind::One(&["pem", "der"]),
                    desc: "The format of the public half, which is PEM by default.",
                    say: Say::new("`format` must be \"pem\" or \"der\"", "not a format", ""),
                    missing: Say::NONE },
            ], Say::new("unknown `public` property `{}`", "not part of the schema",
                "`public` accepts `format`")),
        Node::new("private", "The filename that the private half takes under `keys/private/`.").about("The value is a plain filename, so it carries no `/` and does not start with a dot. The scaffolded `.gitignore` keeps `keys/private/` out of the repository.").example("\"MOK.priv\"")
            .arg(Arg::Str, Say::new("`private` needs a filename", "no filename given", ""))
            .once("")
            .missing(NEEDED),
    ], Say::new("unknown node `{}` in a key", "not part of the schema",
        "a key holds `generator`, `public` and `private`"));

#[rustfmt::skip]
const REPO_SCRIPT: Node = Node::new("repo-script",
    "A repository script beyond the root `repo.sh`. It runs before the packages install.").about(DECLARED_ABOUT).example("\"deb/repo.sh\"")
    .arg(Arg::Str, Say::new("`repo-script` needs a path", "no path given", ""));

#[rustfmt::skip]
const PACKAGES_SCRIPT: Node = Node::new("packages-script",
    "A script beyond the root `packages.sh`. It runs after the declared packages install.").about(DECLARED_ABOUT).example("\"extra/packages.sh\"")
    .arg(Arg::Str, Say::new("`packages-script` needs a path", "no path given", ""));

#[rustfmt::skip]
const SCRIPT: Node = Node::new("script",
    "A script beyond the root `component.sh`. It runs in the component's layer.").about(DECLARED_ABOUT).example("\"rpm/component.sh\"")
    .arg(Arg::Str, Say::new("`script` needs a path", "no path given", ""));

#[rustfmt::skip]
const FILES: Node = Node::new("files",
    "A file tree beyond the root `files/`. The layer copies it onto the image after the root tree.").about(DECLARED_ABOUT).example("\"rpm/files\"")
    .arg(Arg::Str, Say::new("`files` needs a path", "no path given", ""));

#[rustfmt::skip]
const FINALIZE_SCRIPT: Node = Node::new("finalize-script",
    "A finalize hook beyond the root `finalize.sh`.").about(DECLARED_ABOUT).example("\"fedora/finalize.sh\"")
    .arg(Arg::Str, Say::new("`finalize-script` needs a path", "no path given", ""));

const DECLARED_ABOUT: &str = "The path is relative to the component directory and the component or one of its variants ships it. Declarations of one phase apply in the order that the manifest writes them. A gate can hold this node.";

const GATED: &[Node] = &[
    PACKAGES,
    PACKAGE_GROUPS,
    REQUIRES,
    AFTER,
    SATISFIES,
    REPO_SCRIPT,
    PACKAGES_SCRIPT,
    SCRIPT,
    FILES,
    FINALIZE_SCRIPT,
    crate::parse::tree::SEGMENT,
];

const EXCLUSIVE: &str = "exclusive";
const FALLBACK: &str = "fallback";

#[rustfmt::skip]
const PROVIDES_PROPS: &[Prop] = &[
    Prop { name: "witness", kind: Kind::Str,
        desc: "The absolute path in the finished image that witnesses the capability. \
            Without it, nothing witnesses the capability. \
            The build checks the path at the end of the component's layer. It checks the \
            path again at the end of each later component that runs a script or a \
            fragment. If a later component removes the file, then the build stops and \
            names that component. If the component ships a finalize hook, then the build \
            checks the path only after the finalize hooks. If any component in the image \
            `removes` the capability, then the build checks the path only once. A `tail` \
            fragment runs after every witness check.",
        say: Say::new("`witness` must be a string", "not a path", ""),
        missing: Say::NONE },
    Prop { name: "build-only", kind: Kind::Bool,
        desc: "Whether the `witness` exists only while the build runs.",
        say: Say::new("`build-only` takes #true or #false", "not a boolean", ""),
        missing: Say::NONE },
    Prop { name: "role", kind: Kind::One(&[EXCLUSIVE, FALLBACK]),
        desc: "What the component does if another component provides the capability too. \
            With `\"fallback\"`, it builds only if nothing else in the image provides the \
            capability. With `\"exclusive\"`, `buildc check` refuses a second provider. Without \
            `role`, both components build.",
        say: Say::new("`{}` is not a role", "not fallback or exclusive",
            "`role=\"fallback\"` or `role=\"exclusive\"`"),
        missing: Say::NONE },
    Prop { name: "version", kind: Kind::Str,
        desc: "The version that the base probe or the build measured for this capability.",
        say: Say::new("`version` must be a string, such as \"2025.3\"", "not a string", ""),
        missing: Say::NONE },
    Prop { name: "package", kind: Kind::Str,
        desc: "The package whose version measures this capability.",
        say: Say::new("`package` must be a package name", "not a package name", ""),
        missing: Say::NONE },
];

#[rustfmt::skip]
const PROVIDED: Node = Node::new("",
    "One capability in a `provides` block, which the node name names.").example("\"ssh\" witness=\"/usr/sbin/sshd\"")
    .arg(Arg::None, Say::new("`{}` is a second name on one line of the block", "one name per line",
        "give each name its own line"))
    .props(PROVIDES_PROPS, Say::new("unknown `provides` property `{}`", "not part of the schema",
        "a provided name accepts `witness`, `build-only`, `role`, `version` and `package`"))
    .children(&[], Say::new("a provided name holds no `{}`", "not part of the schema", ""));

#[rustfmt::skip]
const MIN: Prop = Prop { name: "min", kind: Kind::Str,
    desc: "The lowest version of the capability that satisfies this requirement.",
    say: Say::new("`min` must be a string, such as \"2025.3\"", "not a string", ""),
    missing: Say::NONE };

#[rustfmt::skip]
const PREFER: Prop = Prop { name: "prefer", kind: Kind::Str,
    desc: "The component that should provide this capability.",
    say: Say::new("`prefer` must be a component path, such as \"container-environment/runtime/podman\"", "not a component path", ""),
    missing: Say::NONE };

#[rustfmt::skip]
const CAPABILITY: Node = Node::new("",
    "One capability in the block, which the node name names.").example("\"kernel-devel\"")
    .arg(Arg::None, Say::new("`{}` is a second name on one line of the block", "one name per line",
        "give each name its own line"))
    .props(&[], Say::new("`{}` is not a property of a capability name", "not part of the schema",
        "a capability name in this block takes no properties"))
    .children(&[], Say::new("a capability name holds no `{}`", "not part of the schema", ""));

#[rustfmt::skip]
const REQUIRED: Node = Node::new("",
    "One capability in a `requires` block, which the node name names.").example("\"libostree\" min=\"2025.3\"")
    .arg(Arg::None, Say::new("`{}` is a second name on one line of the block", "one name per line",
        "give each name its own line"))
    .props(&[MIN, PREFER], Say::new("`{}` is not a `requires` property", "not part of the schema",
        "a required capability accepts `min` and `prefer`"))
    .children(&[], Say::new("a capability name holds no `{}`", "not part of the schema", ""));

#[rustfmt::skip]
const REQUIRES: Node = Node::new("requires",
    "The node names a capability that a component of the image must provide. It also orders the build.").about("A name is one or more lowercase segments joined by `/`. Each segment starts with a lowercase letter. `buildc check` fails when nothing in the image provides the name.").example("\"libostree\" min=\"2025.3\"")
    .arg(Arg::Names, Say::new("`{}` needs a capability name", "nothing named", ""))
    .props(&[MIN, PREFER], Say::new("`{}` is not a `requires` property", "not part of the schema",
        "`requires` accepts `min` and `prefer`; a component that chooses its provider \
         lists it in its body"))
    .children(&[REQUIRED], Say::NONE)
    .notes(&[
        "A `min` is opt-in. A requirement without one is satisfied by any provider. A \
         versioned requirement needs a provider that names the `package` whose version \
         measures the capability.",
        "A pinned base is checked before a build. It is refused when its recorded version \
         is below the minimum and when it records no version. A moving base is measured \
         in the build before the first component layer runs. The build stops when the \
         measured version is below the minimum.",
        "A component's own version is measured after its layer. `buildc validate-image` \
         checks the floor on it.",
    ]);

#[rustfmt::skip]
const AFTER: Node = Node::new("after",
    "A capability that this component builds after. The component does not require it.").about("The name orders the build only when something in the image provides it. A name with no provider is allowed and adds no order.").example("\"vfio\"")
    .arg(Arg::Names, Say::new("`{}` needs a capability name", "nothing named", ""))
    .props(&[], Say::new("`{}` is not an `after` property", "not part of the schema",
        "`after` takes capability names alone"))
    .children(&[CAPABILITY], Say::NONE);

#[rustfmt::skip]
const PACKAGES: Node = Node::new("packages", "The packages that this component installs.").about("A package name is a literal, or a string option reference that resolves to one. The resolved name takes letters, digits and `. _ + : -`, with at most one `=` before a version. The layer sources `/ctx/lib/packages.helper.sh` and calls its `install_packages` once for each batch. The build environment ships that file through `helpers`.").example("\"htop\" \"tmux\"")
    .arg(Arg::Names, Say::new("`packages` needs at least one name", "nothing to install",
        "`packages \"htop\" \"tmux\"`, or `on \"distro/fedora\" { packages \"vim-enhanced\" }` \
         where the names differ between distributions"))
    .props(&[
        Prop { name: "enablerepo", kind: Kind::Str,
            desc: "A repository that is enabled for this install only. The image needs an \
                enabled component that provides `build-environment/enablerepo`.",
            say: Say::NONE,
            missing: Say::NONE },
    ], Say::new("unknown `packages` property `{}`", "not part of the schema",
        "`packages` accepts `enablerepo`"))
    .children(&[PACKAGE], Say::NONE);

#[rustfmt::skip]
const PACKAGE: Node = Node::new("",
    "One name in the block, which the node name names.").example("\"htop\"")
    .arg(Arg::None, Say::new("`{}` is a second name on one line of the block", "one name per line",
        "give each name its own line"))
    .props(&[], Say::new("`{}` describes the whole batch, and this sits on one name", "on one name",
        "move it onto the block node, or write the name in its own `packages` node with it"))
    .children(&[], Say::new("a package name holds no `{}`", "not part of the schema", ""));

#[rustfmt::skip]
const PACKAGE_GROUPS: Node = Node::new("package-groups",
    "The package groups that this component installs.").about("The image needs an enabled component that provides `build-environment/package-groups`. The layer calls `install_groups` from `/ctx/lib/packages.helper.sh` once for each batch.").example("\"kde-desktop\"")
    .arg(Arg::Names, Say::new("`package-groups` needs at least one name", "nothing to install",
        "`package-groups \"kde-desktop\"`"))
    .props(&[
        Prop { name: "enablerepo", kind: Kind::Str,
            desc: "A repository that is enabled for this install only.",
            say: Say::NONE,
            missing: Say::NONE },
    ], Say::new("unknown `package-groups` property `{}`", "not part of the schema",
        "`package-groups` accepts `enablerepo`"))
    .children(&[PACKAGE], Say::NONE);

#[rustfmt::skip]
const SATISFIES: Node = Node::new("satisfies",
    "An audit declaration of the benchmarks and rules that this component claims to harden. `buildc` \
     records the claim and certifies nothing, and the scan checks it after the build.").about("Each child is one benchmark, and the child node name is the benchmark. Its string arguments are rule IDs, and a benchmark with none is refused.")
    .once("a component makes one claim set per gate; two blocks in one place split it")
    .children(BENCHMARKS, Say::NONE)
    .lists(&[
        ("`buildc generate` writes every claim into `generated/plan.json`. The compliance job in \
          `.github/workflows/image-build.yml` then:", &[
            "resolves each number to an XCCDF rule ID through the SSG datastream;",
            "scans the pushed image and compares each claim with the scan result;",
            "reports a number that maps to no rule as a failed declaration;",
            "reports a rule that the image fails as a false claim;",
            "reports a failed rule as a composition failure, if the overlay of another component \
             owns the final copy of a file that this component ships. `plan.json` carries \
             `overlay_overridden` for that case;",
            "skips a target whose components declare nothing, and says so;",
            "reads `.components[]` only and never `.skipped[]`, because a skipped component adds no \
             layer.",
        ]),
    ]);

#[rustfmt::skip]
pub(crate) const BENCHMARKS: &[Node] = &[
    Node::new("", "One benchmark, which the node name names, with the rule numbers that it covers. The set of benchmarks is open.").example("stig \"RHEL-09-232010\"")
        .arg(Arg::Strs, Say::new("`{}` has no rules listed", "nothing to cover", ""))
        .unique(Say::new("benchmark `{}` is declared twice", "already declared above", "")),
];

#[rustfmt::skip]
const ON_PROPS: &[Prop] = &[
    Prop { name: "absent", kind: Kind::Str,
        desc: "The capability whose absence applies the gate.",
        say: Say::new("`absent` must be a capability name", "not a capability name", ""),
        missing: Say::NONE },
];

#[rustfmt::skip]
const ON: Node = Node::new("on",
    "The declarations that the build takes only where the named capabilities are present, or where one is absent.").about("A capability is present for a component when the base, a component that the base imports or a component earlier in build order provides it. A component that builds between that provider and the gated component and removes the capability makes the capability absent. `on \"x\" \"y\"` applies when one of the named capabilities is present. `on absent=\"x\"` applies when `x` is absent. Every gate is read. A bad declaration is therefore reported even where the gate does not apply.").example("\"docker\"")
    .arg(Arg::Many(None), Say::new("`on` names capabilities and `{}` is not one", "not a capability name",
        "`on \"docker\" { packages \"docker-compose\" }`; one gate takes as many capabilities as \
         share the declaration"))
    .props(ON_PROPS, Say::new("`{}` is not an `on` property", "not part of the schema",
        "`on` takes capability names, or `absent=\"<capability>\"`"))
    .children(GATED, Say::new("`{}` is not gated", "not allowed in an `on` block",
        "an `on` block holds `packages`, `package-groups`, `requires`, `after`, \
         `satisfies`, the declared scripts and file trees, and component paths; everything else a \
         manifest declares applies everywhere"))
    .notes(&[
        "A declaration outside a gate applies wherever the component builds. A declaration \
         inside a gate applies where the gate does.",
        "`provides` stays outside a gate. A gate never changes what the component provides.",
        "A gate reads the capabilities present before the component builds. A provider that the \
         component brings in through its own imports never settles one of its gates. A capability \
         that a later component provides is absent.",
        "`buildc` settles every gate when it composes the image. The build holds only the \
         declarations that apply.",
    ]);

#[rustfmt::skip]
const BASE_BOOTLOADER: Node = Node::new("bootloader",
    "The bootloaders that an image on this base can install, with the default first.").about("Each name must be `grub2` or `systemd`, the two bootloaders the installer writes.").example("\"grub2\"")
    .arg(Arg::Strs, Say::new("`bootloader` needs a name", "no bootloader given",
        "`bootloader \"grub2\"`, or `bootloader \"grub2\" \"systemd\"` where the base \
         carries both"))
    .once("");

#[rustfmt::skip]
const BASE_SCAP_CONTENT: Node = Node::new("scap-content",
    "The SSG datastream file that remediates and measures an image on this base, and the pin it is fetched by.").about("The value is a bare filename. The `pin` child states the `url` and the `sha256` that the fetched datastream must match.").example("\"ssg-fedora-ds.xml\"")
    .arg(Arg::Str, Say::new("`scap-content` needs a filename", "no file given",
        "`scap-content \"ssg-cs10-ds.xml\"`, the datastream file the pin delivers"))
    .once("")
    .children(&[crate::provenance::evidence::PIN], Say::new("`scap-content` holds no `{}`", "not allowed in `scap-content`",
        "`scap-content` holds one `pin`, where the datastream comes from and what it hashes to"));

#[rustfmt::skip]
pub const COMPONENT: Node = Node::new("component",
    "A component declares what it builds on, what it needs and what it installs.").about("A component's name is its path. A directory that holds `component.kdl` is named by the directory and a `<name>.kdl` file is named by the file without `.kdl`. The directory `<name>/` holds the component's content wherever the manifest lives. A component that another component defines inline is named by the path that lists it. An image is a component that a build in `buildc.kdl` names.").scaffolds(&["schema-version", "description"])
    .children(&[
        FILE_SCHEMA_VERSION,
        Node::new("description", "One line that names the component in the resolved build summary. On a component that a build's tree reaches, it is also the OCI label `org.opencontainers.image.description`.").example("\"Traditional CLI utilities\"")
            .arg(Arg::Str, Say::new("`description` needs a string", "no description given", ""))
            .once(""),
        crate::parse::image::OCI_LABELS,
        crate::parse::image::CONFORMS,
        Node::new("targets",
            "The capabilities that this component works on. One of them must be present before the component builds. Omit `targets` to work on every base.").about("An image in which no named capability is present before the component reports the component as unsupported.").example("\"distro/fedora\" \"distro/debian\"")
            .arg(Arg::Strs, Say::new("`{}` needs at least one capability", "nothing named",
                "`targets \"rpm\"`, one name for each capability the component works on"))
            .props(&[], Say::new("`{}` is not a `targets` property", "not part of the schema",
                "`targets` takes capability names alone")),
        Node::new("hidden", "Omits this component from component pickers; the component still builds.").about("An explicit path still selects it. A picker omits it until `h` reveals it, or `H` where the picker filters text with `h`.").example("#true")
            .arg(Arg::Bool, Say::new("`hidden` takes #true or #false", "not a boolean",
                "`hidden #true` keeps the component out of component pickers"))
            .once(""),

        Node::new("provides", "A capability that this component provides for the components that require it.").about("A name is one or more lowercase segments joined by `/`. Each segment starts with a lowercase letter. `base-image` is provided by a `base` node. A manifest cannot declare it. A provided name also counts as each name above it. `provides \"build-environment/dnf\"` meets `requires \"build-environment\"`, `targets \"build-environment\"` and `on \"build-environment\"`. A component provides a name below another name only where it supplies that capability too.").example("\"flatpak\"")
            .arg(Arg::Names, Say::new("`{}` needs a capability name", "nothing named", ""))
            .props(PROVIDES_PROPS, Say::new("unknown `provides` property `{}`", "not part of the schema",
                "`provides` accepts `witness`, `build-only`, `role`, `version` and `package`"))
            .children(&[PROVIDED], Say::NONE)
            .notes(&[
                "The build checks the finished image for the witness file.",
                "A `provides` without `witness`, such as `rechunking`, has no witness. \
                 `buildc` holds no default path for a name.",
                "A `version` is the measured result for this capability, not a value to \
                 write by hand. A `provides` that carries a `version` must also name the \
                 `package` it was measured from. A `version` without `package` is \
                 refused.",
                "`buildc validate-image` checks the finished image for the witness of each name \
                 that the base or a component provides with a `witness`. `base-sig-probe` reads \
                 those witnesses when it measures a base, except the ones of a component that \
                 meets a base requirement or that the base imports.",
                "The witness of `luks-initramfs` is inside an archive. If a target declares it, \
                 then the build validates the initramfs with `lsinitrd`. If no target declares \
                 it, then the installer does not offer root encryption.",
                "Declare `luks-initramfs` in a custom base or component only if its initramfs \
                 unlocks LUKS. `buildc build` then proves that the binary is present before the \
                 installer offers it.",
                "Many enabled components may provide one capability. If one of them declares it \
                 `role=\"exclusive\"`, then `buildc check` refuses a second provider that builds \
                 into the same image. `buildc add component` asks whether to replace the \
                 first.",
                "A component with `role=\"fallback\"` steps aside for the base and for any \
                 component of the image that is no fallback. The place where the image lists that \
                 component does not matter. If two fallbacks provide one capability, then the \
                 first one in build order builds. A provider that the fallback itself lists does \
                 not count.",
                "A component with more than one fallback capability steps aside only if each of \
                 them has another provider. The components that it lists still build. `buildc \
                 why` and the plan name the skipped component and the provider that took its \
                 place.",
                "A capability name is lowercase letters, digits and dashes, and starts with a \
                 letter. The generated graph writes the name unquoted into a mermaid label and a \
                 markdown table cell.",
            ]),
        REQUIRES,
        REPO_SCRIPT,
        PACKAGES_SCRIPT,
        SCRIPT,
        FILES,
        FINALIZE_SCRIPT,
        AFTER,
        Node::new("removes", "A capability that this component withdraws from the image.").about("A name is one or more lowercase segments joined by `/`. Each segment starts with a lowercase letter. `buildc check` reports a name that the base and the other enabled components do not provide.").example("\"bootupctl\"")
            .arg(Arg::Names, Say::new("`{}` needs a capability name", "nothing named",
                "`removes \"bootupctl\"`, one name for each capability this component takes away"))
            .props(&[], Say::new("`{}` is not a `removes` property", "not part of the schema",
                "`removes` takes capability names alone"))
            .children(&[CAPABILITY], Say::NONE),

        Node::new("overrides", "An absolute path that this component replaces on purpose.").about("The path is absolute, and it must name a file that an earlier component ships. `buildc check` reports an override that replaces nothing, so one cannot outlive the collision it was added for.").example("\"/etc/containers/policy.json\"")
            .arg(Arg::Strs, Say::NONE)
            .props(&[], Say::new("`{}` is not an `overrides` property", "not part of the schema",
                "")),
        Node::new("mode", "The octal file mode that one path in the overlay of this component takes.").about("The path must name a regular file that the component ships under `files/`, and the mode is an octal number up to `07777`. A `fragment` with `standard-layer #false` refuses the mode, because the fragment replaces the layer that would apply it.").example("\"/etc/audit/rules.d/audit.rules\" \"0600\"")
            .arg(Arg::StrPair("path", "octal mode"),
                Say::new("`mode` needs one path and one octal file mode", "incomplete",
                    "`mode \"/etc/example.conf\" \"0644\"`"))
            .unique(Say::new("mode for `{}` is declared twice", "already declared above", ""))
            .props(&[], Say::new("`{}` is not a `mode` property", "not part of the schema",
                "`mode \"/etc/example.conf\" \"0440\"`")),

        KEY,

        Node::new("secret", "A build secret that the layer of this component mounts.").about("Each name is the ID of a BuildKit secret that the component layer mounts at `/run/secrets/<name>`. The value comes from the build command, and a secret the build does not supply is not an error.").example("\"mok_privkey\"")
            .arg(Arg::Strs, Say::new("`{}` needs a name", "nothing named", "")),
        Node::new("arg", "A build argument that the layer of this component reads.").about("Each name becomes an environment variable in the component's layer script. The value comes from a build argument, and the manifest does not hold it.").example("\"KERNEL\"")
            .arg(Arg::Strs, Say::new("`{}` needs a name", "nothing named", "")),
        Node::new("helpers", "Files from this component that every component layer mounts by basename into `/ctx/lib`.").about("The path is relative to the component directory and the file must exist there. The basename is the mount name. Two enabled components therefore cannot share a basename.").example("\"lib/packages.helper.sh\"")
            .arg(Arg::Strs, Say::new("`helpers` needs a path", "nothing named", "")),

        Node::new("allow-verify",
            "One `buildc validate-image` diagnostic that the check accepts on one unit, while the check still covers every other diagnostic and unit of the image.").about("The class must be one that `buildc validate-image` reports, and the same class on the same unit is accepted once.").example("\"man-page-missing\" unit=\"plasmalogin.service\"")
            .arg(Arg::Str, Say::NONE)
            .props(&[
                Prop { name: "unit", kind: Kind::Str,
                    desc: "The unit the exception applies to.",
                    say: Say::new("`unit` must be a string", "not a string", ""),
                    missing: Say::NONE },
            ], Say::new("unknown `allow-verify` property `{}`", "not part of the schema",
                "`allow-verify` accepts `unit`")),

        Node::new("refuses",
            "One benchmark rule that this component leaves unsatisfied on purpose.").about("The `because` reason states why the rule stays unsatisfied, and a refusal without one is reported. The same rule may be refused once in a component.").example("\"grub2_nousb_argument\" because=\"it removes the keyboard\"")
            .arg(Arg::Str, Say::new("`refuses` needs a rule ID", "nothing named",
                "`refuses \"grub2_nousb_argument\" because=\"it removes the keyboard\"`"))
            .unique(Say::new("`{}` is refused twice", "already refused above", ""))
            .props(&[
                Prop { name: "because", kind: Kind::Str,
                    desc: "Why the component leaves the rule unsatisfied.",
                    say: Say::new("`because` must be a string", "not a string", ""),
                    missing: Say::NONE },
            ], Say::new("unknown `refuses` property `{}`", "not part of the schema",
                "`refuses` accepts `because`"))
            .notes(&[
                "Remediation does not set a refused rule. If the image's `conforms` \
                 holds `allow-remediation` for the rule, then remediation can set it.",
            ]),

        Node::new("collects", "A filename that this component gathers from every component that ships one. A collector claims one filename across the image.").about("The filename is claimed once across the image, and `into` must be an absolute path. `buildc check` reports a shipped file that no enabled collector claims.").example("\"flatpaks.list\" into=\"/usr/share/flatpak-defaults/apps.list\" priority=500")
            .arg(Arg::Str, Say::NONE)
            .props(&[
                Prop { name: "into", kind: Kind::Str,
                    desc: "The absolute path that receives the assembled file.",
                    say: Say::NONE,
                    missing: Say::NONE },
                Prop { name: "priority", kind: Kind::Int(PRIORITIES.0, PRIORITIES.1),
                    desc: "The position of a contribution that declares no priority.",
                    say: PRIORITY,
                    missing: Say::NONE },
            ], Say::new("unknown `collects` property `{}`", "not part of the schema",
                "`collects` accepts `into` and `priority`"))
            .notes(&[
                "The build stages each contribution as `<into>.d/NNNN-<component>.part`. The \
                 finalize phase assembles the parts in that order, so the build order of the \
                 contributors does not change the assembled file.",
                "A component ships at most one copy of a collected file. The copy in the selected \
                 variant wins over the copy at the component root.",
            ]),
        Node::new("contributes", "A file that this component ships for another component to collect.").example("\"flatpaks.list\"")
            .arg(Arg::Str, Say::NONE)
            .props(&[
                Prop { name: "priority", kind: Kind::Int(PRIORITIES.0, PRIORITIES.1),
                    desc: "The position that this file takes in the assembled file.",
                    say: PRIORITY,
                    missing: Say::NONE },
            ], Say::new("unknown `contributes` property `{}`", "not part of the schema",
                "`contributes` accepts `priority`")),

        Node::new("fragment",
            "Where the component's `Containerfile.inc` goes in relation to the generated layer.").about("Shipping `Containerfile.inc` is what adds a fragment, so a component that ships none is refused. A `fragment` with `standard-layer #false` refuses `position`, because the fragment is then the whole layer.").example("position=\"after\"")
            .arg(Arg::None, Say::new("`fragment` takes no arguments", "unexpected value",
                "`fragment position=\"after\"`"))
            .once("")
            .props(&[
                Prop { name: "position", kind: Kind::One(&["before", "after", "tail"]),
                    desc: "Where the fragment goes. `before`, the default, puts it above the \
                        generated block. `after` puts it below the block. `tail` puts it below the \
                        finalize layer, where the lineage stage has ended and can be named. If \
                        the component ships no finalize hook, then a witness of an `after` \
                        component is checked after the fragment, and a witness of a `tail` \
                        component is checked at the end of its own layer.",
                    say: Say::new("`position` must be \"before\", \"after\" or \"tail\"", "not a position",
                        "before, the default, puts the fragment above the generated block; after \
                         puts it below; tail puts it below the finalize layer, where the lineage \
                         stage has ended and can be named"),
                    missing: Say::NONE },
                Prop { name: "standard-layer", kind: Kind::Bool,
                    desc: "Whether the build emits the generated block.",
                    say: Say::new("`standard-layer` must be #true or #false", "not a boolean", ""),
                    missing: Say::NONE },
            ], Say::new("unknown fragment property `{}`", "not part of the schema",
                "a fragment accepts `position` and `standard-layer`"))
            .notes(&[
                "The build places the fragment verbatim and replaces `@COMPONENT@` with \
                 `/generated/<image>/components/<dir>`, the component's resolved directory in the \
                 build context. A `COPY --from=ctx` reaches a file that the component ships through \
                 that path.",
                "Every `RUN` bind-mounts over `/etc/hostname`, `/etc/hosts` and \
                 `/etc/resolv.conf`. A fragment writes those three files with a `COPY --from=ctx`.",
            ]),

        options::OPTION,
        options::VARIANT,
        options::DEFAULT_VARIANT,
        asset::ASSET,
        Node::new("permissions", "What the build steps of this component ask of the build.")
            .about("Each child is one build step, and its block holds what that step needs. \
                The package step needs no declaration, because `packages` or a repo file \
                already declares it.")
            .arg(Arg::None, Say::new("`permissions` takes no argument", "the steps belong in the block",
                "`permissions { scripts { network #true } }`"))
            .once("")
            .empty(Say::new("`permissions` declares nothing", "empty block",
                "omit the block if no step asks for anything"))
            .children(&[
                Node::new("scripts", "What the script step of this component needs.")
                    .arg(Arg::None, Say::new("`scripts` takes no argument", "the needs belong in the block",
                        "`scripts { network #true }`"))
                    .once("")
                    .empty(Say::new("`scripts` declares nothing", "empty block",
                        "`scripts { network #true }`, or omit the block"))
                    .children(&[
                        Node::new("network", "Whether the script step reaches the network.")
                            .about("Only a `strict` script rule in `buildc.kdl` reads the value.")
                            .example("#true")
                            .arg(Arg::Bool, Say::new("`network` needs #true or #false", "not a boolean",
                                "`network #true` declares that the script step reaches the network"))
                            .once(""),
                    ], Say::new("`scripts` holds no `{}`", "not part of the schema",
                        "`scripts` holds `network`")),
            ], Say::new("`{}` is not a step that `permissions` declares", "not a step",
                "`permissions` holds `scripts`; a `packages` node or repo file already declares \
                 the package step")),

        PACKAGES,
        PACKAGE_GROUPS,
        SATISFIES,

        ON,

        Node::new("base", "The image reference that an image on this base builds from. It makes the component a base.").about("The reference may carry a `{option}` placeholder and only a string option may fill it. A component with this node provides `base-image`. A second base in one image is therefore refused. A component that derives from a published image records the image's `digest=`, `signed=`, `key=`, `key-sha256=`, `identity=` and `issuer=` on this node. Every other node of the component keeps its meaning. The component's layer builds right after the base image and before every other component.").example("\"quay.io/fedora/fedora-bootc:{version}\"")
            .arg(Arg::Str, Say::new("`base` needs an image reference", "no image given",
                "`base \"quay.io/fedora/fedora-bootc:{version}\"`, the reference a build on this base starts from"))
            .once("")
            .props(crate::parse::tree::BASE_PROPS, Say::new("`{}` is not a `base` property", "not part of the schema",
                "`base` takes its reference, the base facts `digest=`, `signed=`, `key=`, `key-sha256=`, `identity=` and `issuer=`, and a block that holds `bootloader`, `scap-content` and the install answers"))
            .children(&[
                BASE_BOOTLOADER,
                BASE_SCAP_CONTENT,
                crate::parse::image::INSTALL_FILESYSTEM,
                crate::parse::image::INSTALL_COMPOSEFS,
                crate::parse::image::INSTALL_GENERIC_IMAGE,
                crate::parse::image::INSTALL_ADMIN_GROUP,
            ], Say::new("`base` holds no `{}`", "not allowed in `base`",
                "a base's block holds `bootloader`, `scap-content`, `filesystem`, `composefs`, \
                 `generic-image` and `admin-group`; the base facts are properties of the `base` \
                 node")),

        crate::parse::tree::SEGMENT,
    ], Say::NONE)
    .notes(&[
        "A component that a build's tree reaches on the way to the base may set `oci-labels` \
         and `conforms`. The nearest setting reaches the image.",
        "A build whose component builds `os-release` takes the build name as its default \
         hostname. The component can set the `default-hostname` option of `os-release` to \
         another value.",
        "`requires` and `after` decide the build order. The order of the image list only breaks \
         ties.",
        "If nothing provides a `requires`, then `buildc check` fails and names every component that \
         would satisfy it.",
    ]);

fn image_chain(image: &crate::model::image::Image, path: &str) -> bool {
    let mut by = image
        .base_entry
        .as_ref()
        .and_then(|held| held.entry.imported_by.clone());
    while let Some(current) = by {
        if current == path {
            return true;
        }
        by = image
            .entries
            .iter()
            .find(|entry| entry.path == current)
            .and_then(|entry| entry.imported_by.clone());
    }
    false
}

fn batch(node: &KdlNode, src: &Source, issues: &mut Issues, noun: &str) -> Option<PackageGroup> {
    let mut names: Vec<String> = Vec::new();
    for named in crate::parse::names(node) {
        let value = named.name;
        if let Some(problem) = check_package(value) {
            issues.push(
                Issue::new(format!("{noun} name `{value}` {problem}"), src)
                    .at(named.span, "would not survive the RUN line")
                    .help(TOKEN_HELP),
            );
            continue;
        }
        names.push(value.to_string());
    }
    if names.is_empty() {
        return None;
    }

    let mut enablerepo: Option<String> = None;
    if let Some(span) = prop_span(node, "enablerepo") {
        match prop(node, "enablerepo").filter(|v| !v.is_empty()) {
            Some(repo) => match bad_token(repo) {
                Some(problem) => issues.push(
                    Issue::new(format!("repo ID `{repo}` {problem}"), src)
                        .at(span, "would not survive the RUN line")
                        .help(TOKEN_HELP),
                ),
                None => enablerepo = Some(repo.to_string()),
            },
            None => issues.push(
                Issue::new("`enablerepo` needs a repo ID string", src).at(span, "not a string"),
            ),
        }
    }

    Some(PackageGroup {
        packages: names,
        enablerepo,
        span: node.name().span().into(),
    })
}

fn base_facts(nodes: &[KdlNode], src: &Source, issues: &mut Issues) -> Option<BaseFacts> {
    let reference = nodes.iter().find(|node| node.name().value() == "base")?;
    let mut facts = base_block(reference, src, issues);
    facts.scap_pin = child(reference, "scap-content")
        .and_then(|content| child(content, "pin"))
        .map(|pin| crate::provenance::evidence::read(pin, src, issues));
    if facts.image.is_empty() {
        return None;
    }
    for name in &facts.bootloaders {
        if !crate::parse::image::BOOTLOADERS.contains(&name.as_str()) {
            issues.push(
                Issue::new(
                    format!("`{name}` is not a bootloader the installer installs"),
                    src,
                )
                .at(
                    child(reference, "bootloader")
                        .map_or(Span::default(), |node| node.name().span().into()),
                    "not a bootloader",
                )
                .help("the installer writes `grub2` or `systemd`"),
            );
        }
    }
    Some(facts)
}

fn base_block(reference: &KdlNode, src: &Source, issues: &mut Issues) -> BaseFacts {
    let trust = crate::parse::tree::Props::read(
        reference,
        "base",
        &crate::parse::tree::Props::default(),
        src,
        issues,
    );
    let image = string_arg(reference).unwrap_or_default().to_string();
    BaseFacts {
        template: image.clone(),
        image,
        bootloaders: child(reference, "bootloader")
            .map(|node| string_args(node).into_iter().map(str::to_string).collect())
            .unwrap_or_default(),
        install: base_install(reference, src, issues),
        scap_content: text(reference, "scap-content"),
        scap_pin: None,
        digest: trust.digest.map(|(digest, _)| digest),
        signed: trust.signed.is_some_and(|(signed, _)| signed),
        verify: crate::model::component::TrustRoot::of(
            trust.key.as_ref(),
            trust.key_sha256.as_ref(),
            trust.identity.as_ref(),
            trust.issuer.as_ref(),
        ),
    }
}

fn base_install(
    reference: &KdlNode,
    src: &Source,
    issues: &mut Issues,
) -> Option<crate::model::image::Layout> {
    let answers = ["filesystem", "composefs", "generic-image", "admin-group"];
    if !answers.iter().any(|name| child(reference, name).is_some()) {
        return None;
    }
    let mut layout = crate::parse::image::install(reference, src, issues);
    // The base block's `bootloader` lists every bootloader that the base offers. The build's own `install` block picks one.
    layout.bootloader = String::new();
    Some(layout)
}

fn root_suffix(name: &str) -> (&str, Option<&str>) {
    let last = name.rsplit('/').next().unwrap_or_default();
    match last.split_once('.') {
        Some((stem, suffix)) if !stem.is_empty() => {
            (&name[..name.len() - suffix.len() - 1], Some(suffix))
        }
        _ => (name, None),
    }
}

fn is_tree_path(path: &str) -> bool {
    let literal: Vec<&str> = path
        .split('/')
        .map(|part| match crate::parse::tree::is_option_segment(part) {
            true => "option",
            false => part,
        })
        .collect();
    crate::model::image::is_local_path(&literal.join("/"))
}

fn is_tree_node(node: &KdlNode) -> bool {
    !crate::parse::image::is_manifest_node(node.name().value())
}

fn tree_texts<'a>(node: &'a KdlNode, out: &mut Vec<(&'a str, Span)>) {
    out.push((node.name().value(), node.name().span().into()));
    if let Some(path) = crate::parse::string_arg(node) {
        out.push((path, node.name().span().into()));
    }
    let body = crate::parse::tree::body(node);
    for kid in body.settings {
        let span: Span = kid.name().span().into();
        out.extend(string_args(kid).into_iter().map(|text| (text, span)));
    }
    for kid in body.nested {
        tree_texts(kid, out);
    }
}

fn tree_paths<'a>(
    nodes: impl IntoIterator<Item = &'a KdlNode>,
    at: &str,
    components: Option<&Path>,
) -> Vec<String> {
    fn walk(
        node: &KdlNode,
        own: &str,
        parent: &str,
        rooted: bool,
        components: Option<&Path>,
        out: &mut Vec<String>,
    ) {
        let name = node.name().value();
        let body = crate::parse::tree::body(node);
        let (mut path, mut rooted) = (parent.to_string(), rooted);
        if is_explicit_path(name) {
            let Ok(context) = crate::parse::tree::context(parent, name) else {
                return;
            };
            (path, rooted) = (context, true);
            out.push(path.clone());
        } else {
            let segments = crate::parse::tree::segments(name);
            for (at, segment) in segments.iter().enumerate() {
                let local = crate::parse::tree::join(&path, segment);
                let inline = body.inline.is_some() && at + 1 == segments.len();
                let library = at == 0 && crate::parse::prop(node, "library").is_some();
                let here = components.is_some_and(|components| {
                    let at = components.join(&local);
                    at.is_dir() || !layout::manifests_at(&at).is_empty()
                });
                (path, rooted) = if inline || rooted {
                    (local, rooted)
                } else if library {
                    (crate::parse::tree::as_written(own, &path, segment), true)
                } else if crate::parse::tree::is_option_segment(segment) {
                    (local, true)
                } else if here {
                    (local, false)
                } else {
                    ((*segment).to_string(), true)
                };
                out.push(path.clone());
            }
        }
        for kid in body.nested {
            walk(kid, own, &path, rooted, components, out);
        }
    }
    let mut out = Vec::new();
    for node in nodes.into_iter().filter(|node| is_tree_node(node)) {
        walk(node, at, at, false, components, &mut out);
    }
    out
}

/// The components folder that holds the manifest at `file` for the component at `at`.
/// A directory component's manifest sits one folder below the components folder for each path segment.
/// A `<name>.kdl` component's manifest sits one folder less.
fn components_root(file: &Path, at: &str) -> Option<PathBuf> {
    let parts = at.split('/').filter(|part| !part.is_empty()).count();
    let dir = file.file_name()? == std::ffi::OsStr::new(layout::MANIFEST_FILE);
    let mut root = file.parent()?.to_path_buf();
    let depth = match dir {
        true => parts,
        false => parts.saturating_sub(1),
    };
    for _ in 0..depth {
        root.pop();
    }
    Some(root)
}

/// Refuse an option segment in a file outside every library, which reads the repository root.
fn refuse_outside_option(
    name: &str,
    path: &str,
    span: Span,
    src: &Source,
    issues: &mut Issues,
) -> bool {
    if crate::parse::tree::option_segments(path) == 0 {
        return false;
    }
    issues.push(
        Issue::new(
            format!("`{name}` reads an option in a file outside every library"),
            src,
        )
        .at(span, "an option in a component path")
        .help(
            "a `{option}` segment belongs in a component inside a library; a root \
             file reads the repository root",
        ),
    );
    true
}

fn listed<'a>(nodes: impl IntoIterator<Item = &'a KdlNode>, want: &str) -> Vec<String> {
    nodes
        .into_iter()
        .filter(|node| node.name().value() == want)
        .flat_map(names)
        .map(|named| named.name.to_string())
        .collect()
}

fn reference_names(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    resolve_options::interpolate(text, |name| {
        names.push(name.to_string());
        String::new()
    });
    names
}

fn check_references(top: &[KdlNode], options: &[Opt], src: &Source, issues: &mut Issues) {
    let mut nodes: Vec<&KdlNode> = Vec::new();
    for node in top {
        match node.name().value() {
            "on" => nodes.extend(kids(node)),
            _ => nodes.push(node),
        }
    }
    let mut texts: Vec<(&str, Span)> = Vec::new();
    for node in nodes {
        match node.name().value() {
            "base" => texts.extend(string_arg(node).map(|text| (text, node.name().span().into()))),
            "packages" | "package-groups" => texts.extend(
                names(node)
                    .into_iter()
                    .map(|named| (named.name, named.span)),
            ),
            _ if is_tree_node(node) => tree_texts(node, &mut texts),
            _ => {}
        }
    }
    for (text, span) in texts {
        for name in reference_names(text) {
            let problem = match options
                .iter()
                .find(|opt| opt.name == name)
                .map(|opt| opt.ty)
            {
                Some(OptType::String | OptType::Password) => continue,
                None if resolve_options::BUILD_VALUES.contains(&name.as_str()) => continue,
                Some(OptType::Bool) => format!("`{{{name}}}` reads a bool option"),
                Some(OptType::List) => format!("`{{{name}}}` reads a list option"),
                Some(OptType::Secret) => format!("`{{{name}}}` reads a secret option"),
                None => format!("`{{{name}}}` names no option of this component"),
            };
            issues.push(
                Issue::new(problem, src)
                    .at(span, "not a string option")
                    .help(format!(
                        "only a string option interpolates: declare `option \"{name}\" type=\"string\"`"
                    )),
            );
        }
    }
}

fn escaped(escape: &layout::Escape, held: &str) -> Issue {
    let (at, title) = layout::escaped(escape, held);
    Issue::new(title, &Source::new(at.display().to_string(), String::new())).help(
        "a component reads files from its own library alone; replace the link with the file it points to",
    )
}

pub(crate) fn two_manifests(path: &str, files: &[std::path::PathBuf]) -> Option<Issue> {
    let [first, second, ..] = files else {
        return None;
    };
    let src = Source::new(second.display().to_string(), String::new());
    Some(
        Issue::new(format!("`{path}` has two manifests"), &src).help(format!(
            "a component's manifest lives in one place; merge {} into {} and delete one",
            second.display(),
            first.display()
        )),
    )
}

fn gate(node: &KdlNode, src: &Source, issues: &mut Issues) -> Gate {
    let span: Span = node.name().span().into();
    let named = string_args(node);
    let (names, absent) = match (named.as_slice(), prop(node, "absent")) {
        ([], Some(name)) => (vec![name], true),
        ([_, ..], None) => (named, false),
        ([], None) | ([_, ..], Some(_)) => {
            issues.push(
                Issue::new(
                    "`on` names the capabilities it needs, or one with `absent=`",
                    src,
                )
                .at(span, "one form per gate")
                .help("`on \"docker\" { … }` or `on absent=\"flatpak\" { … }`"),
            );
            return Gate {
                names: Vec::new(),
                absent: false,
                included: false,
            };
        }
    };
    let mut out: Vec<String> = Vec::new();
    for name in names {
        check_capability(name, span, src, issues);
        if out.iter().any(|seen| seen == name) {
            issues.push(
                Issue::new(format!("`{name}` is named twice on one gate"), src)
                    .at(span, "already named here"),
            );
            continue;
        }
        out.push(name.to_string());
    }
    Gate {
        names: out,
        absent,
        included: false,
    }
}

pub(crate) fn declares_in(dir: &Path, folder: &str) -> bool {
    manifest_nodes(dir).is_some_and(|nodes| {
        declared_paths(&nodes)
            .iter()
            .any(|declared| Path::new(declared).starts_with(folder))
    })
}

pub(crate) fn declared_trees(dir: &Path) -> Vec<PathBuf> {
    manifest_nodes(dir)
        .map(|nodes| trees_of(&nodes))
        .unwrap_or_default()
}

fn trees_of(nodes: &[KdlNode]) -> Vec<PathBuf> {
    declared(nodes)
        .filter(|node| node.name().value() == Phase::Files.node())
        .filter_map(string_arg)
        .map(PathBuf::from)
        .collect()
}

fn manifest_nodes(dir: &Path) -> Option<Vec<KdlNode>> {
    std::fs::read_to_string(layout::manifest_at(dir))
        .ok()
        .and_then(|text| text.parse::<KdlDocument>().ok())
        .map(|doc| doc.nodes().to_vec())
}

/// The declarations inside an `on` gate count whether or not the gate applies.
fn declared(nodes: &[KdlNode]) -> impl Iterator<Item = &KdlNode> {
    nodes
        .iter()
        .flat_map(|node| match node.name().value() {
            "on" => kids(node).iter().collect(),
            _ => vec![node],
        })
        .filter(|node| {
            Phase::ALL
                .iter()
                .any(|phase| phase.node() == node.name().value())
        })
}

fn declared_paths(nodes: &[KdlNode]) -> Vec<&str> {
    declared(nodes).filter_map(string_arg).collect()
}

fn undeclared_scripts(
    component: &str,
    nodes: &[KdlNode],
    dir: &Path,
    src: &Source,
    issues: &mut Issues,
) {
    let named = declared_paths(nodes);
    let trees = trees_of(nodes);
    let held = layout::held_components(dir);
    let mut todo = vec![dir.to_path_buf()];
    while let Some(at) = todo.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(rel) = path.strip_prefix(dir) else {
                continue;
            };
            // Overlay trees hold image content. Variants and nested components carry root scripts of their own.
            if rel == Path::new(layout::VARIANTS)
                || rel == Path::new(layout::OVERLAY)
                || trees.iter().any(|tree| rel.starts_with(tree))
                || held.iter().any(|child| rel.starts_with(child))
            {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                todo.push(path);
                continue;
            }
            let Some(phase) = Phase::ALL.into_iter().find(|phase| {
                *phase != Phase::Files
                    && rel
                        .file_name()
                        .is_some_and(|name| name == phase.convention())
            }) else {
                continue;
            };
            let rel = rel.display().to_string();
            if rel == phase.convention() || named.contains(&rel.as_str()) {
                continue;
            }
            issues.push(
                Issue::new(format!("`{component}` ships `{rel}` and no declaration names it"), src)
                    .help(format!(
                        "a script outside the component's root runs only if the manifest declares it. Declare it as `{} \"{rel}\"`. Put the declaration inside an `on` gate if only some images run it",
                        phase.node()
                    )),
            );
        }
    }
}

fn phase_example(phase: Phase) -> &'static str {
    let node = match phase {
        Phase::Repo => REPO_SCRIPT,
        Phase::Packages => PACKAGES_SCRIPT,
        Phase::Script => SCRIPT,
        Phase::Files => FILES,
        Phase::Finalize => FINALIZE_SCRIPT,
    };
    node.example.trim_matches('"')
}

struct RepoSchema<'a> {
    version: Option<u32>,
    src: &'a Source,
}

#[derive(Clone, Copy)]
struct Place<'a> {
    path: &'a str,
    home: &'a Path,
    root: &'a Path,
    library: Option<&'a str>,
    outside: bool,
    build: bool,
    origins: Option<&'a Path>,
}

/// The root files that the file at `name` names with an explicit quoted path.
/// A root file is outside every library. One root file can therefore bring another.
/// `None` means the file could not be read or parsed, so the reach is unknown.
pub(crate) fn root_imports(
    root: &Path,
    name: &str,
    home: &Path,
    version: Option<u32>,
    repo_src: &Source,
) -> Option<Vec<(String, String)>> {
    let Ok(text) = std::fs::read_to_string(layout::manifest_at(home)) else {
        return None;
    };
    let place = Place {
        path: name,
        home,
        root,
        library: None,
        outside: true,
        build: false,
        origins: None,
    };
    // This reach parse discards its issues because the load parses the file again for real.
    let mut ignored = Issues::default();
    let component = Component::parse_against(
        place,
        text,
        None,
        RepoSchema {
            version,
            src: repo_src,
        },
        &mut ignored,
    )?;
    Some(
        component
            .imports
            .into_iter()
            .filter(|import| import.inline.is_none())
            .filter_map(|import| Some((import.path, import.root_file?)))
            .collect(),
    )
}

struct Gated {
    declared: usize,
    packages: usize,
    groups: usize,
    requires: usize,
    imports: usize,
    after: usize,
    satisfies: usize,
}

fn ranged(node: &KdlNode, key: &str, (low, high): (i128, i128)) -> Option<u32> {
    int_prop(node, key)
        .filter(|value| (low..=high).contains(value))
        .and_then(|value| u32::try_from(value).ok())
}

fn priority(node: &KdlNode) -> Option<u32> {
    ranged(node, "priority", PRIORITIES)
}

fn bad_priority(node: &KdlNode) -> bool {
    prop_span(node, "priority").is_some() && priority(node).is_none()
}

pub(crate) fn regular_overlay_file(root: &Path, path: &str) -> bool {
    let mut at = root.to_path_buf();
    let mut parts = path.trim_start_matches('/').split('/').peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        let Ok(metadata) = at.symlink_metadata() else {
            return false;
        };
        if match parts.peek() {
            Some(_) => !metadata.is_dir(),
            None => !metadata.is_file(),
        } {
            return false;
        }
    }
    true
}

impl Component {
    pub fn load(
        entry: &Entry,
        image: &Image,
        root: &Path,
        disk: &Disk,
        repo_version: Option<u32>,
        repo_src: &Source,
        issues: &mut Issues,
    ) -> Option<Self> {
        let dir_rel = &entry.path;
        let home = entry.dir(root);
        let library = entry.library();
        let held = format!(
            "`{}` in {}",
            entry.path,
            crate::resolve::library::shown(library)
        );
        if let Some(escape) = layout::escape(entry.tree(root), &home) {
            issues.push(escaped(&escape, &held));
            return None;
        }
        let files = layout::manifests_at(&home);
        if let Some(issue) = two_manifests(&entry.path, &files) {
            issues.push(issue);
            return None;
        }
        let file = layout::manifest_at(&home).display().to_string();
        // A copy of a remote component lives in a local library.
        // A component that a remote library holds is never such a copy and has no origins file.
        let origins = match &entry.held {
            Some(held) if held.remote.is_some() => None,
            Some(held) => Some(held.components.join(layout::ORIGINS_FILE)),
            None => Some(layout::origins(root)),
        };

        let place = Place {
            path: &entry.path,
            home: &home,
            root,
            library,
            outside: entry.home.is_some(),
            build: entry.build,
            origins: origins.as_deref(),
        };
        let present = image.present_before(&entry.path);
        let presence = image.base.as_ref().map(|_| present.as_slice());
        let mut component = match &entry.inline {
            Some(inline)
                if files
                    .iter()
                    .any(|held| held.display().to_string() != inline.src.name()) =>
            {
                issues.push(
                    Issue::new(
                        format!("`{}` is defined inline and in a manifest file", entry.path),
                        &inline.src,
                    )
                    .at(entry.span, "defined here")
                    .help(format!(
                        "a component's manifest lives in one place; list `{}` by its path alone, \
                         or move the inline definition into {file}",
                        entry.path
                    )),
                );
                return None;
            }
            Some(inline) => {
                let nodes = crate::parse::image::nodes_at(&inline.src, &inline.spans);
                Self::parse_inline(place, &nodes, presence, &inline.src, issues)
            }
            None => match std::fs::read_to_string(&file) {
                Ok(text) => Self::parse_against(
                    place,
                    text,
                    presence,
                    RepoSchema {
                        version: repo_version,
                        src: repo_src,
                    },
                    issues,
                )?,
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    issues.push(
                        Issue::new(format!("{file} cannot be read: {err}"), &image.src)
                            .at(entry.span, "component.kdl unreadable"),
                    );
                    return None;
                }
                Err(_) if entry.held.is_some() || disk.is_component(dir_rel) => {
                    Self::bare(place, issues)
                }
                Err(_) => {
                    issues.push(
                        Issue::new(format!("`{}` is not a component", entry.path), &image.src)
                            .at(entry.span, "nothing to build")
                            .help(format!(
                                "give components/{dir_rel} a component.kdl, a component.sh, a \
                                 repo.sh, a packages.sh, a finalize.sh, a files/ directory, a \
                                 Containerfile.inc or a file that another component collects. \
                                 Or define the component inline with a manifest node such as \
                                 `packages`"
                            )),
                    );
                    return None;
                }
            },
        };
        let resolved = resolve_options::resolve(
            &component.options,
            &component.variants,
            component.default_variant.as_deref(),
            &component.src,
            entry,
            image,
            issues,
        );
        component.resolved = resolved.env;
        component.changes = resolved.changes;
        component.variant = resolved.variant;
        component.variant_default = resolved.variant_default;
        resolve_options::apply(&mut component, entry, image, issues);
        if !component.variant_content(&home, entry, issues) {
            return None;
        }
        // The library walk above skips an overlay.
        // A helper path can run through one and gets its own check here.
        let through = component
            .helpers
            .iter()
            .find_map(|helper| layout::leaves(&home, &home.join(&helper.name)));
        if let Some(escape) = through {
            issues.push(escaped(&escape, &held));
            return None;
        }
        Some(component)
    }

    fn variant_content(&mut self, home: &Path, entry: &Entry, issues: &mut Issues) -> bool {
        if let Ok(entries) = std::fs::read_dir(home.join(layout::VARIANTS)) {
            for held in entries.flatten() {
                if !held.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let name = held.file_name().to_string_lossy().to_string();
                if !self.variants.iter().any(|variant| variant.name == name) {
                    issues.push(
                        Issue::new(
                            format!(
                                "`{}` holds `variants/{name}`, which is not a declared variant",
                                self.path
                            ),
                            &self.src,
                        )
                        .help("declare it with `variant \"<name>\"`, or remove the directory"),
                    );
                }
            }
        }
        // An unselected variant is checked too because selecting it later must not meet a manifest or a component.
        for variant in &self.variants {
            let dir = layout::variant_dir(home, &variant.name);
            if !dir.is_dir() {
                continue;
            }
            if layout::manifest_at(&dir).is_file() {
                issues.push(
                    Issue::new(
                        format!(
                            "variant `{}` of `{}` holds a manifest",
                            variant.name, self.path
                        ),
                        &self.src,
                    )
                    .at(entry.span, "a variant is content")
                    .help(
                        "a variant declares nothing; keep its declaration in the component's manifest",
                    ),
                );
                return false;
            }
            if let Some(nested) = layout::held_components(&dir).first() {
                issues.push(
                    Issue::new(
                        format!(
                            "variant `{}` of `{}` holds a component at `{}`",
                            variant.name,
                            self.path,
                            nested.display()
                        ),
                        &self.src,
                    )
                    .at(entry.span, "a variant is content")
                    .help(
                        "a variant holds files and scripts; move the nested component out of its directory",
                    ),
                );
                return false;
            }
        }
        if let Some(variant) = self.variant.clone() {
            let dir = layout::variant_dir(home, &variant);
            let fragment = dir.join(layout::FRAGMENT);
            if fragment.is_file() {
                if self.fragment.is_none() && !self.fragment_declared {
                    issues.push(
                        Issue::new(
                            format!(
                                "variant `{variant}` of `{}` ships a Containerfile.inc, and the component declares no `fragment`",
                                self.path
                            ),
                            &self.src,
                        )
                        .at(entry.span, "no fragment declared")
                        .help(
                            "add `fragment` to the component, or remove the variant's Containerfile.inc",
                        ),
                    );
                } else {
                    self.fragment = std::fs::read_to_string(&fragment).ok();
                }
            }
        }
        if self.fragment_declared && self.fragment.is_none() {
            issues.push(
                Issue::new(
                    format!(
                        "`{}` declares `fragment` but ships no Containerfile.inc",
                        self.path
                    ),
                    &self.src,
                )
                .at(entry.span, "nothing to place")
                .help("ship the file at the component root or in the selected variant's directory"),
            );
        }
        true
    }

    pub(crate) fn refuse_image_facts(
        &self,
        image: &crate::model::image::Image,
        issues: &mut Issues,
    ) {
        // The calling command skips the build's own component. That component may set every image field.
        let image_component = image_chain(image, &self.path);
        if !image_component {
            for (name, span) in &self.fields {
                issues.push(
                    Issue::new(
                        format!(
                            "`{}` sets `{name}`. Only the image or its base chain takes that field",
                            self.path
                        ),
                        &self.src,
                    )
                    .at(*span, "not the component a build names")
                    .help(format!(
                        "move `{name}` to the component that `builds` in buildc.kdl names"
                    )),
                );
            }
        }
        for import in &self.imports {
            if image_component
                && image
                    .base_entry
                    .as_ref()
                    .is_some_and(|held| held.entry.path == import.path)
            {
                continue;
            }
            crate::parse::tree::refuse_base_facts(
                &import.path,
                &[
                    ("digest", import.digest.as_ref().map(|(_, span)| *span)),
                    ("signed", import.signed.map(|(_, span)| span)),
                    ("key", import.key.as_ref().map(|(_, span)| *span)),
                    (
                        "key-sha256",
                        import.key_sha256.as_ref().map(|(_, span)| *span),
                    ),
                    ("identity", import.identity.as_ref().map(|(_, span)| *span)),
                    ("issuer", import.issuer.as_ref().map(|(_, span)| *span)),
                ],
                &self.src,
                issues,
            );
        }
    }

    fn bare(place: Place, issues: &mut Issues) -> Self {
        let src = Source::new(place.home.display().to_string(), String::new());
        let component = Self::empty(place, &src);
        let component = Self::rest(component, place.path, place.root, place.home, &src, issues);
        undeclared_scripts(place.path, &[], place.home, &src, issues);
        component
    }

    fn empty(place: Place, src: &Source) -> Self {
        Self {
            path: place.path.to_string(),
            dir: place.path.to_string(),
            home: place.home.to_path_buf(),
            library: place.library.map(str::to_string),
            build: place.build,
            description: String::new(),
            targets: Vec::new(),
            hidden: false,
            provides: Vec::new(),
            exclusive: Vec::new(),
            fallback: Vec::new(),
            declared: Vec::new(),
            requires: Vec::new(),
            base: None,
            imports: Vec::new(),
            removes: Vec::new(),
            after: Vec::new(),
            policies: [layout::SELINUX, layout::APPARMOR]
                .iter()
                .filter(|policy| !policy.files(place.home).is_empty())
                .map(|policy| policy.capability)
                .collect(),
            files: Vec::new(),
            overrides: Vec::new(),
            verify_exceptions: Vec::new(),
            refuses: Vec::new(),
            collects: Vec::new(),
            contributes: Vec::new(),
            modes: Vec::new(),
            keys: Vec::new(),
            refused_keys: Vec::new(),
            secrets: Vec::new(),
            args: Vec::new(),
            options: Vec::new(),
            variants: Vec::new(),
            default_variant: None,
            variant: None,
            variant_default: false,
            assets: Vec::new(),
            packages: Vec::new(),
            groups: Vec::new(),
            helpers: Vec::new(),
            satisfies: Vec::new(),
            gates: Vec::new(),
            resolved: Vec::new(),
            changes: Vec::new(),
            fragment: std::fs::read_to_string(place.home.join("Containerfile.inc")).ok(),
            fragment_declared: false,
            fragment_position: Position::default(),
            standard_layer: true,
            content: crate::provenance::origins::hash(place.home),
            imported: place.origins.and_then(|file| {
                crate::provenance::origins::read_at(file)
                    .into_iter()
                    .find(|held| held.name == place.path)
            }),
            repo: place.home.join(layout::REPO_SCRIPT).is_file(),
            network: None,
            access: Access::OPEN,
            fields: Vec::new(),
            keywords: Vec::new(),
            logo_url: String::new(),
            conforms: String::new(),
            allows: Vec::new(),
            outside: place.outside,
            src: src.clone(),
        }
    }

    fn parse_against(
        place: Place,
        text: String,
        presence: Option<&[String]>,
        repo: RepoSchema,
        issues: &mut Issues,
    ) -> Option<Self> {
        let RepoSchema {
            version: repo_version,
            src: repo_src,
        } = repo;
        let file = layout::manifest_at(place.home).display().to_string();

        let src = &Source::new(&file, text.clone());
        let doc: KdlDocument = match text.parse() {
            Ok(doc) => doc,
            Err(err) => {
                issues.push(syntax_issue(&err, &file, src));
                return None;
            }
        };

        check_doc(&doc, &COMPONENT, src, issues);
        crate::parse::check_file_version(&doc, repo_version, repo_src, src, issues);
        Some(Self::parse_doc(place, doc.nodes(), presence, src, issues))
    }

    fn parse_inline(
        place: Place,
        nodes: &[KdlNode],
        presence: Option<&[String]>,
        src: &Source,
        issues: &mut Issues,
    ) -> Self {
        crate::parse::schema::check_part(nodes, &COMPONENT, src, issues);
        if let Some(version) = nodes
            .iter()
            .find(|node| node.name().value() == "schema-version")
        {
            issues.push(
                Issue::new(
                    format!("`{}` declares a schema version inline", place.path),
                    src,
                )
                .at(version.name().span(), "set by the image file")
                .help("the image file's own `schema-version` covers the definitions it holds"),
            );
        }
        Self::parse_doc(place, nodes, presence, src, issues)
    }

    fn parse_doc(
        place: Place,
        nodes: &[KdlNode],
        presence: Option<&[String]>,
        src: &Source,
        issues: &mut Issues,
    ) -> Self {
        let mut component = Self::empty(place, src);

        let mut fragment_seen = false;
        for node in nodes {
            match node.name().value() {
                "on" => {}
                _ => {
                    component.take(node, place.home, src, issues, &mut fragment_seen);
                    continue;
                }
            }
            if kids(node).is_empty() {
                issues.push(
                    Issue::new("`on` gates nothing", src)
                        .at(node.name().span(), "an empty block")
                        .help("a gate with nothing in it says the component does something where the gate applies and then does not. Drop the gate or move the declaration inside"),
                );
            }
            let mut gate = gate(node, src, issues);
            let keep = presence.is_none_or(|presence| gate.applies(presence));
            gate.included = keep;
            component.gates.push(gate);
            let mark = component.gated();
            for child in kids(node) {
                let name = child.name().value();
                // The schema walk cannot refuse an ungated manifest node here because the tree segment in `GATED` matches every name.
                if !is_tree_node(child) && !GATED.iter().any(|gated| gated.name == name) {
                    ON.child_say.raise(name, child.name().span(), src, issues);
                }
                component.take(child, place.home, src, issues, &mut fragment_seen);
            }
            if !keep {
                component.ungate(mark);
            }
        }

        check_references(nodes, &component.options, src, issues);
        for import in &component.imports {
            for name in reference_names(&import.path) {
                let declared = component
                    .options
                    .iter()
                    .any(|option| option.name == name && option.ty == OptType::String);
                if !declared && resolve_options::BUILD_VALUES.contains(&name.as_str()) {
                    issues.push(
                        Issue::new(
                            format!(
                                "`{}` reads `{{{name}}}`, which is no option of this component",
                                import.path
                            ),
                            src,
                        )
                        .at(import.span, "a component path reads a string option")
                        .help(
                            "a build value does not fill a path segment; declare a string option",
                        ),
                    );
                }
            }
        }
        component.check_variants(src, issues);
        component.base = base_facts(nodes, src, issues);
        if component.base.is_some() {
            component.provides.push(Capability {
                name: BASE_IMAGE.to_string(),
                span: Span::default(),
                version: None,
                package: None,
            });
            component.exclusive.push(BASE_IMAGE.to_string());
        }

        let component = Self::rest(component, place.path, place.root, place.home, src, issues);
        undeclared_scripts(&component.path, nodes, place.home, src, issues);
        component
    }

    pub(crate) fn parse(
        path: &str,
        dir_rel: &str,
        root: &Path,
        text: String,
        present: Option<&[String]>,
        issues: &mut Issues,
    ) -> Option<Self> {
        let home = layout::component(root, dir_rel);
        let origins = layout::origins(root);
        Self::parse_against(
            Place {
                path,
                home: &home,
                root,
                library: None,
                outside: false,
                build: false,
                origins: Some(&origins),
            },
            text,
            present,
            RepoSchema {
                version: Some(crate::model::image::SCHEMA_VERSION),
                src: &Source::new("buildc.kdl", "schema-version 1\n"),
            },
            issues,
        )
    }

    fn take(
        &mut self,
        node: &KdlNode,
        dir: &Path,
        src: &Source,
        issues: &mut Issues,
        fragment_seen: &mut bool,
    ) {
        let component = self;
        {
            match node.name().value() {
                "description" => {
                    if component.description.is_empty() {
                        component.description = string_arg(node).unwrap_or_default().to_string();
                    }
                }
                "targets" => component.parse_targets(node, src, issues),
                "hidden" => component.hidden = hidden_nodes(std::iter::once(node)),
                kind @ ("provides" | "requires" | "after" | "removes") => {
                    component.parse_capabilities(kind, node, src, issues)
                }
                "overrides" => component.parse_overrides(node, src, issues),
                "mode" => component.parse_mode(node, src, issues),
                "secret" => {
                    for name in string_args(node) {
                        if secret_id(name, node, src, issues) {
                            component.secrets.push(Decl {
                                name: name.to_string(),
                                span: node.name().span().into(),
                            });
                        }
                    }
                }
                "arg" => {
                    for name in string_args(node) {
                        if variable(name, node, src, issues) {
                            component.args.push(Decl {
                                name: name.to_string(),
                                span: node.name().span().into(),
                            });
                        }
                    }
                }
                "helpers" => component.parse_helpers(node, dir, src, issues),
                "allow-verify" => component.parse_allow_verify(node, src, issues),
                "refuses" => component.parse_refuses(node, src, issues),
                "collects" => component.parse_collects(node, src, issues),
                "contributes" => component.parse_contributes(node, dir, src, issues),
                "fragment" => {
                    if *fragment_seen {
                        return;
                    }
                    *fragment_seen = true;
                    component.fragment_declared = true;
                    component.parse_fragment(node, src, issues);
                }
                "option" => {
                    if let Some(opt) = options::parse_option(node, src, issues) {
                        if child(node, "default").is_none() && !flag(node, "optional") {
                            issues.push(
                                Issue::new(format!("option `{}` declares no `default`", opt.name), src)
                                    .at(opt.span, "needs a `default` or `optional=#true`")
                                    .help("give it a `default`, or declare `optional=#true` if the component builds without a value"),
                            );
                        }
                        if !component.options.iter().any(|o| o.name == opt.name) {
                            component.options.push(opt);
                        }
                    }
                }
                "permissions" => {
                    component.network = child(node, "scripts")
                        .and_then(|scripts| child(scripts, "network"))
                        .filter(|network| bool_arg(network) == Some(true))
                        .map(|network| network.name().span().into());
                }
                "asset" => {
                    if let Some(pin) = asset::parse(node, src, issues) {
                        if !component.assets.iter().any(|a| a.name == pin.name) {
                            component.assets.push(pin);
                        }
                    }
                }
                "variant" => {
                    if let Some(variant) = options::parse_variant(node) {
                        if !crate::model::image::is_variant(&variant.name) {
                            issues.push(
                                Issue::new(
                                    format!("variant `{}` is not a usable name", variant.name),
                                    src,
                                )
                                .at(node.name().span(), "not a variant name")
                                .help("a variant name is a path segment, so lowercase letters, digits, dashes and dots, starting with a letter"),
                            );
                        }
                        if !component.variants.iter().any(|v| v.name == variant.name) {
                            component.variants.push(variant);
                        }
                    }
                }
                "default-variant" => {
                    component.default_variant = string_arg(node).map(str::to_string);
                }
                "key" => match parse_key(node, src, issues) {
                    Some(key) => {
                        if !component.keys.iter().any(|k| k.kind == key.kind) {
                            component.keys.push(key);
                        }
                    }
                    None => component
                        .refused_keys
                        .extend(string_arg(node).map(key_capability)),
                },
                "repo-script" => component.parse_declared(Phase::Repo, node, dir, src, issues),
                "packages-script" => {
                    component.parse_declared(Phase::Packages, node, dir, src, issues)
                }
                "script" => component.parse_declared(Phase::Script, node, dir, src, issues),
                "files" => component.parse_declared(Phase::Files, node, dir, src, issues),
                "finalize-script" => {
                    component.parse_declared(Phase::Finalize, node, dir, src, issues)
                }
                "packages" => component.parse_packages(node, src, issues),
                "package-groups" => component.parse_package_groups(node, src, issues),
                "satisfies" => component.satisfies.extend(coverages(node, src, issues)),
                "component" => {
                    issues.push(
                        Issue::new(
                            "`component` is no longer a node. Write the path as the node name",
                            src,
                        )
                        .at(node.name().span(), "the path belongs in the node name")
                        .help(
                            "`component \"/a/b\"` becomes `\"/a/b\"` and `component \"./shared\"` \
                             becomes `\"./shared\"`. A nested child is written as `a { b }` or as `a.b`. \
                             A `component \"/\"` block becomes a plain block in a build tree",
                        ),
                    );
                }
                name if crate::parse::image::is_field(name) => {
                    component.parse_field(node);
                    component
                        .fields
                        .push((name.to_string(), node.name().span().into()));
                }
                name if crate::parse::image::is_manifest_node(name) => {}
                _ => {
                    let (at, top) = component.top();
                    component.parse_tree(node, &at, &top, src, issues);
                }
            }
        }
    }

    fn check_variants(&self, src: &Source, issues: &mut Issues) {
        let declared: Vec<&str> = self.variants.iter().map(|v| v.name.as_str()).collect();
        match (&self.default_variant, self.variants.is_empty()) {
            (Some(name), true) => issues.push(
                Issue::new(
                    format!(
                        "`{}` names `{name}` as its default variant, and it declares no variants",
                        self.path
                    ),
                    src,
                )
                .help("a default variant needs a `variant` node of the same name"),
            ),
            (Some(name), false) if !declared.contains(&name.as_str()) => issues.push(
                Issue::new(
                    format!(
                        "`{}` names `{name}` as its default variant, which it does not declare",
                        self.path
                    ),
                    src,
                )
                .help(format!("declared variants: {}", declared.join(", "))),
            ),
            (None, false) => issues.push(
                Issue::new(
                    format!("`{}` declares variants but no `default-variant`", self.path),
                    src,
                )
                .help(format!(
                    "`default-variant \"<name>\"` names the variant an entry takes when it selects \
                     none; declared variants: {}",
                    declared.join(", ")
                )),
            ),
            _ => {}
        }
    }

    /// A component file outside every library has no path in a library to read its bare children below.
    /// They read from the library root instead.
    fn top(&self) -> (String, Props) {
        match self.outside || self.build {
            true => (
                String::new(),
                Props {
                    rooted: true,
                    ..Props::default()
                },
            ),
            false => (self.path.clone(), Props::default()),
        }
    }

    fn parse_field(&mut self, node: &KdlNode) {
        match node.name().value() {
            "oci-labels" => {
                self.keywords = kids(node)
                    .iter()
                    .filter(|kid| kid.name().value() == "keywords")
                    .flat_map(|kid| string_args(kid).into_iter().map(str::to_string))
                    .collect();
                self.logo_url = text(node, "logo-url");
            }
            "conforms" => {
                self.conforms = string_arg(node).unwrap_or_default().to_string();
                self.allows = kids(node)
                    .iter()
                    .filter(|kid| kid.name().value() == "allow-remediation")
                    .filter_map(|kid| {
                        Some(Refusal {
                            rule: string_arg(kid)?.to_string(),
                            because: prop(kid, "because").unwrap_or_default().to_string(),
                            span: kid.name().span().into(),
                        })
                    })
                    .collect();
            }
            _ => {}
        }
    }

    fn gated(&self) -> Gated {
        Gated {
            declared: self.declared.len(),
            packages: self.packages.len(),
            groups: self.groups.len(),
            requires: self.requires.len(),
            imports: self.imports.len(),
            after: self.after.len(),
            satisfies: self.satisfies.len(),
        }
    }

    fn ungate(&mut self, mark: Gated) {
        self.declared.truncate(mark.declared);
        self.packages.truncate(mark.packages);
        self.groups.truncate(mark.groups);
        self.requires.truncate(mark.requires);
        self.imports.truncate(mark.imports);
        self.after.truncate(mark.after);
        self.satisfies.truncate(mark.satisfies);
    }

    fn rest(
        mut component: Self,
        path: &str,
        root: &Path,
        dir: &Path,
        src: &Source,
        issues: &mut Issues,
    ) -> Self {
        for key in &component.keys {
            let name = key_capability(&key.kind);
            if !component.provides.iter().any(|d| d.name == name) {
                component.provides.push(Capability {
                    name: name.clone(),
                    span: key.span,
                    version: None,
                    package: None,
                });
            }
            if !component.files.iter().any(|f| f.name == name) {
                component.files.push(Located {
                    name,
                    file: key.public.clone(),
                    build_only: false,
                });
            }
        }

        for key in &component.keys {
            let file = layout::public_key(root, &key.public);
            if !layout::nonempty(&file) {
                issues.push(
                    Issue::new(
                        format!("`{}` has no public half for its {} key", path, key.kind),
                        src,
                    )
                    .at(key.span, format!("{} is missing or empty", file.display()))
                    .help(format!("run `buildc create key {}`", key.kind)),
                );
            }
        }

        if !component.standard_layer {
            let dropped = component
                .secrets
                .iter()
                .map(|d| ("secret", d.name.as_str(), d.span))
                .chain(
                    component
                        .args
                        .iter()
                        .map(|d| ("arg", d.name.as_str(), d.span)),
                )
                .chain(
                    component
                        .options
                        .iter()
                        .map(|o| ("option", o.name.as_str(), o.span)),
                )
                .chain(
                    component
                        .assets
                        .iter()
                        .map(|a| ("asset", a.name.as_str(), a.span)),
                )
                .chain(
                    component
                        .modes
                        .iter()
                        .map(|m| ("mode", m.path.as_str(), m.span)),
                );
            for (kind, name, span) in dropped {
                issues.push(
                    Issue::new(
                        format!(
                            "`{path}` declares `{kind} \"{name}\"` with no standard layer to carry it"
                        ),
                        src,
                    )
                    .at(span, "nowhere to land")
                    .help("`standard-layer #false` makes the fragment the whole layer, so it has to carry this itself; drop one or the other"),
                );
            }
        }

        // A mode can name a file that only a gated tree ships. The check counts every declared tree, including a tree whose gate does not apply to this image.
        let every_tree: Vec<PathBuf> = src
            .text()
            .parse::<KdlDocument>()
            .map(|doc| trees_of(doc.nodes()))
            .unwrap_or_default();
        let trees: Vec<PathBuf> = component
            .paths(Phase::Files)
            .map(PathBuf::from)
            .chain(every_tree)
            .map(|tree| dir.join(tree))
            .collect();
        component.modes.retain(|declared| {
            let shipped = trees
                .iter()
                .any(|tree| regular_overlay_file(tree, &declared.path));
            if !shipped {
                issues.push(
                    Issue::new(
                        format!("`{path}` declares a mode for a file it does not ship"),
                        src,
                    )
                    .at(
                        declared.span,
                        format!("{} is missing from every file tree", declared.path),
                    )
                    .help("shipping the overlay file is what makes its mode meaningful"),
                );
            }
            shipped
        });
        component.repo |= component
            .declared
            .iter()
            .any(|declared| declared.phase == Phase::Repo);
        crate::provenance::check_fetch(&component, dir, issues);

        component
    }

    fn parse_targets(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        for named in names(node) {
            check_capability(named.name, named.span, src, issues);
            self.targets.push(named.name.to_string());
        }
    }

    fn parse_capabilities(
        &mut self,
        kind: &str,
        node: &KdlNode,
        src: &Source,
        issues: &mut Issues,
    ) {
        for named in names(node) {
            let name = named.name.to_string();
            let plugin = kind == "requires" && crate::plugin::is_capability(&name);
            if plugin {
                self.require_plugin(named.node, &name, named.span, src, issues);
                continue;
            }
            if name.contains(':') && matches!(kind, "provides" | "removes") {
                issues.push(
                    Issue::new(
                        format!("a component cannot provide or remove `{name}` because the name holds a colon"),
                        src,
                    )
                    .at(named.span, "a name from outside the components")
                    .help(
                        "an enabled plugin provides its `plugin:` names to every image; a \
                             component provides and removes names without a colon",
                    ),
                );
                continue;
            }
            check_capability(&name, named.span, src, issues);
            let decl = Decl {
                name: name.clone(),
                span: named.span,
            };
            match kind {
                "provides" => {
                    if name == BASE_IMAGE {
                        issues.push(
                            Issue::new("`base-image` is what a `base` node provides", src)
                                .at(decl.span, "declared by hand")
                                .help("a base declares `base \"<image reference>\"`, which provides `base-image`"),
                        );
                    }
                    let version = version_prop(named.node, "version", src, issues);
                    let package = package_prop(named.node, src, issues);
                    let version = match (&version, &package) {
                        (Some(_), None) => {
                            issues.push(
                                Issue::new(
                                    format!("`{name}` carries a `version` and no `package`"),
                                    src,
                                )
                                .at(decl.span, "nothing names the package to measure")
                                .help(
                                    "a version is measured from a package. A `provides` \
                                     that carries a `version` names its `package`.",
                                ),
                            );
                            None
                        }
                        _ => version,
                    };
                    self.locate(named.node, &name, decl.span, src, issues);
                    match prop(named.node, "role") {
                        Some(EXCLUSIVE) => self.exclusive.push(name.clone()),
                        Some(FALLBACK) => self.fallback.push(name.clone()),
                        _ => {}
                    }
                    self.provides.push(Capability {
                        name,
                        span: decl.span,
                        version,
                        package,
                    });
                }
                "requires" => {
                    let min = version_prop(named.node, "min", src, issues);
                    let prefer = prop(named.node, "prefer").map(str::to_string);
                    if let Some(path) = &prefer {
                        if !crate::model::image::is_local_path(path) {
                            issues.push(
                                Issue::new(
                                    format!("`{path}` is not a component path for `prefer`"),
                                    src,
                                )
                                .at(named.span, "not a component path")
                                .help("`prefer` names a component path, lowercase letters, digits, dashes and dots, optionally prefixed by a library"),
                            );
                        }
                    }
                    self.requires.push(Requirement {
                        name,
                        span: decl.span,
                        min,
                        prefer,
                    });
                }
                "removes" => self.removes.push(decl),
                _ => self.after.push(decl),
            }
        }
    }

    fn require_plugin(
        &mut self,
        node: &KdlNode,
        name: &str,
        span: Span,
        src: &Source,
        issues: &mut Issues,
    ) {
        for key in ["min", "prefer"] {
            if prop(node, key).is_some() {
                issues.push(
                    Issue::new(format!("`{key}` has no meaning on `{name}`"), src)
                        .at(span, "a plugin capability")
                        .help("an enabled plugin provides the name to every image; require it by name alone"),
                );
            }
        }
        self.requires.push(Requirement {
            name: name.to_string(),
            span,
            min: None,
            prefer: None,
        });
    }

    fn parse_explicit(
        &mut self,
        node: &KdlNode,
        parent: &str,
        above: &Props,
        src: &Source,
        issues: &mut Issues,
    ) {
        let name = node.name().value();
        let span: Span = node.name().span().into();
        if self.outside && refuse_outside_option(name, name, span, src, issues) {
            return;
        }
        let (name, suffix) = match self.outside {
            true => root_suffix(name),
            false => (name, None),
        };
        if suffix.is_some_and(|suffix| !crate::model::image::is_name(suffix)) {
            issues.push(
                Issue::new(
                    format!("`{}` is not a root file path", node.name().value()),
                    src,
                )
                .at(span, "not a file name")
                .help(
                    "a root file's name may hold one suffix after a dot, as `./image-name.image`",
                ),
            );
            return;
        }
        let context = match crate::parse::tree::context(parent, name) {
            Ok(context) => context,
            Err(problem) => {
                issues.push(
                    Issue::new(problem, src)
                        .at(span, "not a path in the library")
                        .help(
                            "`/` reads from the library root, `.` is the current context, and \
                             each `..` goes up one segment",
                        ),
                );
                return;
            }
        };
        let last = name.rsplit('/').next().unwrap_or_default();
        if matches!(last, "" | "." | "..") {
            issues.push(
                Issue::new(format!("`{name}` names no component"), src)
                    .at(span, "a context, not a component")
                    .help("a quoted path names a component; write the component's path"),
            );
            return;
        }
        if crate::parse::tree::option_segments(&context) > 1 {
            issues.push(
                Issue::new(
                    format!("`{context}` reads more than one `{{option}}` segment"),
                    src,
                )
                .at(span, "more than one reference")
                .help("a component path reads one string option"),
            );
            return;
        }
        if !is_tree_path(&context) {
            issues.push(
                Issue::new(format!("`{context}` is not a component path"), src)
                    .at(span, "not a path in a library")
                    .help("a segment is lowercase letters, digits and dashes; a quoted path separates segments with `/`"),
            );
            return;
        }
        let mut props = Props::read(node, &context, above, src, issues);
        // A quoted path that starts with `/` keeps its children at the root. A relative quoted path lets them resolve below it first.
        props.rooted |= name.starts_with('/');
        // A root file reaches another root file with an explicit path. A build is a root file too.
        props.root_file = self.outside.then(|| match suffix {
            Some(suffix) => format!("{context}.{suffix}"),
            None => context.clone(),
        });
        self.parse_instance(node, context, props, span, src, issues);
    }

    fn parse_tree(
        &mut self,
        node: &KdlNode,
        parent: &str,
        above: &Props,
        src: &Source,
        issues: &mut Issues,
    ) {
        let name = node.name().value();
        let span: Span = node.name().span().into();
        if is_explicit_path(name) {
            self.parse_explicit(node, parent, above, src, issues);
            return;
        }
        let parts = crate::parse::tree::segments(name);
        if parts.iter().any(|part| part.is_empty()) {
            issues.push(
                Issue::new(format!("`{name}` is not a component path"), src)
                    .at(span, "not a path in a library")
                    .help("a dot separates component path segments, so each side needs a name"),
            );
            return;
        }
        let slash = parts.join("/");
        if self.outside && refuse_outside_option(name, &slash, span, src, issues) {
            return;
        }
        if crate::parse::tree::is_option_segment(parts[0]) && parent == self.top().0 {
            issues.push(
                Issue::new(format!("`{slash}` is not a component path"), src)
                    .at(span, "not a path in a library")
                    .help(
                        "an `{option}` segment follows a component name, as in \
                         `media-codecs.{repo}`",
                    ),
            );
            return;
        }
        let whole = crate::parse::tree::join(parent, &slash);
        if crate::parse::tree::option_segments(&whole) > 1 {
            issues.push(
                Issue::new(
                    format!("`{whole}` reads more than one `{{option}}` segment"),
                    src,
                )
                .at(span, "more than one reference")
                .help("a component path reads one string option"),
            );
            return;
        }
        if node.entries().iter().any(|entry| entry.name().is_none()) {
            let help = match name {
                _ if [BASE_BOOTLOADER, BASE_SCAP_CONTENT]
                    .iter()
                    .any(|held| held.name == name) =>
                {
                    format!(
                        "`{name}` belongs in the `base` block, as `base \"<image reference>\" {{ {name} \"…\" }}`"
                    )
                }
                "id" => "the build name in `buildc.kdl` is the image's published name".to_string(),
                "name" | "pretty-name" | "url" | "issues-url" => format!(
                    "the os-release fields are options of the `os-release` component; list \
                     `os-release` in the image and set {} in its block",
                    match name {
                        "url" => "`home-url` and `documentation-url`".to_string(),
                        "issues-url" => "`support-url` and `bug-report-url`".to_string(),
                        other => format!("`{other}`"),
                    }
                ),
                _ => format!(
                    "`{name}` is no manifest node, so it reads as a component path, and a \
                     path segment takes no argument"
                ),
            };
            issues.push(
                Issue::new(format!("`{name}` takes no argument"), src)
                    .at(span, "a path segment")
                    .help(help),
            );
            return;
        }
        if !is_tree_path(&slash) {
            issues.push(
                Issue::new(format!("`{slash}` is not a component path"), src)
                    .at(span, "not a path in a library")
                    .help("a segment is lowercase letters, digits and dashes; a dot separates segments"),
            );
            return;
        }
        let body = crate::parse::tree::body(node);
        let library = crate::parse::prop(node, "library").is_some();
        let mut above_segment = above.clone();
        let mut path = parent.to_string();
        let mut leading: Vec<String> = Vec::new();
        for (at, segment) in parts.iter().enumerate() {
            if at > 0 {
                leading.push(path.clone());
            }
            let inline = body.inline.is_some() && at + 1 == parts.len();
            (path, above_segment.rooted) =
                self.placed(&path, segment, &above_segment, library && at == 0, inline);
        }
        let mut props = Props::read(node, &path, above, src, issues);
        props.rooted = above_segment.rooted;
        for path in leading {
            self.imports.push(Import {
                path,
                organises: true,
                library: props.library.clone(),
                pin: props.pin.clone(),
                span,
                ..Import::default()
            });
        }
        self.parse_instance(node, path, props, span, src, issues);
    }

    fn placed(
        &self,
        parent: &str,
        segment: &str,
        above: &Props,
        library: bool,
        inline: bool,
    ) -> (String, bool) {
        let below = crate::parse::tree::join(parent, segment);
        if inline {
            return (below, above.rooted);
        }
        if above.rooted || above.inline || self.outside || above.library.is_some() {
            return (below, true);
        }
        if library {
            return (
                crate::parse::tree::as_written(&self.path, parent, segment),
                true,
            );
        }
        if crate::parse::tree::is_option_segment(segment) {
            return (below, true);
        }
        match self.local_tree(&below) {
            true => (below, false),
            false => (segment.to_string(), true),
        }
    }

    fn local_tree(&self, path: &str) -> bool {
        self.tree_root().is_some_and(|root| {
            let at = root.join(path);
            !layout::manifests_at(&at).is_empty() || at.is_dir()
        })
    }

    fn tree_root(&self) -> Option<std::path::PathBuf> {
        let mut root = self.home.clone();
        for _ in self.path.split('/').filter(|part| !part.is_empty()) {
            if !root.pop() {
                return None;
            }
        }
        Some(root)
    }

    fn parse_instance(
        &mut self,
        node: &KdlNode,
        path: String,
        props: Props,
        span: Span,
        src: &Source,
        issues: &mut Issues,
    ) {
        let body = crate::parse::tree::body(node);
        let organises = crate::parse::tree::organises(node, &body);
        let crate::parse::tree::Body {
            settings: set,
            inline,
            nested,
        } = body;
        let mut below = props.clone();
        below.inline = inline.is_some();
        self.imports.push(Import {
            path: path.clone(),
            organises,
            inline,
            root_file: props.root_file.clone(),
            digest: props.digest.clone(),
            signed: props.signed,
            key: props.key.clone(),
            key_sha256: props.key_sha256.clone(),
            identity: props.identity.clone(),
            issuer: props.issuer.clone(),
            variant: props.variant.clone(),
            library: props.library.clone(),
            pin: props.pin.clone(),
            options: set
                .iter()
                .map(|kid| options::setting(kid, src, issues))
                .collect(),
            span,
        });
        for kid in nested {
            self.parse_tree(kid, &path, &below, src, issues);
        }
    }

    fn locate(
        &mut self,
        node: &KdlNode,
        name: &str,
        span: Span,
        src: &Source,
        issues: &mut Issues,
    ) {
        let build_only = flag(node, "build-only");
        let Some(witness) = prop(node, "witness") else {
            if build_only {
                issues.push(
                    Issue::new("`build-only` describes a `witness`, and none is given", src)
                        .at(span, "no `witness`")
                        .help("`provides \"x\" witness=\"/usr/libexec/x\" build-only=#true`"),
                );
            }
            return;
        };
        check_path(witness, span, src, issues);
        self.files.push(Located {
            name: name.to_string(),
            file: witness.to_string(),
            build_only,
        });
    }

    fn parse_overrides(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        for path in string_args(node) {
            if !path.starts_with('/') {
                issues.push(
                    Issue::new(format!("`{path}` is not an absolute path"), src)
                        .at(node.name().span(), "an exact path in the image"),
                );
            }
            self.overrides.push(Decl {
                name: path.to_string(),
                span: node.name().span().into(),
            });
        }
    }

    fn parse_mode(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        let args: Vec<_> = node
            .entries()
            .iter()
            .filter(|entry| entry.name().is_none())
            .collect();
        if args.len() != 2 {
            return;
        }
        let Some(path) = args[0].value().as_string() else {
            return;
        };
        let Some(given) = args[1].value().as_string() else {
            return;
        };

        if path == "/"
            || !path.starts_with('/')
            || path
                .split('/')
                .skip(1)
                .any(|part| part.is_empty() || matches!(part, "." | ".."))
        {
            issues.push(
                Issue::new(
                    format!("`{path}` is not a normal absolute overlay path"),
                    src,
                )
                .at(args[0].span(), "not a file path under `files/`")
                .help(
                    "name the path exactly as it lands in the image, such as `/etc/example.conf`",
                ),
            );
            return;
        }

        if given.is_empty() || !given.bytes().all(|byte| (b'0'..=b'7').contains(&byte)) {
            issues.push(
                Issue::new(format!("`{given}` is not an octal file mode"), src)
                    .at(args[1].span(), "use only digits 0 through 7")
                    .help("a chmod file mode such as `0440`"),
            );
            return;
        }
        let mode = match u32::from_str_radix(given, 8) {
            Ok(mode) if mode <= 0o7777 => mode,
            _ => {
                issues.push(
                    Issue::new(format!("file mode `{given}` is out of range"), src)
                        .at(args[1].span(), "greater than 07777"),
                );
                return;
            }
        };

        self.modes.push(FileMode {
            path: path.to_string(),
            mode,
            span: args[0].span().into(),
        });
    }

    fn parse_refuses(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        let span: Span = node.name().span().into();
        let Some(rule) = string_arg(node).map(str::to_string) else {
            return;
        };
        let because = prop(node, "because").unwrap_or_default().to_string();
        if because.is_empty() {
            issues.push(
                Issue::new(format!("`{rule}` is refused without a reason"), src)
                    .at(span, "no `because`")
                    .help(
                        "a refusal keeps a rule out of remediation for good, so the reason is \
                         what stops the next reader undoing it: `because=\"the base is on \
                         yescrypt, which is stronger\"`",
                    ),
            );
        }
        self.refuses.push(crate::model::component::Refusal {
            rule,
            because,
            span,
        });
    }

    fn parse_allow_verify(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        let span: Span = node.name().span().into();
        let class = string_arg(node).map(str::to_string);
        let unit = prop(node, "unit").map(str::to_string);

        let (Some(class), Some(unit)) = (class, unit) else {
            let missing = match (string_arg(node), prop(node, "unit")) {
                (None, _) => "a diagnostic class",
                (_, None) => "unit=, the unit it applies to",
                _ => "both a class and a unit",
            };
            issues.push(
                Issue::new(format!("`allow-verify` needs {missing}"), src)
                    .at(span, "incomplete")
                    .help(
                        "`allow-verify \"man-page-missing\" unit=\"plasmalogin.service\"`, \
                         which accepts one diagnostic on one unit and leaves the rest of the \
                         image checked",
                    ),
            );
            return;
        };

        if !VERIFY_CLASSES.iter().any(|(name, _)| *name == class) {
            issues.push(
                Issue::new(format!("`{class}` is not a verify diagnostic class"), src)
                    .at(span, "not one of the known classes")
                    .help(format!(
                        "known classes: {}. Each is named in full, and `buildc validate-image` holds what it stands for",
                        class_names()
                    )),
            );
        } else if let Some(dup) = self
            .verify_exceptions
            .iter()
            .find(|e| e.class == class && e.unit == unit)
        {
            issues.push(
                Issue::new(format!("`{class}` is allowed twice on `{unit}`"), src)
                    .at(dup.span, "first here")
                    .at(span, "and again here"),
            );
        } else {
            self.verify_exceptions
                .push(VerifyException { class, unit, span });
        }
    }

    fn parse_collects(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        if bad_priority(node) {
            return;
        }
        let collected = string_args(node).first().map(|s| s.to_string());
        let into = prop(node, "into");
        match (collected, into, priority(node)) {
            (Some(collected), _, _)
                if collected.is_empty()
                    || collected.contains('/')
                    || matches!(collected.as_str(), "." | "..") =>
            {
                issues.push(
                    Issue::new(format!("`{collected}` is not a filename"), src)
                        .at(node.name().span(), "the collected name goes here")
                        .help("the build reads each contribution from this name inside the contributing component, so it is a plain name such as `flatpaks.list`"),
                );
            }
            (Some(collected), Some(into), Some(priority)) if into.starts_with('/') => {
                self.collects.push(Collect {
                    file: collected,
                    into: into.to_string(),
                    priority,
                    span: node.name().span().into(),
                })
            }
            (collected, into, priority) => {
                let missing = if collected.is_none() {
                    "the filename it collects"
                } else if into.is_none() {
                    "into=, where the build puts them"
                } else if priority.is_none() {
                    "priority=, where a contribution lands when it names none"
                } else {
                    "an absolute into="
                };
                issues.push(
                    Issue::new(format!("`collects` needs {missing}"), src)
                        .at(node.name().span(), "incomplete")
                        .help("`collects \"justfile.inc\" into=\"/usr/share/just/justfile.apps\" priority=500`"),
                );
            }
        }
    }

    fn parse_contributes(&mut self, node: &KdlNode, dir: &Path, src: &Source, issues: &mut Issues) {
        if bad_priority(node) {
            return;
        }
        let contributed = string_args(node).first().map(|s| s.to_string());
        match (contributed, priority(node)) {
            (Some(contributed), Some(priority)) => {
                if !dir.join(&contributed).is_file() {
                    issues.push(
                        Issue::new(
                            format!("`{}` orders a {contributed} it does not ship", self.path),
                            src,
                        )
                        .at(node.name().span(), "nothing to order")
                        .help("shipping the file is what contributes it; this node only says where it lands"),
                    );
                } else if let Some(dup) = self.contributes.iter().find(|c| c.file == contributed) {
                    issues.push(
                        Issue::new(format!("`{contributed}` is ordered twice"), src)
                            .at(dup.span, "first here")
                            .at(node.name().span(), "and again here"),
                    );
                } else {
                    self.contributes.push(Contribution {
                        file: contributed,
                        priority,
                        span: node.name().span().into(),
                    });
                }
            }
            (contributed, _) => {
                let missing = match contributed.is_none() {
                    true => "the filename it contributes",
                    false => "priority=, which is the only thing it declares",
                };
                issues.push(
                    Issue::new(format!("`contributes` needs {missing}"), src)
                        .at(node.name().span(), "incomplete")
                        .help("`contributes \"justfile.inc\" priority=900`, for a component that has to land after the rest"),
                );
            }
        }
    }

    fn parse_fragment(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        let position = prop(node, "position").filter(|p| matches!(*p, "before" | "after" | "tail"));
        self.fragment_position = match position {
            Some("after") => Position::After,
            Some("tail") => Position::Tail,
            _ => Position::Before,
        };
        self.standard_layer = boolean(node, "standard-layer").unwrap_or(true);

        if !self.standard_layer {
            if let Some(span) = position.and_then(|_| prop_span(node, "position")) {
                issues.push(
                    Issue::new(
                        "`position` says nothing without a standard layer",
                        src,
                    )
                    .at(span, "there is nothing to be before or after")
                    .help("`standard-layer #false` makes the fragment the only thing this component emits"),
                );
            }
        }
    }

    fn parse_declared(
        &mut self,
        phase: Phase,
        node: &KdlNode,
        dir: &Path,
        src: &Source,
        issues: &mut Issues,
    ) {
        let Some(declared) = string_arg(node) else {
            return;
        };
        let span: Span = node.name().span().into();
        if !plain_path(declared) {
            issues.push(
                Issue::new(
                    format!("`{declared}` has a character that a declared path cannot hold"),
                    src,
                )
                .at(span, "not a plain path")
                .help("a declared path holds letters, digits and `. _ - + /`"),
            );
            return;
        }
        let path = Path::new(declared);
        if path.is_absolute()
            || path
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            issues.push(
                Issue::new(
                    format!("`{declared}` is not a path inside this component"),
                    src,
                )
                .at(span, "a declaration names component content")
                .help(format!(
                    "name a relative path inside this component, such as `{}`",
                    phase_example(phase)
                )),
            );
            return;
        }
        let ships = |at: &Path| match phase {
            Phase::Files => at.join(path).is_dir(),
            Phase::Repo | Phase::Packages | Phase::Script | Phase::Finalize => {
                at.join(path).is_file()
            }
        };
        let variants = std::fs::read_dir(dir.join(layout::VARIANTS))
            .into_iter()
            .flatten()
            .flatten()
            .map(|variant| variant.path());
        if !ships(dir) && !variants.into_iter().any(|variant| ships(&variant)) {
            issues.push(
                Issue::new(
                    format!("`{}` declares `{declared}` but does not ship it", self.path),
                    src,
                )
                .at(span, format!("{declared} is missing"))
                .help("ship the path in the component or in one of its variants"),
            );
            return;
        }
        self.declared.push(Declared {
            phase,
            path: declared.to_string(),
            span,
        });
    }

    fn parse_helpers(&mut self, node: &KdlNode, dir: &Path, src: &Source, issues: &mut Issues) {
        for helper in string_args(node) {
            let path = Path::new(helper);
            if !plain_path(helper) {
                issues.push(
                    Issue::new(
                        format!("`{helper}` has a character that a helper path cannot hold"),
                        src,
                    )
                    .at(node.name().span(), "not a plain path")
                    .help("a helper path holds letters, digits and `. _ - + /`"),
                );
            } else if path.is_absolute()
                || path
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                issues.push(
                    Issue::new(format!("`{helper}` is not a path inside this component"), src)
                        .at(node.name().span(), "helpers are component content")
                        .help("name a relative file shipped inside this component, such as `lib/packages.helper.sh`"),
                );
            } else if !dir.join(path).is_file() {
                issues.push(
                    Issue::new(
                        format!("`{}` declares a helper it does not ship", self.path),
                        src,
                    )
                    .at(node.name().span(), format!("{helper} is missing"))
                    .help("shipping the file is what makes it available to component layers"),
                );
            } else {
                self.helpers.push(Decl {
                    name: helper.to_string(),
                    span: node.name().span().into(),
                });
            }
        }
    }

    fn parse_packages(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        self.packages.extend(batch(node, src, issues, "package"));
    }

    fn parse_package_groups(&mut self, node: &KdlNode, src: &Source, issues: &mut Issues) {
        self.groups
            .extend(batch(node, src, issues, "package group"));
    }
}

pub(crate) fn coverages(node: &KdlNode, src: &Source, issues: &mut Issues) -> Vec<Coverage> {
    let Some(children) = node.children() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for child in children.nodes() {
        let benchmark = child.name().value().to_string();
        if benchmark.is_empty() {
            issues.push(
                Issue::new("a benchmark name is required inside `satisfies`", src)
                    .at(child.name().span(), "empty name")
                    .help("`satisfies { cis-fedora \"1.1.1.1\" }`"),
            );
            continue;
        }
        out.push(Coverage {
            benchmark,
            rules: child
                .entries()
                .iter()
                .filter(|entry| entry.name().is_none())
                .filter_map(|entry| entry.value().as_string().map(str::to_string))
                .collect(),
            span: child.name().span().into(),
        });
    }
    out
}

pub(crate) fn key_capability(kind: &str) -> String {
    format!("{kind}-key")
}

pub fn parse_key(node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<Key> {
    let kind = string_arg(node)?.to_string();
    let generator = child(node, "generator")?;
    let public = child(node, "public")?;
    let private = child(node, "private")?;

    let path = string_arg(public)?;
    if !path.starts_with('/') || path.split('/').any(|part| part == "..") {
        issues.push(
            Issue::new(format!("`{path}` is not an absolute path in the image"), src)
                .at(public.name().span(), "the public half goes here")
                .help("it is the path the built image ships the public half at, and the component's files/ overlay is what puts it there"),
        );
        return None;
    }

    let name = string_arg(private)?;
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        issues.push(
            Issue::new(format!("`{name}` is not a filename"), src)
                .at(private.name().span(), "the private half is written here")
                .help("the private half is written under keys/private/ and never committed, so it is a plain name"),
        );
        return None;
    }

    let profile = prop(generator, "profile").map(str::to_string);
    let format = prop(public, "format").unwrap_or("pem").to_string();
    if profile.as_deref() == Some("pcr-signing") && format != "pem" {
        issues.push(
            Issue::new(
                format!("`pcr-signing` writes a PEM public key, and `format` says {format}"),
                src,
            )
            .at(public.name().span(), "the public half goes here")
            .help(
                "ukify embeds it and systemd-cryptenroll verifies the policy with it, \
                 and both read PEM",
            ),
        );
        return None;
    }

    let bits = match prop_span(generator, "bits") {
        Some(_) => ranged(generator, "bits", KEY_SIZES)?,
        None => BITS,
    };
    Some(Key {
        kind,
        generator: string_arg(generator)
            .filter(|g| GENERATORS.contains(g))?
            .to_string(),
        profile,
        bits,
        public: path.to_string(),
        format,
        private: name.to_string(),
        span: node.name().span().into(),
    })
}

pub fn satisfies_span(kdl: &str) -> Option<Span> {
    let doc: KdlDocument = kdl.parse().ok()?;
    let node = doc
        .nodes()
        .iter()
        .find(|node| node.name().value() == "satisfies")?;
    Some(node.span().into())
}

#[derive(Default)]
pub(crate) struct PackageLine {
    pub node: Option<Span>,
    pub names: Vec<String>,
}

fn package_names(node: &KdlNode) -> Vec<String> {
    crate::parse::names(node)
        .into_iter()
        .map(|named| named.name.to_string())
        .collect()
}

fn gather_packages(nodes: &[&KdlNode], names: &mut Vec<String>) {
    for node in nodes {
        match node.name().value() {
            "packages" => names.extend(package_names(node)),
            // A gated package counts as listed so that the same name is not added a second time.
            "on" => {
                let below: Vec<&KdlNode> = kids(node).iter().collect();
                gather_packages(&below, names);
            }
            _ => {}
        }
    }
}

fn package_line(nodes: &[&KdlNode]) -> PackageLine {
    let mut names = Vec::new();
    gather_packages(nodes, &mut names);
    let node = nodes
        .iter()
        .find(|node| node.name().value() == "packages")
        .map(|node| node.span().into());
    PackageLine { node, names }
}

pub(crate) fn packages(text: &str) -> Result<PackageLine, String> {
    let doc: KdlDocument = text.parse().map_err(|_| "is not valid KDL".to_string())?;
    let nodes: Vec<&KdlNode> = doc.nodes().iter().collect();
    Ok(package_line(&nodes))
}

pub(crate) fn inline_packages(src: &Source, spans: &[Span]) -> PackageLine {
    let held = crate::parse::image::nodes_at(src, spans);
    let nodes: Vec<&KdlNode> = held.iter().collect();
    package_line(&nodes)
}

pub(crate) fn check_package(name: &str) -> Option<&'static str> {
    // The build resolves an option's value later.
    // Each option reference stands in as the valid token `x` so that only the literal text is judged.
    let literal = resolve_options::interpolate(name, |_| "x".to_string());
    bad_package(&literal)
}

#[derive(Default)]
pub struct Summary {
    pub description: String,
    pub hidden: bool,
    pub provides: Vec<String>,
    pub exclusive: Vec<String>,
    pub fallback: Vec<String>,
    pub targets: Vec<String>,
    pub requires: Vec<String>,
    pub prefers: std::collections::BTreeMap<String, String>,
    pub imports: Vec<String>,
    pub own_imports: Vec<String>,
    pub keys: Vec<String>,
    pub args: Vec<String>,
    pub options: Vec<String>,
    pub satisfies: Vec<String>,
}

fn default(doc: &KdlDocument, name: &str) -> String {
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "option" && string_arg(node) == Some(name))
        .find_map(|node| child(node, "default").and_then(string_arg))
        .unwrap_or_default()
        .to_string()
}

fn names_library(node: &KdlNode) -> bool {
    prop(node, "library").is_some() || kids(node).iter().any(names_library)
}

pub fn summary(file: &Path, at: &str) -> Summary {
    let Some(doc) = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| text.parse::<KdlDocument>().ok())
    else {
        return Summary::default();
    };
    let nodes: Vec<&KdlNode> = doc
        .nodes()
        .iter()
        .flat_map(|node| match node.name().value() {
            "on" => kids(node).iter().collect(),
            _ => vec![node],
        })
        .collect();
    let strings = |name: &str| -> Vec<String> {
        nodes
            .iter()
            .filter(|node| node.name().value() == name)
            .flat_map(|node| node.entries())
            .filter(|entry| entry.name().is_none())
            .filter_map(|entry| entry.value().as_string().map(str::to_string))
            .collect()
    };
    let listed = |name: &str| listed(nodes.iter().copied(), name);
    let based = doc.nodes().iter().any(|node| node.name().value() == "base");
    let mut provides = listed("provides");
    provides.extend(strings("key").iter().map(|kind| key_capability(kind)));
    provides.extend(based.then(|| BASE_IMAGE.to_string()));
    let with_role = |role: &str| -> Vec<String> {
        nodes
            .iter()
            .filter(|node| node.name().value() == "provides")
            .flat_map(|node| names(node))
            .filter(|named| prop(named.node, "role") == Some(role))
            .map(|named| named.name.to_string())
            .collect()
    };
    let mut exclusive = with_role(EXCLUSIVE);
    exclusive.extend(based.then(|| BASE_IMAGE.to_string()));
    let fallback = with_role(FALLBACK);
    let root = components_root(file, at);
    let imports = |nodes: &[&KdlNode]| -> Vec<String> {
        tree_paths(nodes.iter().copied(), at, root.as_deref())
            .iter()
            .map(|path| resolve_options::interpolate(path, |name| default(&doc, name)))
            .collect()
    };
    let own: Vec<&KdlNode> = doc
        .nodes()
        .iter()
        .filter(|node| node.name().value() != "on" && !names_library(node))
        .collect();
    Summary {
        description: strings("description").join(" "),
        hidden: hidden_nodes(nodes.iter().copied()),
        provides,
        exclusive,
        fallback,
        targets: strings("targets"),
        requires: nodes
            .iter()
            .filter(|node| node.name().value() == "requires")
            .flat_map(|node| names(node))
            .map(|named| named.name.to_string())
            .collect(),
        prefers: nodes
            .iter()
            .filter(|node| node.name().value() == "requires")
            .flat_map(|node| names(node))
            .filter_map(|named| {
                Some((
                    named.name.to_string(),
                    prop(named.node, "prefer")?.to_string(),
                ))
            })
            .collect(),
        imports: imports(&nodes),
        own_imports: imports(&own),
        keys: strings("key"),
        args: strings("arg"),
        options: strings("option"),
        satisfies: nodes
            .iter()
            .filter(|node| node.name().value() == "satisfies")
            .filter_map(|node| node.children())
            .flat_map(KdlDocument::nodes)
            .flat_map(KdlNode::entries)
            .filter(|entry| entry.name().is_none())
            .filter_map(|entry| entry.value().as_string().map(str::to_string))
            .collect(),
    }
}

pub fn offered_base(
    dir: &Path,
    name: String,
    owner: Option<String>,
) -> Option<crate::model::component::BaseComponent> {
    let manifest = std::fs::read_to_string(dir.join(crate::layout::MANIFEST_FILE)).ok()?;
    let doc: KdlDocument = manifest.parse().ok()?;
    let nodes = doc.nodes();
    let one = |want: &str| -> String {
        nodes
            .iter()
            .find(|node| node.name().value() == want)
            .and_then(string_arg)
            .unwrap_or_default()
            .to_string()
    };
    let base = base_block(
        nodes.iter().find(|node| node.name().value() == "base")?,
        &Source::new("base", String::new()),
        &mut Issues::default(),
    );
    let own = listed(nodes.iter(), "provides");
    let nodes: Vec<&KdlNode> = nodes
        .iter()
        .flat_map(|node| match node.name().value() {
            "on" if gate(
                node,
                &Source::new("on", String::new()),
                &mut Issues::default(),
            )
            .applies(&own) =>
            {
                kids(node).iter().collect()
            }
            _ => vec![node],
        })
        .collect();
    let listed = |want: &str| listed(nodes.iter().copied(), want);
    let version = nodes
        .iter()
        .find(|node| node.name().value() == "option" && string_arg(node) == Some("version"))
        .and_then(|node| child(node, "default"))
        .and_then(string_arg)
        .map(str::to_string);
    let image = crate::resolve::options::interpolate(&base.template, |option| match option {
        "version" => version.clone().unwrap_or_default(),
        _ => String::new(),
    });
    Some(crate::model::component::BaseComponent {
        imports: tree_paths(
            nodes.iter().copied(),
            &name,
            components_root(&dir.join(layout::MANIFEST_FILE), &name).as_deref(),
        ),
        name,
        owner,
        image,
        provides: listed("provides"),
        requires: listed("requires"),
        about: one("description"),
        version,
        scap_content: base.scap_content,
        bootloaders: base.bootloaders,
    })
}

fn hidden_nodes<'a>(nodes: impl IntoIterator<Item = &'a KdlNode>) -> bool {
    nodes
        .into_iter()
        .any(|node| node.name().value() == "hidden" && bool_arg(node) == Some(true))
}

pub(crate) fn hidden(file: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(file) else {
        return false;
    };
    let Ok(doc) = text.parse::<KdlDocument>() else {
        return false;
    };
    hidden_nodes(doc.nodes().iter())
}

pub(crate) fn inline_hidden(src: &Source, spans: &[Span]) -> bool {
    hidden_nodes(crate::parse::image::nodes_at(src, spans).iter())
}

pub fn check_unlisted(list: &List, root: &Path, disk: &Disk, issues: &mut Issues) {
    let mut listed: BTreeSet<String> = list
        .builds
        .iter()
        .map(|build| build.component.clone())
        .collect();
    listed.extend(
        list.images
            .iter()
            .flat_map(|image| image.listed())
            .map(|entry| entry.path.clone()),
    );

    for dir in disk.components() {
        if !crate::model::image::is_local_path(dir) {
            let file = layout::manifest(root, dir);
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let src = Source::new(file.display().to_string(), text.clone());
            let span = text
                .parse::<KdlDocument>()
                .ok()
                .and_then(|doc| {
                    doc.nodes()
                        .first()
                        .map(|node| Span::from(node.name().span()))
                })
                .unwrap_or_default();
            issues.push(
                Issue::new(format!("`{dir}` is not a component path"), &src)
                    .at(span, "not a component path")
                    .help(
                        "A component directory name takes lowercase letters, digits and dashes \
                         and may end in one `@<tag>`. A dot separates path segments. A component \
                         directory or file name may not contain one.",
                    ),
            );
            continue;
        }
        if listed.contains(dir) {
            continue;
        }
        let file = layout::manifest(root, dir);
        if let Ok(text) = std::fs::read_to_string(&file) {
            Component::parse_against(
                Place {
                    path: dir,
                    home: &layout::component(root, dir),
                    root,
                    library: None,
                    outside: false,
                    build: false,
                    origins: Some(&layout::origins(root)),
                },
                text,
                None,
                RepoSchema {
                    version: list.schema_version,
                    src: &list.repo_src,
                },
                issues,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paths_of_a_tree_leave_out_an_inline_definitions_own_nodes() {
        let doc: KdlDocument = "tools {\n    permissions { scripts { network #true; }; }\n}\nhardware {\n    nvidia\n}\n"
            .parse()
            .unwrap();
        assert_eq!(
            tree_paths(doc.nodes(), "", None),
            vec!["tools", "hardware", "hardware/nvidia"]
        );
    }

    #[test]
    fn a_dotted_inline_definition_has_the_paths_of_its_nested_form() {
        let root =
            std::env::temp_dir().join(format!("buildc-tree-paths-inline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a")).unwrap();
        let paths = |text: &str| {
            let doc: KdlDocument = text.parse().unwrap();
            tree_paths(doc.nodes(), "a", Some(&root))
        };
        let dotted = paths("tools.extra {\n    packages \"vim\"\n}\n");
        let nested = paths("tools {\n    extra {\n        packages \"vim\"\n    }\n}\n");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(nested, ["tools", "tools/extra"]);
        assert_eq!(dotted, nested);
    }

    #[test]
    fn each_segment_of_a_dotted_name_takes_its_library_and_its_pin() {
        let listed = |text: &str| -> Vec<(String, Option<String>, Option<String>, bool)> {
            let mut issues = Issues::default();
            let text = format!("schema-version 1\n{text}");
            let component =
                Component::parse("x", "x", Path::new("."), text, None, &mut issues).unwrap();
            assert_eq!(issues.findings(), Vec::<String>::new());
            component
                .imports
                .into_iter()
                .map(|import| (import.path, import.library, import.pin, import.organises))
                .collect()
        };
        let dotted = listed("tools.shell library=\"up\" pin=\"v1\" {\n    zsh\n}\n");
        assert_eq!(
            dotted,
            listed("tools library=\"up\" pin=\"v1\" {\n    shell {\n        zsh\n    }\n}\n")
        );
        assert!(
            dotted.len() == 3
                && dotted
                    .iter()
                    .all(|(_, _, pin, _)| pin.as_deref() == Some("v1")),
            "{dotted:?}"
        );
    }

    #[test]
    fn a_sibling_file_component_is_found_below_the_component() {
        let root =
            std::env::temp_dir().join(format!("buildc-tree-paths-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/b.kdl"), "").unwrap();
        let doc: KdlDocument = "b\n".parse().unwrap();
        let paths = tree_paths(doc.nodes(), "a", Some(&root));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(paths, ["a/b"]);
    }

    #[test]
    fn a_node_that_names_a_library_reads_the_root_of_that_library() {
        let root =
            std::env::temp_dir().join(format!("buildc-tree-paths-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/b.kdl"), "").unwrap();
        std::fs::create_dir_all(root.join("a/c")).unwrap();
        let doc: KdlDocument = "b library=\"other\"\nc {\n    d library=\"other\"\n}\n"
            .parse()
            .unwrap();
        let paths = tree_paths(doc.nodes(), "a", Some(&root));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(paths, ["b", "a/c", "c/d"]);
    }

    fn messages(text: &str) -> Vec<String> {
        let text = format!("schema-version 1\n{text}");
        let doc: KdlDocument = text.parse().expect("valid KDL");
        let src = Source::new("component.kdl", text);
        let mut issues = Issues::default();
        check_doc(&doc, &COMPONENT, &src, &mut issues);
        issues.findings()
    }

    fn parsed(name: &str, text: &str) -> Vec<String> {
        let mut issues = Issues::default();
        let text = format!("schema-version 1\n{text}");
        Component::parse(name, name, Path::new("."), text, None, &mut issues);
        issues.findings()
    }

    #[test]
    fn a_package_line_holds_the_first_packages_node_and_every_listed_name() {
        let text =
            "schema-version 1\n\npackages {\n    \"htop\"\n}\non \"fedora\" { packages \"git\" }\n";
        let line = packages(text).expect("valid KDL");
        assert_eq!(line.node.map(|node| node.offset), text.find("packages"));
        assert_eq!(line.names, ["htop", "git"]);
    }

    #[test]
    fn a_manifest_declares_its_schema_version() {
        let doc: KdlDocument = "packages \"nano\"\n".parse().expect("valid KDL");
        let src = Source::new("component.kdl", "packages \"nano\"\n");
        let mut issues = Issues::default();
        check_doc(&doc, &COMPONENT, &src, &mut issues);
        assert_eq!(
            issues.findings(),
            ["this file declares no `schema-version`"]
        );
    }

    #[test]
    fn targets_names_capabilities() {
        let text = "schema-version 1\n\ntargets \"rpm\" \"debian\"\n";
        let mut issues = Issues::default();
        let component = Component::parse(
            "editor",
            "editor",
            Path::new("."),
            text.to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(component.targets, ["rpm", "debian"]);
        assert_eq!(
            parsed("path-target", "targets \"/rpm\""),
            ["`/rpm` is a path where a capability is named"]
        );
    }

    #[test]
    fn an_out_of_range_priority_is_reported_once() {
        let found = parsed("absent", "contributes \"other.inc\" priority=-1\n");
        assert_eq!(found, ["`priority` is a number from 0 to 9999"]);
    }

    #[test]
    fn an_out_of_range_key_size_drops_the_key() {
        let text = "key \"secureboot\" {\n\
                    generator \"openssl\" bits=-1\n\
                    public \"/usr/share/secureboot/sb_cert.der\"\n\
                    private \"MOK.priv\"\n\
                    }\n";
        let mut issues = Issues::default();
        let component = Component::parse(
            "keys",
            "keys",
            Path::new("."),
            format!("schema-version 1\n{text}"),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(component.keys.is_empty());
        assert_eq!(issues.findings(), ["`bits` is a number from 2048 to 16384"]);
    }

    #[test]
    fn a_witness_names_one_capability() {
        let found = parsed(
            "located",
            "provides \"one\" \"two\" witness=\"/usr/bin/one\"\n\
             provides \"three\" build-only=#true\n\
             provides \"four\" witness=\"usr/four\"\n\
             requires \"/usr/bin/five\"\n",
        );
        assert!(
            found
                .iter()
                .any(|m| m.contains("`witness` describes one name, and this `provides` writes 2")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|m| m.contains("describes a `witness`")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.contains("`usr/four` is not an absolute path")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|m| m.contains("`/usr/bin/five` is a path where")),
            "{found:?}"
        );

        let text = "provides \"helpers\" witness=\"/usr/libexec/helpers.sh\" build-only=#true\n";
        let component = Component::parse(
            "kept",
            "kept",
            Path::new("."),
            text.to_string(),
            None,
            &mut Issues::default(),
        )
        .expect("a component");
        assert_eq!(component.provides[0].name, "helpers");
        assert_eq!(component.files[0].file, "/usr/libexec/helpers.sh");
        assert!(component.files[0].build_only);
        assert_eq!(key_capability("secureboot"), "secureboot-key");
    }

    #[test]
    fn a_block_gives_each_name_its_own_properties() {
        let text = "schema-version 1\nprovides {\n    \"one\"\n    \"two\" witness=\"/usr/bin/two\" role=\"exclusive\"\n}\nrequires { \"three\"; \"four\"; }\n";
        let mut issues = Issues::default();
        let component = Component::parse(
            "block",
            "block",
            Path::new("."),
            text.to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let provided: Vec<&str> = component.provides.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(provided, ["one", "two"]);
        assert_eq!(component.files.len(), 1);
        assert_eq!(component.files[0].name, "two");
        assert_eq!(component.exclusive, ["two"]);
        let required: Vec<&str> = component.requires.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(required, ["three", "four"]);
    }

    #[test]
    fn a_block_refuses_a_property_on_itself_and_two_names_on_one_line() {
        let found = parsed(
            "block-refused",
            "provides role=\"exclusive\" {\n    \"one\"\n}\nrequires {\n    \"a\" \"b\"\n}\n",
        );
        assert!(
            found.contains(&"`role` describes one name of the `provides` block".to_string()),
            "{found:?}"
        );
        assert!(
            found.contains(&"`b` is a second name on one line of the block".to_string()),
            "{found:?}"
        );
    }

    #[test]
    fn a_list_node_refuses_a_positional_that_is_no_name() {
        let found = parsed(
            "number-refused",
            "requires 5 {\n    \"a\"\n}\npackages {\n    \"htop\" 5\n}\nprovides \"one\" 7\n",
        );
        assert_eq!(
            found,
            [
                "a `requires` name has to be a string",
                "`requires` writes names on its line and a block",
                "`5` is a second name on one line of the block",
                "a `provides` name has to be a string",
            ]
        );
    }

    #[test]
    fn a_base_block_holds_only_the_base_fields() {
        let found = parsed(
            "base-block",
            "base \"example\" { bootloader \"grub2\"; packages \"vim\"; }",
        );
        assert_eq!(found, ["`base` holds no `packages`"]);
    }

    #[test]
    fn a_packages_block_installs_as_one_batch_under_its_enablerepo() {
        let text = "schema-version 1\ntargets \"fedora\"\npackages enablerepo=\"secureblue\" {\n    \"trivalent\"\n    \"trivalent-qt6-ui\"\n}\npackages \"htop\"\n";
        let mut issues = Issues::default();
        let component = Component::parse(
            "batch",
            "batch",
            Path::new("."),
            text.to_string(),
            Some(&["fedora".to_string()]),
            &mut issues,
        )
        .expect("a component");
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let batches: Vec<(Vec<String>, Option<String>)> = component
            .packages
            .iter()
            .map(|batch| (batch.packages.clone(), batch.enablerepo.clone()))
            .collect();
        assert_eq!(
            batches,
            [
                (
                    vec!["trivalent".to_string(), "trivalent-qt6-ui".to_string()],
                    Some("secureblue".to_string())
                ),
                (vec!["htop".to_string()], None),
            ]
        );
    }

    #[test]
    fn a_package_name_in_a_block_refuses_a_property() {
        let found = parsed(
            "package-prop",
            "targets \"fedora\"\npackages {\n    \"trivalent\" enablerepo=\"secureblue\"\n}\n",
        );
        assert_eq!(
            found,
            ["`enablerepo` describes the whole batch, and this sits on one name"]
        );
    }

    #[test]
    fn a_refusal_wants_its_reason_and_is_kept_without_one() {
        let with = parsed(
            "refuses-well",
            r#"
description "refuses one rule"
targets "fedora"
refuses "set_password_hashing_algorithm_logindefs" \
    because="the base is on yescrypt, which is stronger than the SHA512 this asks for"
"#,
        );
        assert!(with.is_empty(), "{with:?}");

        let bare = r#"
description "refuses one rule and says nothing"
targets "fedora"
refuses "grub2_nousb_argument"
"#;
        let without = parsed("refuses-bare", bare);
        assert!(
            without
                .iter()
                .any(|m| m.contains("refused without a reason")
                    && m.contains("grub2_nousb_argument")),
            "{without:?}"
        );
        let mut issues = Issues::default();
        let component = Component::parse(
            "refuses-bare",
            "refuses-bare",
            Path::new("."),
            bare.to_string(),
            None,
            &mut issues,
        )
        .expect("a component missing only a reason still parses");
        assert_eq!(
            component
                .refuses
                .iter()
                .map(|r| r.rule.as_str())
                .collect::<Vec<_>>(),
            ["grub2_nousb_argument"]
        );

        let twice = messages(
            r#"
description "twice"
targets "fedora"
refuses "grub2_nousb_argument" because="one"
refuses "grub2_nousb_argument" because="two"
"#,
        );
        assert!(
            twice.iter().any(|m| m.contains("is refused twice")),
            "{twice:?}"
        );
    }

    #[test]
    fn a_version_is_read_from_a_named_package() {
        let mut issues = Issues::default();
        let text = "schema-version 1\nprovides \"libostree\" version=\"2025.3\" package=\"libostree-1-1\"\n";
        let component = Component::parse(
            "measured",
            "measured",
            Path::new("."),
            text.to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(
            component.provides[0].version.as_ref().map(Version::as_str),
            Some("2025.3")
        );
        assert_eq!(
            component.provides[0].package.as_deref(),
            Some("libostree-1-1")
        );
    }

    #[test]
    fn a_version_without_a_package_is_refused_and_dropped() {
        let mut issues = Issues::default();
        let text = "schema-version 1\nprovides \"libostree\" version=\"2025.3\"\n";
        let component = Component::parse(
            "unmeasured",
            "unmeasured",
            Path::new("."),
            text.to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(
            issues
                .findings()
                .iter()
                .any(|m| m.contains("carries a `version` and no `package`")),
            "{}",
            issues.plain()
        );
        assert!(component.provides[0].version.is_none());
    }

    #[test]
    fn a_minimum_parses_on_the_line_and_in_the_block() {
        let mut issues = Issues::default();
        let text = "schema-version 1\nrequires \"libostree\" min=\"2025.3\"\nrequires {\n    \"buildah\" min=\"1.44\"\n}\n";
        let component = Component::parse(
            "floors",
            "floors",
            Path::new("."),
            text.to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(issues.is_empty(), "{}", issues.plain());
        assert_eq!(
            component
                .requires
                .iter()
                .map(|decl| (decl.name.as_str(), decl.min.as_ref().map(Version::as_str)))
                .collect::<Vec<_>>(),
            [("libostree", Some("2025.3")), ("buildah", Some("1.44")),]
        );
    }

    #[test]
    fn a_minimum_that_is_not_dotted_is_refused() {
        let found = parsed("floor", "requires \"libostree\" min=\"2025.3-rc1\"\n");
        assert!(
            found.iter().any(|m| m.contains("is not a dotted version")),
            "{found:?}"
        );
    }

    #[test]
    fn an_offered_base_reads_the_tree_under_its_own_family_gate() {
        let dir = std::env::temp_dir().join(format!("buildc-offered-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(layout::MANIFEST_FILE),
            "on \"fedora\" \"rhel\" {\n    \"/build-environment/dnf\"\n}\non \"debian\" {\n    \"/build-environment/apt\"\n}\nbase \"quay.io/fedora/fedora-bootc:44\"\nprovides \"rpm\" \"fedora\"\n",
        )
        .unwrap();
        let base = offered_base(&dir, "base-image/fedora-bootc".to_string(), None).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(base.imports, ["build-environment/dnf"]);
    }

    #[test]
    fn a_summary_names_only_the_capabilities_declared_exclusive() {
        let dir = std::env::temp_dir().join(format!("buildc-exclusive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(layout::MANIFEST_FILE);
        std::fs::write(
            &file,
            "provides \"one\" role=\"exclusive\"\nprovides \"two\"\nkey \"cosign\" { generator \"cosign\" }\n",
        )
        .unwrap();
        let read = summary(&file, "");
        assert_eq!(read.exclusive, ["one"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_summary_names_only_the_capabilities_that_yield() {
        let file =
            std::env::temp_dir().join(format!("buildc-summary-yields-{}.kdl", std::process::id()));
        std::fs::write(
            &file,
            "provides \"one\" role=\"fallback\"\nprovides \"two\"\nrequires \"three\" role=\"fallback\"\n",
        )
        .unwrap();
        let read = summary(&file, "");
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read.fallback, ["one"]);
    }

    #[test]
    fn a_base_field_in_a_component_tree_points_at_the_base_block() {
        let mut issues = Issues::default();
        let text = "schema-version 1\nbootloader \"grub2\"\n";
        Component::parse(
            "a",
            "a",
            Path::new("."),
            text.to_string(),
            None,
            &mut issues,
        );
        assert!(
            issues
                .plain()
                .contains("`bootloader` belongs in the `base` block"),
            "{}",
            issues.plain()
        );
    }

    #[test]
    fn a_summary_reads_a_gated_requirement_and_a_gated_claim() {
        let dir = std::env::temp_dir().join(format!("buildc-gated-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(layout::MANIFEST_FILE);
        std::fs::write(
            &file,
            r#"
description "gated"
targets "fedora" "debian"
requires "everywhere"
satisfies { cis-fedora "1.1.1.1" }
on "fedora" {
    requires "on-fedora"
    satisfies { stig "CCI-000199" }
}
"#,
        )
        .unwrap();
        let read = summary(&file, "");
        assert_eq!(read.requires, ["everywhere", "on-fedora"]);
        assert_eq!(read.satisfies, ["1.1.1.1", "CCI-000199"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bare_child_is_read_below_the_component_then_at_the_library_root() {
        let root = std::env::temp_dir().join(format!("buildc-bare-child-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("components/hardware/nvidia/local")).unwrap();
        std::fs::create_dir_all(root.join("components/common")).unwrap();
        let mut issues = Issues::default();
        let text = "schema-version 1\nlocal\ncommon\n\"../shared\" library=\"upstream\"\n\"/fedora/build-environment\"\n";
        let component = Component::parse(
            "hardware/nvidia",
            "hardware/nvidia",
            &root,
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let read: Vec<_> = component
            .imports
            .iter()
            .map(|import| (import.path.as_str(), import.library.as_deref()))
            .collect();
        assert_eq!(
            read,
            [
                ("hardware/nvidia/local", None),
                ("common", None),
                ("hardware/shared", Some("upstream")),
                ("fedora/build-environment", None),
            ]
        );
    }

    #[test]
    fn a_quoted_relative_import_reads_its_children_below_it() {
        let root =
            std::env::temp_dir().join(format!("buildc-relative-child-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("components/component2/child")).unwrap();
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"../component2\" {\n    child\n}\n";
        let component = Component::parse("parent", "parent", &root, text.into(), None, &mut issues)
            .expect("the manifest parses");
        std::fs::remove_dir_all(&root).unwrap();
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let read: Vec<_> = component
            .imports
            .iter()
            .map(|import| import.path.as_str())
            .collect();
        assert_eq!(read, ["component2", "component2/child"]);
    }

    #[test]
    fn a_quoted_component_block_lists_the_component_it_names_and_its_children_below_it() {
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"/hardware\" {\n    version \"\"\n    nvidia\n}\n";
        let component = Component::parse(
            "desktop/workstation",
            "desktop/workstation",
            Path::new("."),
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let read: Vec<_> = component
            .imports
            .iter()
            .map(|import| (import.path.as_str(), import.organises))
            .collect();
        assert_eq!(read, [("hardware", false), ("hardware/nvidia", false)]);
        assert_eq!(
            component.imports[0]
                .options
                .iter()
                .map(|option| option.name.as_str())
                .collect::<Vec<_>>(),
            ["version"]
        );
    }

    #[test]
    fn a_default_variant_with_no_variants_is_refused() {
        let mut issues = Issues::default();
        let text = "schema-version 1\ndefault-variant \"lean\"\n";
        let component = Component::parse(
            "desktop/workstation",
            "desktop/workstation",
            Path::new("."),
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        let _ = component;
        let found = issues.findings();
        assert!(
            found
                .iter()
                .any(|message| message.contains("as its default variant")),
            "{found:?}"
        );
    }

    #[test]
    fn a_quoted_component_block_selects_a_variant() {
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"/hardware\" variant=\"fast\"\n";
        let component = Component::parse(
            "desktop/workstation",
            "desktop/workstation",
            Path::new("."),
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        assert_eq!(component.imports[0].variant.as_deref(), Some("fast"));
    }

    #[test]
    fn a_quoted_path_that_names_no_component_is_refused() {
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"/\"\n";
        Component::parse(
            "desktop/workstation",
            "desktop/workstation",
            Path::new("."),
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        let found = issues.findings();
        assert!(
            found
                .iter()
                .any(|message| message.contains("`/` names no component")),
            "{found:?}"
        );
    }

    #[test]
    fn a_quoted_relative_path_names_a_component() {
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"./cuda\"\n\"../gnome\"\n";
        let component = Component::parse(
            "desktop/kde",
            "desktop/kde",
            Path::new("."),
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let read: Vec<_> = component
            .imports
            .iter()
            .map(|import| import.path.as_str())
            .collect();
        assert_eq!(read, ["desktop/kde/cuda", "desktop/gnome"]);
    }

    #[test]
    fn a_quoted_path_that_climbs_above_the_root_or_is_not_a_path_is_refused() {
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"../../..\" { one }\n\"/Bad_Name\" { two }\n";
        Component::parse("a/b", "a/b", Path::new("."), text.into(), None, &mut issues)
            .expect("the manifest parses");
        let found = issues.findings();
        for wanted in [
            "climbs above the library root",
            "`/Bad_Name` is not a component path",
        ] {
            assert!(
                found.iter().any(|message| message.contains(wanted)),
                "{wanted}: {found:?}"
            );
        }
    }

    #[test]
    fn a_tree_child_reads_the_library_and_pin_of_the_segment_above_it() {
        let mut issues = Issues::default();
        let text = "schema-version 1\n\"/apps\" library=\"upstream\" pin=\"v1\" {\n    flatpak\n    browser pin=\"v2\"\n}\n";
        let component = Component::parse(
            "tree",
            "tree",
            Path::new("."),
            text.into(),
            None,
            &mut issues,
        )
        .expect("the manifest parses");
        assert!(issues.findings().is_empty(), "{:?}", issues.findings());
        let read: Vec<_> = component
            .imports
            .iter()
            .map(|import| {
                (
                    import.path.as_str(),
                    import.library.as_deref(),
                    import.pin.as_deref(),
                    import.organises,
                )
            })
            .collect();
        assert_eq!(
            read,
            [
                ("apps", Some("upstream"), Some("v1"), true),
                ("apps/flatpak", Some("upstream"), Some("v1"), false),
                ("apps/browser", Some("upstream"), Some("v2"), false),
            ]
        );
    }

    #[test]
    fn a_tree_child_with_an_argument_is_refused() {
        assert_eq!(
            parsed("stray", "drives \"a truck\""),
            ["`drives` takes no argument"]
        );
    }

    #[test]
    fn a_manifest_node_that_takes_no_gate_is_refused_in_one() {
        let found = parsed("gated", "on \"fedora\" { targets \"fedora\"; }");
        assert!(
            found.contains(&"`targets` is not gated".to_string()),
            "{found:?}"
        );
    }

    #[test]
    fn an_on_block_gates_and_a_base_provides_any_family() {
        let gate = parsed("gated", "on \"fedora\" { }");
        assert!(gate.contains(&"`on` gates nothing".to_string()), "{gate:?}");
        let base = parsed("base", "base \"example\"\nprovides \"arch\"");
        assert!(base.is_empty(), "{base:?}");
    }

    #[test]
    fn an_arch_property_is_refused_on_targets_and_on() {
        let found = parsed(
            "arch",
            "targets \"fedora\" arch=\"x86_64\"\non \"fedora\" arch=\"x86_64\" { packages \"vim\" }",
        );
        assert_eq!(
            found,
            [
                "`arch` is not a `targets` property",
                "`arch` is not an `on` property"
            ]
        );
    }

    #[test]
    fn hidden_is_false_by_default_and_true_when_declared() {
        let mut issues = Issues::default();
        let plain = Component::parse(
            "plain",
            "plain",
            Path::new("."),
            "schema-version 1\ndescription \"plain\"\n".to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(!plain.hidden);
        let hidden = Component::parse(
            "hidden",
            "hidden",
            Path::new("."),
            "schema-version 1\nhidden #true\n".to_string(),
            None,
            &mut issues,
        )
        .expect("a component");
        assert!(hidden.hidden);
        assert!(issues.plain().is_empty(), "{:?}", issues.plain());
    }

    #[test]
    fn a_summary_reads_a_component_block_as_its_instance_and_children() {
        let file = std::env::temp_dir().join(format!(
            "buildc-summary-component-{}.kdl",
            std::process::id()
        ));
        std::fs::write(
            &file,
            "schema-version 1\n\"/hardware\" {\n    version \"\"\n    nvidia\n}\n",
        )
        .unwrap();
        let summary = summary(&file, "");
        std::fs::remove_file(&file).unwrap();
        assert_eq!(summary.imports, ["hardware", "hardware/nvidia"]);
    }

    #[test]
    fn a_summary_carries_the_hidden_flag() {
        let file =
            std::env::temp_dir().join(format!("buildc-summary-hidden-{}.kdl", std::process::id()));
        std::fs::write(&file, "schema-version 1\nhidden #true\n").unwrap();
        let summary = summary(&file, "");
        std::fs::remove_file(&file).unwrap();
        assert!(summary.hidden);
    }

    #[test]
    fn a_summary_leaves_hidden_false() {
        let file = std::env::temp_dir().join(format!(
            "buildc-summary-not-hidden-{}.kdl",
            std::process::id()
        ));
        std::fs::write(&file, "schema-version 1\nhidden #false\n").unwrap();
        let summary = summary(&file, "");
        std::fs::remove_file(&file).unwrap();
        assert!(!summary.hidden);
    }

    #[test]
    fn hidden_takes_a_boolean_alone() {
        assert_eq!(
            messages("hidden \"yes\""),
            ["`hidden` takes #true or #false"]
        );
    }

    #[test]
    fn the_table_catches_what_the_corpus_does_not() {
        let found = messages(
            r#"
targets "fedora"
description
description "twice"
provides
provides "one" "two" witness="/usr/bin/one"
provides "three" build-only=#true
provides "four" witness="usr/four" build-only="yes" lifetime="long"
requires "/usr/bin/five"
mode "/etc/one"
secret
allow-verify "man-page-missing" unit=1 scope="image"
collects "justfile.inc" into="/etc/one" priority=90000 mode="append"
contributes "justfile.inc" priority=100 mode="append"
fragment "here" position="sideways" standard-layer="no" placement="last"
fragment
packages "one" enablerepo="two" weak=#true
package-groups "one" weak=#true
drives "a truck"
satisfies {
    "" "1.1.1.1"
    cis-fedora
    cis-fedora "1"
    cis-fedora "2"
}
satisfies
family
on "fedora" { }
on "fedora" { targets "debian"; packages }
"#,
        );
        assert_eq!(
            found,
            [
                "`description` needs a string",
                "`description` is declared twice",
                "`provides` needs a capability name",
                "`witness` describes one name, and this `provides` writes 2",
                "`build-only` takes #true or #false",
                "unknown `provides` property `lifetime`",
                "`mode` needs one path and one octal file mode",
                "`secret` needs a name",
                "`unit` must be a string",
                "unknown `allow-verify` property `scope`",
                "`priority` is a number from 0 to 9999",
                "unknown `collects` property `mode`",
                "unknown `contributes` property `mode`",
                "`fragment` takes no arguments",
                "`position` must be \"before\", \"after\" or \"tail\"",
                "`standard-layer` must be #true or #false",
                "unknown fragment property `placement`",
                "`fragment` is declared twice",
                "unknown `packages` property `weak`",
                "unknown `package-groups` property `weak`",
                "`cis-fedora` has no rules listed",
                "benchmark `cis-fedora` is declared twice",
                "`satisfies` is declared twice",
                "`packages` needs at least one name",
            ]
        );
    }

    #[test]
    fn a_mode_may_name_a_file_that_a_later_declared_tree_ships() {
        let root = std::env::temp_dir().join(format!("buildc-mode-family-{}", std::process::id()));
        let component = layout::component(&root, "one");
        let files = component.join("deb").join(layout::OVERLAY).join("etc");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("family.conf"), "deb\n").unwrap();

        let mut issues = Issues::default();
        Component::parse(
            "one",
            "one",
            &root,
            "schema-version 1\ndescription \"family mode\"\nmode \"/etc/family.conf\" \"0600\"\nfiles \"deb/files\"\n"
                .to_string(),
            None,
            &mut issues,
        );
        let found = issues.plain();
        assert!(!found.contains("does not ship"), "{found}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn modes_need_a_regular_overlay_file_and_a_standard_layer() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("buildc-mode-{}", std::process::id()));
        let component = layout::component(&root, "one");
        let files = component.join(layout::OVERLAY).join("etc");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("regular.conf"), "regular\n").unwrap();
        symlink("regular.conf", files.join("link.conf")).unwrap();
        std::fs::write(component.join("Containerfile.inc"), "RUN true\n").unwrap();

        let mut issues = Issues::default();
        Component::parse(
            "one",
            "one",
            &root,
            r#"
description "mode checks"
targets "fedora"
mode "/etc/link.conf" "0440"
mode "/etc/regular.conf" "0440"
fragment standard-layer=#false
"#
            .to_string(),
            None,
            &mut issues,
        );
        let found = issues.plain();
        assert!(
            found.contains("declares a mode for a file it does not ship"),
            "{found}"
        );
        assert!(
            found.contains("declares `mode \"/etc/regular.conf\"` with no standard layer"),
            "{found}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn package_groups_and_enablerepo_reach_both_dnf_families() {
        assert!(parsed(
            "dnf",
            r#"
description "package groups"
targets "fedora" "rhel"
package-groups "kde-desktop"
packages "tailscale" enablerepo="tailscale-stable"
"#
        )
        .is_empty());
    }

    #[test]
    fn a_gate_is_taken_where_it_applies_and_read_everywhere() {
        let manifest = r#"schema-version 1

description "gated"
targets "fedora" "debian" "ubuntu"
packages "curl"
on "fedora" {
    after "hardened-malloc"
    requires "malloc"
    satisfies { stig "CCI-000199" }
    packages "vim-enhanced" "BAD NAME"
}
on "debian" "ubuntu" { packages "vim" }
"#;
        let read = |family: Option<&str>| {
            let present: Option<Vec<String>> = family.map(|family| vec![family.to_string()]);
            let mut issues = Issues::default();
            let component = Component::parse(
                "gated",
                "gated",
                Path::new("."),
                manifest.to_string(),
                present.as_deref(),
                &mut issues,
            )
            .expect("the manifest parses");
            let packages: Vec<String> = component
                .packages
                .iter()
                .map(|batch| batch.packages.join(" "))
                .collect();
            let said: Vec<String> = issues.findings();
            (
                component.after.len(),
                component.requires.len(),
                component.satisfies.len(),
                packages,
                said,
            )
        };

        let (after, requires, satisfies, packages, said) = read(Some("fedora"));
        assert_eq!((after, requires, satisfies), (1, 1, 1));
        assert_eq!(packages, ["curl", "vim-enhanced"]);
        assert_eq!(
            said,
            ["package name `BAD NAME` has a character that is not allowed"]
        );

        let (after, requires, satisfies, packages, said) = read(Some("debian"));
        assert_eq!((after, requires, satisfies), (0, 0, 0));
        assert_eq!(packages, ["curl", "vim"]);
        assert_eq!(
            said,
            ["package name `BAD NAME` has a character that is not allowed"]
        );

        let (after, requires, satisfies, _, _) = read(None);
        assert_eq!((after, requires, satisfies), (1, 1, 1));
    }

    #[test]
    fn a_gate_takes_names_or_one_absent_capability() {
        assert!(parsed("present", "on \"docker\" { packages \"vim\" }").is_empty());
        assert!(parsed("absent", "on absent=\"flatpak\" { packages \"flatpak\" }").is_empty());
        for (name, text) in [
            ("neither", "on { packages \"vim\" }"),
            (
                "both",
                "on \"docker\" absent=\"flatpak\" { packages \"vim\" }",
            ),
        ] {
            assert_eq!(
                parsed(name, text),
                ["`on` names the capabilities it needs, or one with `absent=`"],
                "{name}"
            );
        }
    }

    #[test]
    fn the_table_holds_the_option_variant_and_asset_grammars() {
        let found = messages(
            r#"
targets "fedora"
option "fonts" type="list" scope="image" {
    default "A"
    default "B"
    describe "the fonts"
}
option "fonts" type="list"
variant "lean" scope="image" {
    set
}
variant "lean"
asset "starship" tracked=#true {
    pin {
        version
        sha256 "abc" from="upstream" algorithm="sha512"
    }
    checksum "abc"
}
asset "starship"
"#,
        );
        assert_eq!(
            found,
            [
                "unknown option property `scope`",
                "`default` is declared twice",
                "unknown node `describe` in an option",
                "option `fonts` is declared twice",
                "unknown variant property `scope`",
                "`set` needs an option name",
                "variant `lean` is declared twice",
                "unknown asset property `tracked`",
                "`version` needs a value",
                "`from` must be asset, sidecar or manual",
                "unknown sha256 property `algorithm`",
                "unknown node `checksum` in an asset",
                "asset `starship` is declared twice",
            ]
        );
    }

    #[test]
    fn a_pcr_signing_public_half_is_pem() {
        let found = parsed(
            "pcr",
            "description \"x\"\n\ntargets \"fedora\"\n\n\
             key \"pcr\" {\n\
             \x20   generator \"openssl\" profile=\"pcr-signing\" bits=4096\n\
             \x20   public \"/usr/share/secureboot/pcr.pub\" format=\"der\"\n\
             \x20   private \"pcr.priv\"\n\
             }\n",
        );
        assert_eq!(
            found,
            ["`pcr-signing` writes a PEM public key, and `format` says der"]
        );
    }

    #[test]
    fn a_root_file_name_keeps_a_suffix_only_after_a_stem() {
        assert_eq!(
            root_suffix("./ci/nightly.pipeline"),
            ("./ci/nightly", Some("pipeline"))
        );
        assert_eq!(root_suffix("./ci/.hidden"), ("./ci/.hidden", None));
        assert_eq!(root_suffix("./plain"), ("./plain", None));
    }
}
