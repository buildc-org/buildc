use crate::diag::{Issue, Issues, Source, Span};
use crate::layout;
use crate::model::image::is_name;
use crate::model::options::{check_values, is_null, Opt, OptType, Value};
use crate::parse::options::{args, is_setting, parse_option, setting, OPTIONAL as OPTION_OPTIONAL};
use crate::parse::schema::{check_doc, Arg, Kind, Node, Prop, Say, FILE_SCHEMA_VERSION};
use crate::parse::{child, kids, prop, string_arg, string_args, syntax_issue, variable};
use crate::plugin::{
    is_capability, Access, Command, Files, Hook, Param, Plugin, Requirement, Run, Secret,
    Selection, Wanted,
};
use kdl::{KdlDocument, KdlNode};
use std::path::{Path, PathBuf};

pub(crate) const TARGET_IMAGE: &str = "{target-image}";

const BARE: Say = Say::new(
    "an access entry takes no value",
    "unexpected value",
    "write the entry alone, as `kvm`",
);

#[rustfmt::skip]
const VALUE_DESCRIPTION: Node = Node::new("description", "What the value sets.")
    .example("\"The format of the output\"")
    .arg(Arg::Str, Say::new("`description` needs a string", "no description given", ""))
    .once("");

#[rustfmt::skip]
const CHOICES: Node = Node::new("choices", "The values that the option or the argument accepts.")
    .about("`buildc check` refuses a default or a `buildc.kdl` value outside the list. A plugin \
        command refuses a value outside the list when the user gives it. A `list` checks each \
        of its values. A `bool` takes no `choices`.")
    .example("\"json\" \"text\" \"yaml\"")
    .arg(Arg::Strs, Say::new("`choices` needs at least one value", "nothing listed",
        "`choices \"json\" \"text\"`"))
    .once("");

#[rustfmt::skip]
const VALUE_TYPE: Prop = Prop { name: "type", kind: Kind::One(&["string", "bool", "list", "secret", "password"]),
    desc: "The type of the value. A `secret` option is masked in the command form. It is never a flag, never fills a `{<name>}` value and never travels in `options`. It declares `optional=#true`. A `password` option is a string that the command form asks on two masked rows.",
    say: Say::new("unknown type `{}`", "not a type", "string, bool, list, secret or password"),
    missing: Say::new("this `{}` declares no `type`", "type= is required",
        "string, bool, list, secret or password; an untyped value cannot be checked") };

#[rustfmt::skip]
const NEEDS: Node = Node::new("needs", "The option that must hold a value before the command form takes this one.")
    .about("The command form shows the row as `not set` and takes no input until the named option \
        has a value. `requires` names a capability. A dependency between two options uses \
        `needs`.")
    .example("\"user\"")
    .arg(Arg::Str, Say::new("`needs` names one option", "no option named", "`needs \"user\"`"))
    .once("");

#[rustfmt::skip]
const FROM: Prop = Prop { name: "from", kind: Kind::One(&["builds", "files"]),
    desc: "Where the accepted values come from. `builds` offers the builds that `buildc.kdl` declares. \
        `files` offers the files under `in` whose names fit `match`. The container reads the chosen \
        file read-only at `/files/<name>/<file name>`. The argument's value is that path.",
    say: Say::new("`{}` is not a source of values", "not a source", "`from` takes `builds` or `files`"),
    missing: Say::NONE };

#[rustfmt::skip]
const REFERENCE: Prop = Prop { name: "reference", kind: Kind::Bool,
    desc: "Whether a `builds` value also takes an image reference. A value that holds `/` is a reference \
        and names its registry first, as `quay.io/fedora/fedora-bootc:44` does. `buildc` pulls the reference \
        and pins it to the pulled digest. `{target-image}` names that digest. The value itself becomes \
        the last part of the reference path without its tag, as `fedora-bootc`.",
    say: Say::NONE, missing: Say::NONE };

#[rustfmt::skip]
const IN: Prop = Prop { name: "in", kind: Kind::Str,
    desc: "The repository folder that a `files` value searches. It may read an option's value, as `in=\"{dir}\"` reads option `dir`.",
    say: Say::NONE, missing: Say::NONE };

#[rustfmt::skip]
const MATCH: Node = Node::new("match", "The file names that a `files` value accepts.")
    .about("`*` stands for any run of characters in a file name.")
    .example("\"*.qcow2\" \"*.raw\"")
    .arg(Arg::Strs, Say::new("`match` needs at least one pattern", "nothing listed",
        "`match \"*.qcow2\"`"))
    .once("");

#[rustfmt::skip]
const OPTIONAL: Prop = Prop { name: "optional", kind: Kind::Bool,
    desc: "Whether the plugin runs when the environment of buildc does not set the secret.",
    say: Say::NONE, missing: Say::NONE };

#[rustfmt::skip]
const ARG_DEFAULT: Node = Node::new("default", "The value that the command takes when the user gives none.")
    .example("\"example\"")
    .arg(Arg::Strs, Say::NONE)
    .once("");

#[rustfmt::skip]
const PARAM_TYPE: Prop = Prop { name: "type", kind: Kind::One(&["string", "bool", "list"]),
    desc: "The type of the value. A value with no `type` is a `string`.",
    say: Say::new("unknown type `{}`", "not a type", "string, bool or list"),
    missing: Say::NONE };

#[rustfmt::skip]
const PARAM: Node = Node::new("", "One value of the command, named by its node.")
    .example("type")
    .arg(Arg::None, Say::new("the node names the value and takes nothing on its line",
        "unexpected value", "write the fields in a block, as `type { default \"example\" }`"))
    .once("")
    .props(&[PARAM_TYPE, FROM, IN, REFERENCE], Say::new("unknown property `{}`", "not part of the schema",
        "a value carries `type`, `from`, `in` and `reference`"))
    .children(&[VALUE_DESCRIPTION, ARG_DEFAULT, CHOICES, MATCH], Say::new("unknown node `{}` in a value",
        "not part of the schema", "a value holds `description`, `default`, `choices` and `match`"));

#[rustfmt::skip]
const ARGS: Node = Node::new("args", "The positional arguments of the command, in the order that the user gives them.")
    .about("If `run` names no `args`, then a plugin with `terminal` access takes the words of the \
        command, then each argument in the order of the command's `args`, then each flag as `--<name>=<value>`. \
        A `bool` flag goes as `--<name>` or `--no-<name>`. A plugin that speaks the plugin protocol \
        takes only the words of the command and reads every value from `options` in buildc's first line.")
    .arg(Arg::None, Say::new("`args` holds its values in a block", "not a block",
        "write `args { type }`, with one value on each line"))
    .once("")
    .empty(Say::new("`args` has no values in it", "empty block",
        "omit the block; a command with no positional arguments declares nothing here"))
    .children(&[PARAM], Say::NONE);

#[rustfmt::skip]
const COMMAND_DESCRIPTION: Node = Node::new("description", "The help line of the command.")
    .example("\"writes the result for the target under out/\"")
    .arg(Arg::Str, Say::new("`description` needs a string", "no description given", ""))
    .once("");

#[rustfmt::skip]
const EXEC: Prop = Prop { name: "exec", kind: Kind::Str,
    desc: "The executable that the command runs in place of the one that `run` names. A subcommand inherits it. \
        If a child plugin serves the call, then the child runs its own `exec`.",
    say: Say::new("`exec` must be a path", "not a string", ""),
    missing: Say::NONE };

#[rustfmt::skip]
const SELECTION: Node = Node::new("", "A node whose name is one `{<option>}` segment runs the backend child that the option names.")
    .about("The parent option names the child for this call. `buildc.kdl` sets the option and \
        the option's flag sets it for one call. A property names an argument of \
        the command and a value. The node serves a call that gives the argument that value. A node \
        with no property serves every call of its command. A node whose option holds no value serves \
        no call. The first node in declaration order that serves a call runs. Each child node in the block sets an \
        argument or an option of the backend's `default` entry. A value may read an argument or flag of the command, \
        `{target-image}`, `{published-image}`, `{filesystem}`, `{bootloader}` and `{composefs}`. \
        An argument that takes a build or a file reads one argument of the same kind whole, such as \
        `target \"{target}\"`. \
        `buildc` sends the target image and its published reference to the backend by itself.")
    .example("\"{choice}\" kind=\"one\"")
    .arg(Arg::None, Say::NONE)
    .props(&[], Say::NONE)
    .children(&[], Say::NONE)
    .notes(&[
        "`buildc check` refuses two nodes that one call can meet unless the earlier node's option \
         is optional. It also refuses an option value that names no child folder and a value \
         that the backend does not accept.",
    ]);

#[rustfmt::skip]
const RUNS_DEFAULT: Node = Node::new("default", "Runs the `default` entry of the plugin under the name of this command.")
    .about("The command takes the arguments and options of the entry. It holds no node but `description` beside this one.")
    .arg(Arg::None, Say::new("`default` in a command takes no value", "unexpected value",
        "write `default` alone; the plugin's `commands` block holds the entry"))
    .once("");

#[rustfmt::skip]
const NESTED: Node = Node::new("command", "A subcommand of the subcommand. It holds the nodes of a subcommand.")
    .example("\"grandchild\"")
    .arg(Arg::Str, Say::new("`command` needs a name", "no name given", "`command \"grandchild\"`"))
    .unique(Say::new("command `{}` is declared twice", "already declared above", ""));

#[rustfmt::skip]
const SUBCOMMAND: Node = Node::new("command", "A subcommand of the command.")
    .example("\"child\"")
    .arg(Arg::Str, Say::new("`command` needs a name", "no name given", "`command \"child\"`"))
    .unique(Say::new("command `{}` is declared twice", "already declared above", ""))
    .props(&[EXEC], Say::new("unknown command property `{}`", "not part of the schema",
        "a command carries `exec`"))
    .children(&[COMMAND_DESCRIPTION, ARGS, COMMAND_OPTION, COMMAND_GROUP, NESTED, RUNS_DEFAULT, SELECTION], Say::NONE);

