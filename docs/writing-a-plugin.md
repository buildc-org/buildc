# Writing a plugin

## Deciding what a plugin is for

A plugin adds work that only some repositories need. It can report findings during `buildc check`, write files during `buildc generate`, and add commands to buildc.

Every plugin carries a manifest named `plugin.kdl` in the plugin's directory. The manifest declares what the plugin needs and what it offers. Every manifest node is listed on [the plugin schema](schema/plugin.md).

## Placing the plugin

A plugin is a directory in a library's `plugins/` folder. A library is a collection of components and plugins. A repository is a library too.

Develop your plugin in the repository's own `plugins/` folder and test it there first.

A repository turns a plugin on with a node of the plugin's name at the root of `buildc.kdl`. `buildc add plugin` writes that node once the user agrees to the plugin's access. The node's `version=` must equal the manifest's `version`.

A plugin from a library other than the default one also needs `library=`:

```kdl
disk version="0.3.0"
scan library="contrib" version="0.1.0"
```

Do not name your plugin after a node of [`buildc.kdl`](schema/buildc.md), such as `registry` or `builds`. buildc reads that name as its own node and `buildc check` refuses the plugin.

## Child plugins

A subdirectory of a plugin with its own `plugin.kdl` is a child plugin. Most children extend the parent with their own options, hooks and capabilities. A backend is the exception. A parent command picks it through an option, as [Backends](#backends) describes.

List a child in the parent's `private` node, as `private "helper"`, to keep it out of `buildc.kdl`. Only a selection node of the parent then reaches it. A repository can name every other child.

Naming follows a build's component tree. `vm` enables the plugin and every child that extends it. `vm { gpu }` enables the plugin and, of its children, only `gpu`. `vm.gpu` is the short form of that block.

A quoted path, such as `"disk/image-builder"`, enables the child without its parent. The child then adds its own commands to buildc and takes its version from the parent's manifest. It takes the parent's licence too unless it declares its own. A child that the parent's node enables adds no commands.

Offer a capability with `provides "plugin:<name>"`, for example `provides "plugin:vm"`. A plugin's name provides nothing by itself and `provides` takes only `plugin:` names. An enabled plugin provides to every image of the repository.

Depend on a capability with `requires "plugin:<name>"`. A child that needs its parent declares it the same way, for example `gpu` with `requires "plugin:vm"`.

`buildc check` refuses a plugin whose requirement no enabled plugin provides.

## Giving the plugin its image

The plugin runs in a container. Keep the image's build in the plugin's directory: a `buildc.kdl` that builds `image.kdl`, and a `components/` folder for components only this image needs.

Run `buildc generate` and `buildc build` in that directory, publish the image, and name it in the manifest's `run` block by tag or digest. A reviewer then reads what the plugin runs next to what it asks for.

If the image sits under the `registry` that the plugin's repository declares and no `image.kdl` sits beside the manifest, `buildc check` refuses the plugin.

Name another project's official image, such as a tool's own image, by digest; it needs no build of its own.

`buildc add plugin` resolves a tag to a digest and records it in `buildc.lock.kdl`. Runs use that digest until `buildc update plugin <name>` resolves the tag again.

Name an image the container needs beside the one it runs with `uses` in `run`, as `uses "ghcr.io/example/live:1"`. The lock records its digest like the run image's. Before the container starts, buildc pulls each `uses` digest into the image store the container sees unless the store already holds it. The container then needs no network for it. `{uses:live}` in `args` reads the pinned reference. Here `live` is the last part of the repository path.

A plugin that declares `uses` also declares `image-store`.

While you develop in the repository's own `plugins/` folder, build the image locally and leave it unpushed. It keeps its `localhost/` name and buildc reads its digest from the local image store.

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

With no `access` entries, the container has a read-only root, no capabilities and no network. Each entry grants one thing more. What each entry grants is listed on [the access reference](schema/plugin.md#access).

`init` runs systemd as the container's first process. It gives a writable root and the container tool's default capabilities because a system bus needs them. A command of an `init` plugin starts only once the container's system bus answers.

`image-store` gives back the default capabilities and adds the host's image store. `BUILDC_IMAGE_STORE` then holds the store's path.

`privileged` gives a writable root, the host's process namespace and the host's `/dev`. `bootc install` needs all three to write a disk. `buildc check` refuses `privileged` together with `run { init }` because systemd cannot be the first process in the host's process namespace.

`port "2222"` lets the host connect to the container. buildc publishes it on a free port of `127.0.0.1` and passes that port as `PORT_2222`. The plugin can then tell the user where to connect. Publishing needs a network namespace and the container therefore also reaches the network. A port keeps SELinux separation.

Ask for only the access the plugin needs.

`reads`, `writes`, `display` and `image-store` turn SELinux label separation off for the container because SELinux refuses those to a confined container. On an SELinux host, `buildc add plugin` shows a `selinux off` row for such a plugin.

### Paths

Each `reads` and `writes` entry names a repository path, mounted at `/repo/<path>`. The working directory is `/repo`.

A missing `reads` path stays unmounted. A missing `writes` path is created before the container starts.

buildc refuses a path that leads outside the repository, the repository root itself, or a path into `.git`.

### The plan

buildc mounts the resolved plan at `/plan/plan.json`. It holds every build with its components and options, each build's login access, and the pipelines the repository names.

A build's login access names its public SSH key paths, the file names of its private keys, and whether the image imports a password. It holds no key and no password.

### Options

A plugin that speaks the plugin protocol reads its options from buildc's first line, in `options`. Each value has the type that the manifest declares: a string, a bool or a list of strings. An option without a value is left out. An option with `env=` also arrives as that environment variable, for a tool that reads its own variable. buildc sets no other option variable because every tool that the plugin starts inherits the plugin's environment.

A plugin with `terminal` access reads each option as an environment variable `OPT_<NAME>`. `<NAME>` is the option name in capitals with `-` as `_`. The options at the top of a child's manifest arrive as `OPT_<CHILD>_<NAME>`, whether its parent or its path enables it. The options of a `default` entry arrive as `OPT_<NAME>`. An option with `env=` arrives under that name instead. An optional option without a value arrives as no variable. The absence lets the script tell an unset option from an empty string.

An option the user never set arrives with its default. A `bool` arrives as `1` or `0`. A `list` arrives as its values joined by spaces.

### Secrets

A `secret` access entry takes its value from the environment variable of that name where buildc runs. If it is unset, buildc refuses to run the plugin.

Mark secrets the plugin can run without with `optional=#true` on their entry. Each unset optional secret stays unset in the container. A plugin with a required and an optional secret declares two `secret` entries.

A secret's value cannot hold a line break and must be UTF-8 text.

### Output

Write your own output to standard error. Standard output carries the plugin protocol, for a command and a hook alike.

buildc shows the plugin's standard error on the terminal without escape sequences or hidden characters. Tabs and carriage returns stay.

## Talking to buildc: the plugin protocol

A running command or hook talks to buildc over its standard input and output, one JSON object per line. buildc draws each question with its own widgets. Every plugin looks alike and a change to buildc's interface reaches every plugin without a rebuild of the plugin's image.

In Rust, link the `buildc-plugin` crate from the `buildc-org/common` repository. `Ui::connect` starts the protocol. `Ui` asks with `confirm`, `choose`, `multi`, `line`, `secret`, `secret_twice` and `form`, and sends `note` and `progress`:

```rust
use buildc_plugin::{Error, Ui};
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) | Err(Error::Cancelled) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Error> {
    let mut ui = Ui::connect()?;
    ui.on_cancel(remove_the_half_written_disk);
    if !ui.confirm("go", "Build `deb` with `bootc`?", "Build with bootc", "Stop", true)? {
        return Ok(());
    }
    let user = ui.line("user", "Account name", Some("core"), None)?;
    build_the_disk(&user);
    Ok(())
}
```

A program in another language writes the same JSON lines.

Give every tool the plugin runs `/dev/null` as standard input. A tool that reads the plugin's standard input would take buildc's answers and the cancel.

buildc writes the first line. It names the protocol versions buildc supports, says whether a user can answer and carries the plugin's options:

```json
{"buildc": "0.2.11", "versions": [1], "terminal": true, "options": {"image": "out/web/disk.qcow2", "ram": "8G", "tpm": false}}
```

Answer with the protocol version before any other line:

```json
{"v": 1}
```

A question carries an `id` the plugin chooses and an `ask` kind. buildc answers with the same `id`. One question is open at a time:

```json
{"id": "go", "ask": "confirm", "text": "Build `deb` with `bootc`?", "yes": "Build with bootc", "no": "Stop", "default": true}
{"id": "go", "answer": true}
```

The kinds and their fields:

- `confirm` (`text`, `yes`, `no`, `default`) answers `true` or `false`.
- `choose` (`text`, `choices` each with `value`, `label`, `about`, and `default`) answers the chosen `value`.
- `multi` (`text`, `choices`, `default` as a list) answers a list of values.
- `line` (`text`, `default`, `placeholder`) answers a string.
- `secret` (`text`, `twice`) answers a string. With `"twice": true`, buildc asks the secret on two rows and answers only when both rows match.
- `form` (`title`, `fields` each with `id`, `label`, `kind` of `line`, `secret`, `fixed`, `choose` or `confirm`, `choices`, `default`, `value`, `about`, `optional`) answers an object of field `id` to value. A `secret` field also takes `twice`. A `fixed` field shows its `value`, takes no input and has no entry in the answer.

`{"note": "..."}` shows a line under the plugin's name. `{"progress": "copy", "text": "copying the image", "done": 3, "total": 10}` reports progress, and `{"progress": "copy", "finished": true}` ends it. Neither takes an answer.

Every question shows with the plugin's name in front of it. A question cannot change the frame, the colours or the position.

If buildc cannot ask, it answers with a `refused` reason and prints the refusal. The plugin then exits and buildc exits 1 with the refusal.

`"terminal": false` in the first line says no user can answer: outside a terminal, in CI and with `--no-tui`. buildc then answers a question with its default and writes the question and answer to standard error, or refuses a question with no default and every `secret`.

buildc reads a `secret` or a `form` only in a terminal it draws because a typed line would echo.

Put a value that a call can give in an option. The value reaches the plugin in `options` in buildc's first line, before the plugin asks anything. The plugin then asks only for the values that it does not hold.

### Cancellation

The user cancels with Escape at a question or with Ctrl-C at any point. buildc sends `{"cancel": true}` and prints "<plugin> has been cancelled and is cleaning up before terminating. To terminate the operation before it finishes, press Ctrl + C now."

Register a cleanup with `on_cancel`. The crate runs the cleanup on its own thread while the program's other threads keep running. Make the cleanup stop the program's tool before it removes what the tool wrote. The program exits 0 once the cleanup returns.

A program with no cleanup learns of the cancel from its next question, note or progress. Each of them returns `Cancelled`.

The crate ends a program that still runs 60 seconds after the cancel, with status 124. The end of standard input counts as a cancel too.

After a cancel, buildc refuses any further question and keeps showing the plugin's notes until it ends. It never stops the plugin on its own clock because buildc's own teardown follows the plugin.

A cancel whose cleanup succeeds exits 0. A second Ctrl-C returns at once with status 130.

### Limits

buildc ends the call for a line on standard output that is not a protocol message, and for a text holding a control character, a direction mark, a zero-width character or a line separator. It also ends the call for a line over 64 KiB, a text over 2,000 characters, more than 200 choices or more than 50 form fields, and for a `choose`, `multi` or form `choose` default that names none of its choices.

### Raw terminal access

Declare `terminal` in `access` for a program that needs the raw terminal, such as an interactive serial console. buildc then runs it with `-i -t` and uses no protocol with it. `buildc add plugin` shows that it takes over the terminal.

## Answering hooks

Name the hooks the plugin answers in `hooks`: `check`, `generate` or both.

buildc runs the plugin once per declared hook during every `buildc check`, `buildc generate` and `buildc verify`. No hook runs while the repository has a problem. `buildc check` lists the problems instead.

An enabled child that names a hook runs for it too. A private backend declares no hooks.

A hook starts with no arguments. The `reads` and `writes` paths are read-only during a hook because buildc writes the files the hook returns.

A hook speaks the plugin protocol. buildc's first line carries the hook's input in `hook`:

```json
{"buildc": "0.2.11", "versions": [1], "terminal": false, "hook": {"hook": "generate", "plugin": "greeting", "enabled": [], "plan": "/plan/plan.json"}}
```

`hook.hook` is `check` or `generate`. `hook.plugin` is the plugin's name, `<parent>/<child>` for a child. `hook.enabled` lists the plugin's enabled children. `hook.plan` is the plan's path in the container. One executable can answer both hooks by reading `hook.hook`.

Send the version first, add notes or progress along the way if they help, and finish with one `answer` before exiting 0. In Rust, `Ui::hook` returns the input and `Ui::answer` sends the answer.

The answer is one line that starts with its `answer` key and holds no other key. It may be up to 16 MiB because it carries whole generated files.

A `check` hook may ask a question under the same rules as a command. `generate` and `verify` refuse a hook's question because an answer that changed a generated file would be recorded nowhere and `verify` could not reproduce it. A `generate` hook's first line therefore always says `"terminal": false`. The hook then takes its own defaults. A value that changes generated files belongs in an option.

A failed exit, a hook that ends without an answer and a second answer are each reported at the plugin's `plugin.kdl` and buildc tells the user the plugin's own output says why.

If the user cancels a hook, buildc runs no further hook and says the user stopped it.

Answer `check` with a `findings` list. Each finding needs `message`:

```json
{"answer": {
  "findings": [
    {
      "message": "the repository builds one image",
      "file": "buildc.kdl",
      "line": 3,
      "label": "this build",
      "help": "add a second build to compare against"
    }
  ]
}}
```

`file` and `line` point at a repository line, counting from 1. `label` marks it. `help` says what the user can do. `buildc check` shows `plugin <name>: <message>`. A finding whose `file` lies outside the repository shows without a file. buildc removes hidden characters from each finding's text and shows it on one line.

Answer `generate` with a `files` list, each a `path` relative to the repository and its `content` as text:

```json
{"answer": {
  "files": [
    { "path": "out/greeting.txt", "content": "hello\n" }
  ]
}}
```

The examples above are spread over several lines to make them easier to read. Write each one as a single line when your plugin answers.

Each path must lie under one of the plugin's `writes` paths. buildc refuses a path outside them, a path that buildc or another plugin already writes, and a path holding a hidden character.

`buildc generate` writes each returned file. `buildc verify` runs the hook again and reports a file that no longer matches.

buildc records the plugin's written paths under `plugins` in `generated/snapshot.json`. A path the plugin stops returning stays on disk until the next `buildc generate` deletes it and `buildc verify` reports it as stale until then. The plugin never writes that record.

## Adding commands

Add commands in a `commands` node. They nest to any depth. `buildc --help` lists them from the manifest without starting the container.

Give positional arguments in an `args` block. Each node is named for its value. A value with no `type=` is a string.

Every option a command reads is a flag of that command. Declare an option at the top of the manifest when `buildc.kdl` may set it. Declare it inside the command's block when only a call sets it:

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

A command reads an option through a selection node that names it, a `{<option>}` placeholder in a selection node's block, an `args` source such as `in="{dir}"`, or the `run` `args`. A command whose `run` names no `args` reads every option because every option reaches the plugin. A plugin that speaks the plugin protocol reads each option in buildc's first line. A plugin with `terminal` access reads each option as an `OPT_` variable.

A flag takes its option's type, choices and description. A `bool` option gives `--<name>` and `--no-<name>`. A secret option is never a flag.

An `option` inside a command's block takes the same nodes as a plugin option. It is a flag of that command and the commands nested in it. `buildc.kdl` cannot set it. Its name cannot be a plugin option's name, an argument's name or `help`.

Every option declares a `default` or `optional=#true`. An optional option holds no value until a call gives the flag.

A command option named `filesystem`, `bootloader` or `composefs` can declare `from="install"` in place of a default. Its value is the target image's install answer and its flag overrides that answer for one call. An image that records no answer, such as a stock base image, then takes the flag. If a backend's `run` argument reads an answer that neither the image nor a flag gives, the call is refused. It names each missing flag, or names `buildc build` when the store holds no image of the build. The option is a `string`. A call therefore sets it as `--composefs=true`.

A `from="builds"` argument with `reference=#true` also takes an image reference, such as `quay.io/fedora/fedora-bootc:44`. A value holding `/` is a reference and a value without one is a build. A reference names its registry first. buildc pulls it and pins it to the pulled digest. `{target-image}` names that digest. The argument passes the last part of the reference path without its tag, here `fedora-bootc`. A `root` plugin pulls the same digest into the root store with the user's registry logins. A reference is given on the command line because the terminal form offers only builds.

Write a value's description as what the value is, such as "The size of the disk", never how the user gives it. It serves the form and `--help` alike.

buildc checks every value the user gives against its type and `choices`. A value not given takes its default. A value with no default is asked for in the terminal UI. With `--no-tui` the command fails instead and names the missing argument. A `bool` option is never asked for.

### The `default` entry

Declare a `default` entry in `commands` for a plugin that does one job. The entry takes `args` and `option` nodes like a command and becomes the command `buildc <plugin>`:

```kdl
commands {
    default {
        description "Scans the image of a build"
        args {
            target from="builds"
        }
    }
    command "audit" {
        default
    }
}
```

The plugin `scan` with this manifest adds `buildc scan` and `buildc audit`. Write `default` inside a `command` to run the entry under a second name.

A backend declares its inputs in its `default` entry, as [Backends](#backends) shows.

### The command form

In a terminal, a call opens a form of the command's arguments and options before the command runs. Each value that the call gives fills its row. Every other row starts at its default or reads `not set`. A call that gives every row runs at once. `--no-tui` and a call without a terminal never open the form. A script therefore never stops at it. The form adds no manifest node.

The form lists the arguments first, then the options outside a group, then each group in the order the manifest declares it.

Each row starts at the value the call would take, with the value's description on the same line. A value with no setting reads `not set`.

A value with `choices`, a `bool`, a build, a file and a backend option are pickers. Any other value is text.

A backend option lists only the backends that serve the arguments in the form. If the option holds a value and one backend serves the command, the form names that backend above the rows and offers no choice.

An option that an argument's `in=` reads, such as `dir`, has no row. A call changes it with its flag.

`type="secret"` holds a value the user types and nobody else should see, such as a password. The form masks it and it never becomes a flag or a placeholder. It stays out of shell history and process arguments as a result.

Give a secret option `env=` and declare the same name as a `secret` access entry on every plugin with a `run` block that can serve the option: the plugin and each backend that runs. `buildc check` refuses a secret option that a running container does not read. The value then reaches the container through the secrets env file and the user agrees to it with the rest of the access:

```kdl
option "password" type="secret" env="VM_PASSWORD" optional=#true {
    description "The password of the account that user names"
    needs "user"
}
```

If buildc's environment already sets that variable, the form shows it masked and takes no input.

`type="password"` holds a masked value. The form asks it on two rows and takes it only when both rows match. It is a flag and a protocol plugin reads it from `options` as a string.

Gather options under a heading with `group "<heading>"`. It applies in the form and `--help`. A grouped option is otherwise the same option and `buildc.kdl` sets it by its name alone.

Use `needs "<option>"` to keep a row at `not set` until another option holds a value.

### File arguments

Declare `from="files"` for a value that takes one file. `in=` names the repository folder to search and may read an option, such as `in="{dir}"`. A `match` node lists accepted file names and `*` stands for any run of characters:

```kdl
args {
    image from="files" in="{dir}" {
        match "*.qcow2" "*.raw" "*.iso"
        description "The disk image file, or the build whose disk image boots"
    }
}
```

`buildc check` refuses `in=` or `match` on a value without `from="files"` and an `in=` folder outside the repository.

buildc chooses the file on the user's machine before the container starts. A value that names a file is that file, even outside the repository. Any other value narrows the search to the folder of that name under `in`. `buildc vm run web`, for example, searches `out/web/`. One match is used. Several open a picker in a terminal and are refused without one. A folder that cannot be read is reported with its path.

buildc mounts the chosen file read-only at `/files/<argument>/<file name>` and the value becomes that path. The container sees no other part of the repository through the argument. A path that holds a colon is refused because a container mount cannot name it.

A file inside the repository is relabelled for SELinux and the container keeps separation. A file outside the repository would be relabelled for good. On an SELinux host, buildc therefore asks the user whether to run without separation. The question defaults to no and without a terminal buildc refuses the file. A host without SELinux has no separation to drop and mounts the file without asking.

### How a command runs

A command talks to buildc through the plugin protocol. A command of a plugin that declares `terminal` runs with the user's own terminal instead. Its mounts are writable exactly as `access` declares. Its exit status becomes buildc's. If `generated/plan.json` exists, it is mounted at `/plan/plan.json`.

If `run` names no `args`, then the executable receives the command's words, then each positional argument in `args` order, then each flag as `--<name>=<value>`. A `bool` flag is `--<name>` when true and `--no-<name>` when false. A `default` entry passes no command words. The program then runs the same way under each name.

If `run` names `args`, buildc fills placeholders before the container starts. `{<name>}` is the value of the argument or flag that `<name>` names. `{target-image}` is the image that `buildc build` made for the build that a `from="builds"` argument names. `{filesystem}`, `{bootloader}` and `{composefs}` are the install answers that the image's build record holds. buildc reads the record at `/usr/share/buildc/build.json` from the image without running it. `{composefs}` is `true` or `false`. An unknown placeholder is refused. `{{` and `}}` write a literal brace. Every local user can read a filled value in the host's process list. A secret therefore never belongs in `args`. A plugin that speaks the plugin protocol reads every value from `options` in buildc's first line instead.

`{published-image}` is the reference the record says the image is published under, such as `ghcr.io/owner/fedora:latest`. It is empty for an image that publishes nowhere. A build's record counts only when it names the build's own repository. For a reference, `{published-image}` is the reference as typed unless its image's record names the same repository under another tag. It is empty for a reference that names a digest.

An installer records the image it installs from as the source of updates. A `root` plugin therefore finds the target in the root store under its published reference and `{target-image}` names that reference. buildc gives that reference back to the image that held it before the run.

If a build's image was made from other generated files than the repository holds, buildc warns and still uses the image's answers.

Name a command's own executable with `exec=`. Its subcommands inherit it.

A command name cannot clash with a buildc command or another enabled plugin's command. `buildc check` refuses either.

## Backends

A command can hand its work to a backend, a child plugin that one of the plugin's options names. The user picks it by setting that option in `buildc.kdl`. The option is an ordinary flag. Setting `--qcow2=image-builder`, for example, picks a backend for one call. buildc adds no backend flag of its own and the plugin chooses the option's name.

Inside the command, a selection node chooses which backend runs. Its name is one `{<option>}` segment. Its `type=` property names the argument value it serves. Its block passes values into the backend's options:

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
            target "{target}"
            type "{type}"
        }
    }
}
```

An option that a selection node reads lists no `choices`. Its value names a child. buildc looks for that child in the library that holds the plugin.

Another library can offer a backend at the same path, as `plugins/disk/bootc-anywhere` in a community library does for `disk`. The repository names that library on the setting, as `iso "bootc-anywhere" library="contrib"`.

Declare `targets` with the capabilities a target image must provide when the plugin serves only some images, as `targets "lineage/fedora"`. A backend declares `targets` the same way.

The target image is the image a `from="builds"` argument names. Its capabilities come from `plan.json` for a build and from the build record for a reference. A reference with no build record is not checked.

A plugin refuses a target that provides none of its targets. A selection passes over a backend that refuses the target. If no other node serves the call, buildc refuses it and names the backends that serve that target. The command form offers only the backends that serve the chosen build and `--help`, `why` and `add plugin` name each backend with the targets it serves.

A selection node with no property serves every call of its command. A node whose option holds no value serves no call. The first node in declaration order that serves a call runs. An optional command option therefore picks a backend for one call and overrides the nodes below it:

```kdl
commands {
    command "build" {
        option "builder" type="string" optional=#true {
            description "The backend that builds the disk image in place of the one its type names"
        }
        "{builder}" {
            target "{target}"
            type "{type}"
        }
        "{qcow2}" type="qcow2" {
            target "{target}"
            type "{type}"
        }
    }
}
```

`build qcow2 --builder=image-builder` runs `image-builder` and `build qcow2` runs what `qcow2` names.

A value in a node's block reads an argument or option of the command, or one of `{target-image}`, `{published-image}`, `{filesystem}`, `{bootloader}` and `{composefs}`.

An argument of the backend that takes a build or a file accepts one value. That value is the parent's argument of the same kind, as `target "{target}"`. buildc gives the backend `{target-image}` and `{published-image}` by itself and the node never passes them.

The backend declares what it reads in the `default` entry of its manifest. The backend serves a node when the entry declares each value that the node passes and accepts that value. The `bootc` backend below serves `qcow2` and `raw` and never `iso`:

```kdl
// bootc/plugin.kdl
commands {
    default {
        args {
            target from="builds"
            type {
                choices "qcow2" "raw"
                default "qcow2"
            }
        }
    }
    command "disk" {
        default
    }
}
run {
    image "{target-image}"
    args "bootc" "install" "to-disk"
}
```

One entry serves both ways to enable the backend. `disk` in `buildc.kdl` runs it through `buildc disk build`. `"disk/bootc"` runs it alone, as `buildc bootc` and `buildc disk`.

`buildc check` refuses two enabled plugins that add the same command. `disk` and `"disk/bootc"` both add `buildc disk`. A repository enables one of them.

buildc lists the backends that serve each option in `buildc why plugin:<name>`, in the command's `--help` and in its errors. The manifest therefore repeats no list.

Every option of the entry declares a `default`, `from="install"` or `optional=#true`. An option the node does not pass takes its default. An optional option without a value stays unset. `buildc.kdl` cannot set an option of the entry. Declare an option at the top of the backend's manifest when the repository may set it in the backend's node.

