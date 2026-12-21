# Writing a plugin

A plugin adds work that only some repositories need. It can report findings during `buildc check`, write files during `buildc generate`, and add new commands to buildc.

## Deciding what a plugin is for

Every plugin has a manifest, a file named `plugin.kdl` in the plugin's directory. The manifest declares what the plugin needs and what it offers. The rest of this page builds up that manifest piece by piece. Every manifest node is listed on [the plugin schema](schema/plugin.md).

## Placing the plugin

A plugin is a directory in a library's `plugins/` folder. A library is a collection of components and plugins. A repository is a library too. Develop your plugin in the repository's own `plugins/` folder and test it there first.

A repository turns a plugin on with a node of the plugin's name in the `plugins` block of `buildc.kdl`. Run `buildc add plugin` to write that node after you agree to the plugin's access. The node's `version=` must equal the version the manifest declares.

## Child plugins

A subdirectory of a plugin that has its own `plugin.kdl` is a child plugin. Most children extend their parent with their own commands, options and hooks. A backend is the exception. A parent command picks a backend through an option, as the Backends section below describes.

A child can declare `private`. `buildc.kdl` can never name a private child. Only a selection node reaches it. Any other child can be named in `buildc.kdl`, including a non-private backend.

Naming follows a build's component tree. `vm` enables the plugin and every child that extends it. `vm { gpu }` enables the plugin and `gpu`. `vm.gpu` enables `gpu` alone. The parent's commands, hooks and `provides` stay off.

Offer a capability with `provides "plugin:<name>"`, for example `provides "plugin:vm"`. A plugin's name provides nothing by itself. `provides` takes only `plugin:` names. An enabled plugin provides that capability to every image of the repository.

Depend on a capability with `requires "plugin:<name>"`. A child that needs its parent declares it the same way, for example `gpu` with `requires "plugin:vm"`. `buildc check` refuses a plugin whose requirement no enabled plugin provides. So `vm.gpu` alone fails when `gpu` requires `plugin:vm`.

## Giving the plugin its image

The plugin runs in a container. It needs an image to run that container. Keep the image's build in the plugin's directory: a `buildc.kdl` that builds `image.kdl`, and a `components/` folder for components only this image needs. Run `buildc generate` and `buildc build` in that directory, publish the image, and name it in the manifest's `run` block by tag or digest. A reviewer then reads what the plugin runs next to what it asks for.

If the image sits under the registry that the plugin's repository declares and no `image.kdl` sits beside the manifest, `buildc check` refuses the plugin. To name another project's official image, such as a tool's own image, name it by digest. It needs no build of its own.

`buildc add plugin` resolves a tag to a digest and records it in `buildc.lock.kdl`. Runs use that digest until `buildc update plugin <name>` resolves the tag again.

A container that needs another image beside the one it runs names it with `uses` in `run`, as `uses "ghcr.io/example/live:1"`. The lock records its digest the same way. Before the container starts, buildc pulls that digest into the image store that the container sees. If the store already holds the digest, then nothing is pulled. The container then needs no network for the image. `{uses:live}` in `args` reads the pinned reference, where `live` is the last part of the repository path. A plugin that declares `uses` also declares `image-store`.

While you develop in the repository's own `plugins/` folder, build the image locally and leave it unpushed. It keeps its `localhost/` name. buildc reads its digest from the local image store.

Here is a manifest for a plugin that writes a greeting:

```kdl
schema-version 1
description "Writes a greeting into out/"
version "0.1.0"
licence "Apache-2.0"
option "greeting" type="string" {
    default "hello"
}
run {
    image "ghcr.io/example/greeting:1"
    exec "/usr/bin/greeting"
}
access {
    writes "out/"
}
hooks "generate"
```

## What the container gets