#[rustfmt::skip]
const COMMAND: Node = Node::new("command", "A command that the plugin adds to `buildc`.")
    .about("`buildc --help` lists the command without running the plugin. A command name cannot \
        be the name of a `buildc` command or of another enabled plugin's command.")
    .example("\"example\"")
    .arg(Arg::Str, Say::new("`command` needs a name", "no name given", "`command \"example\"`"))
    .unique(Say::new("command `{}` is declared twice", "already declared above", ""))
    .props(&[EXEC], Say::new("unknown command property `{}`", "not part of the schema",
        "a command carries `exec`"))
    .children(&[COMMAND_DESCRIPTION, ARGS, COMMAND_OPTION, COMMAND_GROUP, SUBCOMMAND, RUNS_DEFAULT, SELECTION], Say::NONE);

#[rustfmt::skip]
const ENTRY: Node = Node::new("default", "The entry that serves a call that names the plugin alone.")
    .about("The entry becomes the command `buildc <plugin>`. A backend declares its inputs here once. A \
        selection node of the parent fills the arguments and options of the entry. A repository \
        that enables the backend by its path gives them on the command line. \
        `command \"<name>\" { default }` runs the entry under a second name. The container gets no \
        command words from an entry. The program then runs the same way for each of these calls.")
    .arg(Arg::None, Say::new("the `default` entry takes no value on its line", "unexpected value",
        "write its fields in a block, as `default { args { type } }`"))
    .once("a plugin has one `default` entry")
    .props(&[EXEC], Say::new("unknown property `{}` on `default`", "not part of the schema",
        "the entry carries `exec`"))
    .children(&[COMMAND_DESCRIPTION, ARGS, COMMAND_OPTION, COMMAND_GROUP, SELECTION], Say::NONE);

#[rustfmt::skip]
const RUN: Node = Node::new("run", "The image that the plugin runs in and the executable inside it.")
    .about("Every plugin runs in a container because the container grants only what `access` names.")
    .once("")
    .children(&[
        Node::new("image", "The image that the container runs.")
            .about("The reference names a tag or a digest. `buildc.lock.kdl` records the digest of a tag, and every run uses that digest. `{target-image}` runs the image of the build that the command names.")
            .example("\"ghcr.io/example/tool:1\"")
            .arg(Arg::Str, Say::new("`image` needs a reference", "no image given",
                "`image \"<name>:<tag>\"` or `image \"<name>@sha256:<digest>\"`"))
            .once("")
            .missing(Say::new("`run` names no `{}`", "no image",
                "`image \"<name>:<tag>\"`, the image that the container runs")),
        Node::new("exec", "The executable that the hooks and the commands run.")
            .example("\"/usr/bin/tool\"")
            .arg(Arg::Str, Say::new("`exec` needs a path", "no path given", ""))
            .once(""),
        Node::new("args", "The arguments that the executable takes.")
            .about("`buildc` fills each `{<argument>}`, each install answer such as `{filesystem}` \
                and the `{target-image}` value before it starts the container. Every local user can \
                read a filled value in the process list. A plugin that speaks the plugin protocol \
                also gets every value in `options` in buildc's first line. Its `args` then need no \
                `{<argument>}`.")
            .example("\"--kind\" \"{kind}\" \"{target-image}\"")
            .arg(Arg::Strs, Say::new("`args` needs at least one value", "nothing listed", ""))
            .once(""),
        Node::new("init", "Starts the container with systemd as PID 1.")
            .about("The command then runs inside the running container. A tool that talks to a system bus needs it.")
            .arg(Arg::None, BARE)
            .once(""),
        Node::new("uses", "An image that the container needs beside the image that it runs.")
            .about("The reference names its registry and a tag or a digest. `buildc.lock.kdl` records the digest of a tag. \
                Before the container starts, buildc pulls that digest into the image store that the container sees, unless the store \
                already holds it. The container then needs no network for the image. `{uses:<name>}` in `args` reads the pinned \
                reference, where `<name>` is the last part of the repository path. A plugin that declares `uses` declares `image-store` in `access`. \
                Each image that `run` uses needs a different last part. `uses` cannot name `{target-image}`.")
            .example("\"ghcr.io/example/live:1\"")
            .arg(Arg::Str, Say::new("`uses` needs an image reference", "no image given",
                "`uses \"ghcr.io/example/live:1\"`")),
    ], Say::new("unknown node `{}` in `run`", "not part of the schema",
        "`run` holds `image`, `exec`, `args`, `init` and `uses`"));

#[rustfmt::skip]
const ACCESS: Node = Node::new("access", "What the container of the plugin gets.")
    .about("The container gets each entry here and nothing else. Without an entry it runs \
        rootless with a read-only root, no capabilities and no network. An entry belongs to the \
        plugin that declares it. A repository that enables only rootless child plugins grants no \
        root. `reads`, `writes`, `display` and `image-store` run the container without SELinux \
        label separation.")
    .once("")
    .children(&[
        Node::new("network", "The network.")
            .about("The entry may name the hosts that the plugin reaches. `buildc` grants the whole \
                network either way because no container flag limits a container to named hosts.")
            .example("\"example.com\"")
            .arg(Arg::Many(None), Say::new("`{}` is not a host name", "not a string", ""))
            .once(""),
        Node::new("port", "Ports of the container that the host reaches.")
            .about("`buildc` publishes each container port `<n>` on a free port of the host's \
                `127.0.0.1` and passes that host port as `PORT_<n>`. Publishing needs a network \
                namespace. The container then also reaches the network.")
            .example("\"2222\"")
            .arg(Arg::Strs, Say::new("`port` needs a port number", "nothing listed", "`port \"2222\"`"))
            .once(""),
        Node::new("reads", "Repository paths that the container reads.").example("\"out/\"")
            .arg(Arg::Strs, Say::new("`reads` needs a path", "nothing listed", "`reads \"out/\"`"))
            .once(""),
        Node::new("writes", "Repository paths that the container writes.").example("\"out/\"")
            .arg(Arg::Strs, Say::new("`writes` needs a path", "nothing listed", "`writes \"out/\"`"))
            .once(""),
        Node::new("image-store", "The local container images.").arg(Arg::None, BARE).once(""),
        Node::new("kvm", "Hardware virtualisation through `/dev/kvm`.").arg(Arg::None, BARE).once(""),
        Node::new("display", "A window on the user's display.").arg(Arg::None, BARE).once(""),
        Node::new("terminal", "The user's terminal in place of the plugin protocol.")
            .about("The plugin reads the keyboard and writes to the screen itself. Without a terminal, it gets no standard input.")
            .arg(Arg::None, BARE).once(""),
        Node::new("root", "Rootful podman.")
            .about("`buildc` asks for root through polkit in a desktop session and through `sudo` otherwise.")
            .arg(Arg::None, BARE).once(""),
        Node::new("privileged", "Every device of the host, its process namespace, a writable root and none of the limits of the container.").arg(Arg::None, BARE).once(""),
        Node::new("secret", "The secrets that the container reads, by name.").example("\"REGISTRY_TOKEN\"")
            .arg(Arg::Strs, Say::new("`secret` needs a name", "nothing listed", ""))
            .props(&[OPTIONAL], Say::new("unknown property `{}`", "not part of the schema",
                "`secret` carries `optional`")),
    ], Say::new("unknown node `{}` in `access`", "not part of the schema",
        "`access` holds `network`, `port`, `reads`, `writes`, `image-store`, `kvm`, `display`, \
         `root`, `privileged` and `secret`"));

#[rustfmt::skip]
const OPTION_ENV: Prop = Prop { name: "env", kind: Kind::Str,
    desc: "The variable that the container reads the value from, in place of `OPT_<NAME>`. \
        A tool that reads its own variable then needs no wrapper. \
        A plugin that speaks the plugin protocol gets an option as a variable only through `env=`.",
    say: Say::new("`{}` must be a variable name", "not a string", "`env=\"TIMEOUT\"`"),
    missing: Say::NONE };

#[rustfmt::skip]
const OPTION_FROM: Prop = Prop { name: "from", kind: Kind::One(&["install"]),
    desc: "Where the option gets its value when a call gives no flag. `install` reads the install answer \
        of the same name from the build record of the target image. A recorded answer outside the option's \
        `choices` counts as missing. The option is a `string` named `filesystem`, `bootloader` or `composefs`. \
        It declares no `default` and no `optional`. Its command takes a `from=\"builds\"` value.",
    say: Say::new("`{}` is not a source of values", "not a source", "`from` takes `install`"),
    missing: Say::NONE };

#[rustfmt::skip]
const COMMAND_OPTION: Node = Node::new("option", "One value that a call of the command sets with its flag.")
    .about("The option is a flag of the command and of the commands nested in it. `buildc.kdl` \
        cannot set it. The value reaches the container the way a plugin option's value does.")
    .example("\"builder\" type=\"string\"")
    .arg(Arg::Str, Say::new("`option` needs a name", "no name given",
        "`option \"builder\" type=\"string\" optional=#true`"))
    .unique(Say::new("option `{}` is declared twice", "already declared above", ""))
    .props(&[VALUE_TYPE, OPTION_ENV, OPTION_OPTIONAL, OPTION_FROM], Say::new("unknown option property `{}`", "not part of the schema",
        "an option carries `type`, `env`, `optional` and `from` and holds every other field as a child node"))
    .children(&[
        VALUE_DESCRIPTION,
        Node::new("default", "The value that the command takes when the call gives no flag.")
            .example("\"60\"")
            .arg(Arg::Strs, Say::NONE)
            .once("")
            .pick(),
        CHOICES,
        NEEDS,
    ], Say::new("unknown node `{}` in an option", "not part of the schema",
        "an option holds `description`, `default`, `choices` and `needs`"));