Add a backend from another library with `buildc add plugin <plugin>.<backend>`. If several libraries hold it, the command asks which one; without a terminal, `--library <name>` names it. It then asks whether the backend becomes the default of an option it serves. A yes writes that option's setting. A no writes a child node instead, as `bootc-anywhere library="contrib"` inside the plugin's node. The backend then runs only when a call names it, as `--iso=bootc-anywhere`. The lock records the backend with its own commit and its own agreed access.

`buildc add plugin` refuses a backend that the parent's own library already holds.

`buildc update` compares a backend from another library with its own lock entry. It shows new access and asks before it moves the backend. Without a terminal and without `--agree`, the parent and its backends stay at their locked commits.

Copy a backend into the repository with `buildc copy plugin <plugin>.<backend>`. It lands in the repository's own `plugins/<plugin>/`.

`buildc check` refuses:

- a selection node naming an undeclared option
- `choices` on an option a selection node reads
- an option named `help`
- an option value that names no child in any declared library
- a plugin in another library that `buildc.kdl` names without `library=`
- two enabled plugins that add the same command
- two selection nodes the same call could satisfy, unless the earlier node's option is optional
- a backend that does not accept a value its node passes
- a private backend that declares hooks
- a backend that reads a placeholder that is not one of its options

## Writing an executor plugin

An executor is a plugin that turns the repository's pipelines into the files a CI service runs. A pipeline is an ordered list of buildc commands that a library defines in `pipeline.kdl`. Every pipeline node is on [the pipeline schema](schema/pipeline.md).

The repository names the pipelines it runs and `buildc generate` writes each into `plan.json` under `pipelines`.

Answer the `generate` hook. Read the plan from `/plan/plan.json` and return one workflow file per pipeline:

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

`steps` arrive in run order. `after` names the steps that finish first. The executor needs no ordering logic of its own.

Run a step with `per_build` once per build, replacing `{build}` in its `run` with the build's name.

A step's `when` is `publish`, `pr` or null. A `publish` step runs only in a run that publishes and a `pr` step only in a pull request.

`run` is the buildc command without the leading `buildc`. `permissions` and `secrets` name what the step needs from the CI service. Translate `permissions` and `secrets` into the CI service's own syntax.