With no `access` entries, the container has a read-only root, no capabilities and no network. Each entry in `access` grants one thing more. What each entry grants is on [the access reference](schema/plugin.md#access).

`run { init }` runs systemd as the container's first process. It gives a writable root and the container tool's default capabilities because a system bus needs them. A command of an `init` plugin starts once the container's system bus answers.

`image-store` gives back the default capabilities and adds the host's image store. `BUILDC_IMAGE_STORE` then holds the store's path.

`privileged` gives a writable root, the host's process namespace and the host's `/dev`. `bootc install` needs these to write a disk. `buildc check` refuses `privileged` together with `run { init }` because systemd cannot be the first process in the host's process namespace.

`port "2222"` lets the host connect to the container. buildc publishes it on a free port of `127.0.0.1` and passes that port as `PORT_2222`. The plugin can then tell you where to connect. Publishing needs a network namespace. The container therefore also reaches the network. A port keeps SELinux separation.

Ask for only the access your plugin needs. `reads`, `writes`, `display` and `image-store` turn off SELinux label separation for the container because SELinux refuses those to a confined container. On an SELinux host, `buildc add plugin` shows a `selinux off` row for such a plugin.

### Paths

Each `reads` and `writes` entry names a repository path, mounted at `/repo/<path>`. The working directory is `/repo`. A missing `reads` path stays unmounted. A missing `writes` path is created before the container starts. buildc refuses a path that leads outside the repository, the repository root itself, or a path into `.git`.

### The plan

buildc mounts the resolved plan at `/plan/plan.json`. It holds every build with its components and options, each build's login access, and the pipelines the repository names. A build's login access names its public SSH key paths and the file names of its private keys, and it says whether the image imports a password. It holds no key and no password.

### Options

Each option arrives in the container as an environment variable `OPT_<NAME>`, the name in capitals with `-` as `_`. A child's option is `OPT_<CHILD>_<NAME>`. An option with `env=` arrives under that name instead. A tool that reads its own variable then gets the value unchanged.

An optional option without a value arrives as no variable. Your script can then tell an unset option from an empty string. An option you never set arrives with its default. A `bool` option arrives as `1` or `0`. A `list` option arrives as its values joined by spaces.

### Secrets

A `secret` access entry takes its value from the environment variable of that name where buildc runs. If that variable is unset, buildc refuses to run the plugin.

Mark a secret the plugin can run without with `optional=#true` on its entry. Each unset optional secret stays unset in the container. A plugin with one required and one optional secret declares two `secret` entries.

A secret's value cannot hold a line break. It must be UTF-8 text.

### Output

Write diagnostics to standard error. A hook needs standard output free for its answer.

## Answering hooks

Name the hooks your plugin answers in `hooks`: `check`, `generate`, or both. buildc runs the plugin once per declared hook during every `buildc check`, `buildc generate` and `buildc verify`. No hook runs while the repository has a problem. `buildc check` lists the problems instead.

An enabled child that names a hook runs for it too. A private backend declares no hooks.

A hook starts with no arguments. The `reads` and `writes` paths are read-only during a hook because buildc writes the files the hook returns.

buildc writes one JSON document to standard input. `hook` is `check` or `generate`. `plugin` is the plugin's name, or `<parent>/<child>` for a child. `enabled` lists the plugin's enabled children. `plan` is the plan's path in the container. One executable can answer both hooks by reading `hook`. Here is what buildc writes to a hook's standard input:

```json
{
  "v": 1,
  "hook": "generate",
  "plugin": "greeting",
  "enabled": [],
  "plan": "/plan/plan.json"
}
```

Print one JSON document to standard output and exit 0. Any other exit status, or output that is not JSON, is reported at the plugin's `plugin.kdl`. buildc tells you that the plugin's own output says why.

Answer `check` with a `findings` list. Each finding needs a `message`. Here is an answer to the check hook:

```json
{
  "v": 1,
  "findings": [
    {
      "message": "the repository builds one image",
      "file": "buildc.kdl",
      "line": 3,
      "label": "this build",
      "help": "add a second build to compare against"
    }
  ]
}
```

`file` and `line` point at a repository line, counting from 1. `label` marks it. `help` says what you can do. `buildc check` shows `plugin <name>: <message>`. A finding whose `file` lies outside the repository shows without a file. buildc strips control characters from every text the plugin returns.

Answer `generate` with a `files` list, each a `path` relative to the repository and its `content` as text. Here is an answer to the generate hook:

```json
{
  "v": 1,
  "files": [
    { "path": "out/greeting.txt", "content": "hello\n" }
  ]
}
```

Each path must lie under one of the plugin's `writes` paths. buildc refuses a path outside them. It also refuses a path that buildc or another plugin already writes.

`buildc generate` writes each returned file. `buildc verify` runs the hook again and reports a file that no longer matches.

buildc records the plugin's written paths under `plugins` in `generated/snapshot.json`. A path the plugin stops returning stays on disk until the next `buildc generate` deletes it. `buildc verify` reports it as stale until then. The plugin never writes that record.

## Adding commands

Add commands in a `commands` node. They nest to any depth. `buildc --help` lists them from the manifest without starting the container.

Give positional arguments in an `args` block. Each node is named for its value. A value with no `type=` is a string.

Every option a command reads is a flag of that command. Declare an option at the top of the manifest when `buildc.kdl` may set it. Declare it inside the command's block when only a call sets it. Here are top-level options and a command:

```kdl
option "size" type="string" {
    description "The size of the disk"
    default "20G"
}
option "quiet" type="bool" {
    description "Whether the command prints nothing"
    default #false
}
commands {
    command "build" {
        description "Builds a disk image of a build"
        args {
            type {
                description "The disk image to build"
                choices "qcow2" "raw" "iso"
                default "qcow2"
            }
            target from="builds"
        }
    }
}
```

A command reads an option through a selection node that names it, a `{<option>}` placeholder in a selection node's block, an `args` source such as `in="{dir}"`, or the `run` block's `args`. A command whose `run` names no `args` reads every option because every option reaches the container as an `OPT_` variable.

A flag takes its option's type, choices and description. A `bool` option gives `--<name>` and `--no-<name>`. A secret option is never a flag.

An `option` inside a command's block takes the same nodes as a plugin option. It is a flag of that command and the commands nested in it. `buildc.kdl` cannot set it. Its name cannot be a plugin option's name, an argument's name, or `help`.

Every option declares a `default` or `optional=#true`. An optional option holds no value until a call gives the flag.

A command option named `filesystem`, `bootloader` or `composefs` can declare `from="install"` in place of a default. Its value is the install answer of the target image and its flag overrides that answer for one call. An image that records no answer, such as a stock base image, then takes the flag. If a `run` argument of the backend reads an answer that neither the image nor a flag gives, then the call is refused and names each missing flag. If the store holds no image of the build, then the call names `buildc build` instead. The option is a `string`. A call therefore sets it as `--composefs=true`.

A `from="builds"` argument with `reference=#true` also takes an image reference, such as `quay.io/fedora/fedora-bootc:44`. A value that holds `/` is a reference and a value without one is always a build. A reference names its registry first, as `quay.io/` does. buildc pulls the reference and pins it to the pulled digest. `{target-image}` names that digest. The argument passes the last part of the reference path without its tag, here `fedora-bootc`. A `root` plugin pulls the same digest into the root store with the registry logins of the user. A reference is given on the command line because the terminal form offers only builds.

Write a value's description as what the value is, such as "The size of the disk", never how you give it. It serves the form and `--help` alike.

buildc checks every value you give against its type and `choices`. A value not given takes its default. A value with no default is asked for in the terminal UI. With `--no-tui` the command fails instead and names the missing argument. A `bool` option is never asked for.

### The command form

A bare call has no argument and no flag. It opens a form in a terminal before the command runs. A call with any argument or flag runs at once. A script never stops at the form. `--no-tui` never opens the form. The form adds no manifest node.

The form lists the arguments first, then the options outside a group, then each group in the order the manifest declares it.

Each row starts at the value the call would take, with the value's description on the same line. A value with no setting reads `not set`.

A value with `choices`, a `bool`, a build, a file and a backend option are pickers. Any other value is text.

A backend option lists only the backends that serve the arguments in the form. If the option holds a value and one backend serves the command, the form names that backend above the rows and offers no choice.

An option that an argument's `in=` reads, such as `dir`, has no row. A call changes it with its flag.

`type="secret"` holds a value you type that nobody else should see, such as a password. It is masked in the form. It is never a flag or a placeholder. It stays out of shell history and process arguments.

Give a secret option `env=`. Declare the same name as a `secret` access entry on every plugin with a `run` block that can serve the option: the plugin itself and each backend that runs. `buildc check` refuses a secret option that a running container does not read. The value then reaches the container through the secrets env file. You agree to it with the rest of the access. Here is a secret option that needs another option:

```kdl
option "password" type="secret" env="VM_PASSWORD" optional=#true {
    description "The password of the account that user names"
    needs "user"
}
```

If buildc's environment already sets that variable, the form shows it masked and takes no input.

Gather options under a heading with `group "<heading>"`. It applies in the form and `--help`. A grouped option is otherwise the same option. `buildc.kdl` sets it by its name alone.

Use `needs "<option>"` to keep a row at `not set` until another option holds a value.

### File arguments

Declare `from="files"` for a value that takes one file. `in=` names the repository folder to search and may read an option, such as `in="{dir}"`. A `match` node lists accepted file names. `*` stands for any run of characters. Here is a file argument:

```kdl
args {
    image from="files" in="{dir}" {
        match "*.qcow2" "*.raw" "*.iso"
        description "The disk image file, or the build whose disk image boots"
    }
}
```

`buildc check` refuses `in=` or `match` on a value without `from="files"`. It also refuses an `in=` folder outside the repository.

buildc chooses the file on your machine before the container starts. A value that names a file is that file, even outside the repository. Any other value narrows the search to the folder of that name under `in`. For example, `buildc vm run web` searches `out/web/`. One match is used. Several open a picker in a terminal and are refused without one. A folder that cannot be read is reported with its path.

buildc mounts the chosen file read-only at `/files/<argument>/<file name>`. The value becomes that path. The container sees no other part of the repository through the argument. A path that holds a colon is refused because a container mount cannot name it.

A file inside the repository is relabelled for SELinux. The container keeps separation. A file outside the repository would be relabelled for good. On an SELinux host, buildc asks whether to run without separation. The question defaults to no. Without a terminal, buildc refuses the file. A host without SELinux has no separation to drop. buildc then mounts the file without asking.

### How a command runs

A command runs with your own terminal. Its mounts are writable exactly as `access` declares. Its exit status becomes buildc's. If `generated/plan.json` exists, it is mounted at `/plan/plan.json`.

If `run` names no `args`, the executable receives the command's words, then each positional argument in `args` order, then each flag as `--<name>=<value>`. A `bool` flag is `--<name>` when true and `--no-<name>` when false.

If `run` names `args`, buildc fills placeholders before the container starts. `{<name>}` is that argument or flag. `{target-image}` is the image `buildc build` made for the build a `from="builds"` argument names. `{filesystem}`, `{bootloader}` and `{composefs}` are the install answers that the build record of that image holds. buildc reads the record at `/usr/share/buildc/build.json` from the image without running it. `{composefs}` is `true` or `false`. `{published-image}` is the reference that the record says the image is published under, such as `ghcr.io/owner/fedora:latest`. The placeholder is empty for an image that publishes nowhere. A build's record counts only when it names the build's own repository. For a reference, `{published-image}` is the reference as typed unless the record of its image names the same repository under another tag. For a reference that names a digest, `{published-image}` is empty because a digest never moves. An installer records the image that it installs from as the source of updates. A `root` plugin therefore finds the target in the root store under its published reference and `{target-image}` names that reference. buildc gives that reference back to the image that held it before the run. If the image of a build was made from other generated files than the repository holds, then buildc warns and still uses the answers of the image. An unknown placeholder is refused. `{{` and `}}` write a literal brace.

Name a command's own executable with `exec=`. Its subcommands inherit it.

A command name cannot clash with a buildc command or another enabled plugin's command. `buildc check` refuses either.

## Backends

A command can hand its work to a backend, a child plugin that one of the plugin's options names. You pick it by setting that option in `buildc.kdl`. The option is an ordinary flag. `--qcow2=image-builder` picks a backend for one call. buildc adds no backend flag of its own. The plugin chooses the option's name.

Inside the command, a selection node chooses which backend runs. Its name is one `{<option>}` segment. Its `type=` property names the argument value it serves. Its block passes values into the backend's options. Here is an option that picks a backend and its selection node:

```kdl
option "qcow2" type="string" {
    default "bootc"
}
commands {
    command "build" {
        args {
            type {
                choices "qcow2" "raw" "iso"
                default "qcow2"
            }
            target from="builds"
        }
        "{qcow2}" type="qcow2" {
            type "{type}"
            target-image "{target-image}"
        }
    }
}
```

An option that a selection node reads lists no `choices`. Its value names a child. buildc looks for that child in the plugin's own folder, then in the other libraries the repository enables under the same path. So another library can offer a backend, as `plugins/disk/bootc-anywhere` in a community library does for `disk`.

A backend resolves its library as a component path does. If one library holds it, that library serves it. If several do, the default library serves it. Otherwise `library="<name>"` on the setting names the library, as `iso "bootc-anywhere" library="contrib"`.

A plugin that serves only some images declares `targets` with the capabilities that the target image must provide, as `targets "lineage/fedora"`. The target image is the image that a `from="builds"` argument names. Its capabilities come from `plan.json` for a build and from the build record for an image reference. A plugin refuses a target that provides none of its targets. A backend declares `targets` the same way. A selection passes over a backend that refuses the target. If no other node serves the call, then buildc refuses the call and names the backends that serve that target. An image reference with no build record is not checked. The command form offers only the backends that serve the chosen build. `--help`, `why` and `add plugin` name each backend with the targets that it serves.

A selection node with no property serves every call of its command. A node whose option holds no value serves no call. The first node in declaration order that serves a call runs. An optional command option can therefore pick a backend for one call and override the nodes below it. For example, `build qcow2 --builder=image-builder` runs `image-builder`, and `build qcow2` runs what `qcow2` names:

```kdl
commands {
    command "build" {
        option "builder" type="string" optional=#true {
            description "The backend that builds the disk image in place of the one its type names"
        }
        "{builder}" {
            type "{type}"
            target-image "{target-image}"
        }
        "{qcow2}" type="qcow2" {
            type "{type}"
            target-image "{target-image}"
        }
    }
}
```

A value in a node's block reads an argument or option of the command, or one of `{target-image}`, `{published-image}`, `{filesystem}`, `{bootloader}` and `{composefs}`.

The backend declares the options it reads, and those decide which calls it serves. It serves a node when it declares each option the node passes and accepts each value passed. Here is a backend's own manifest. The `bootc` backend below serves `qcow2` and `raw`. It never serves `iso`.

```kdl
// bootc/plugin.kdl
option "type" type="string" {
    choices "qcow2" "raw"
}
option "target-image" type="string"
run {
    image "{target-image}"
    args "bootc" "install" "to-disk"
}
```

buildc lists the backends that serve each option in `buildc why plugin:<name>`, in the command's `--help` and in its errors. The manifest itself repeats no list.

A backend's option may leave out `default` because the selection node supplies the value. `buildc.kdl` cannot set an option that a node already passes. A backend option the node does not pass takes the `buildc.kdl` setting for that child, then its default. An optional option without a value stays unset.

Add a backend from another library with `buildc add plugin <plugin>.<backend>`. If several libraries hold it, the command asks which one. Without a terminal, `--library <name>` names the library. The command then asks whether the backend becomes the default of an option that it serves. A yes writes that option's setting. A no writes a child node, as `bootc-anywhere library="contrib"` inside the plugin's node. The backend is then available and runs only when a call names it, as `--iso=bootc-anywhere`. The lock records the backend with its own commit and its own agreed access.

`buildc add plugin` refuses a backend that the parent's own library already holds.

`buildc update` compares a backend from another library with its own lock entry. It shows new access and asks before it moves the backend. Without a terminal and without `--agree`, the parent and its backends stay at their locked commits.

Copy a backend into the repository with `buildc copy plugin <plugin>.<backend>`. It lands in the repository's own `plugins/<plugin>/`.

`buildc check` refuses several shapes here. A selection node cannot name an undeclared option. An option a selection node reads cannot have `choices`. No option can be named `help`. An option value cannot name a child that no enabled library holds. Two selection nodes cannot both satisfy the same call unless the earlier node's option is optional. A backend cannot be named where it does not accept a value its node passes. A private backend cannot declare hooks. A backend cannot read a placeholder that is not one of its own options.

## Writing an executor plugin

An executor is a plugin that turns the repository's pipelines into the files a CI service runs. A pipeline is an ordered list of buildc commands that a library defines in `pipeline.kdl`. Every pipeline node is on [the pipeline schema](schema/pipeline.md).

The repository names the pipelines it runs. `buildc generate` writes each one into `plan.json` under `pipelines`. Answer the `generate` hook: read the plan from `/plan/plan.json` and return one workflow file per pipeline. Here is the shape an executor reads from the plan:

```json
{
  "pipelines": {
    "image-build": {
      "triggers": [{ "on": "push" }],
      "builds": ["workstation"],
      "steps": [
        {
          "name": "build",
          "per_build": true,
          "when": null,
          "run": ["build", "{build}"],
          "after": ["check"],
          "permissions": [],
          "secrets": []
        }
      ]
    }
  }
}
```

`triggers` lists when the pipeline runs. `on` is `push`, `pr`, `schedule`, `tag` or `manual`. `schedule` adds `frequency` and `time`. `tag` adds `pattern`. `builds` lists the builds the pipeline runs for.

`steps` arrive in run order. `after` names the steps that finish first. The executor itself needs no ordering logic.

Run a step with `per_build` once per build, and replace `{build}` in its `run` with the build's name.

A step's `when` is `publish`, `pr` or null. A `publish` step runs only in a run that publishes. A `pr` step runs only in a pull request.

`run` is the buildc command without the leading `buildc`. `permissions` and `secrets` name what the step needs from the CI service. Translate `permissions` and `secrets` into the CI service's own syntax.