#[rustfmt::skip]
const PLUGIN_OPTION: Node = Node::new("option", "One value that `buildc.kdl` can set on the plugin.")
    .about("A hook and a plugin that speaks the plugin protocol read the value from `options` in \
        buildc's first line. Plugins can also receive option variables with the `env=` property on \
        the option node. For plugins that expose its own terminal, the plugin will receive each of \
        its options as `OPT_<NAME>` in its environment. `<NAME>` is the option name in upper case with each dash as an underscore. An option of a \
        child plugin with `terminal` access reaches the container as `OPT_<CHILD>_<NAME>`. Each command that reads the option takes it as a `--<name>` flag for \
        one call. A `bool` option also gives `--no-<name>`.")
    .example("\"timeout\" type=\"string\"")
    .arg(Arg::Str, Say::new("`option` needs a name", "no name given",
        "`option \"timeout\" type=\"string\" { default \"60\" }`"))
    .unique(Say::new("option `{}` is declared twice", "already declared above", ""))
    .props(&[VALUE_TYPE, OPTION_ENV, OPTION_OPTIONAL], Say::new("unknown option property `{}`", "not part of the schema",
        "an option carries `type`, `env` and `optional` and holds every other field as a child node"))
    .children(&[
        VALUE_DESCRIPTION,
        Node::new("default", "The value that the plugin takes when `buildc.kdl` sets none.")
            .about("An option without `optional=#true` declares a `default`.")
            .example("\"60\"")
            .arg(Arg::Strs, Say::NONE)
            .once("")
            .pick(),
        CHOICES,
        NEEDS,
    ], Say::new("unknown node `{}` in an option", "not part of the schema",
        "an option holds `description`, `default`, `choices` and `needs`"));

#[rustfmt::skip]
const PLUGIN_GROUP: Node = Node::new("group", "Options that the command form and `--help` show under one heading.")
    .about("A grouped option is the same option in every other respect and `buildc.kdl` sets it \
        by its name alone. The command form shows the arguments first, then the options outside a group, \
        then each group in the order the manifest declares them.")
    .example("\"Login\"")
    .arg(Arg::Str, Say::new("`group` needs a heading", "no heading given", "`group \"Login\" { option … }`"))
    .children(&[PLUGIN_OPTION], Say::new("unknown node `{}` in a group", "not part of the schema",
        "a group holds `option` nodes alone"));

#[rustfmt::skip]
const COMMAND_GROUP: Node = Node::new("group", "Options of the command that the command form and `--help` show under one heading.")
    .about("A grouped option is the same option in every other respect.")
    .example("\"Disk\"")
    .arg(Arg::Str, Say::new("`group` needs a heading", "no heading given", "`group \"Disk\" { option … }`"))
    .children(&[COMMAND_OPTION], Say::new("unknown node `{}` in a group", "not part of the schema",
        "a group holds `option` nodes alone"));

#[rustfmt::skip]
pub const ENABLED: Node = Node::new("", "A plugin that this repository enables, named by its directory.")
    .about("Every other node at the root of `buildc.kdl` names a plugin. A name that is neither a node \
        of `buildc.kdl` nor a plugin is refused. A plugin adds its commands to `buildc`. \
        A name without `library=` reads the default library. \
        A child node with a value sets an option of the plugin. A child node without a value names a \
        child plugin. If the block names no child, then every child that extends the plugin is enabled. \
        `parent.child` is the short form of `parent { child }`. The `library=` and \
        `version=` of the short form belong to the parent. A quoted path, such as `\"parent/child\"`, enables the child without its \
        parent. The commands of a child join `buildc` only through its path.")
    .example("plugin-name version=\"0.1.0\"")
    .props(&[
        Prop { name: "library", kind: Kind::Str,
            desc: "The library that holds the plugin. If it is absent, then the plugin is in the default \
                library. On a setting or a child node, it names the library that holds the backend. \
                If it is absent there, then the backend is in the library of its parent.",
            say: Say::new("`{}` must be a library name", "not a string", ""),
            missing: Say::NONE },
        Prop { name: "version", kind: Kind::Str,
            desc: "The release that the plugin's `plugin.kdl` must declare. If it is absent, then \
                the plugin follows the commit of its library. A child takes the release of its parent.",
            say: Say::new("`{}` must be a release", "not a string", "`version=\"0.1.0\"`"),
            missing: Say::NONE },
    ], Say::NONE)
    .notes(&[
        "A child node that names a backend from another library makes the backend available without \
         choosing it. A call then runs the backend when the call's flag names it, as `--iso=bootc-anywhere`.",
        "An enabled plugin gives every image of the repository each `plugin:` name in its own \
         `provides` and in the `provides` of each enabled child.",
        "`buildc check` names each enabled plugin with its version, its library, its licence and \
         its pin.",
        "`buildc.kdl` cannot name a child that its parent lists as `private`.",
    ]);

#[rustfmt::skip]
pub const PLUGIN: Node = Node::new("plugin",
    "A plugin declares what it adds to `buildc`, the image it runs in and what that image may reach.")
    .about("A plugin is a directory in the plugins folder of a library, and `plugin.kdl` is its \
        manifest. A subdirectory that holds its own `plugin.kdl` is a child plugin. A child \
        that a selection node of a command names is a backend, and the parent owns its \
        interface. Any other child extends its parent with its own interface.")
    .scaffolds(&["schema-version", "description", "version", "licence"])
    .children(&[
        FILE_SCHEMA_VERSION,
        Node::new("description", "One line that names the plugin when `buildc add plugin` lists it.")
            .example("\"Runs a tool on the build\"")
            .arg(Arg::Str, Say::new("`description` needs a string", "no description given", ""))
            .once("")
            .missing(Say::new("this plugin declares no `{}`", "no description",
                "`description \"<one line>\"` for `buildc add plugin` to show beside the name")),
        Node::new("version", "The release of the plugin.")
            .about("The plugin at the top of its directory declares it. A child plugin declares \
                none because it is released with its parent.")
            .example("\"0.1.0\"")
            .arg(Arg::Str, Say::new("`version` needs a release", "no release given", "`version \"0.1.0\"`"))
            .once(""),
        Node::new("licence", "The licence of the plugin, as an SPDX expression.")
            .about("The plugin at the top of its directory declares it. A child plugin that wraps \
                a tool under another licence may declare its own. Any other child takes the licence of its parent.")
            .example("\"Apache-2.0\"")
            .arg(Arg::Str, Say::new("`licence` needs an SPDX expression", "no licence given",
                "`licence \"Apache-2.0\"`"))
            .once(""),
        Node::new("provides", "Capabilities that the plugin provides to every image of the repository.")
            .about("Each name starts with `plugin:` and the rest is one or more lowercase \
                segments joined by `/`. A component requires the name as it requires any \
                capability. Two plugins can provide one name. A component then requires a \
                function and leaves the choice of plugin to the repository.")
            .example("\"plugin:tool\"")
            .arg(Arg::Strs, Say::new("`provides` needs a capability name", "nothing named",
                "`provides \"plugin:tool\"`")),
        Node::new("requires", "Capabilities of other plugins that this plugin needs.")
            .about("Each name starts with `plugin:`. `buildc check` refuses the plugin while no \
                enabled plugin provides the name. A plugin serves every image, so it requires \
                plugin capabilities alone.")
            .example("\"plugin:other\"")
            .arg(Arg::Strs, Say::new("`requires` needs a capability name", "nothing named",
                "`requires \"plugin:other\"`")),
        Node::new("targets", "The capabilities that the plugin serves in a target image.")
            .about("The target image is the image that a `from=\"builds\"` argument names. It must provide one of \
                the capabilities before the plugin runs. A plugin refuses a target that provides \
                none of them. A selection passes over a backend that refuses the target, and a \
                call that only such backends serve is refused. A plugin without `targets` serves \
                every target. A target image that carries no build record, such as a stock base \
                image, is not checked.")
            .example("\"lineage/fedora\"")
            .arg(Arg::Strs, Say::new("`targets` needs a capability name", "nothing named",
                "`targets \"lineage/fedora\"`, one name for each capability that the plugin serves")),
        Node::new("private", "The child plugins that `buildc.kdl` cannot name.")
            .about("The plugin at the top of its directory lists its private children. Each name is a folder in the \
                plugin's own directory. A selection node of the plugin still runs a private child as a backend.")
            .example("\"helper\"")
            .arg(Arg::Strs, Say::new("`private` names at least one child plugin", "nothing named",
                "`private \"helper\"` in the parent's plugin.kdl"))
            .once(""),
        PLUGIN_OPTION,
        PLUGIN_GROUP,
        RUN,
        ACCESS,
        Node::new("hooks", "The hooks that the plugin answers.")
            .about("`buildc` runs the plugin for these hooks alone. `check` adds findings to \
                `buildc check` and `generate` adds files to `buildc generate`.")
            .example("\"check\" \"generate\"")
            .arg(Arg::Many(Some(&["check", "generate"])), Say::new("`{}` is not a hook",
                "not a hook", "`hooks` takes `check` and `generate`"))
            .once(""),
        Node::new("commands", "The commands that the plugin adds to `buildc`.")
            .once("")
            .children(&[ENTRY, COMMAND], Say::new("unknown node `{}` in `commands`", "not part of the schema",
                "`default` is the entry of the plugin. Each other command is `command \"<name>\"` because a node named for the command \
                 would collide with the nodes of the schema")),
    ], Say::new("unknown node `{}` in plugin.kdl", "not part of the schema",
        "plugin.kdl holds `schema-version`, `description`, `version`, `licence`, `provides`, \
         `requires`, `private`, `option`, `run`, `access`, `hooks` and `commands`"));

pub fn load(
    dir: &Path,
    schema_version: Option<u32>,
    repo_src: &Source,
    issues: &mut Issues,
) -> Option<Plugin> {
    read(dir, true, schema_version, repo_src, issues)
}

pub fn load_child(
    dir: &Path,
    schema_version: Option<u32>,
    repo_src: &Source,
    issues: &mut Issues,
) -> Option<Plugin> {
    read(dir, false, schema_version, repo_src, issues)
}

