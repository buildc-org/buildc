# Components

A directory component is a directory under `components/`, at whatever depth groups it, and its path names the component. A component can also be a `<name>.kdl` file or an inline definition in another component, as [the component schema](component.md) describes. The build reads the files below by convention, so a component can be as small as one `component.sh`. Any one of `component.kdl`, `component.sh`, `repo.sh`, `packages.sh`, `finalize.sh`, `Containerfile.inc` and `files/` marks a directory as a component. A component can also hold other components. A tree that lists a nested component under its bare parent segments, as `hardware { nvidia }`, also lists each parent segment that is a component. A tree that lists the outer component gets none of the components inside it. The walk that finds components passes over the directories that the build of a component reads.

```text
components/<component-name>/
           ├── apparmor/
           ├── files/
           ├── selinux/
           │   └── *.te
           ├── <collected file>
           ├── <declared path>
           ├── Containerfile.inc
           ├── component.kdl
           ├── component.sh
           ├── finalize.sh
           ├── packages.sh
           └── repo.sh
```

| Path | Description |
| --- | --- |
| `component.kdl` | What the component declares about itself. A component with only a script and `files/` can leave it out. A component fetched from another repository needs one. See [`component.kdl`](component.md). |
| `component.sh` | The install logic. The build sources it in the layer of the component, after the keys and before the policies and `files/`. |
| `packages.sh` | Package work that the declarations cannot express. The package step sources it after the declared packages, with the network that `packages` in `buildc.kdl` allows. It can call the build environment's `install_packages`. |
| `finalize.sh` | The finalize phase sources it, in resolved order. |
| `files/` | An overlay that the build copies over `/`. |
| `repo.sh` | A package repository file. The build sources it first. If `repo.sh` sets `REPO_ID` and `/etc/yum.repos.d/<REPO_ID>.repo` already exists, then the build skips it. |
| `Containerfile.inc` | Containerfile lines that the build adds verbatim, for a need that the fields cannot express. `fragment` in `component.kdl` places them. |
| `selinux/*.te` | SELinux policy. If the image provides `selinux-policy`, then the build compiles and installs it. |
| `apparmor/` | AppArmor profiles. If the image provides `apparmor-policy`, then the build validates them and places them in `/etc/apparmor.d`. |
| `<declared path>` | A script or file tree that the manifest declares by its path. It joins the phase that the declaration names. |
| `<collected file>` | A part of a file that another component collects. The build stages it for that component. |

A policy directory follows these rules:

- A component that ships `selinux/` or `apparmor/` builds after the component that provides that MAC, as if it declared `after`.
- A component can ship both policy directories. The build takes each directory only where the image has that MAC. An image with no MAC installs no policy and needs no provider.
- A policy directory declares no requirement. A component that needs a MAC declares `requires "selinux-policy"` or `requires "apparmor-policy"`, and `buildc` refuses it on an image without that MAC.

A declared path joins one phase of the component's layer:

- `repo-script`, `packages-script`, `script`, `files` and `finalize-script` each name a path relative to the component directory.
- The root `repo.sh`, `packages.sh`, `component.sh`, `files/` and `finalize.sh` come first. The declarations of the same phase follow in the order that the manifest writes them.
- A declaration inside an `on` gate applies only where the gate applies.
- A selected variant's copy of a declared path replaces the component's copy.
- If a script named like a root script sits outside the root and no declaration names it, then `buildc check` reports it.

> [!NOTE]
> buildc reserves `files/`, `variants/`, `selinux/` and `apparmor/` in a component. A directory with its own `component.kdl` or a `<name>.kdl` beside it is a nested component. Every other directory that the manifest does not declare is content that only a script reads.
