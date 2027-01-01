# Creating a bootc image

This page teaches how a buildc repository and its schema work. You build two workstation images that share the same requirements: fedora-bootc 44 as the base, the KDE Plasma desktop, the Firefox browser, and Flatpak with two Flatpak apps, Flatseal and Bitwarden.

You start from what you already know from building container images: a script that runs during the build and a file tree copied into the image. workstation-1 is written by hand. Its one component of its own is a shell script and a file tree, exactly as a Containerfile would do it.

workstation-2 builds the same desktop from a component library and the buildc commands instead. The library components add checked dependencies and package installs that fit the base.

The last part of the page builds an image locally and sets up CI that publishes a signed image.

This page is a thorough introduction. It is not the fastest route to a working repository. `buildc create repo` scaffolds a ready repository with defaults in one command.

Run this tutorial somewhere disposable because it creates keys and reads the `buildc` library and the community library.

## Create the repository

Create the directory, put it under git and create the starting files.

```sh
mkdir buildc-tutorial
cd buildc-tutorial
buildc create git
mkdir components
touch buildc.kdl workstation-1.kdl
```

`buildc create git` runs `git init` and writes a `.gitignore` that ignores `keys/private/`, `out/` and `.cache/`. It refuses a directory that is already inside a git repository because a repository does not nest.

You now have:

```text
buildc-tutorial/
├── .gitignore
├── components/
├── buildc.kdl
└── workstation-1.kdl
```

`buildc.kdl` holds the repository settings: the schema version, the name, the builds, the libraries the repository reads, where images publish and the CI workflows. `workstation-1.kdl` is an image file. An image file is a component file at the repository root, and a build in `buildc.kdl` names it. `components/` holds the components you write yourself. A component is a directory under `components/`.