/// A child has no release of its own and takes the version of its parent.
pub fn load_enabled(
    dir: &Path,
    path: &str,
    schema_version: Option<u32>,
    repo_src: &Source,
    issues: &mut Issues,
) -> Option<Plugin> {
    if crate::plugin::child_path(path).is_none() {
        return load(dir, schema_version, repo_src, issues);
    }
    let mut plugin = load_child(dir, schema_version, repo_src, issues)?;
    let file = dir.with_file_name(layout::PLUGIN_FILE);
    let parent = match file.exists() {
        true => Some(manifest(&file, issues)?.1),
        false => None,
    };
    let field = |name: &str| {
        let text = string_arg(parent.as_ref()?.get(name)?)?;
        (!text.chars().any(char::is_control)).then(|| text.to_string())
    };
    plugin.version = field("version");
    plugin.licence = plugin.licence.or_else(|| field("licence"));
    plugin.private = parent
        .as_ref()
        .and_then(|parent| parent.get("private"))
        .is_some_and(|node| string_args(node).contains(&plugin.name.as_str()));
    plugin.name = path.to_string();
    Some(plugin)
}

fn manifest(file: &Path, issues: &mut Issues) -> Option<(Source, KdlDocument)> {
    let shown = file.display().to_string();
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) => {
            issues.push(Issue::new(
                format!("cannot read {shown}: {err}"),
                &Source::new(&shown, ""),
            ));
            return None;
        }
    };
    let src = Source::new(&shown, text.clone());
    match text.parse() {
        Ok(doc) => Some((src, doc)),
        Err(err) => {
            issues.push(syntax_issue(&err, &shown, &src));
            None
        }
    }
}

fn read(
    dir: &Path,
    top: bool,
    schema_version: Option<u32>,
    repo_src: &Source,
    issues: &mut Issues,
) -> Option<Plugin> {
    let (src, doc) = manifest(&dir.join(layout::PLUGIN_FILE), issues)?;
    check_doc(&doc, &PLUGIN, &src, issues);
    crate::parse::check_file_version(&doc, schema_version, repo_src, &src, issues);
    let nodes = |name: &'static str| {
        doc.nodes()
            .iter()
            .filter(move |node| node.name().value() == name)
    };
    let text_of = |name| {
        nodes(name)
            .next()
            .and_then(string_arg)
            .filter(|text| !text.chars().any(char::is_control))
            .map(str::to_string)
    };
    let name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();

    for field in ["version", "licence"] {
        match (top, nodes(field).next()) {
            (true, None) => issues.push(
                Issue::new(format!("plugin `{name}` declares no `{field}`"), &src).help(format!(
                    "the plugin at the top of its directory declares `{field}` and \
                         `buildc check` names it beside the plugin"
                )),
            ),
            (false, Some(node)) if field == "version" => issues.push(
                Issue::new(
                    format!("child plugin `{name}` declares its own `{field}`"),
                    &src,
                )
                .at(node.name().span(), "on a child plugin")
                .help(format!(
                    "a child plugin is released with its parent; declare `{field}` in the \
                     parent's plugin.kdl alone"
                )),
            ),
            (_, Some(node)) => {
                if string_arg(node).is_some_and(|text| text.chars().any(char::is_control)) {
                    issues.push(
                        Issue::new(format!("the `{field}` of plugin `{name}` holds a control character"), &src)
                            .at(node.name().span(), "not printable")
                            .help(format!(
                                "`buildc check` prints the `{field}` on the terminal; write it with printable characters alone"
                            )),
                    );
                }
            }
            (false, None) => {}
        }
    }

    let mut provides = Vec::new();
    for node in nodes("provides") {
        for capability in string_args(node) {
            if !is_capability(capability) {
                issues.push(
                    Issue::new(format!("`{capability}` is not a plugin capability"), &src)
                        .at(node.name().span(), "outside `plugin:`")
                        .help(
                            "a plugin provides only names that start with `plugin:`, as \
                             `plugin:tool`",
                        ),
                );
                continue;
            }
            provides.push(capability.to_string());
        }
    }

    let requires = requires_of(nodes("requires"), &src, issues);
    let targets = targets_of(nodes("targets"), &src, issues);

    let run = run_block(nodes("run").next(), &src, issues);

    let access = nodes("access")
        .next()
        .map(|node| access(node, &src, issues))
        .unwrap_or_default();
    check_uses(
        run.as_ref(),
        nodes("run").next(),
        &access,
        &name,
        &src,
        issues,
    );
    let privileged = nodes("access")
        .next()
        .and_then(|node| child(node, "privileged"));
    if let Some(node) = privileged.filter(|_| run.as_ref().is_some_and(|run| run.init)) {
        issues.push(
            Issue::new("a plugin cannot declare both `privileged` and `run { init }`", &src)
                .at(node.name().span(), "shares the host's processes")
                .help("systemd starts as the first process of the container only in a namespace of its own; drop `init` or `privileged`"),
        );
    }

    let hooks = nodes("hooks")
        .flat_map(string_args)
        .filter_map(|hook| match hook {
            "check" => Some(Hook::Check),
            "generate" => Some(Hook::Generate),
            _ => None,
        })
        .collect();

    let declared: Vec<(&KdlNode, Option<String>)> = grouped(nodes("option"), nodes("group"));
    let options = grouped_options(&declared, &src, issues);
    let env_names = env_names(&declared, &src, issues);

    let entry = nodes("commands")
        .flat_map(kids)
        .find(|node| node.name().value() == ENTRY.name)
        .map(|node| body(node, name.clone(), 1, &src, issues));
    let commands = nodes("commands")
        .flat_map(kids)
        .filter(|node| node.name().value() == "command")
        .filter_map(|node| command(node, 1, &src, issues))
        .collect();

    let mut children = Vec::new();
    if top {
        children = child_plugins(dir, &name, schema_version, repo_src, &src, issues);
        if let Some(issue) = reserved(&name, &src) {
            issues.push(issue);
        }
        if children.iter().any(|child| child.name == ENTRY.name) {
            issues.push(
                Issue::new(
                    format!("plugin `{name}` holds a child named `{}`", ENTRY.name),
                    &src,
                )
                .help("`default` names the entry of a plugin; rename the child's directory"),
            );
        }
    }
    private_children(
        nodes("private").next(),
        top,
        &name,
        &mut children,
        &src,
        issues,
    );

    let mut plugin = Plugin {
        name,
        dir: dir.to_path_buf(),
        description: text_of("description").unwrap_or_default(),
        version: text_of("version"),
        licence: text_of("licence"),
        provides,
        requires,
        targets,
        private: false,
        run,
        access,
        hooks,
        options,
        env_names,
        entry,
        commands,
        children,
    };
    for option in plugin.options.iter().filter(|option| option.name == "help") {
        issues.push(
            Issue::new(
                format!("option `{}` is not usable as an option name", option.name),
                &src,
            )
            .at(option.span, "reserved for a flag that buildc adds")
            .help("buildc adds `--help` to a command; name the option something else"),
        );
    }
    derive_flags(&mut plugin, &src, issues);
    place_entry(&mut plugin, &src, issues);
    defaults_fit(&plugin, &src, issues);
    options_fit(&plugin, &src, issues);
    if top {
        backends_fit(&plugin, &src, issues);
    }
    Some(plugin)
}

fn child_plugins(
    dir: &Path,
    name: &str,
    schema_version: Option<u32>,
    repo_src: &Source,
    src: &Source,
    issues: &mut Issues,
) -> Vec<Plugin> {
    let mut children = Vec::new();
    for child in child_dirs(dir, src, issues) {
        let named = child
            .file_name()
            .is_some_and(|name| crate::model::image::is_name(&name.to_string_lossy()));
        if !named {
            issues.push(
            Issue::new(
                format!("plugin `{name}` holds a child plugin whose folder name is not a name"),
                src,
            )
            .help("a child plugin's folder name starts with a lowercase letter and holds lowercase letters, digits and `-`"),
        );
            continue;
        }
        children.extend(read(&child, false, schema_version, repo_src, issues));
    }
    children
}

fn defaults_fit(plugin: &Plugin, src: &Source, issues: &mut Issues) {
    for option in plugin
        .options
        .iter()
        .filter(|option| option.default.is_empty())
    {
        issues.push(
            Issue::new(
                format!("option `{}` of plugin `{}` declares no `default`", option.name, plugin.name),
                src,
            )
            .at(option.span, "needs a `default` or `optional=#true`")
            .help("give it a `default`, or declare `optional=#true` if the plugin runs without a value"),
        );
    }
    for command in declared_commands(plugin) {
        for option in command
            .options
            .iter()
            .filter(|option| option.default.is_empty())
        {
            issues.push(
                Issue::new(
                    format!(
                        "option `{}` of command `{}` declares no `default`",
                        option.name, command.name
                    ),
                    src,
                )
                .at(option.span, "needs a `default` or `optional=#true`")
                .help("declare `optional=#true` for an option that a call may leave unset"),
            );
        }
    }
}

fn declared_commands(plugin: &Plugin) -> Vec<&Command> {
    fn own(command: &Command) -> Vec<&Command> {
        let nested = command.commands.iter().filter(|sub| !sub.is_entry);
        std::iter::once(command)
            .chain(nested.flat_map(own))
            .collect()
    }
    plugin.own_commands().flat_map(own).collect()
}

