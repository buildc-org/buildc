<a id="plugin.kdl"></a>

# `plugin.kdl`

Location: `plugins/<name>/plugin.kdl` in a library, and `plugins/<name>/<child>/plugin.kdl` for a child plugin. The `library` block in `buildc.kdl` can name another folder in place of `plugins/`.

A plugin is a directory in the plugins folder of a library, and `plugin.kdl` is its manifest. A subdirectory that holds its own `plugin.kdl` is a child plugin. A child that a selection node of a command names is a backend, and the parent owns its interface. Any other child extends its parent with its own interface.

```kdl
schema-version 1
description "Runs a tool on the build"
version "0.1.0"
licence "Apache-2.0"
```

| Field | Accepts | Description |
| --- | --- | --- |
| [`schema-version`](#schema-version) (required) | *number* | The schema release that this file is written against. |
| [`description`](#description) (required) | *string* | One line that names the plugin when `buildc add plugin` lists it. |
| [`version`](#version) (optional) | *string* | The release of the plugin. |
| [`licence`](#licence) (optional) | *string* | The licence of the plugin, as an SPDX expression. |
| [`provides`](#provides) (optional,&nbsp;repeatable) | *list of strings* | Capabilities that the plugin provides to every image of the repository. |
| [`requires`](#requires) (optional,&nbsp;repeatable) | *list of strings* | Capabilities of other plugins that this plugin needs. |
| [`targets`](#targets) (optional,&nbsp;repeatable) | *list of strings* | The capabilities that the plugin serves in a target image. |
| [`private`](#private) (optional) | *list of strings* | The child plugins that `buildc.kdl` cannot name. |
| [`option`](#option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;} | One value that `buildc.kdl` can set on the plugin. |
| [`group`](#group) (optional,&nbsp;repeatable) | *string*, then optionally {&nbsp;[fields](#group-fields)&nbsp;} | Options that the command form and `--help` show under one heading. |
| [`run`](#run) (optional) | {&nbsp;[fields](#run-fields)&nbsp;} | The image that the plugin runs in and the executable inside it. |
| [`access`](#access) (optional) | optionally {&nbsp;[fields](#access-fields)&nbsp;} | What the container of the plugin gets. |
| [`hooks`](#hooks) (optional) | optionally any of `check` or `generate` | The hooks that the plugin answers. |
| [`commands`](#commands) (optional) | optionally {&nbsp;[fields](#commands-fields)&nbsp;} | The commands that the plugin adds to `buildc`. |

<a id="schema-version"></a>

## `schema-version` (required)

The number states the release the file is written against. `buildc` reports a file whose number differs from the one `buildc.kdl` declares, and it reports a file that carries none.

```kdl
schema-version 1
```

Accepts: *number*

> [!NOTE]
> A file cannot declare a schema newer than `buildc.kdl`.
>
> Every command that writes a new schema file declares the current version. `buildc` never changes the schema version.

<a id="description"></a>

## `description` (required)

One line that names the plugin when `buildc add plugin` lists it.

```kdl
description "Runs a tool on the build"
```

Accepts: *string*

<a id="version"></a>

## `version` (optional)

The plugin at the top of its directory declares it. A child plugin declares none because it is released with its parent.

```kdl
version "0.1.0"
```

Accepts: *string*

<a id="licence"></a>

## `licence` (optional)

The plugin at the top of its directory declares it. A child plugin that wraps a tool under another licence may declare its own. Any other child takes the licence of its parent.

```kdl
licence "Apache-2.0"
```

Accepts: *string*

<a id="provides"></a>

## `provides` (optional, repeatable)

Each name starts with `plugin:` and the rest is one or more lowercase segments joined by `/`. A component requires the name as it requires any capability. Two plugins can provide one name. A component then requires a function and leaves the choice of plugin to the repository.

```kdl
provides "plugin:tool"
```

Accepts: *list of strings*

<a id="requires"></a>

## `requires` (optional, repeatable)

Each name starts with `plugin:`. `buildc check` refuses the plugin while no enabled plugin provides the name. A plugin serves every image, so it requires plugin capabilities alone.

```kdl
requires "plugin:other"
```

Accepts: *list of strings*

<a id="targets"></a>

## `targets` (optional, repeatable)

The target image is the image that a `from="builds"` argument names. It must provide one of the capabilities before the plugin runs. A plugin refuses a target that provides none of them. A selection passes over a backend that refuses the target, and a call that only such backends serve is refused. A plugin without `targets` serves every target. A target image that carries no build record, such as a stock base image, is not checked.

```kdl
targets "lineage/fedora"
```

Accepts: *list of strings*

<a id="private"></a>

## `private` (optional)

The plugin at the top of its directory lists its private children. Each name is a folder in the plugin's own directory. A selection node of the plugin still runs a private child as a backend.

```kdl
private "helper"
```

Accepts: *list of strings*

<a id="option"></a>

## `option` (optional, unique)

A hook and a plugin that speaks the plugin protocol read the value from `options` in buildc's first line. Plugins can also receive option variables with the `env=` property on the option node. For plugins that expose its own terminal, the plugin will receive each of its options as `OPT_<NAME>` in its environment. `<NAME>` is the option name in upper case with each dash as an underscore. An option of a child plugin with `terminal` access reaches the container as `OPT_<CHILD>_<NAME>`. Each command that reads the option takes it as a `--<name>` flag for one call. A `bool` option also gives `--no-<name>`.

```kdl
option "timeout" type="string" {
    default "60"
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `type=` (required) | `string` or `bool` or `list` or `secret` or `password` | The type of the value. A `secret` option is masked in the command form. It is never a flag, never fills a `{<name>}` value and never travels in `options`. It declares `optional=#true`. A `password` option is a string that the command form asks on two masked rows. |
| `env=` (optional) | *string* | The variable that the container reads the value from, in place of `OPT_<NAME>`. A tool that reads its own variable then needs no wrapper. A plugin that speaks the plugin protocol gets an option as a variable only through `env=`. |
| `optional=` (optional) | *boolean* | The option holds no value unless a setting or a flag gives one. An optional option declares no `default`. A `bool` option is never optional. |

<a id="option-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#option-description) (optional) | *string* | What the value sets. |
| [`default`](#option-default) (optional) | *list of strings* | The value that the plugin takes when `buildc.kdl` sets none. |
| [`choices`](#option-choices) (optional) | *list of strings* | The values that the option or the argument accepts. |
| [`needs`](#option-needs) (optional) | *string* | The option that must hold a value before the command form takes this one. |

<a id="option-description"></a>

### `description` (optional)

What the value sets.

```kdl
option "timeout" type="string" {
    description "The format of the output"
}
```

Accepts: *string*

<a id="option-default"></a>

### `default` (optional)

An option without `optional=#true` declares a `default`.

```kdl
option "timeout" type="string" {
    default "60"
}
```

Accepts: *list of strings*

<a id="option-choices"></a>

### `choices` (optional)

`buildc check` refuses a default or a `buildc.kdl` value outside the list. A plugin command refuses a value outside the list when the user gives it. A `list` checks each of its values. A `bool` takes no `choices`.

```kdl
option "timeout" type="string" {
    choices "json" "text" "yaml"
}
```

Accepts: *list of strings*

<a id="option-needs"></a>

### `needs` (optional)

The command form shows the row as `not set` and takes no input until the named option has a value. `requires` names a capability. A dependency between two options uses `needs`.

```kdl
option "timeout" type="string" {
    needs "user"
}
```

Accepts: *string*

<a id="group"></a>

## `group` (optional, repeatable)

A grouped option is the same option in every other respect and `buildc.kdl` sets it by its name alone. The command form shows the arguments first, then the options outside a group, then each group in the order the manifest declares them.

```kdl
group "Login"
```

Accepts: *string*, then optionally {&nbsp;[fields](#group-fields)&nbsp;}

<a id="group-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`option`](#option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;} | One value that `buildc.kdl` can set on the plugin. |

<a id="run"></a>

## `run` (optional)

Every plugin runs in a container because the container grants only what `access` names.

```kdl
run {
    image "ghcr.io/example/tool:1"
}
```

Accepts: {&nbsp;[fields](#run-fields)&nbsp;}

<a id="run-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`image`](#run-image) (required) | *string* | The image that the container runs. |
| [`exec`](#run-exec) (optional) | *string* | The executable that the hooks and the commands run. |
| [`args`](#run-args) (optional) | *list of strings* | The arguments that the executable takes. |
| [`init`](#run-init) (optional) |  | Starts the container with systemd as PID 1. |
| [`uses`](#run-uses) (optional,&nbsp;repeatable) | *string* | An image that the container needs beside the image that it runs. |

<a id="run-image"></a>

### `image` (required)

The reference names a tag or a digest. `buildc.lock.kdl` records the digest of a tag, and every run uses that digest. `{target-image}` runs the image of the build that the command names.

```kdl
run {
    image "ghcr.io/example/tool:1"
}
```

Accepts: *string*

<a id="run-exec"></a>

### `exec` (optional)

The executable that the hooks and the commands run.

```kdl
run {
    exec "/usr/bin/tool"
}
```

Accepts: *string*

<a id="run-args"></a>

### `args` (optional)

`buildc` fills each `{<argument>}`, each install answer such as `{filesystem}` and the `{target-image}` value before it starts the container. Every local user can read a filled value in the process list. A plugin that speaks the plugin protocol also gets every value in `options` in buildc's first line. Its `args` then need no `{<argument>}`.

```kdl
run {
    args "--kind" "{kind}" "{target-image}"
}
```

Accepts: *list of strings*

<a id="run-init"></a>

### `init` (optional)

The command then runs inside the running container. A tool that talks to a system bus needs it.

```kdl
run {
    init
}
```

<a id="run-uses"></a>

### `uses` (optional, repeatable)

The reference names its registry and a tag or a digest. `buildc.lock.kdl` records the digest of a tag. Before the container starts, buildc pulls that digest into the image store that the container sees, unless the store already holds it. The container then needs no network for the image. `{uses:<name>}` in `args` reads the pinned reference, where `<name>` is the last part of the repository path. A plugin that declares `uses` declares `image-store` in `access`. Each image that `run` uses needs a different last part. `uses` cannot name `{target-image}`.

```kdl
run {
    uses "ghcr.io/example/live:1"
}
```

Accepts: *string*

<a id="access"></a>

## `access` (optional)

The container gets each entry here and nothing else. Without an entry it runs rootless with a read-only root, no capabilities and no network. An entry belongs to the plugin that declares it. A repository that enables only rootless child plugins grants no root. `reads`, `writes`, `display` and `image-store` run the container without SELinux label separation.

```kdl
access
```

Accepts: optionally {&nbsp;[fields](#access-fields)&nbsp;}

<a id="access-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`network`](#access-network) (optional) | optionally a *list of strings* | The network. |
| [`port`](#access-port) (optional) | *list of strings* | Ports of the container that the host reaches. |
| [`reads`](#access-reads) (optional) | *list of strings* | Repository paths that the container reads. |
| [`writes`](#access-writes) (optional) | *list of strings* | Repository paths that the container writes. |
| [`image-store`](#access-image-store) (optional) |  | The local container images. |
| [`kvm`](#access-kvm) (optional) |  | Hardware virtualisation through `/dev/kvm`. |
| [`display`](#access-display) (optional) |  | A window on the user's display. |
| [`terminal`](#access-terminal) (optional) |  | The user's terminal in place of the plugin protocol. |
| [`root`](#access-root) (optional) |  | Rootful podman. |
| [`privileged`](#access-privileged) (optional) |  | Every device of the host, its process namespace, a writable root and none of the limits of the container. |
| [`secret`](#access-secret) (optional,&nbsp;repeatable) | *list of strings* | The secrets that the container reads, by name. |

<a id="access-network"></a>

### `network` (optional)

The entry may name the hosts that the plugin reaches. `buildc` grants the whole network either way because no container flag limits a container to named hosts.

```kdl
access {
    network "example.com"
}
```

Accepts: optionally a *list of strings*

<a id="access-port"></a>

### `port` (optional)

`buildc` publishes each container port `<n>` on a free port of the host's `127.0.0.1` and passes that host port as `PORT_<n>`. Publishing needs a network namespace. The container then also reaches the network.

```kdl
access {
    port "2222"
}
```

Accepts: *list of strings*

<a id="access-reads"></a>

### `reads` (optional)

Repository paths that the container reads.

```kdl
access {
    reads "out/"
}
```

Accepts: *list of strings*

<a id="access-writes"></a>

### `writes` (optional)

Repository paths that the container writes.

```kdl
access {
    writes "out/"
}
```

Accepts: *list of strings*

<a id="access-image-store"></a>

### `image-store` (optional)

The local container images.

```kdl
access {
    image-store
}
```

<a id="access-kvm"></a>

### `kvm` (optional)

Hardware virtualisation through `/dev/kvm`.

```kdl
access {
    kvm
}
```

<a id="access-display"></a>

### `display` (optional)

A window on the user's display.

```kdl
access {
    display
}
```

<a id="access-terminal"></a>

### `terminal` (optional)

The plugin reads the keyboard and writes to the screen itself. Without a terminal, it gets no standard input.

```kdl
access {
    terminal
}
```

<a id="access-root"></a>

### `root` (optional)

`buildc` asks for root through polkit in a desktop session and through `sudo` otherwise.

```kdl
access {
    root
}
```

<a id="access-privileged"></a>

### `privileged` (optional)

Every device of the host, its process namespace, a writable root and none of the limits of the container.

```kdl
access {
    privileged
}
```

<a id="access-secret"></a>

### `secret` (optional, repeatable)

The secrets that the container reads, by name.

```kdl
access {
    secret "REGISTRY_TOKEN"
}
```

Accepts: *list of strings*

| Property | Accepts | Description |
| --- | --- | --- |
| `optional=` (optional) | *boolean* | Whether the plugin runs when the environment of buildc does not set the secret. |

<a id="hooks"></a>

## `hooks` (optional)

`buildc` runs the plugin for these hooks alone. `check` adds findings to `buildc check` and `generate` adds files to `buildc generate`.

```kdl
hooks "check" "generate"
```

Accepts: optionally any of `check` or `generate`

<a id="commands"></a>

## `commands` (optional)

The commands that the plugin adds to `buildc`.

```kdl
commands
```

Accepts: optionally {&nbsp;[fields](#commands-fields)&nbsp;}

<a id="commands-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`default`](#commands-default) (optional) | optionally {&nbsp;[fields](#commands-default-fields)&nbsp;} | The entry that serves a call that names the plugin alone. |
| [`command`](#commands-command) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-command-fields)&nbsp;} | A command that the plugin adds to `buildc`. |

<a id="commands-default"></a>

### `default` (optional)

The entry becomes the command `buildc <plugin>`. A backend declares its inputs here once. A selection node of the parent fills the arguments and options of the entry. A repository that enables the backend by its path gives them on the command line. `command "<name>" { default }` runs the entry under a second name. The container gets no command words from an entry. The program then runs the same way for each of these calls.

```kdl
commands {
    default exec="…"
}
```

Accepts: optionally {&nbsp;[fields](#commands-default-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `exec=` (optional) | *string* | The executable that the command runs in place of the one that `run` names. A subcommand inherits it. If a child plugin serves the call, then the child runs its own `exec`. |

<a id="commands-default-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#commands-default-description) (optional) | *string* | The help line of the command. |
| [`args`](#commands-default-args) (optional) | {&nbsp;[fields](#commands-default-args-fields)&nbsp;} | The positional arguments of the command, in the order that the user gives them. |
| [`option`](#commands-default-option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-default-option-fields)&nbsp;} | One value that a call of the command sets with its flag. |
| [`group`](#commands-default-group) (optional,&nbsp;repeatable) | *string*, then optionally {&nbsp;[fields](#commands-default-group-fields)&nbsp;} | Options of the command that the command form and `--help` show under one heading. |
| [`<name>`](#commands-default-name) (optional,&nbsp;repeatable) |  | A node whose name is one `{<option>}` segment runs the backend child that the option names. |

<a id="commands-default-description"></a>

#### `description` (optional)

The help line of the command.

```kdl
commands {
    default exec="…" {
        description "writes the result for the target under out/"
    }
}
```

Accepts: *string*

<a id="commands-default-args"></a>

#### `args` (optional)

If `run` names no `args`, then a plugin with `terminal` access takes the words of the command, then each argument in the order of the command's `args`, then each flag as `--<name>=<value>`. A `bool` flag goes as `--<name>` or `--no-<name>`. A plugin that speaks the plugin protocol takes only the words of the command and reads every value from `options` in buildc's first line.

```kdl
commands {
    default exec="…" {
        args {
            type
        }
    }
}
```

Accepts: {&nbsp;[fields](#commands-default-args-fields)&nbsp;}

<a id="commands-default-args-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#commands-default-args-name) (optional) | optionally {&nbsp;[fields](#commands-default-args-name-fields)&nbsp;} | One value of the command, named by its node. |

<a id="commands-default-args-name"></a>

##### `<name>` (optional)

One value of the command, named by its node.

```kdl
commands {
    default exec="…" {
        args {
            type
        }
    }
}
```

Accepts: optionally {&nbsp;[fields](#commands-default-args-name-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `type=` (optional) | `string` or `bool` or `list` | The type of the value. A value with no `type` is a `string`. |
| `from=` (optional) | `builds` or `files` | Where the accepted values come from. `builds` offers the builds that `buildc.kdl` declares. `files` offers the files under `in` whose names fit `match`. The container reads the chosen file read-only at `/files/<name>/<file name>`. The argument's value is that path. |
| `in=` (optional) | *string* | The repository folder that a `files` value searches. It may read an option's value, as `in="{dir}"` reads option `dir`. |
| `reference=` (optional) | *boolean* | Whether a `builds` value also takes an image reference. A value that holds `/` is a reference and names its registry first, as `quay.io/fedora/fedora-bootc:44` does. `buildc` pulls the reference and pins it to the pulled digest. `{target-image}` names that digest. The value itself becomes the last part of the reference path without its tag, as `fedora-bootc`. |

<a id="commands-default-args-name-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#option-description) (optional) | *string* | What the value sets. |
| [`default`](#commands-default-args-name-default) (optional) | *list of strings* | The value that the command takes when the user gives none. |
| [`choices`](#option-choices) (optional) | *list of strings* | The values that the option or the argument accepts. |
| [`match`](#commands-default-args-name-match) (optional) | *list of strings* | The file names that a `files` value accepts. |

<a id="commands-default-args-name-default"></a>

###### `default` (optional)

The value that the command takes when the user gives none.

```kdl
commands {
    default exec="…" {
        args {
            type {
                default "example"
            }
        }
    }
}
```

Accepts: *list of strings*

<a id="commands-default-args-name-match"></a>

###### `match` (optional)

`*` stands for any run of characters in a file name.

```kdl
commands {
    default exec="…" {
        args {
            type {
                match "*.qcow2" "*.raw"
            }
        }
    }
}
```

Accepts: *list of strings*

<a id="commands-default-option"></a>

#### `option` (optional, unique)

The option is a flag of the command and of the commands nested in it. `buildc.kdl` cannot set it. The value reaches the container the way a plugin option's value does.

```kdl
commands {
    default exec="…" {
        option "builder" type="string" {
            default "60"
        }
    }
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#commands-default-option-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `type=` (required) | `string` or `bool` or `list` or `secret` or `password` | The type of the value. A `secret` option is masked in the command form. It is never a flag, never fills a `{<name>}` value and never travels in `options`. It declares `optional=#true`. A `password` option is a string that the command form asks on two masked rows. |
| `env=` (optional) | *string* | The variable that the container reads the value from, in place of `OPT_<NAME>`. A tool that reads its own variable then needs no wrapper. A plugin that speaks the plugin protocol gets an option as a variable only through `env=`. |
| `optional=` (optional) | *boolean* | The option holds no value unless a setting or a flag gives one. An optional option declares no `default`. A `bool` option is never optional. |
| `from=` (optional) | `install` | Where the option gets its value when a call gives no flag. `install` reads the install answer of the same name from the build record of the target image. A recorded answer outside the option's `choices` counts as missing. The option is a `string` named `filesystem`, `bootloader` or `composefs`. It declares no `default` and no `optional`. Its command takes a `from="builds"` value. |

<a id="commands-default-option-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#option-description) (optional) | *string* | What the value sets. |
| [`default`](#commands-default-option-default) (optional) | *list of strings* | The value that the command takes when the call gives no flag. |
| [`choices`](#option-choices) (optional) | *list of strings* | The values that the option or the argument accepts. |
| [`needs`](#option-needs) (optional) | *string* | The option that must hold a value before the command form takes this one. |

<a id="commands-default-option-default"></a>

##### `default` (optional)

The value that the command takes when the call gives no flag.

```kdl
commands {
    default exec="…" {
        option "builder" type="string" {
            default "60"
        }
    }
}
```

Accepts: *list of strings*

<a id="commands-default-group"></a>

#### `group` (optional, repeatable)

A grouped option is the same option in every other respect.

```kdl
commands {
    default exec="…" {
        group "Disk"
    }
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#commands-default-group-fields)&nbsp;}

<a id="commands-default-group-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`option`](#commands-default-option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-default-option-fields)&nbsp;} | One value that a call of the command sets with its flag. |

<a id="commands-default-name"></a>

#### `<name>` (optional, repeatable)

The parent option names the child for this call. `buildc.kdl` sets the option and the option's flag sets it for one call. A property names an argument of the command and a value. The node serves a call that gives the argument that value. A node with no property serves every call of its command. A node whose option holds no value serves no call. The first node in declaration order that serves a call runs. Each child node in the block sets an argument or an option of the backend's `default` entry. A value may read an argument or flag of the command, `{target-image}`, `{published-image}`, `{filesystem}`, `{bootloader}` and `{composefs}`. An argument that takes a build or a file reads one argument of the same kind whole, such as `target "{target}"`. `buildc` sends the target image and its published reference to the backend by itself.

```kdl
commands {
    default exec="…" {
        "{choice}" kind="one"
    }
}
```

> [!NOTE]
> `buildc check` refuses two nodes that one call can meet unless the earlier node's option is optional. It also refuses an option value that names no child folder and a value that the backend does not accept.

<a id="commands-command"></a>

### `command` (optional, unique)

`buildc --help` lists the command without running the plugin. A command name cannot be the name of a `buildc` command or of another enabled plugin's command.

```kdl
commands {
    command "example"
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#commands-command-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `exec=` (optional) | *string* | The executable that the command runs in place of the one that `run` names. A subcommand inherits it. If a child plugin serves the call, then the child runs its own `exec`. |

<a id="commands-command-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#commands-default-description) (optional) | *string* | The help line of the command. |
| [`args`](#commands-default-args) (optional) | {&nbsp;[fields](#commands-default-args-fields)&nbsp;} | The positional arguments of the command, in the order that the user gives them. |
| [`option`](#commands-default-option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-default-option-fields)&nbsp;} | One value that a call of the command sets with its flag. |
| [`group`](#commands-default-group) (optional,&nbsp;repeatable) | *string*, then optionally {&nbsp;[fields](#commands-default-group-fields)&nbsp;} | Options of the command that the command form and `--help` show under one heading. |
| [`command`](#commands-command-command) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-command-command-fields)&nbsp;} | A subcommand of the command. |
| [`default`](#commands-command-default) (optional) |  | Runs the `default` entry of the plugin under the name of this command. |
| [`<name>`](#commands-default-name) (optional,&nbsp;repeatable) |  | A node whose name is one `{<option>}` segment runs the backend child that the option names. |

<a id="commands-command-command"></a>

#### `command` (optional, unique)

A subcommand of the command.

```kdl
commands {
    command "example" {
        command "child"
    }
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#commands-command-command-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `exec=` (optional) | *string* | The executable that the command runs in place of the one that `run` names. A subcommand inherits it. If a child plugin serves the call, then the child runs its own `exec`. |

<a id="commands-command-command-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#commands-default-description) (optional) | *string* | The help line of the command. |
| [`args`](#commands-default-args) (optional) | {&nbsp;[fields](#commands-default-args-fields)&nbsp;} | The positional arguments of the command, in the order that the user gives them. |
| [`option`](#commands-default-option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-default-option-fields)&nbsp;} | One value that a call of the command sets with its flag. |
| [`group`](#commands-default-group) (optional,&nbsp;repeatable) | *string*, then optionally {&nbsp;[fields](#commands-default-group-fields)&nbsp;} | Options of the command that the command form and `--help` show under one heading. |
| [`command`](#commands-command-command-command) (optional,&nbsp;unique) | *string* | A subcommand of the subcommand. It holds the nodes of a subcommand. |
| [`default`](#commands-command-default) (optional) |  | Runs the `default` entry of the plugin under the name of this command. |
| [`<name>`](#commands-default-name) (optional,&nbsp;repeatable) |  | A node whose name is one `{<option>}` segment runs the backend child that the option names. |

<a id="commands-command-command-command"></a>

##### `command` (optional, unique)

A subcommand of the subcommand. It holds the nodes of a subcommand.

```kdl
commands {
    command "example" {
        command "child" {
            command "grandchild"
        }
    }
}
```

Accepts: *string*

<a id="commands-command-default"></a>

#### `default` (optional)

The command takes the arguments and options of the entry. It holds no node but `description` beside this one.

```kdl
commands {
    command "example" {
        default
    }
}
```
