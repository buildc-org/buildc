# Writing a plugin

A plugin adds work to buildc that only some repositories need. This page covers what buildc hands your plugin and what your plugin must answer. Use it to write a plugin and test it.

## What a plugin is

A plugin can report findings in `buildc check`, write files in `buildc generate` and add commands of its own to buildc.

Your plugin's manifest is a file named `plugin.kdl`. It declares what your plugin needs and what it offers. Every node the manifest accepts is listed on [the plugin schema](schema/plugin.md).

## Where a plugin lives

A plugin lives in a directory inside a library's `plugins/` folder. A library is a collection of components and plugins that a repository can use. A repository is a library in its own right. You can develop a plugin inside the repository's own `plugins/` folder and test it there before it goes anywhere else.

The plugin's directory holds its manifest, `plugin.kdl`.

A repository turns a plugin on by adding a node named for the plugin inside the `plugins` block of its `buildc.kdl` file. Running `buildc add plugin` writes that node once the user agrees to the access your plugin asks for. The node's `version=` property must equal the `version` your manifest declares.

## Child plugins

A subdirectory of a plugin that holds its own `plugin.kdl` is a child plugin. Most children extend their parent: each adds its own commands, options and hooks alongside the parent's. A backend is the exception. One of the parent's commands picks a backend through an option instead of running it on its own. See [Backends](#backends) for how that works.

A child plugin can declare itself `private`. `buildc.kdl` can never name a private child directly. A private child is reached only through the selection node that a backend uses. [Backends](#backends) describes that node. Every other child, including a backend that is not private, can be named directly in `buildc.kdl`.

`buildc.kdl` names a plugin and its children the way a build names components in its tree. Writing `vm` enables the plugin and every child that extends it. Writing `vm { gpu }` enables the plugin and the `gpu` child. Writing `vm.gpu` enables `gpu` alone. The parent's own commands, hooks and `provides` stay off in that case.

A plugin offers a capability only by declaring it. Write `provides "plugin:<name>"` in your manifest to offer that capability, for example `provides "plugin:vm"`. A plugin's own name provides nothing by default. `provides` accepts only names that start with `plugin:`. An enabled plugin provides its declared names to every image of the repository.

If your plugin needs another plugin's capability, declare `requires "plugin:<name>"` in your manifest, naming the capability you depend on. A child plugin that needs its own parent enabled declares the requirement the same way. For example, `gpu` can declare `requires "plugin:vm"` to require its parent `vm`. `buildc check` refuses to enable a plugin when no enabled plugin provides its requirement. Enabling a child without its parent, as `vm.gpu` does, leaves the parent's commands, hooks and `provides` off. A `requires "plugin:vm"` on `gpu` is then unmet. `vm.gpu` alone therefore fails `check`.

## The plugin's image

Your plugin runs as a container. Build its image and publish it to a registry. Then name it in the manifest's `run` block by tag or by digest.

Running `buildc add plugin` resolves the tag to a digest and records that digest in `buildc.lock.kdl`. Every run after that uses the recorded digest until the user runs `buildc update plugin <name>` to resolve the tag again.

While you develop a plugin in the repository's own `plugins/` folder, you can skip the registry entirely. Build the image locally with podman and leave it unpushed. It keeps its `localhost/` name. buildc reads its digest straight from your image store.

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

Without any `access` entries, your plugin's container starts locked down. It gets a read-only root filesystem, no capabilities at all, and no network. Each `access` entry in the manifest grants one thing more. [The access reference](schema/plugin.md#access) lists what every entry grants. Two are worth calling out here. `init` gives a writable root and gives back the container tool's default capabilities. `image-store` gives back the container tool's default capabilities and adds the host's image store.

Ask for only the access your plugin needs. A plugin that declares `reads`, `writes`, `display` or `image-store` runs without SELinux label separation because SELinux refuses those kinds of access to a confined container. On a host that runs SELinux, `buildc add plugin` shows the user a `selinux off` row for a plugin that needs this access. A plugin that asks for only what it needs keeps its SELinux confinement.

### Paths

Each `reads` and `writes` entry names a path in the repository. buildc mounts it at `/repo/<path>` inside the container. The container's working directory is `/repo`. A `reads` path that does not exist is left unmounted. A `writes` path that does not exist is created before the container starts. buildc refuses a path that leads outside the repository, to the repository's own root, or into `.git`.

### The plan

buildc mounts the plan it has resolved at `/plan/plan.json` inside the container. The plan holds every build with its components and options. It also lists the pipelines the repository names.

### Options

Each option your manifest declares arrives in the container as an environment variable. Its name is `OPT_` followed by the option's name in capitals, with every `-` written as `_`. A child plugin's option becomes `OPT_<CHILD>_<NAME>`. If an option declares `env=`, that name is used instead. A tool that already reads its own variable name gets the value unchanged.

Every option arrives with a value because an option the user never set takes its default. A `bool` option arrives as `1` or `0`. A `list` option arrives as its values joined by spaces.

If your manifest declares `image-store` access, `BUILDC_IMAGE_STORE` holds the path to the user's image store.

### Secrets

A `secret` entry takes its value from an environment variable of that name on the machine that runs buildc. If that variable is unset, buildc refuses to run your plugin at all. A secret's value can never hold a line break.

### Output

Write diagnostics to standard error. The user sees them there. A hook needs standard output free for its answer. The next section describes that answer.

## Hooks

Your manifest's `hooks` node names which hooks your plugin answers: `check`, `generate`, or both. buildc runs your plugin once for each hook you declare, during every `buildc check`, `buildc generate` and `buildc verify`.

No hook runs while the repository has a problem. `buildc check` lists each problem it finds instead. An enabled child plugin that names a hook runs for that hook too. A private backend declares no hooks at all.

A hook starts your plugin with no arguments. The repository's `reads` and `writes` paths are mounted read-only during a hook because buildc is the one that writes the files a hook returns.

buildc writes one JSON document to your plugin's standard input:

```json
{
  "v": 1,
  "hook": "generate",
  "plugin": "greeting",
  "enabled": [],
  "plan": "/plan/plan.json"
}
```

`hook` is `check` or `generate`. `plugin` is your plugin's own name, written `<parent>/<child>` for a child plugin. `enabled` lists the children of your plugin that the repository has enabled. `plan` is the plan's path inside the container. One executable can answer both hooks by reading the `hook` field.

Print one JSON document to standard output and exit 0. The document's shape depends on which hook you are answering. The next two sections cover each shape. If your plugin exits with any other status or prints text that is not JSON, buildc reports the failure at your plugin's `plugin.kdl`. It tells the user that your plugin's own output says why.

### Answering the check hook

Answer the `check` hook with a `findings` list. Each finding needs a `message`.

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

`file` and `line` point at a line of a repository file, counting from 1. `label` marks that line. `help` says what the user can do about the finding. `buildc check` shows each finding as `plugin <name>: <message>`. If a finding's `file` lies outside the repository, buildc shows the finding without a file. buildc strips control characters from every text your plugin gives it.

### Answering the generate hook

Answer the `generate` hook with a `files` list. Each file has a `path` relative to the repository and its `content` as text.

```json
{
  "v": 1,
  "files": [
    { "path": "out/greeting.txt", "content": "hello\n" }
  ]
}
```

Every path must lie under one of your plugin's `writes` paths. buildc refuses a path outside those paths and a path that buildc itself or another plugin already writes.

`buildc generate` writes each file you return. `buildc verify` runs your hook again and reports any file that no longer matches what you returned. buildc records your plugin's written paths itself, under `plugins` in `generated/snapshot.json`. If you stop returning a path, the file stays on disk until the next `buildc generate` deletes it. `buildc verify` reports that file as stale until then. Your plugin never writes this record.

## Adding commands

Your manifest's `commands` node adds commands to buildc. `buildc --help` lists them straight from the manifest without starting your container. Commands can nest to any depth.

Give a command's positional arguments in an `args` block and its named arguments in a `flags` block. Each node in either block is named for the value it holds. A value with no `type=` is a string.

```kdl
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
        flags {
            size {
                description "The size of the disk"
                default "20G"
            }
            quiet type="bool"
        }
    }
}
```

buildc checks every value the user gives against its type and its `choices`. A value the user does not give takes its default. A value with no default is asked for in the terminal UI. With `--no-tui`, the command fails instead and names the missing argument or flag. A `bool` flag is never asked for. It is true when the user gives it and false otherwise.

A command runs with the user's own terminal. Its mounts are writable exactly as your manifest's `access` declares. The command's exit status becomes buildc's own exit status. If `generated/plan.json` exists, the command gets it too, mounted at `/plan/plan.json`.

If your command's `run` names no `args` of its own, your executable receives the command's own words. Then it receives each positional argument in the order your `args` block declares. Then it receives each flag in the order your `flags` block declares, each written `--<name>=<value>`.

If `run` does name `args`, you choose the arguments yourself. buildc fills placeholders in them before the container starts. `{<name>}` is the argument or flag of that name. `{target-image}` is the image `buildc build` made for the build that a `from="builds"` argument names. `{filesystem}` and `{bootloader}` are that build's install answers. buildc refuses a placeholder it does not know. Write `{{` and `}}` for a literal brace, the same way a component's option value does.

A command can name its own executable with `exec=`. Its subcommands inherit that executable. A command's name cannot clash with a buildc command or with another enabled plugin's command. `buildc check` refuses either clash.

## Backends

A command can hand its work to a backend: a child plugin that one of your plugin's options names. The user picks the backend by setting that option in `buildc.kdl`. For a single call, the user can instead pass `--backend=<child>`.

Inside the command, a selection node chooses which backend runs. Its name is one `{<option>}` segment, naming the option that picks the backend. Its `type=` property names the argument value the node serves. Its block passes values into the backend's own options.

```kdl
option "qcow2" type="string" {
    choices "bootc" "image-builder"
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

A selection node with no property serves every call of its command. A value inside the node's block reads an argument or flag of the command, or one of `{target-image}`, `{filesystem}` and `{bootloader}`.

The backend itself declares the options it reads in its own `run`:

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

A backend's option can leave out `default` because the selection node supplies the value instead. `buildc.kdl` cannot set an option that a selection node already passes.

`buildc check` refuses each of these mistakes:

- a selection node that names an option your manifest never declared
- an option value that names no child folder
- two selection nodes that the same call could satisfy
- a value the backend's option does not accept
- a private backend that declares hooks
- a backend that reads a placeholder that is none of its own options

## Writing an executor plugin

An executor is a plugin that turns the repository's pipelines into the files a CI service runs. A pipeline is an ordered list of buildc commands that a library defines in `pipeline.kdl`. See [the pipeline schema](schema/pipeline.md) for every node it can hold. The repository names the pipelines it runs. `buildc generate` writes each one into `plan.json` under `pipelines`.

An executor answers the `generate` hook. It reads the plan from `/plan/plan.json` and returns one workflow file for each pipeline it finds there.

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

`triggers` lists when the pipeline runs. `on` is `push`, `pr`, `schedule`, `tag` or `manual`. A `schedule` trigger adds `frequency` and `time`. A `tag` trigger adds `pattern`. `builds` lists the builds the pipeline runs for.

`steps` arrive in the order they run. Each step's `after` names the steps that must finish first. Your executor needs no ordering logic of its own. A step with `per_build` set runs once for every build. Your executor replaces `{build}` in that step's `run` with the build's name. A step's `when` is `publish`, `pr` or null. A `publish` step runs only in a run that publishes. A `pr` step runs only in a pull request.

`run` is the buildc command to execute, without the leading `buildc` itself. `permissions` and `secrets` name what the step needs from the CI service. Your executor translates those into that service's own syntax.