fn options_fit(plugin: &Plugin, src: &Source, issues: &mut Issues) {
    let all = declared_commands(plugin);
    let declared: Vec<(&Opt, Option<&str>)> = plugin
        .options
        .iter()
        .map(|option| (option, &plugin.env_names))
        .chain(all.iter().flat_map(|command| {
            command
                .options
                .iter()
                .map(move |option| (option, &command.env_names))
        }))
        .map(|(option, names)| {
            let env = names
                .iter()
                .find(|(name, _)| *name == option.name)
                .map(|(_, env)| env.as_str());
            (option, env)
        })
        .collect();
    let runners: Vec<&Plugin> = std::iter::once(plugin)
        .chain(&plugin.children)
        .filter(|held| held.run.is_some())
        .collect();
    for (option, env) in &declared {
        if let Some(needed) = &option.needs {
            if !declared.iter().any(|(other, _)| other.name == *needed) {
                issues.push(
                    Issue::new(
                        format!(
                            "option `{}` needs `{needed}`, which is no option of the plugin",
                            option.name
                        ),
                        src,
                    )
                    .at(option.span, "names no option")
                    .help(
                        "`needs` names an option that the plugin or one of its commands declares",
                    ),
                );
            }
        }
        if option.ty != OptType::Secret {
            continue;
        }
        match env {
            None => issues.push(
                Issue::new(format!("secret option `{}` names no variable", option.name), src)
                    .at(option.span, "no `env=`")
                    .help("a secret reaches the container through the secrets env file under its `env=` name, such as `env=\"VM_PASSWORD\"`"),
            ),
            Some(env) => {
                let unread: Vec<String> = runners
                    .iter()
                    .filter(|held| !held.access.secrets.iter().any(|secret| secret.name == *env))
                    .map(|held| format!("`{}`", held.name))
                    .collect();
                if runners.is_empty() || !unread.is_empty() {
                    let who = match unread.is_empty() {
                        true => "no container runs to read it".to_string(),
                        false => format!("{} run without a `secret` access entry that reads it", crate::said(&unread)),
                    };
                    issues.push(
                        Issue::new(
                            format!("secret option `{}` reaches the container as `{env}`, and {who}", option.name),
                            src,
                        )
                        .at(option.span, "not in `access`")
                        .help(format!("each plugin with a `run` block that can serve the option declares `secret \"{env}\" optional=#true` in `access`")),
                    );
                }
            }
        }
    }
}

fn requires_of<'a>(
    nodes: impl Iterator<Item = &'a KdlNode>,
    src: &Source,
    issues: &mut Issues,
) -> Vec<Requirement> {
    let mut requires = Vec::new();
    for node in nodes {
        for capability in string_args(node) {
            if !is_capability(capability) {
                issues.push(
                    Issue::new(format!("`{capability}` is not a plugin capability"), src)
                        .at(node.name().span(), "outside `plugin:`")
                        .help("a plugin requires only names that start with `plugin:` because it serves every image"),
                );
                continue;
            }
            requires.push(Requirement {
                name: capability.to_string(),
                span: node.name().span().into(),
            });
        }
    }
    requires
}

fn run_block(node: Option<&KdlNode>, src: &Source, issues: &mut Issues) -> Option<Run> {
    node.and_then(|run| {
        let node = child(run, "image")?;
        let image = string_arg(node)?;
        if !referenced(image) {
            issues.push(
                Issue::new(
                    format!("`{}` is not an image reference", image.escape_debug()),
                    src,
                )
                .at(node.name().span(), "not a tag or a digest")
                .help("write `<name>:<tag>` or `<name>@sha256:<digest>`"),
            );
            return None;
        }
        Some(Run {
            image: image.to_string(),
            digest: None,
            exec: child(run, "exec").and_then(string_arg).map(str::to_string),
            args: child(run, "args")
                .map(|node| string_args(node).into_iter().map(str::to_string).collect())
                .unwrap_or_default(),
            init: child(run, "init").is_some(),
            uses: kids(run)
                .iter()
                .filter(|node| node.name().value() == "uses")
                .filter_map(|node| Some((string_arg(node)?, node.name().span().into())))
                .map(|(image, span)| crate::plugin::UsedImage {
                    image: image.to_string(),
                    digest: None,
                    span,
                })
                .collect(),
        })
    })
}

fn check_uses(
    run: Option<&Run>,
    node: Option<&KdlNode>,
    access: &Access,
    name: &str,
    src: &Source,
    issues: &mut Issues,
) {
    let (Some(run), Some(node)) = (run, node) else {
        return;
    };
    for (index, used) in run.uses.iter().enumerate() {
        let at = used.span;
        let repository = used.image.split('@').next().unwrap_or(&used.image);
        if used.image == TARGET_IMAGE {
            issues.push(
                Issue::new("`uses` cannot name `{target-image}`", src)
                    .at(at, "not a fixed image")
                    .help("`uses` names an image that the plugin needs beside the one that it runs, as `uses \"ghcr.io/example/live:1\"`"),
            );
        } else if !referenced(&used.image) {
            issues.push(
                Issue::new(
                    format!("`{}` is not an image reference", used.image.escape_debug()),
                    src,
                )
                .at(at, "not a tag or a digest")
                .help("write `<registry>/<name>:<tag>` or `<registry>/<name>@sha256:<digest>`"),
            );
        } else if !crate::publish::has_domain(repository) {
            // A root plugin pulls each used image with the user's registry login.
            // A bare name would resolve through the search registries of the host instead of a registry that the plugin names.
            issues.push(
                Issue::new(
                    format!("`{}` names no registry", used.image.escape_debug()),
                    src,
                )
                .at(at, "no registry")
                .help(format!("name the registry, as in `ghcr.io/{}`", used.image)),
            );
        }
        if run
            .uses
            .iter()
            .position(|other| other.name() == used.name())
            != Some(index)
        {
            issues.push(
                Issue::new(format!("plugin `{name}` uses two images named `{}`", used.name()), src)
                    .at(at, "the same name twice")
                    .help("`{uses:<name>}` reads the last part of the repository path. Each image that `run` uses needs a different last part."),
            );
        }
    }
    let at: Span = node.name().span().into();
    for read in std::iter::once(&run.image)
        .chain(&run.args)
        .flat_map(|text| placeholders(text))
    {
        let Some(wanted) = read.strip_prefix(USES_PREFIX) else {
            continue;
        };
        if !run.uses.iter().any(|used| used.name() == wanted) {
            issues.push(
                Issue::new(
                    format!(
                        "plugin `{name}` reads `{{{read}}}` and uses no image named `{wanted}`"
                    ),
                    src,
                )
                .at(at, "an unknown image")
                .help(match run.uses.is_empty() {
                    true => "`run` uses no image.".to_string(),
                    false => format!(
                        "The images that `run` uses are named {}.",
                        crate::said(
                            &run.uses
                                .iter()
                                .map(|used| format!("`{}`", used.name()))
                                .collect::<Vec<_>>()
                        )
                    ),
                }),
            );
        }
    }
    if !run.uses.is_empty() && !access.image_store {
        issues.push(
            Issue::new(format!("plugin `{name}` uses an image and declares no `image-store`"), src)
                .at(at, "the container cannot see the image")
                .help("buildc places each image that `run` uses in the image store. Declare `image-store` in `access`."),
        );
    }
}

fn targets_of<'a>(
    nodes: impl Iterator<Item = &'a KdlNode>,
    src: &Source,
    issues: &mut Issues,
) -> Vec<String> {
    let mut targets = Vec::new();
    for node in nodes {
        for capability in string_args(node) {
            crate::parse::check_capability(capability, node.name().span().into(), src, issues);
            targets.push(capability.to_string());
        }
    }
    targets
}

fn reserved(name: &str, src: &Source) -> Option<Issue> {
    crate::parse::repo::is_root_node(name).then(|| {
        Issue::new(
            format!("plugin `{name}` has the name of a node of buildc.kdl"),
            src,
        )
        .help("buildc.kdl names a plugin by a node at its root; rename the plugin's directory")
    })
}

pub(crate) fn reserved_names(dirs: &[PathBuf], issues: &mut Issues) {
    for dir in dirs {
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        let src = Source::new(dir.join(layout::PLUGIN_FILE).display().to_string(), "");
        if let Some(issue) = reserved(&name, &src) {
            issues.push(issue);
        }
    }
}

fn private_children(
    node: Option<&KdlNode>,
    top: bool,
    name: &str,
    children: &mut [Plugin],
    src: &Source,
    issues: &mut Issues,
) {
    let Some(node) = node else {
        return;
    };
    if !top {
        issues.push(
            Issue::new(format!("child plugin `{name}` declares `private`"), src)
                .at(node.name().span(), "on a child plugin")
                .help(format!("the parent lists its private children, as `private \"{name}\"` in the parent's plugin.kdl")),
        );
        return;
    }
    for listed in string_args(node) {
        match children.iter_mut().find(|child| child.name == listed) {
            Some(child) => child.private = true,
            None => issues.push(
                Issue::new(
                    format!("plugin `{name}` lists `{listed}` as private and holds no such child"),
                    src,
                )
                .at(node.name().span(), "no such child")
                .help("`private` names child plugins in the plugin's own directory"),
            ),
        }
    }
}

fn place_entry(plugin: &mut Plugin, src: &Source, issues: &mut Issues) {
    fn place(command: &mut Command, entry: Option<&Command>, src: &Source, issues: &mut Issues) {
        if let Some(span) = command.runs_default {
            let Some(entry) = entry else {
                issues.push(
                    Issue::new(
                        format!("command `{}` runs `default` and the plugin declares no `default` entry", command.name),
                        src,
                    )
                    .at(span, "no such entry")
                    .help("declare the entry in the `commands` block, as `default { args { type } }`"),
                );
                return;
            };
            if !command.params.is_empty()
                || !command.options.is_empty()
                || !command.selections.is_empty()
                || !command.commands.is_empty()
            {
                issues.push(
                    Issue::new(
                        format!("command `{}` holds `default` and nodes of its own", command.name),
                        src,
                    )
                    .at(span, "takes the whole entry")
                    .help("the command takes its arguments and options from the entry; keep `description` and `default` alone"),
                );
                return;
            }
            let description = std::mem::take(&mut command.description);
            *command = Command {
                name: command.name.clone(),
                description: match description.is_empty() {
                    true => entry.description.clone(),
                    false => description,
                },
                exec: command.exec.take().or_else(|| entry.exec.clone()),
                ..entry.clone()
            };
        }
        for sub in &mut command.commands {
            place(sub, entry, src, issues);
        }
    }
    let entry = plugin.entry.clone();
    for command in &mut plugin.commands {
        place(command, entry.as_ref(), src, issues);
    }
    let Some(mut entry) = entry else {
        return;
    };
    if entry.description.is_empty() {
        entry.description.clone_from(&plugin.description);
    }
    match plugin.commands.iter().find(|command| command.name == entry.name) {
        Some(held) if held.is_entry => {}
        Some(_) => issues.push(
            Issue::new(
                format!("plugin `{}` declares a `default` entry and a command `{}`", plugin.name, entry.name),
                src,
            )
            .help("the entry is already the command of the plugin's own name; rename the command or drop the entry"),
        ),
        None => plugin.commands.insert(0, entry),
    }
}