The [repository layout](https://buildc-org.github.io/buildc/schema/repository/) page lists every file and directory a repository can hold.

`buildc create repo` writes all of this with defaults in one step. This page adds one line at a time instead, so you can see what each line does.

## Write buildc.kdl

Write this into `buildc.kdl`:

<!-- kdl-file: buildc.kdl -->
```kdl
schema-version 1
name "Buildc Tutorial"

builds {
    workstation-1 "./workstation-1"
}
```

`schema-version` is the one required line. `name` is the repository name. Commands derive ids from it, such as the name of the repository's own library later in this page.

`builds` lists the images the repository builds. Each entry is a build name and the component file it reads. `"./workstation-1"` reads `workstation-1.kdl` at the repository root.

A build name is the published image name, the build target and the cache tag. It takes lowercase letters, digits and dashes. It starts with a letter.

The [buildc.kdl](https://buildc-org.github.io/buildc/schema/repo/) page lists every node `buildc.kdl` takes.

## Write the image file

Write this into `workstation-1.kdl`:

<!-- kdl-file: workstation-1.kdl -->
```kdl
schema-version 1

base-image {
    base "quay.io/fedora/fedora-bootc:45"
}
```

Each node in an image file names a component by its path. A nested node holds the next segment of that path. A segment that holds component properties defines that component inline. An inline component needs no directory of its own. In the file above, `base-image` is a component defined inline. Its `base` node makes it the base. The `base` node names the bootc image reference that the build starts from.

An image holds one base, and every layer builds on it.

The image's display name is not a field of the image itself. The `os-release` component's `name` option sets it. The component writes the name into `/usr/lib/os-release`. The boot menu and the desktop read it from there. An image that does not list `os-release`, or that lists it without `name`, keeps the name its base image ships. When an image lists `os-release`, its `default-hostname` option defaults to the build name.

An option value can read two values that buildc supplies. `{image-id}` is the build name, and `{base-url}` is the repository URL that `buildc.kdl` declares as `base-url`. `buildc generate` writes the value in place of the reference, so the generated files hold the text itself. For example:

<!-- kdl-fragment -->
```kdl
os-release {
    name "Workstation"
    home-url "{base-url}"
    bug-report-url "{base-url}/issues"
}
```

If `buildc.kdl` declares no `base-url`, `buildc check` refuses a value that reads `{base-url}` and tells you to declare `base-url "https://host/owner/repository"` in `buildc.kdl`. `buildc create repo` writes `base-url` when you give it an owner. In a repository written by hand, you add the line yourself.

A doubled brace writes a literal brace. A dollar sign is not a reference. An empty `os-release` option writes no line, and the base's own value stays.

The [component schema](https://buildc-org.github.io/buildc/schema/component/) page lists every node an image file takes.

## Write a component by hand

Create the `kde` component directory:

```sh
mkdir components/kde
```

Write this as the whole content of `components/kde/component.sh`. It installs KDE Plasma with the Fedora base's package manager:

```sh
dnf5 install -y plasma-desktop
```

`buildc generate` gives `component.sh` its own `RUN` layer in the generated Containerfile.

Create a file tree:

```sh
mkdir -p components/kde/files/etc/skel/.config
```

Write this as the whole content of `components/kde/files/etc/skel/.config/kdeglobals`:

```ini
[General]
ColorScheme=BreezeDark
```

Everything under a component's `files/` directory is copied into the image at the same path. `components/kde/files/etc/skel/.config/kdeglobals` lands at `/etc/skel/.config/kdeglobals`. The generated Containerfile copies the tree from `generated/<build>/components/kde/files/`.

List `kde` in `workstation-1.kdl`:

<!-- kdl-file: workstation-1.kdl -->
```kdl
schema-version 1

base-image {
    base "quay.io/fedora/fedora-bootc:45"
}
kde
```

The image lists a component by its path under `components/`. `components/boot/uki` and `components/boot/plymouth` are listed as a `boot` block holding `uki` and `plymouth`. `boot` is then a directory that holds components.

A dot is the short form of a block. `boot.uki` means `boot { uki }`. If `boot` were a component of its own, then both forms would list it as well.

Run:

```sh
buildc check
```

```text
buildc: 1 images, 3 components
```

`buildc check` reports one image and three components. The image file is a component too. The three components are therefore `workstation-1`, its base and `kde`. `kde` needs no manifest. A script and a file tree are enough for a component.

The [component directory layouts](https://buildc-org.github.io/buildc/schema/components/) page lists every file and directory a component can use.

## Declare a library

A library is a Git repository of base components and feature components. A base component in a library holds the facts about a base image: what it ships, the components every image on it needs, its installer answers and its bootloader.

The default `buildc` library holds base components for Fedora, CentOS Stream, RHEL, AlmaLinux, Rocky Linux, Debian and Ubuntu under `base-image/`, and feature components for many uses. The Universal Blue bases come from the community library instead.

Run:

```sh
buildc set library buildc
```

A library name on its own adds that default library and asks nothing. Without an argument, a terminal offers the default libraries and another location. `--source` declares a library at an HTTPS Git URL or a path.

`buildc.kdl` now reads:

<!-- kdl-file: buildc.kdl -->
```kdl
schema-version 1
name "Buildc Tutorial"

builds {
    workstation-1 "./workstation-1"
}

libraries default="local-library" {
    local {
        local-library { source "." }
    }
    remote {
        buildc { source "https://github.com/buildc-org/library" }
    }
}
```

The `remote` entry is the `buildc` library. The `local` entry `local-library` names this repository's own components as a library.

An image file reads the default library and `default=` names it. `kde` in `workstation-1.kdl` therefore still reads `components/kde`. A component in a library reads its own library. A component of any other library needs `library=`, as in `kde-plasma library="buildc"`. The components below an entry read the library that the entry names. Every component file therefore shows where each component that it lists comes from.

## Create an image with the CLI

Run:

```sh
buildc create image workstation-2 --base base-image/fedora-bootc
```

`--base` names the library's `base-image/fedora-bootc` base component and skips the base picker. Without arguments, `buildc create image` asks for the image name and the base.

The command writes the new `workstation-2.kdl` at the repository root:

<!-- kdl-file: workstation-2.kdl -->
```kdl
schema-version 1

base-image {
    fedora-bootc library="buildc" signed=#false {
        version "45"
    }
}
os-release library="buildc" {
    name "workstation-2"
}
```

It also adds the build to `buildc.kdl`:

<!-- kdl-fragment -->
```kdl
builds default="workstation-1" {
    workstation-1 "./workstation-1"
    workstation-2 "./workstation-2" {
        install {
            bootloader "grub2"
        }
    }
}
```

Nothing is copied into the repository. The image file lists each library component by its path and names its library. The build reads the component from there.

The base lists one bootloader, `grub2`. The command asks no bootloader question and writes it into the build's `install` block. A base with several bootloaders gets a question instead.

The base lists no `os-release`. The command offers the library's `os-release` and sets its `name` option to the image name. Without a terminal, it takes the offer.

The repository now has two builds, so the command sets `default="workstation-1"` on `builds`. A bare `buildc build` still builds what it built before.

`version "45"` sets the `version` option of the base component. `signed=#false` records that the base publishes no signature. The base signature probe workflow corrects the `signed` value.

This is the library's base component, shortened where the comment says:

<!-- kdl-fragment -->
```kdl
provides {
    "rpm"
    "distro/fedora"
    "lineage/fedora"
    "rechunking"
    "luks-initramfs"
    "initramfs-generation" witness="/usr/bin/dracut"
    "selinux-policy" witness="/usr/sbin/semodule"
    "ssh" witness="/usr/sbin/sshd"
    "package-manager/dnf5" witness="/usr/bin/dnf5" package="dnf5" version="5.4.10.0"
    // and the rest of what the base image ships
}

build-environment.dnf

base "quay.io/fedora/fedora-bootc:{version}" {
    filesystem "xfs"
    composefs #false
    generic-image #false
    admin-group "wheel"
    bootloader "grub2"
    scap-content "ssg-fedora-ds.xml" {
        pin {
            renovate datasource="github-releases" depName="ComplianceAsCode/content" extractVersion="^v(?<version>.+)$"
            version "0.1.82"
            url "https://github.com/ComplianceAsCode/content/releases/download/v{version}/scap-security-guide-{version}.zip"
            sha256 "190a74c09b648db49a5805087a914659b49346cfde974858d3465ade5fc66c7e" from="manual"
        }
    }
}

option "version" type="string" {
    default "45"
}
```

`provides` lists capabilities that the base image already ships, one per line. Components that need those capabilities are satisfied by the base. `distro/fedora` names the package archive and `lineage/fedora` names the distribution that the system layout comes from. buildc gives these two names no meaning of its own. The base states what differs between distributions, and components gate on these names. A short list can go on one line, such as `provides "rechunking" "luks-initramfs"`. A `witness` names a path that proves the capability is there. The build checks the finished image for that path.

`build-environment.dnf` lists the dnf build environment from the root of the same library. Every image on this base therefore builds with the dnf build environment. `workstation-2.kdl` does not need to list it.

`filesystem`, `composefs`, `generic-image` and `admin-group` answer the questions that the installer asks of the base. A build's own `install` block replaces them.

`scap-content` names the benchmark content that remediates the image and that a compliance scan reads. Its `pin` says where `buildc generate` fetches the file and the hash it must match.

`base` also records the trust placed in the published image. `signed=#true` records that the image publishes a cosign signature. `key=` names the public key at a repository path, and `key-sha256=` optionally pins that file's content. `identity=` verifies a keyless signature, and `issuer=` names the OIDC issuer of that identity.

`buildc build` fetches the base image's SPDX attestation and checks its subject against the resolved digest. It refuses a base whose recorded key or identity does not verify. A base with no attestation leaves a gap unless `audit { enforce #true }` is set.

Run `buildc check`:

```text
buildc: `workstation-2` reads `base-image/fedora-bootc` from `buildc` at b400fcd09c4f, which buildc.lock.kdl does not record; `buildc generate` records it
buildc: `workstation-2` reads `build-environment/dnf` from `buildc` at b400fcd09c4f, which buildc.lock.kdl does not record; `buildc generate` records it
buildc: `workstation-2` reads `os-release` from `buildc` at b400fcd09c4f, which buildc.lock.kdl does not record; `buildc generate` records it
buildc: 2 images, 7 components
```

The commit in your own output will differ.

Each library component is read at a commit. `buildc.lock.kdl` records the commit and the content hash of each library component a build reads. Until `buildc generate` writes the lock, `buildc check` reports each component the lock does not record.

The [buildc.lock.kdl](https://buildc-org.github.io/buildc/schema/repo-lock/) page documents the lock file format.

## Create a component with the CLI

Run:

```sh
buildc create component browser --build workstation-2
```

`--build workstation-2` lists the new component in that build's image file. Without arguments, `buildc create component` asks for the name, an optional description and the builds that list it.

The component gets a `component.kdl` with no packages. `buildc create component` asks nothing about packages.

Run:

```sh
buildc add package firefox --component browser
```

<!-- kdl-file: components/browser/component.kdl -->
```kdl
schema-version 1

packages "firefox"
```

`buildc add package` adds names to a component's `packages`. It writes only the names the component does not list yet, so it is safe to repeat.

Without `--component`, a terminal asks for the group name and offers a picker of the components the repository holds. A path the repository does not hold writes a new component.

With `--no-tui`, neither command prompts. `buildc create component <name>` then writes the component with no description and lists it in no build. `buildc add package` without `--component` fails and names that flag.

The [CLI reference](cli.md) lists every argument of both commands.

## Declare a dependency

A missing dependency is expensive to find during the image build or at runtime. `provides` and `requires` in a manifest let buildc find it before the build files exist.

Firefox is a graphical app, so add `requires "graphical-session"` to the browser's manifest:

<!-- kdl-file: components/browser/component.kdl -->
```kdl
schema-version 1

packages "firefox"

requires "graphical-session"
```

Run `buildc check`:

```text
  × `browser` requires `graphical-session`, which nothing enabled provides
   ╭─[./components/browser/component.kdl:5:10]
 4 │ 
 5 │ requires "graphical-session"
   ·          ─────────┬─────────
   ·                   ╰── unsatisfied
   ╰────
  help: `buildc/desktop/gnome` and `buildc/desktop/kde-plasma` each provide
        it; list one of them in this image

buildc: 1 problem in ./components/browser/component.kdl; none in ./buildc.kdl, ./workstation-1.kdl, ./workstation-2.kdl
buildc: `workstation-2` reads `base-image/fedora-bootc` from `buildc` at b400fcd09c4f, which buildc.lock.kdl does not record; `buildc generate` records it
buildc: `workstation-2` reads `build-environment/dnf` from `buildc` at b400fcd09c4f, which buildc.lock.kdl does not record; `buildc generate` records it
buildc: `workstation-2` reads `os-release` from `buildc` at b400fcd09c4f, which buildc.lock.kdl does not record; `buildc generate` records it
```

Nothing in workstation-2 provides `graphical-session` yet. The help names the two library components that provide it, `buildc/desktop/gnome` and `buildc/desktop/kde-plasma`. It tells you to list one of them.

Nothing adds a component to an image on its own. The check names the gap. You choose the provider.

## Add components from a library

Run:

```sh
buildc add component desktop/kde-plasma --in workstation-2
```

It adds the library's `desktop/kde-plasma` to workstation-2:

<!-- kdl-file: workstation-2.kdl -->
```kdl
schema-version 1

base-image {
    fedora-bootc library="buildc" signed=#false {
        version "45"
    }
}
os-release library="buildc" {
    name "workstation-2"
}
browser

desktop {
    kde-plasma library="buildc"
}
```

`buildc add component` copies nothing. The image file references the component, and the build reads it from the library. In a terminal, with no arguments, the command asks which component takes the reference, which components to add, and whether to add the providers they require. A component that a chosen build cannot use names that build after `does not support`.

Run `buildc check` again. It passes because KDE Plasma provides `graphical-session`. `desktop/kde-plasma` requires `build-environment`, and the base already brings `build-environment/dnf`.

This is part of the library manifest of `desktop/kde-plasma`:

<!-- kdl-fragment -->
```kdl
targets "distro/fedora" "lineage/debian"

provides {
    "graphical-session"
    "wayland"
    "plasma-desktop" witness="/usr/bin/plasmashell"
}

provides "display-manager" role="exclusive"

requires "build-environment"

packages {
    "plasma-desktop"
    "plasma-workspace"
    "dolphin"
    "konsole"
    "kate"
    // and the rest of the Plasma application set
}

on "distro/fedora" {
    packages "plasma-login-manager" "kcm-plasmalogin" "kwin" "kscreenlocker"
}
```

`targets` restricts a component to images where one of the capabilities that `targets` lists is present before the component builds. KDE Plasma builds on Fedora and on every distribution of the Debian lineage. `provides` and `requires` name capabilities that a component supplies or needs. A graphical app requires `graphical-session` and a desktop provides it. `role="exclusive"` means a second provider conflicts and `buildc check` refuses a build that would hold two display managers. A component with `role="fallback"` builds only if nothing else in the image provides the capability.

`packages` installs through the `install_packages` helper that the `build-environment` component defines. On this base that component is `build-environment/dnf`. The packages therefore install with dnf. A short list goes on one line. A long one goes in a block with one name per line. Each `packages` node installs as one batch. `on "distro/fedora"` applies the declarations inside it where the named capability is present. One component therefore handles the differences between distributions.

The manifest is opt-in. workstation-1's `kde` builds without one, and its author owns its compatibility with the base.

## Components that extend buildc

A component can also add to the `buildc` tool and to the generation step.

A component's `key` node makes `buildc create key` generate a key pair for it. The public half is installed in the image where the component says. `buildc create key` writes the private half under `keys/private/` and prints the command that stores it as a GitHub secret.

Run:

```sh
buildc add component security/signature-policy --in workstation-2
```

This adds `security/signature-policy`, which verifies image updates with cosign. This is its `key` node:

<!-- kdl-fragment -->
```kdl
key "cosign" {
    generator "cosign"
    public "/etc/pki/containers/cosign.pub"
    private "cosign.key"
}
```

`generator` is one of `cosign`, `openssl` or `ssh-keygen`. Run:

<!-- transcript-command: buildc create key cosign -->
```sh
buildc create key cosign
```

<!-- transcript-output: buildc create key cosign -->
```bash
Private key written to cosign.key
Public key written to cosign.pub
wrote keys/public/etc/pki/containers/cosign.pub
wrote keys/private/cosign.key

the key carries no password, which is what the build workflow decrypts it with.

next:
  commit keys/public/etc/pki/containers/cosign.pub
  gh secret set SIGNING_SECRET < keys/private/cosign.key
```

The `.gitignore` from `buildc create git` already ignores `keys/private/`. `buildc create key` warns when nothing ignores the private half. `buildc check` refuses a component whose key has no public half yet, and its help says to run `buildc create key`.

A component can also gather one named file from every component in the image. Run:

```sh
buildc add component flatpak --in workstation-2
```

`flatpak` lists its child `flatpak/install`. This is part of the `flatpak` manifest:

<!-- kdl-fragment -->
```kdl
provides "flatpak" witness="/usr/bin/flatpak"

install
```

This is part of the `flatpak/install` manifest:

<!-- kdl-fragment -->
```kdl
requires "flatpak"

collects "flatpaks.list" into="/usr/share/flatpak-defaults/apps.list" priority=500

helpers "lib/flatpak.helper.sh"

option "flatpaks" type="list" {
    description "Flatpak IDs that the first boot installs from Flathub"
    default
}
```

`collects` gathers every `flatpaks.list` file in the image into one list. The `flatpaks` option lists the apps of this one image. Set it on the `install` entry inside `flatpak` in `workstation-2.kdl`:

<!-- kdl-fragment -->
```kdl
flatpak library="buildc" {
    install {
        flatpaks "com.github.tchx84.Flatseal"
    }
}
```

The first boot installs Flatseal and every app that a collected `flatpaks.list` names.

The `buildc` library holds the common components. A second library, the community library, holds opinionated and non-free components. Run:

```sh
buildc set library contrib --source https://github.com/buildc-contrib/components
buildc add component flatpak/app/bitwarden --in workstation-2
```

This declares the community library under the name `contrib` and adds its `flatpak/app/bitwarden` component. `buildc.kdl`'s `remote` block now reads:

<!-- kdl-fragment -->
```kdl
remote {
    buildc { source "https://github.com/buildc-org/library" }
    contrib { source "https://github.com/buildc-contrib/components" }
}
```

And the `flatpak` entry in `workstation-2.kdl` reads:

<!-- kdl-fragment -->
```kdl
flatpak library="buildc" {
    install {
        flatpaks "com.github.tchx84.Flatseal"
    }
    app {
        bitwarden library="contrib"
    }
}
```

`install` reads the `buildc` library because the `flatpak` entry names it. `library="contrib"` on `bitwarden` names another library for that entry. The Bitwarden component ships a `flatpaks.list` whose whole content is:

```text
com.bitwarden.desktop
```

`flatpak/install` collects it, so the first boot also installs Bitwarden. The Bitwarden component requires `flatpak` and `graphical-session`, and the image already provides both.

Components can also share files with each other. A component's `helpers` node shares files with every other component's layer. `build-environment/dnf` shares `lib/packages.helper.sh`. That file defines `install_packages` with dnf.

## Check and generate

Run:

```sh
buildc check
buildc generate
```

`buildc check` names what is missing at the line that caused it.

`buildc generate` writes `generated/`. Each build gets `generated/<build>/` with its `Containerfile`, its component scripts under `components/`, `finalize.sh` and the capability graph `graph.md`. `generated/plan.json` records the resolved plan. `generated/lib/` and `generated/scripts/` hold shared helpers and scripts.

`buildc generate` also writes `buildc.lock.kdl`. It records the commit and content hash of each library component that the lock does not hold yet. Every command reads each library component at the commit the lock records. `buildc update` moves the lock to the libraries' new commits. Commit the lock.

Run:

<!-- transcript-command: buildc graph -->
```sh
buildc graph
```

This is the capability graph of the default build, workstation-1:

<!-- transcript-output: buildc graph -->
````markdown
# `workstation-1` capability graph

GENERATED FILE, do not edit.

An arrow points from a provider to what needs it, dotted for `after`,
which orders the build without requiring anything. Layers build left to
right.
A thick arrow points from a component to what it lists or imports.

```mermaid
graph LR
    base["quay.io/fedora/fedora-bootc:45"]
    m0["kde"]
    m1["workstation-1"]
    m1 ==>|"lists"| base
    m1 ==>|"lists"| m0
```

## Capabilities

| Name | Kind | Provided by | Required by | After |
|---|---|---|---|---|
| `base-image` | capability | `base` |  |  |

## Imports

| Component | By | How |
|---|---|---|
| `base-image` | `workstation-1` | lists |
| `kde` | `workstation-1` | lists |
````

The image file is a component too, so the graph shows `workstation-1` listing `kde`.

Run:

<!-- transcript-command: buildc summary -->
```sh
buildc summary
```

<!-- transcript-output: buildc summary -->
```markdown
3 components.

| Component | Description | Options | Satisfies | Refuses |
| --- | --- | --- | --- | --- |
| `base-image` |  |  |  |  |
| `kde` |  |  |  |  |
| `workstation-1` |  |  |  |  |
```

This lists what the default build is made of.

Run:

<!-- transcript-command: buildc why browser -->
```sh
buildc why browser
```

<!-- transcript-output: buildc why browser -->
```markdown
# browser

## Where it is built

workstation-2

## What it exchanges

| Direction | What | With |
| --- | --- | --- |
| requires | `graphical-session` | desktop/kde-plasma |

## What it declares to install

| Packages | Enabled repository |
| --- | --- |
| `firefox` | default |

## What it claims

Nothing. It declares no `satisfies`.

## Where it came from

| Content | Hash |
| --- | --- |
| declared | `b4babb6ab50bfc5e2062ae296d5dc977b0c932431d7fcba974d41280d09d427f` |

It was written in this repository, so no library holds a version to compare it against.

## What it pulls in

Nothing. It declares no `asset`.

## Third-party repositories

None. It ships no repository script.
```

This shows where the browser is built, what it exchanges with other components, what it installs and where it came from.

Run:

<!-- transcript-command: buildc why desktop/kde-plasma -->
```sh
buildc why desktop/kde-plasma
```

<!-- transcript-output: buildc why desktop/kde-plasma -->
```markdown
# desktop/kde-plasma

KDE Plasma desktop environment

## Where it is built

workstation-2

## What it exchanges

| Direction | What | With |
| --- | --- | --- |
| provides | `graphical-session` | browser, flatpak/app/bitwarden |
| provides | `wayland` | nothing |
| provides | `plasma-desktop` | nothing |
| provides | `display-manager` | nothing |
| requires | `build-environment` | build-environment/dnf |

## What its gates include

| Image | Gate | Included | Settled by |
| --- | --- | --- | --- |
| `workstation-2` | `on "distro/fedora"` | yes | `base-image/fedora-bootc` |
| `workstation-2` | `on "distro/ubuntu"` | no | nothing provides it |
| `workstation-2` | `on "lineage/debian"` | no | nothing provides it |

## What it declares to install

| Packages | Enabled repository |
| --- | --- |
| `plasma-desktop`, `plasma-workspace`, `plasma-workspace-wallpapers`, `kscreen`, `breeze-icon-theme`, `xdg-desktop-portal-kde`, `plasma-nm`, `plasma-pa`, `plasma-systemmonitor`, `bluedevil`, `plasma-browser-integration`, `plasma-firewall`, `dolphin`, `konsole`, `ark`, `kate`, `ksystemlog`, `kamera`, `gvfs`, `gvfs-fuse`, `firewalld`, `accountsservice`, `tuned`, `tuned-ppd`, `thermald`, `switcheroo-control`, `udisks2`, `upower`, `xdg-user-dirs`, `pipewire`, `wireplumber`, `bluez`, `pinentry-qt` | default |
| `plasma-login-manager`, `kcm-plasmalogin`, `plasma-setup`, `kwin`, `kscreenlocker`, `plasma-breeze`, `kde-gtk-config`, `kde-settings-plasmalogin`, `kde-settings-pulseaudio`, `polkit-kde`, `pam-kwallet`, `kwalletmanager5`, `plasma-print-manager`, `plasma-firewall-firewalld`, `spectacle`, `kate-plugins`, `kate-krunner-plugin`, `gvfs-client`, `input-remapper`, `systemd-oomd-defaults`, `pipewire-pulseaudio`, `NetworkManager-wifi`, `NetworkManager-bluetooth`, `wpa_supplicant` | default |

## What it claims

Nothing. It declares no `satisfies`.

## Where it came from

| Content | Hash |
| --- | --- |
| declared | `c5c11e1c4ab0f9f4b9f9640fa128546b8be65ef4a554a5da58d1595e4792d8ee` |

It is read from library `buildc`. The repository that builds it holds no copy.

## What it pulls in

Nothing. It declares no `asset`.

## Third-party repositories

None. It ships no repository script.
```

The line below the `Where it came from` table names library `buildc` and says the repository that builds the image holds no copy. A copy's `components/origins.kdl` entry records the commit and content hash it came from instead. `buildc why` names that commit and reports an edit against the recorded hash.

## Copy a component to edit it

A library component is read in place, so you cannot edit it in the repository. Run:

```sh
buildc copy component buildc/desktop/kde-plasma
```

This makes the repository's own copy of `desktop/kde-plasma`. `buildc copy component` copies the component into `components/` and records the library source it came from, the commit and the content hash in `components/origins.kdl`. The copy is the repository's own, and you may edit it.

The command also removes `library="buildc"` from the `desktop/kde-plasma` entry in `workstation-2.kdl`. The entry therefore reads the copy.

`buildc why` on the copy says where it came from and whether it has been edited since. An edit is reported plainly and is not an error.

The [origins.kdl](https://buildc-org.github.io/buildc/schema/origins/) page documents the origins file format.

## Build the image

Run:

<!-- transcript-command: buildc build -->
```sh
buildc build
```

`buildc build` checks that the generated files are current, then builds the default build. `buildc build workstation-2` builds the other one. The image builds on the host with `buildah` and lands in the local Podman store. One line of the output names the tag it builds:

<!-- transcript-output: buildc build -->
```text
buildc: tags workstation-1:latest
```

An image publishes under a registry namespace. `IMAGE_REGISTRY` sets it for one command, and `registry "ghcr.io/<owner>"` in `buildc.kdl` sets it for the repository. Run:

<!-- transcript-command: IMAGE_REGISTRY=ghcr.io/example buildc registry ref -->
```sh
IMAGE_REGISTRY=ghcr.io/example buildc registry ref
```

<!-- transcript-output: IMAGE_REGISTRY=ghcr.io/example buildc registry ref -->
```text
ghcr.io/example/workstation-1:latest
```

This is the reference the default build publishes under.

## Publish with CI

Run:

```sh
buildc set workflows image-build
buildc generate
```

`buildc set workflows` chooses the GitHub Actions workflows and writes them into `buildc.kdl`:

<!-- kdl-fragment -->
```kdl
github {
    workflows {
        image-build
    }
}
```

`buildc generate` then writes `.github/workflows/image-build.yml`. In a terminal without a workflow name, `buildc set workflows` offers every workflow, and a workflow the repository cannot run shows its reason.

Pushed to GitHub, `image-build` builds each image, generates its SBOM (software bill of materials), pushes it to the registry, signs it with cosign using the key in the `SIGNING_SECRET` secret, and attests the SBOM.

A build whose image declares `conforms` is also scanned against its benchmark profile. This tutorial declares none.

The `update-components` workflow runs `buildc update --all` and `buildc generate` on a schedule. It opens a pull request that moves `buildc.lock.kdl` to the libraries' new commits. Each library update is then reviewed before it builds.

The [buildc.kdl workflows](schema/buildc.md#github) page documents the `github` block.
