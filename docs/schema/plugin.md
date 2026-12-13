<a id="plugin.kdl"></a>

# `plugin.kdl`

Location: `plugins/<name>/plugin.kdl` in a library, and `plugins/<name>/<child>/plugin.kdl` for a child plugin. The `library` block in `repo.kdl` can name another folder in place of `plugins/`.

A plugin is a directory in the plugins folder of a library, and `plugin.kdl` is its manifest. A subdirectory that holds its own `plugin.kdl` is a child plugin. A child that a selection node of a command names is a backend, and the parent owns its interface. Any other child extends its parent with its own interface.

```kdl
schema-version 1
description "Builds a disk image from a build and boots it"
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
| [`private`](#private) (optional) |  | Marks a child plugin that only its parent reaches. |
| [`option`](#option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;} | One value that `repo.kdl` can set on the plugin. |
| [`run`](#run) (optional) | {&nbsp;[fields](#run-fields)&nbsp;} | The image that the plugin runs in and the executable inside it. |
| [`access`](#access) (optional) | optionally {&nbsp;[fields](#access-fields)&nbsp;} | What the container of the plugin gets. |
| [`hooks`](#hooks) (optional) | optionally any of `check` or `generate` | The hooks that the plugin answers. |
| [`commands`](#commands) (optional) | optionally {&nbsp;[fields](#commands-fields)&nbsp;} | The commands that the plugin adds to `buildc`. |

<a id="schema-version"></a>

## `schema-version` (required)

The number states the release the file is written against. `buildc` reports a file whose number differs from the one `repo.kdl` declares, and it reports a file that carries none.

```kdl
schema-version 1
```

Accepts: *number*

> [!NOTE]
> A file cannot declare a schema newer than `repo.kdl`.
>
> Every command that writes a new schema file declares the current version. `buildc` never changes the schema version.

<a id="description"></a>

## `description` (required)

One line that names the plugin when `buildc add plugin` lists it.

```kdl
description "Builds a disk image from a build and boots it"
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
provides "plugin:disk"
```

Accepts: *list of strings*

<a id="requires"></a>

## `requires` (optional, repeatable)

Each name starts with `plugin:`. `buildc check` refuses the plugin while no enabled plugin provides the name. A plugin serves every image, so it requires plugin capabilities alone.

```kdl
requires "plugin:vm"
```

Accepts: *list of strings*

<a id="private"></a>

## `private` (optional)

A selection node of the parent runs a private child as a backend. `repo.kdl` cannot name it. A child without `private` may be named in `repo.kdl`.

```kdl
private
```

<a id="option"></a>

## `option` (optional, unique)

The value reaches the container as `OPT_<NAME>`. `<NAME>` is the option name in upper case with each dash as an underscore. An option of a child plugin reaches it as `OPT_<CHILD>_<NAME>`.

```kdl
option "timeout" type="string"
```

Accepts: *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `type=` (required) | `string` or `bool` or `list` | The type of the value. |
| `env=` (optional) | *string* | The variable that the container reads the value from, in place of `OPT_<NAME>`. A tool that reads its own variable then needs no wrapper. |

<a id="option-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#option-description) (optional) | *string* | What the value sets. |
| [`default`](#option-default) (optional) | *list of strings* | The value that the plugin takes when `repo.kdl` sets none. |
| [`choices`](#option-choices) (optional) | *list of strings* | The values that the option or the argument accepts. |

<a id="option-description"></a>

### `description` (optional)

What the value sets.

```kdl
option "timeout" type="string" {
    description "The disk image to build"
}
```

Accepts: *string*

<a id="option-default"></a>

### `default` (optional)

Every option that `repo.kdl` can set declares one. A backend's option may omit it because the selection node of its parent passes the value.

```kdl
option "timeout" type="string" {
    default "60"
}
```

Accepts: *list of strings*

<a id="option-choices"></a>

### `choices` (optional)

`buildc check` refuses a default or a `repo.kdl` value outside the list. A plugin command refuses a value outside the list when the user gives it. A `list` checks each of its values. A `bool` takes no `choices`.

```kdl
option "timeout" type="string" {
    choices "qcow2" "raw" "iso"
}
```

Accepts: *list of strings*

<a id="run"></a>

## `run` (optional)

Every plugin runs in a container because the container grants only what `access` names.

```kdl
run {
    image "ghcr.io/buildc-org/library/disk:1"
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

<a id="run-image"></a>

### `image` (required)

The reference names a tag or a digest. `repo.lock.kdl` records the digest of a tag, and every run uses that digest. `{target-image}` runs the image of the build that the command names.

```kdl
run {
    image "ghcr.io/buildc-org/library/disk:1"
}
```

Accepts: *string*

<a id="run-exec"></a>

### `exec` (optional)

The executable that the hooks and the commands run.

```kdl
run {
    exec "/usr/bin/disk"
}
```

Accepts: *string*

<a id="run-args"></a>

### `args` (optional)

`buildc` fills each `{<argument>}`, each install answer such as `{filesystem}` and `{target-image}` before it starts the container.

```kdl
run {
    args "--type" "{type}" "{target-image}"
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

<a id="access"></a>

## `access` (optional)

The container gets each entry here and nothing else. Without an entry it runs rootless with a read-only root, no capabilities and no network. An entry belongs to the plugin that declares it. A repository that enables only rootless child plugins grants no root.

```kdl
access
```

Accepts: optionally {&nbsp;[fields](#access-fields)&nbsp;}

<a id="access-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`network`](#access-network) (optional) | optionally a *list of strings* | The network. |
| [`reads`](#access-reads) (optional) | *list of strings* | Repository paths that the container reads. |
| [`writes`](#access-writes) (optional) | *list of strings* | Repository paths that the container writes. |
| [`image-store`](#access-image-store) (optional) |  | The local container images. |
| [`kvm`](#access-kvm) (optional) |  | Hardware virtualisation through `/dev/kvm`. |
| [`display`](#access-display) (optional) |  | A window on the user's display. |
| [`root`](#access-root) (optional) |  | Rootful podman. |
| [`privileged`](#access-privileged) (optional) |  | Every device of the host and none of the limits of the container. |
| [`secret`](#access-secret) (optional) | *list of strings* | The secrets that the container reads, by name. |

<a id="access-network"></a>

### `network` (optional)

The entry may name the hosts that the plugin reaches. `buildc` grants the whole network either way because no container flag limits a container to named hosts.

```kdl
access {
    network "api.anthropic.com"
}
```

Accepts: optionally a *list of strings*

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

Every device of the host and none of the limits of the container.

```kdl
access {
    privileged
}
```

<a id="access-secret"></a>

### `secret` (optional)

The secrets that the container reads, by name.

```kdl
access {
    secret "REGISTRY_TOKEN"
}
```

Accepts: *list of strings*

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
| [`command`](#commands-command) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-command-fields)&nbsp;} | A command that the plugin adds to `buildc`. |

<a id="commands-command"></a>

### `command` (optional, unique)

`buildc --help` lists the command without running the plugin. A command name cannot be the name of a `buildc` command or of another enabled plugin's command.

```kdl
commands {
    command "disk"
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#commands-command-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `exec=` (optional) | *string* | The executable that the command runs in place of the one that `run` names. A subcommand inherits it. If a child plugin serves the call, then the child runs its own `exec`. |

<a id="commands-command-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#commands-command-description) (optional) | *string* | The help line of the command. |
| [`args`](#commands-command-args) (optional) | {&nbsp;[fields](#commands-command-args-fields)&nbsp;} | The positional arguments of the command, in the order that the user gives them. |
| [`flags`](#commands-command-flags) (optional) | {&nbsp;[fields](#commands-command-flags-fields)&nbsp;} | The named arguments of the command, each given as `--<name>`. |
| [`command`](#commands-command-command) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#commands-command-command-fields)&nbsp;} | A subcommand of the command. |
| [`<name>`](#commands-command-name) (optional,&nbsp;repeatable) |  | A node whose name is one `{<option>}` segment runs the backend child that the option names. |

<a id="commands-command-description"></a>

#### `description` (optional)

The help line of the command.

```kdl
commands {
    command "disk" {
        description "write the disk image for the target under out/"
    }
}
```

Accepts: *string*

<a id="commands-command-args"></a>

#### `args` (optional)

If `run` names no `args`, then the executable takes the words of the command, then each argument in the order of `args`, then each flag in the order of `flags` as `--<name>=<value>`.

```kdl
commands {
    command "disk" {
        args {
            type
        }
    }
}
```

Accepts: {&nbsp;[fields](#commands-command-args-fields)&nbsp;}

<a id="commands-command-args-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#commands-command-args-name) (optional) | optionally {&nbsp;[fields](#commands-command-args-name-fields)&nbsp;} | One value of the command, named by its node. |

<a id="commands-command-args-name"></a>

##### `<name>` (optional)

One value of the command, named by its node.

```kdl
commands {
    command "disk" {
        args {
            type
        }
    }
}
```

Accepts: optionally {&nbsp;[fields](#commands-command-args-name-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `type=` (optional) | `string` or `bool` or `list` | The type of the value. A value with no `type` is a `string`. |
| `from=` (optional) | `builds` | Where the accepted values come from. `builds` offers the builds that `repo.kdl` declares. |

<a id="commands-command-args-name-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#option-description) (optional) | *string* | What the value sets. |
| [`default`](#commands-command-args-name-default) (optional) | *list of strings* | The value that the command takes when the user gives none. |
| [`choices`](#option-choices) (optional) | *list of strings* | The values that the option or the argument accepts. |

<a id="commands-command-args-name-default"></a>

###### `default` (optional)

The value that the command takes when the user gives none.

```kdl
commands {
    command "disk" {
        args {
            type {
                default "qcow2"
            }
        }
    }
}
```

Accepts: *list of strings*

<a id="commands-command-flags"></a>

#### `flags` (optional)

The named arguments of the command, each given as `--<name>`.

```kdl
commands {
    command "disk" {
        flags {
            size
        }
    }
}
```

Accepts: {&nbsp;[fields](#commands-command-flags-fields)&nbsp;}

<a id="commands-command-flags-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#commands-command-args-name) (optional) | optionally {&nbsp;[fields](#commands-command-args-name-fields)&nbsp;} | One value of the command, named by its node. |

<a id="commands-command-command"></a>

#### `command` (optional, unique)

A subcommand of the command.

```kdl
commands {
    command "disk" {
        command "build"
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
| [`description`](#commands-command-description) (optional) | *string* | The help line of the command. |
| [`args`](#commands-command-args) (optional) | {&nbsp;[fields](#commands-command-args-fields)&nbsp;} | The positional arguments of the command, in the order that the user gives them. |
| [`flags`](#commands-command-flags) (optional) | {&nbsp;[fields](#commands-command-flags-fields)&nbsp;} | The named arguments of the command, each given as `--<name>`. |
| [`command`](#commands-command-command-command) (optional,&nbsp;unique) | *string* | A subcommand of the subcommand. It holds the nodes of a subcommand. |
| [`<name>`](#commands-command-name) (optional,&nbsp;repeatable) |  | A node whose name is one `{<option>}` segment runs the backend child that the option names. |

<a id="commands-command-command-command"></a>

##### `command` (optional, unique)

A subcommand of the subcommand. It holds the nodes of a subcommand.

```kdl
commands {
    command "disk" {
        command "build" {
            command "qcow2"
        }
    }
}
```

Accepts: *string*

<a id="commands-command-name"></a>

#### `<name>` (optional, repeatable)

The parent option names the child for this call. `repo.kdl` sets the option. `--backend=<child>` sets it for one call. A property names an argument of the command and the value that a call gives it for the node to serve the call. A node with no property serves every call of its command. Each child node in the block sets an option of the backend child. A value may read an argument or flag of the command, `{target-image}`, `{filesystem}` and `{bootloader}`.

```kdl
commands {
    command "disk" {
        "{qcow2}" type="qcow2"
    }
}
```

> [!NOTE]
> A backend child declares no `hooks`, and `repo.kdl` neither names it nor sets its options.
>
> `buildc check` refuses two nodes that one call can meet, an option value that names no child folder, and a value that a backend's option does not accept.