fn printable(node: &KdlNode, field: &str, src: &Source, issues: &mut Issues) -> String {
    let Some(text) = child(node, field).and_then(string_arg) else {
        return String::new();
    };
    if !text.chars().any(char::is_control) {
        return text.to_string();
    }
    issues.push(
        Issue::new(
            format!(
                "the `{field}` of `{}` holds a control character",
                string_arg(node).unwrap_or_default().escape_debug()
            ),
            src,
        )
        .at(node.name().span(), "not printable")
        .help(format!(
            "write the `{field}` with printable characters alone"
        )),
    );
    String::new()
}

fn named(node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<String> {
    checked_name(string_arg(node)?, node, src, issues)
}

fn checked_name(name: &str, node: &KdlNode, src: &Source, issues: &mut Issues) -> Option<String> {
    if is_name(name) {
        return Some(name.to_string());
    }
    issues.push(
        Issue::new(format!("`{}` is not a name", name.escape_debug()), src)
            .at(node.name().span(), "not a name")
            .help("a name starts with a lowercase letter and holds lowercase letters, digits and dashes"),
    );
    None
}

fn env_names(
    declared: &[(&KdlNode, Option<String>)],
    src: &Source,
    issues: &mut Issues,
) -> Vec<(String, String)> {
    declared
        .iter()
        .filter_map(|(node, _)| {
            let env = prop(node, "env")?;
            let name = string_arg(node)?;
            variable(env, node, src, issues).then(|| (name.to_string(), env.to_string()))
        })
        .collect()
}

fn grouped<'a>(
    options: impl Iterator<Item = &'a KdlNode>,
    groups: impl Iterator<Item = &'a KdlNode>,
) -> Vec<(&'a KdlNode, Option<String>)> {
    let mut out: Vec<(&KdlNode, Option<String>)> = options.map(|node| (node, None)).collect();
    for group in groups {
        let heading = string_arg(group).map(str::to_string);
        out.extend(
            kids(group)
                .iter()
                .filter(|kid| kid.name().value() == "option")
                .map(|kid| (kid, heading.clone())),
        );
    }
    out
}

fn grouped_options(
    declared: &[(&KdlNode, Option<String>)],
    src: &Source,
    issues: &mut Issues,
) -> Vec<Opt> {
    let mut options: Vec<Opt> = Vec::new();
    for (node, group) in declared {
        let Some(mut option) = parse_option(node, src, issues) else {
            continue;
        };
        if options.iter().any(|held| held.name == option.name) {
            issues.push(
                Issue::new(format!("option `{}` is declared twice", option.name), src)
                    .at(
                        option.span,
                        "already declared in another group or outside one",
                    )
                    .help("an option has one name in the plugin, whichever group holds it"),
            );
            continue;
        }
        option.group.clone_from(group);
        options.push(option);
    }
    options
}

const COMMAND_NODES: [&str; 6] = [
    "description",
    "args",
    "command",
    "option",
    "group",
    "default",
];

pub(crate) const INSTALL_ANSWERS: [&str; 3] = ["filesystem", "bootloader", "composefs"];

pub(crate) const USES_PREFIX: &str = "uses:";

pub(crate) const PROVIDED: [&str; 5] = [
    "target-image",
    "published-image",
    INSTALL_ANSWERS[0],
    INSTALL_ANSWERS[1],
    INSTALL_ANSWERS[2],
];

fn selection(
    node: &KdlNode,
    command: &str,
    params: &[Param],
    src: &Source,
    issues: &mut Issues,
) -> Option<Selection> {
    let name = node.name().value();
    let span = node.name().span();
    let Some(option) =
        crate::parse::tree::is_option_segment(name).then(|| &name[1..name.len() - 1])
    else {
        issues.push(
            Issue::new(format!("unknown node `{}` in command `{command}`", name.escape_debug()), src)
                .at(span, "not part of the schema")
                .help("a command holds `description`, `args`, `command` and a node such as `\"{choice}\"` that names the option that picks a backend"),
        );
        return None;
    };
    if node.entries().iter().any(|entry| entry.name().is_none()) {
        issues.push(
            Issue::new(format!("`{name}` takes no value on its line"), src)
                .at(span, "a value on the line")
                .help("a property names the argument value that the node serves, as `\"{choice}\" kind=\"one\"`"),
        );
    }
    let mut when = Vec::new();
    for entry in node.entries() {
        let Some(arg) = entry.name().map(|key| key.value()) else {
            continue;
        };
        match entry.value().as_string() {
            Some(value) => when.push((arg.to_string(), value.to_string())),
            None => issues.push(
                Issue::new(format!("`{arg}=` on `{name}` must be a string"), src)
                    .at(entry.span(), "not a string"),
            ),
        }
    }
    let mut settings = Vec::new();
    for kid in kids(node) {
        let set = setting(kid, src, issues);
        if set.values.is_empty() || !set.removes.is_empty() {
            issues.push(
                Issue::new(
                    format!("`{}` in `{name}` passes no single value", set.name),
                    src,
                )
                .at(kid.name().span(), "no value to pass")
                .help(format!(
                    "write the value that the backend's option takes, as `{} \"<value>\"`",
                    set.name
                )),
            );
            continue;
        }
        settings.push(set);
    }
    let named = |takes: fn(&Param) -> bool| -> Vec<String> {
        params
            .iter()
            .filter(|param| takes(param))
            .map(|param| param.name.clone())
            .collect()
    };
    Some(Selection {
        option: option.to_string(),
        when,
        settings,
        build_args: named(|param| param.from_builds),
        file_args: named(|param| param.files.is_some()),
        span: span.into(),
    })
}

pub(crate) fn placeholders(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    crate::resolve::options::interpolate(text, |name| {
        out.push(name.to_string());
        String::new()
    });
    out
}

fn derive_flags(plugin: &mut Plugin, src: &Source, issues: &mut Issues) {
    let reads_all =
        !plugin.access.terminal || plugin.run.as_ref().is_none_or(|run| run.args.is_empty());
    let run_args: Vec<String> = plugin.run.as_ref().map_or(Vec::new(), |run| {
        run.args.iter().flat_map(|arg| placeholders(arg)).collect()
    });

    fn flag(option: &Opt) -> Param {
        Param {
            name: option.name.clone(),
            flag: true,
            ty: option.ty,
            description: option.description.clone(),
            default: Vec::new(),
            choices: option.choices.clone(),
            from_builds: false,
            reference: false,
            files: None,
            group: option.group.clone(),
        }
    }

    fn derive(
        options: &[Opt],
        inherited: &[&Opt],
        command: &mut Command,
        reads_all: bool,
        run_args: &[String],
        src: &Source,
        issues: &mut Issues,
    ) {
        let scoped: Vec<&Opt> = inherited.iter().copied().chain(&command.options).collect();
        for option in &scoped {
            let clash = if option.name == "help" {
                Some("reserved for a flag that buildc adds")
            } else if options.iter().any(|held| held.name == option.name) {
                Some("also an option of the plugin")
            } else if command.params.iter().any(|param| param.name == option.name) {
                Some("also an argument of the command")
            } else {
                None
            };
            if let Some(clash) = clash {
                issues.push(
                    Issue::new(
                        format!(
                            "option `{}` of command `{}` is not usable as a flag",
                            option.name, command.name
                        ),
                        src,
                    )
                    .at(option.span, clash)
                    .help("a command's option takes a name that no plugin option, argument or `help` holds"),
                );
                continue;
            }
            command.params.push(flag(option));
        }
        let mut read: Vec<String> = Vec::new();
        for selection in &command.selections {
            read.push(selection.option.clone());
            for set in &selection.settings {
                for value in set.values.iter().filter_map(Value::as_string) {
                    read.extend(placeholders(value));
                }
            }
        }
        for param in &command.params {
            if let Some(files) = &param.files {
                read.extend(placeholders(&files.within));
            }
        }
        if reads_all {
            read.extend(options.iter().map(|option| option.name.clone()));
        } else {
            read.extend(run_args.iter().cloned());
        }
        for option in options
            .iter()
            .filter(|option| read.iter().any(|name| name == &option.name))
        {
            if command.params.iter().any(|param| param.name == option.name) {
                issues.push(
                    Issue::new(
                        format!(
                            "option `{}` is also an argument of command `{}`",
                            option.name, command.name
                        ),
                        src,
                    )
                    .at(option.span, "read as a flag")
                    .help("an argument and an option cannot share one name; rename one of them"),
                );
                continue;
            }
            command.params.push(flag(option));
        }
        for sub in command
            .commands
            .iter_mut()
            .filter(|sub| sub.runs_default.is_none())
        {
            derive(options, &scoped, sub, reads_all, run_args, src, issues);
        }
    }

    let options = &plugin.options;
    let commands = plugin.entry.iter_mut().chain(&mut plugin.commands);
    for command in commands.filter(|command| command.runs_default.is_none()) {
        derive(options, &[], command, reads_all, &run_args, src, issues);
    }
}

fn backends_fit(plugin: &Plugin, src: &Source, issues: &mut Issues) {
    fn visit(
        plugin: &Plugin,
        inherited: &[&Opt],
        command: &Command,
        src: &Source,
        issues: &mut Issues,
    ) {
        let scoped: Vec<&Opt> = inherited.iter().copied().chain(&command.options).collect();
        let unset = |selection: &Selection| {
            plugin
                .options
                .iter()
                .chain(scoped.iter().copied())
                .find(|option| option.name == selection.option)
                .is_some_and(|option| is_null(&option.default))
        };
        for (at, selection) in command.selections.iter().enumerate() {
            selection_fits(plugin, &scoped, command, selection, src, issues);
            if let Some(first) = command.selections[..at]
                .iter()
                .find(|first| first.overlaps(selection) && !unset(first))
            {
                issues.push(
                    Issue::new(
                        format!("`{{{}}}` and `{{{}}}` in command `{}` both serve one call", first.option, selection.option, command.name),
                        src,
                    )
                    .at(first.span, "serves it first")
                    .at(selection.span, "and serves it again")
                    .help("give each node a property that names a different argument value, as `kind=\"one\"`. Or declare the earlier node's option `optional=#true`. That node then runs only when a call sets the option."),
                );
            }
        }
        for sub in command.commands.iter().filter(|sub| !sub.is_entry) {
            visit(plugin, &scoped, sub, src, issues);
        }
    }
    for command in plugin.own_commands() {
        visit(plugin, &[], command, src, issues);
    }
    let backends = plugin.backends();
    for child in &plugin.children {
        let file = child.dir.join(layout::PLUGIN_FILE).display().to_string();
        let child_src = Source::new(&file, "");
        let picked = backends.contains(&child.name.as_str());
        if child.private && !picked {
            issues.push(
                Issue::new(format!("child `{}` of plugin `{}` is private and no selection node picks it", child.name, plugin.name), &child_src)
                    .help(format!("a private child runs only as a backend of `{}`; give its `default` entry the values that a selection node passes, or take it out of `private`", plugin.name)),
            );
        }
        if child.entry.iter().chain(&child.commands).any(has_selection) {
            issues.push(
                Issue::new(format!("child `{}` of plugin `{}` holds a selection node", child.name, plugin.name), &child_src)
                    .help("a child has no backends of its own; a selection node sits in a command of the plugin at the top of its directory"),
            );
        }
        if !picked {
            continue;
        }
        if child.private && !child.hooks.is_empty() {
            issues.push(
                Issue::new(format!("private backend `{}` of plugin `{}` declares `hooks`", child.name, plugin.name), &child_src)
                    .help("a private backend runs only inside a command of its parent; declare the hooks in the parent"),
            );
        }
        let Some(run) = &child.run else {
            continue;
        };
        for name in std::iter::once(&run.image)
            .chain(&run.args)
            .flat_map(|text| placeholders(text))
        {
            // Reading the backend's own plugin.kdl already refused a `{uses:<name>}` that names no used image.
            if !PROVIDED.contains(&name.as_str())
                && !name.starts_with(USES_PREFIX)
                && !child.options.iter().any(|option| option.name == name)
                && child.input(&name).is_none()
            {
                issues.push(
                    Issue::new(
                        format!(
                            "backend `{}` reads `{{{name}}}` and declares no value of that name",
                            child.name
                        ),
                        &child_src,
                    )
                    .help(format!(
                        "declare `{name}` in the `default` entry of the backend, or read one of {}",
                        PROVIDED
                            .map(|provided| format!("`{{{provided}}}`"))
                            .join(", ")
                    )),
                );
            }
        }
    }
}

fn has_selection(command: &Command) -> bool {
    !command.selections.is_empty() || command.commands.iter().any(has_selection)
}

fn selection_fits(
    plugin: &Plugin,
    scoped: &[&Opt],
    command: &Command,
    selection: &Selection,
    src: &Source,
    issues: &mut Issues,
) {
    let at = selection.span;
    let Some(option) = plugin
        .options
        .iter()
        .chain(scoped.iter().copied())
        .find(|option| option.name == selection.option)
    else {
        issues.push(
            Issue::new(
                format!(
                    "`{{{}}}` reads an option that plugin `{}` does not declare",
                    selection.option, plugin.name
                ),
                src,
            )
            .at(at, "no such option")
            .help(format!(
                "declare `option \"{}\" type=\"string\"`, whose value names the backend",
                selection.option
            )),
        );
        return;
    };
    if option.ty != OptType::String || !option.choices.is_empty() {
        issues.push(
            Issue::new(
                format!(
                    "option `{}` picks a backend, so it is a string with no `choices`",
                    option.name
                ),
                src,
            )
            .at(at, "picks a backend")
            .help(format!(
                "its value names a child of `{}` in any enabled library, and buildc lists the backends that serve it; declare `option \"{}\" type=\"string\"`",
                plugin.name, option.name
            )),
        );
        return;
    }
    for (arg, value) in &selection.when {
        let Some(param) = command
            .params
            .iter()
            .find(|param| !param.flag && param.name == *arg)
        else {
            issues.push(
                Issue::new(
                    format!("`{arg}=` names no argument of command `{}`", command.name),
                    src,
                )
                .at(at, "no such argument")
                .help("a property names an argument in the command's `args` block"),
            );
            continue;
        };
        if !param.choices.is_empty() && !param.choices.contains(value) {
            issues.push(
                Issue::new(
                    format!(
                        "argument `{arg}` of command `{}` does not take `{value}`",
                        command.name
                    ),
                    src,
                )
                .at(at, "not one of the choices")
                .help(format!(
                    "`{arg}` takes {}",
                    crate::said(
                        &param
                            .choices
                            .iter()
                            .map(|choice| format!("`{choice}`"))
                            .collect::<Vec<_>>()
                    )
                )),
            );
        }
    }
    for set in &selection.settings {
        for name in set
            .values
            .iter()
            .filter_map(Value::as_string)
            .flat_map(placeholders)
        {
            if !PROVIDED.contains(&name.as_str())
                && !command.params.iter().any(|param| param.name == name)
            {
                issues.push(
                    Issue::new(format!("`{}` passes `{{{name}}}` and command `{}` has no argument or flag of that name", set.name, command.name), src)
                        .at(set.span, "an unknown value")
                        .help("a passed value reads an argument or flag of the command, `{target-image}`, `{published-image}`, `{filesystem}`, `{bootloader}` or `{composefs}`"),
                );
            }
        }
    }
}

fn command(node: &KdlNode, depth: usize, src: &Source, issues: &mut Issues) -> Option<Command> {
    let name = named(node, src, issues)?;
    Some(body(node, name, depth, src, issues))
}

fn body(node: &KdlNode, name: String, depth: usize, src: &Source, issues: &mut Issues) -> Command {
    let params: Vec<Param> = child(node, "args")
        .map(kids)
        .unwrap_or_default()
        .iter()
        .filter_map(|kid| param(kid, false, src, issues))
        .collect();
    let selections = kids(node)
        .iter()
        .filter(|kid| !COMMAND_NODES.contains(&kid.name().value()))
        .filter_map(|kid| selection(kid, &name, &params, src, issues))
        .collect();
    let declared: Vec<(&KdlNode, Option<String>)> = grouped(
        kids(node)
            .iter()
            .filter(|kid| kid.name().value() == "option"),
        kids(node)
            .iter()
            .filter(|kid| kid.name().value() == "group"),
    );
    let mut options = grouped_options(&declared, src, issues);
    let env_names = env_names(&declared, src, issues);
    let from_install = from_install(&declared, &mut options, src, issues);
    let takes_build = params.iter().any(|param| param.from_builds);
    if let (false, Some(name)) = (takes_build, from_install.first()) {
        issues.push(
            Issue::new(
                format!("option `{name}` reads an install answer but its command takes no build"),
                src,
            )
            .at(node.name().span(), "refused")
            .help("give the command a `from=\"builds\"` value in `args`"),
        );
    }
    Command {
        is_entry: node.name().value() == ENTRY.name,
        runs_default: child(node, "default").map(|node| node.name().span().into()),
        description: printable(node, "description", src, issues),
        exec: prop(node, "exec").map(str::to_string),
        params,
        options,
        env_names,
        from_install,
        selections,
        commands: kids(node)
            .iter()
            .filter(|kid| kid.name().value() == "command")
            .filter_map(|kid| {
                // A const cannot name itself. The schema of a nested command therefore lists no nodes.
                // Each command below the second level is checked against the subcommand schema here.
                if depth >= 2 {
                    crate::parse::schema::check(kid, &SUBCOMMAND, src, issues);
                }
                command(kid, depth + 1, src, issues)
            })
            .collect(),
        name,
    }
}

fn from_install(
    declared: &[(&KdlNode, Option<String>)],
    options: &mut [Opt],
    src: &Source,
    issues: &mut Issues,
) -> Vec<String> {
    let mut names = Vec::new();
    for (node, _) in declared {
        if prop(node, "from") != Some("install") {
            continue;
        }
        let Some(option) =
            string_arg(node).and_then(|name| options.iter_mut().find(|option| option.name == name))
        else {
            continue;
        };
        let refusal = if !INSTALL_ANSWERS.contains(&option.name.as_str()) {
            Some("names no install answer")
        } else if option.ty != OptType::String {
            Some("is not a `string`")
        } else if child(node, "default").is_some() {
            Some("declares a `default`")
        } else if crate::parse::flag(node, "optional") {
            Some("is `optional`")
        } else {
            None
        };
        if let Some(said) = refusal {
            issues.push(
                Issue::new(
                    format!("option `{}` reads an install answer but {said}", option.name),
                    src,
                )
                .at(option.span, "refused")
                .help("`from=\"install\"` serves a `string` option named `filesystem`, `bootloader` or `composefs` with no `default` and no `optional`"),
            );
            continue;
        }
        option.default = vec![Value::Null];
        names.push(option.name.clone());
    }
    names
}

fn files(
    node: &KdlNode,
    name: &str,
    chooses: bool,
    src: &Source,
    issues: &mut Issues,
) -> Option<Option<Files>> {
    let within = prop(node, "in");
    let patterns: Vec<String> = child(node, "match")
        .map(|held| string_args(held).into_iter().map(str::to_string).collect())
        .unwrap_or_default();
    let refuse = |issues: &mut Issues, said: &str, help: &str| {
        issues.push(
            Issue::new(format!("value `{name}` {said}"), src)
                .at(node.name().span(), "refused")
                .help(help.to_string()),
        );
    };
    if prop(node, "from") != Some("files") {
        if within.is_some() || child(node, "match").is_some() {
            refuse(
                issues,
                "names a folder or a pattern but takes no files",
                "`in` and `match` serve a value that declares `from=\"files\"`",
            );
            return None;
        }
        return Some(None);
    }
    let Some(within) = within.filter(|_| !patterns.is_empty()) else {
        refuse(
            issues,
            "takes files but lacks `in` or `match`",
            "write `in=\"{dir}\"` on the value and `match \"*.qcow2\"` in its block",
        );
        return None;
    };
    if chooses {
        refuse(
            issues,
            "takes files and lists `choices`",
            "the files under `in` are the values; drop `choices`",
        );
        return None;
    }
    // A folder that reads an option has no path to check until a call gives the option a value.
    if !within.contains('{') && !inside(within) {
        refuse(
            issues,
            "searches a folder outside the repository",
            "`in` names a folder below the repository root and outside `.git`, such as `out/`",
        );
        return None;
    }
    Some(Some(Files {
        within: within.to_string(),
        patterns,
    }))
}

fn param(node: &KdlNode, flag: bool, src: &Source, issues: &mut Issues) -> Option<Param> {
    let name = checked_name(node.name().value(), node, src, issues)?;
    let ty = match prop(node, "type") {
        Some(ty) => OptType::parse(ty)?,
        None => OptType::String,
    };
    let default = child(node, "default").map(args).unwrap_or_default();
    let choices: Vec<String> = child(node, "choices")
        .map(|choices| {
            string_args(choices)
                .into_iter()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if choices
        .iter()
        .any(|choice| choice.chars().any(char::is_control))
    {
        issues.push(
            Issue::new(
                format!("a choice of `{name}` holds a control character"),
                src,
            )
            .at(node.name().span(), "not printable")
            .help("write each choice with printable characters alone"),
        );
        return None;
    }
    if !default.is_empty() {
        check_values(
            &name,
            ty,
            &choices,
            &default,
            src,
            node.name().span().into(),
            issues,
        );
    }
    let files = files(node, &name, !choices.is_empty(), src, issues)?;
    let reference = crate::parse::flag(node, "reference");
    if reference && prop(node, "from") != Some("builds") {
        issues.push(
            Issue::new(
                format!("value `{name}` takes a reference but declares no `from=\"builds\"`"),
                src,
            )
            .at(node.name().span(), "refused")
            .help("`reference=#true` serves a value that declares `from=\"builds\"`"),
        );
        return None;
    }
    Some(Param {
        flag,
        ty,
        description: printable(node, "description", src, issues),
        default,
        choices,
        from_builds: prop(node, "from") == Some("builds"),
        reference,
        files,
        name,
        group: None,
    })
}

pub(crate) fn inside(path: &str) -> bool {
    crate::provenance::origins::inside(path)
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|part| part.as_os_str() != ".git")
}

fn access(node: &KdlNode, src: &Source, issues: &mut Issues) -> Access {
    let ports = ports(node, src, issues);
    let mut paths = |name| {
        let Some(entry) = child(node, name) else {
            return Vec::new();
        };
        string_args(entry)
            .into_iter()
            .filter(|path| {
                if path.chars().any(char::is_control) {
                    issues.push(
                        Issue::new(format!("a `{name}` path holds a control character"), src)
                            .at(entry.name().span(), "not printable")
                            .help("`buildc add plugin` prints each path on the terminal; write it with printable characters alone"),
                    );
                    return false;
                }
                let inside = inside(path);
                if !inside {
                    issues.push(
                        Issue::new(format!("`{path}` is not a path inside the repository"), src)
                            .at(entry.name().span(), "outside the repository")
                            .help("`reads` and `writes` take paths below the repository root and outside `.git`, such as `out/`"),
                    );
                }
                inside
            })
            .map(str::to_string)
            .collect()
    };
    let has = |name| child(node, name).is_some();
    Access {
        network: has("network"),
        ports,
        reads: paths("reads"),
        writes: paths("writes"),
        image_store: has("image-store"),
        kvm: has("kvm"),
        display: has("display"),
        terminal: has("terminal"),
        root: has("root"),
        privileged: has("privileged"),
        secrets: secrets(node, src, issues),
    }
}

fn ports(node: &KdlNode, src: &Source, issues: &mut Issues) -> Vec<u16> {
    let Some(entry) = child(node, "port") else {
        return Vec::new();
    };
    string_args(entry)
        .into_iter()
        .filter_map(|port| match port.parse::<u16>() {
            Ok(number) if number > 0 => Some(number),
            _ => {
                issues.push(
                    Issue::new(format!("`{port}` is not a port number"), src)
                        .at(entry.name().span(), "not a port")
                        .help("`port` takes numbers from 1 to 65535, such as `port \"2222\"`"),
                );
                None
            }
        })
        .collect()
}

fn secrets(node: &KdlNode, src: &Source, issues: &mut Issues) -> Vec<Secret> {
    let mut secrets: Vec<Secret> = Vec::new();
    for entry in kids(node)
        .iter()
        .filter(|kid| kid.name().value() == "secret")
    {
        let optional = crate::parse::flag(entry, "optional");
        for name in string_args(entry) {
            if !variable(name, entry, src, issues) {
                continue;
            }
            if secrets.iter().any(|secret| secret.name == name) {
                issues.push(
                    Issue::new(format!("secret `{name}` is declared twice"), src)
                        .at(entry.name().span(), "declared again")
                        .help("name each secret once, on the `secret` node that says whether it is optional"),
                );
                continue;
            }
            secrets.push(Secret {
                name: name.to_string(),
                optional,
            });
        }
    }
    secrets
}

fn child_dirs(dir: &Path, src: &Source, issues: &mut Issues) -> Vec<PathBuf> {
    let unread = |err: std::io::Error| {
        Issue::new(
            format!("cannot read the plugin folder {}: {err}", dir.display()),
            src,
        )
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => {
            issues.push(unread(err));
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) if entry.path().join(layout::PLUGIN_FILE).is_file() => {
                found.push(entry.path())
            }
            Ok(_) => {}
            Err(err) => issues.push(unread(err)),
        }
    }
    found.sort();
    found
}

fn referenced(image: &str) -> bool {
    let named = |name: &str| {
        !name.is_empty()
            // The container tool reads an image name that starts with a dash as a flag.
            && !name.starts_with('-')
            && name.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '@' | '{' | '}'))
    };
    image == TARGET_IMAGE
        || match image.rsplit_once("@sha256:") {
            Some((name, digest)) => named(name) && crate::plugin::is_digest(digest),
            None => named(image),
        }
}

pub fn wanted<'a>(nodes: impl Iterator<Item = &'a KdlNode>, src: &Source) -> Vec<Wanted> {
    let mut found: Vec<Wanted> = Vec::new();
    for node in nodes {
        let one = top(node, src);
        if let Some(first) = found.iter_mut().find(|held| held.name == one.name) {
            first.issues.push(
                Issue::new(format!("plugin `{}` is enabled twice", one.name), src)
                    .at(first.span, "first here")
                    .at(one.span, "and again here")
                    .help("one node enables a plugin and all of its children"),
            );
            continue;
        }
        found.push(one);
    }
    found
}

fn top(node: &KdlNode, src: &Source) -> Wanted {
    let written = node.name().value();
    let span: Span = node.name().span().into();
    let mut issues = Issues::default();
    for entry in node.entries() {
        match entry.name().map(|name| name.value()) {
            Some("library" | "version") => {}
            Some(name) => issues.push(
                Issue::new(format!("unknown plugin property `{name}`"), src)
                    .at(entry.span(), "not part of the schema")
                    .help("a plugin takes `library` and `version`"),
            ),
            None => issues.push(
                Issue::new(format!("plugin `{written}` takes no value on its line"), src)
                    .at(entry.span(), "a value on the line")
                    .help(format!("write an option of the plugin in its block, as `{written} {{ <option> \"value\" }}`")),
            ),
        }
    }
    let Some((parent, child)) = written.split_once('.') else {
        let held = block(node, written, src, &mut issues);
        return Wanted { issues, ..held };
    };
    if !crate::model::image::is_segment(child) {
        issues.push(
            Issue::new(
                format!("`{written}` is not a plugin and one of its children"),
                src,
            )
            .at(span, "not two plugin names")
            .help("a dotted name joins a plugin and one child, as `parent.child`"),
        );
    }
    let inner = Wanted {
        library: None,
        version: None,
        ..block(node, child, src, &mut issues)
    };
    Wanted {
        name: parent.to_string(),
        library: prop(node, "library").map(str::to_string),
        version: prop(node, "version").map(str::to_string),
        span,
        children: vec![inner],
        settings: Vec::new(),
        issues,
    }
}

fn inner(node: &KdlNode, src: &Source, issues: &mut Issues) -> Wanted {
    let name = node.name().value();
    let span: Span = node.name().span().into();
    if !is_name(name) {
        issues.push(
            Issue::new(format!("`{name}` is not a plugin name"), src)
                .at(span, "not a directory name")
                .help("a plugin is named by its directory: lowercase letters, digits and dashes, starting with a letter"),
        );
    }
    if prop(node, "version").is_some() {
        issues.push(
            Issue::new(
                format!("`version=` on the child `{name}` belongs on its parent plugin"),
                src,
            )
            .at(span, "on a child plugin")
            .help("a child plugin carries no release of its own"),
        );
    }
    block(node, name, src, issues)
}

fn block(node: &KdlNode, name: &str, src: &Source, issues: &mut Issues) -> Wanted {
    let mut wanted = Wanted {
        library: prop(node, "library").map(str::to_string),
        version: prop(node, "version").map(str::to_string),
        name: name.to_string(),
        span: node.name().span().into(),
        children: Vec::new(),
        settings: Vec::new(),
        issues: Issues::default(),
    };
    for kid in kids(node) {
        match is_setting(kid) {
            true => {
                let mut set = setting(kid, src, issues);
                set.backend_library = prop(kid, "library").map(str::to_string);
                wanted.settings.push(set);
            }
            false => wanted.children.push(inner(kid, src, issues)),
        }
    }
    wanted
}
