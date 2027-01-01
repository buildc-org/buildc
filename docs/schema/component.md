<a id="component.kdl"></a>

# `component.kdl`

Location: `components/<name>.kdl`, or `components/<name>/component.kdl` in the directory of the component. A `<name>.kdl` file at the repository root is a component when `builds` names it as `./<name>` or another root file reaches it as `"./<name>"`.

A component's name is its path. A directory that holds `component.kdl` is named by the directory and a `<name>.kdl` file is named by the file without `.kdl`. The directory `<name>/` holds the component's content wherever the manifest lives. A component that another component defines inline is named by the path that lists it. An image is a component that a build in `buildc.kdl` names.

```kdl
schema-version 1
description "Traditional CLI utilities"
```

| Field | Accepts | Description |
| --- | --- | --- |
| [`schema-version`](#schema-version) (required) | *number* | The schema release that this file is written against. |
| [`description`](#description) (optional) | *string* | One line that names the component in the resolved build summary. On a component that a build's tree reaches, it is also the OCI label `org.opencontainers.image.description`. |
| [`oci-labels`](#oci-labels) (optional) | {&nbsp;[fields](#oci-labels-fields)&nbsp;} | The labels that the build stamps on the published image. |
| [`conforms`](#conforms) (optional) | *string*, then optionally {&nbsp;[fields](#conforms-fields)&nbsp;} | The benchmark profile that a scan measures the image against. |
| [`targets`](#targets) (optional,&nbsp;repeatable) | *list of strings* | The capabilities that this component works on. One of them must be present before the component builds. Omit `targets` to work on every base. |
| [`hidden`](#hidden) (optional) | *boolean* | Omits this component from component pickers; the component still builds. |
| [`provides`](#provides) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#provides-fields)&nbsp;} | A capability that this component provides for the components that require it. |
| [`requires`](#requires) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#requires-fields)&nbsp;} | The node names a capability that a component of the image must provide. It also orders the build. |
| [`repo-script`](#repo-script) (optional,&nbsp;repeatable) | *string* | A repository script beyond the root `repo.sh`. It runs before the packages install. |
| [`packages-script`](#packages-script) (optional,&nbsp;repeatable) | *string* | A script beyond the root `packages.sh`. It runs after the declared packages install. |
| [`script`](#script) (optional,&nbsp;repeatable) | *string* | A script beyond the root `component.sh`. It runs in the component's layer. |
| [`files`](#files) (optional,&nbsp;repeatable) | *string* | A file tree beyond the root `files/`. The layer copies it onto the image after the root tree. |
| [`finalize-script`](#finalize-script) (optional,&nbsp;repeatable) | *string* | A finalize hook beyond the root `finalize.sh`. |
| [`after`](#after) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#after-fields)&nbsp;} | A capability that this component builds after. The component does not require it. |
| [`removes`](#removes) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#removes-fields)&nbsp;} | A capability that this component withdraws from the image. |
| [`overrides`](#overrides) (optional,&nbsp;repeatable) | *list of strings* | An absolute path that this component replaces on purpose. |
| [`mode`](#mode) (optional,&nbsp;unique) | *path*, then *octal mode* | The octal file mode that one path in the overlay of this component takes. |
| [`key`](#key) (optional,&nbsp;unique) | *string*, then {&nbsp;[fields](#key-fields)&nbsp;} | A key that `buildc create key` generates for this component. |
| [`secret`](#secret) (optional,&nbsp;repeatable) | *list of strings* | A build secret that the layer of this component mounts. |
| [`arg`](#arg) (optional,&nbsp;repeatable) | *list of strings* | A build argument that the layer of this component reads. |
| [`helpers`](#helpers) (optional,&nbsp;repeatable) | *list of strings* | Files from this component that every component layer mounts by basename into `/ctx/lib`. |
| [`allow-verify`](#allow-verify) (optional,&nbsp;repeatable) | *string* | One `buildc validate-image` diagnostic that the check accepts on one unit, while the check still covers every other diagnostic and unit of the image. |
| [`refuses`](#refuses) (optional,&nbsp;unique) | *string* | One benchmark rule that this component leaves unsatisfied on purpose. |
| [`collects`](#collects) (optional,&nbsp;repeatable) | *string* | A filename that this component gathers from every component that ships one. A collector claims one filename across the image. |
| [`contributes`](#contributes) (optional,&nbsp;repeatable) | *string* | A file that this component ships for another component to collect. |
| [`fragment`](#fragment) (optional) |  | Where the component's `Containerfile.inc` goes in relation to the generated layer. |
| [`option`](#option) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;} | One value that an image can set on this component. |
| [`variant`](#variant) (optional,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#variant-fields)&nbsp;} | A named set of option values that an image selects with `variant=`. |
| [`default-variant`](#default-variant) (optional) | *string* | The variant that an entry takes when it selects none. |
| [`asset`](#asset) (optional,&nbsp;unique) | *string*, then {&nbsp;[fields](#asset-fields)&nbsp;} | A pinned upstream payload that the component fetches during its own layer. |
| [`permissions`](#permissions) (optional) | {&nbsp;[fields](#permissions-fields)&nbsp;} | What the build steps of this component ask of the build. |
| [`packages`](#packages) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#packages-fields)&nbsp;} | The packages that this component installs. |
| [`package-groups`](#package-groups) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#package-groups-fields)&nbsp;} | The package groups that this component installs. |
| [`satisfies`](#satisfies) (optional) | optionally {&nbsp;[fields](#satisfies-fields)&nbsp;} | An audit declaration of the benchmarks and rules that this component claims to harden. `buildc` records the claim and certifies nothing, and the scan checks it after the build. |
| [`on`](#on) (optional,&nbsp;repeatable) | optionally a *list of strings*, then optionally {&nbsp;[fields](#on-fields)&nbsp;} | The declarations that the build takes only where the named capabilities are present, or where one is absent. |
| [`base`](#base) (optional) | *string*, then optionally {&nbsp;[fields](#base-fields)&nbsp;} | The image reference that an image on this base builds from. It makes the component a base. |
| [`<name>`](#name) (optional,&nbsp;repeatable) |  | A node whose name is a component path. |

> [!NOTE]
> A component that a build's tree reaches on the way to the base may set `oci-labels` and `conforms`. The nearest setting reaches the image.
>
> A build whose component builds `os-release` takes the build name as its default hostname. The component can set the `default-hostname` option of `os-release` to another value.
>
> `requires` and `after` decide the build order. The order of the image list only breaks ties.
>
> If nothing provides a `requires`, then `buildc check` fails and names every component that would satisfy it.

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

## `description` (optional)

One line that names the component in the resolved build summary. On a component that a build's tree reaches, it is also the OCI label `org.opencontainers.image.description`.

```kdl
description "Traditional CLI utilities"
```

Accepts: *string*

<a id="oci-labels"></a>

## `oci-labels` (optional)

The build also stamps `description` as the label `org.opencontainers.image.description`.

```kdl
oci-labels {
    keywords "desktop" "kde"
}
```

Accepts: {&nbsp;[fields](#oci-labels-fields)&nbsp;}

<a id="oci-labels-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`keywords`](#oci-labels-keywords) (optional,&nbsp;repeatable) | *list of strings* | OCI label `io.artifacthub.package.keywords`. The keywords of the image, which the build joins with commas. |
| [`logo-url`](#oci-labels-logo-url) (optional) | *string* | OCI label `io.artifacthub.package.logo-url`. The URL that points at the logo of the image. |

<a id="oci-labels-keywords"></a>

### `keywords` (optional, repeatable)

OCI label `io.artifacthub.package.keywords`. The keywords of the image, which the build joins with commas.

```kdl
oci-labels {
    keywords "desktop" "kde"
}
```

Accepts: *list of strings*

<a id="oci-labels-logo-url"></a>

### `logo-url` (optional)

OCI label `io.artifacthub.package.logo-url`. The URL that points at the logo of the image.

```kdl
oci-labels {
    logo-url "https://github.com/owner/workstation/raw/main/logo.svg"
}
```

Accepts: *string*

<a id="conforms"></a>

## `conforms` (optional)

The name selects a profile in the SSG datastream that the base pins, and `buildc scap` measures the target against its rules. `buildc scap` refuses a name the datastream does not carry.

```kdl
conforms "standard"
```

Accepts: *string*, then optionally {&nbsp;[fields](#conforms-fields)&nbsp;}

<a id="conforms-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`allow-remediation`](#conforms-allow-remediation) (optional,&nbsp;unique) | *string* | One rule an installed component refuses that this image lets remediation set anyway. |

> [!NOTE]
> A scan reports the result. A failed rule fails `buildc scap` only if `audit { enforce #true }` is set.

<a id="conforms-allow-remediation"></a>

### `allow-remediation` (optional, unique)

The rule must be one that a component the image installs refuses, or the allowance lifts nothing and `buildc scap` reports it.

```kdl
conforms "standard" {
    allow-remediation "grub2_nousb_argument" because="this machine has no USB keyboard"
}
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `because=` (optional) | *string* | Why this image overrides the component's judgement. |

<a id="targets"></a>

## `targets` (optional, repeatable)

An image in which no named capability is present before the component reports the component as unsupported.

```kdl
targets "distro/fedora" "distro/debian"
```

Accepts: *list of strings*

<a id="hidden"></a>

## `hidden` (optional)

An explicit path still selects it. A picker omits it until `h` reveals it, or `H` where the picker filters text with `h`.

```kdl
hidden #true
```

Accepts: *boolean*

<a id="provides"></a>

## `provides` (optional, repeatable)

A name is one or more lowercase segments joined by `/`. Each segment starts with a lowercase letter. `base-image` is provided by a `base` node. A manifest cannot declare it. A provided name also counts as each name above it. `provides "build-environment/dnf"` meets `requires "build-environment"`, `targets "build-environment"` and `on "build-environment"`. A component provides a name below another name only where it supplies that capability too.

```kdl
provides "flatpak"
```

Accepts: *list of strings*, or {&nbsp;[one name per line](#provides-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `witness=` (optional) | *string* | The absolute path in the finished image that witnesses the capability. Without it, nothing witnesses the capability. The build checks the path at the end of the component's layer. It checks the path again at the end of each later component that runs a script or a fragment. If a later component removes the file, then the build stops and names that component. If the component ships a finalize hook, then the build checks the path only after the finalize hooks. If any component in the image `removes` the capability, then the build checks the path only once. A `tail` fragment runs after every witness check. |
| `build-only=` (optional) | *boolean* | Whether the `witness` exists only while the build runs. |
| `role=` (optional) | `exclusive` or `fallback` | What the component does if another component provides the capability too. With `"fallback"`, it builds only if nothing else in the image provides the capability. With `"exclusive"`, `buildc check` refuses a second provider. Without `role`, both components build. |
| `version=` (optional) | *string* | The version that the base probe or the build measured for this capability. |
| `package=` (optional) | *string* | The package whose version measures this capability. |

<a id="provides-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#provides-name) (optional,&nbsp;repeatable) |  | One capability in a `provides` block, which the node name names. |

> [!NOTE]
> The build checks the finished image for the witness file.
>
> A `provides` without `witness`, such as `rechunking`, has no witness. `buildc` holds no default path for a name.
>
> A `version` is the measured result for this capability, not a value to write by hand. A `provides` that carries a `version` must also name the `package` it was measured from. A `version` without `package` is refused.
>
> `buildc validate-image` checks the finished image for the witness of each name that the base or a component provides with a `witness`. `base-sig-probe` reads those witnesses when it measures a base, except the ones of a component that meets a base requirement or that the base imports.
>
> The witness of `luks-initramfs` is inside an archive. If a target declares it, then the build validates the initramfs with `lsinitrd`. If no target declares it, then the installer does not offer root encryption.
>
> Declare `luks-initramfs` in a custom base or component only if its initramfs unlocks LUKS. `buildc build` then proves that the binary is present before the installer offers it.
>
> Many enabled components may provide one capability. If one of them declares it `role="exclusive"`, then `buildc check` refuses a second provider that builds into the same image. `buildc add component` asks whether to replace the first.
>
> A component with `role="fallback"` steps aside for the base and for any component of the image that is no fallback. The place where the image lists that component does not matter. If two fallbacks provide one capability, then the first one in build order builds. A provider that the fallback itself lists does not count.
>
> A component with more than one fallback capability steps aside only if each of them has another provider. The components that it lists still build. `buildc why` and the plan name the skipped component and the provider that took its place.
>
> A capability name is lowercase letters, digits and dashes, and starts with a letter. The generated graph writes the name unquoted into a mermaid label and a markdown table cell.

<a id="provides-name"></a>

### `<name>` (optional, repeatable)

One capability in a `provides` block, which the node name names.

```kdl
provides {
    "ssh" witness="/usr/sbin/sshd"
}
```

| Property | Accepts | Description |
| --- | --- | --- |
| `witness=` (optional) | *string* | The absolute path in the finished image that witnesses the capability. Without it, nothing witnesses the capability. The build checks the path at the end of the component's layer. It checks the path again at the end of each later component that runs a script or a fragment. If a later component removes the file, then the build stops and names that component. If the component ships a finalize hook, then the build checks the path only after the finalize hooks. If any component in the image `removes` the capability, then the build checks the path only once. A `tail` fragment runs after every witness check. |
| `build-only=` (optional) | *boolean* | Whether the `witness` exists only while the build runs. |
| `role=` (optional) | `exclusive` or `fallback` | What the component does if another component provides the capability too. With `"fallback"`, it builds only if nothing else in the image provides the capability. With `"exclusive"`, `buildc check` refuses a second provider. Without `role`, both components build. |
| `version=` (optional) | *string* | The version that the base probe or the build measured for this capability. |
| `package=` (optional) | *string* | The package whose version measures this capability. |

<a id="requires"></a>

## `requires` (optional, repeatable)

A name is one or more lowercase segments joined by `/`. Each segment starts with a lowercase letter. `buildc check` fails when nothing in the image provides the name.

```kdl
requires "libostree" min="2025.3"
```

Accepts: *list of strings*, or {&nbsp;[one name per line](#requires-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `min=` (optional) | *string* | The lowest version of the capability that satisfies this requirement. |
| `prefer=` (optional) | *string* | The component that should provide this capability. |

<a id="requires-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#requires-name) (optional,&nbsp;repeatable) |  | One capability in a `requires` block, which the node name names. |

> [!NOTE]
> A `min` is opt-in. A requirement without one is satisfied by any provider. A versioned requirement needs a provider that names the `package` whose version measures the capability.
>
> A pinned base is checked before a build. It is refused when its recorded version is below the minimum and when it records no version. A moving base is measured in the build before the first component layer runs. The build stops when the measured version is below the minimum.
>
> A component's own version is measured after its layer. `buildc validate-image` checks the floor on it.

<a id="requires-name"></a>

### `<name>` (optional, repeatable)

One capability in a `requires` block, which the node name names.

```kdl
requires {
    "libostree" min="2025.3"
}
```

| Property | Accepts | Description |
| --- | --- | --- |
| `min=` (optional) | *string* | The lowest version of the capability that satisfies this requirement. |
| `prefer=` (optional) | *string* | The component that should provide this capability. |

<a id="repo-script"></a>

## `repo-script` (optional, repeatable)

The path is relative to the component directory and the component or one of its variants ships it. Declarations of one phase apply in the order that the manifest writes them. A gate can hold this node.

```kdl
repo-script "deb/repo.sh"
```

Accepts: *string*

<a id="packages-script"></a>

## `packages-script` (optional, repeatable)

The path is relative to the component directory and the component or one of its variants ships it. Declarations of one phase apply in the order that the manifest writes them. A gate can hold this node.

```kdl
packages-script "extra/packages.sh"
```

Accepts: *string*

<a id="script"></a>

## `script` (optional, repeatable)

The path is relative to the component directory and the component or one of its variants ships it. Declarations of one phase apply in the order that the manifest writes them. A gate can hold this node.

```kdl
script "rpm/component.sh"
```

Accepts: *string*

<a id="files"></a>

## `files` (optional, repeatable)

The path is relative to the component directory and the component or one of its variants ships it. Declarations of one phase apply in the order that the manifest writes them. A gate can hold this node.

```kdl
files "rpm/files"
```

Accepts: *string*

<a id="finalize-script"></a>

## `finalize-script` (optional, repeatable)

The path is relative to the component directory and the component or one of its variants ships it. Declarations of one phase apply in the order that the manifest writes them. A gate can hold this node.

```kdl
finalize-script "fedora/finalize.sh"
```

Accepts: *string*

<a id="after"></a>

## `after` (optional, repeatable)

The name orders the build only when something in the image provides it. A name with no provider is allowed and adds no order.

```kdl
after "vfio"
```

Accepts: *list of strings*, or {&nbsp;[one name per line](#after-fields)&nbsp;}

<a id="after-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#after-name) (optional,&nbsp;repeatable) |  | One capability in the block, which the node name names. |

<a id="after-name"></a>

### `<name>` (optional, repeatable)

One capability in the block, which the node name names.

```kdl
after {
    "kernel-devel"
}
```

<a id="removes"></a>

## `removes` (optional, repeatable)

A name is one or more lowercase segments joined by `/`. Each segment starts with a lowercase letter. `buildc check` reports a name that the base and the other enabled components do not provide.

```kdl
removes "bootupctl"
```

Accepts: *list of strings*, or {&nbsp;[one name per line](#removes-fields)&nbsp;}

<a id="removes-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#after-name) (optional,&nbsp;repeatable) |  | One capability in the block, which the node name names. |

<a id="overrides"></a>

## `overrides` (optional, repeatable)

The path is absolute, and it must name a file that an earlier component ships. `buildc check` reports an override that replaces nothing, so one cannot outlive the collision it was added for.

```kdl
overrides "/etc/containers/policy.json"
```

Accepts: *list of strings*

<a id="mode"></a>

## `mode` (optional, unique)

The path must name a regular file that the component ships under `files/`, and the mode is an octal number up to `07777`. A `fragment` with `standard-layer #false` refuses the mode, because the fragment replaces the layer that would apply it.

```kdl
mode "/etc/audit/rules.d/audit.rules" "0600"
```

Accepts: *path*, then *octal mode*

<a id="key"></a>

## `key` (optional, unique)

A complete block provides the `<kind>-key` capability and ships the public half as a witness. The public file must exist under `keys/public/` at the path that `public` names.

```kdl
key "secureboot" {
    generator "openssl" profile="module-signing"
    public "/usr/share/secureboot/sb_cert.der" format="der"
    private "MOK.priv"
}
```

Accepts: *string*, then {&nbsp;[fields](#key-fields)&nbsp;}

<a id="key-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`generator`](#key-generator) (required) | `cosign` or `openssl` or `ssh-keygen` | The generator that writes this key. |
| [`public`](#key-public) (required) | *string* | Where the public half ships, which witnesses the `<kind>-key` capability of this component. |
| [`private`](#key-private) (required) | *string* | The filename that the private half takes under `keys/private/`. |

<a id="key-generator"></a>

### `generator` (required)

`openssl` needs a `profile`, and `bits` is its RSA key size. `cosign` and `ssh-keygen` take no profile.

```kdl
key "secureboot" {
    generator "openssl" profile="module-signing"
}
```

Accepts: `cosign` or `openssl` or `ssh-keygen`

| Property | Accepts | Description |
| --- | --- | --- |
| `profile=` (optional) | `module-signing` or `pcr-signing` or `tls-ca` | The purpose that the generator serves, if the generator has more than one purpose. |
| `bits=` (optional) | *number* from 2048 to 16384 | The RSA key size, which is 4096 by default. |

<a id="key-public"></a>

### `public` (required)

The path is absolute and holds no `..` segment. The public file must exist under `keys/public/`, and a `pcr-signing` key takes PEM alone.

```kdl
key "secureboot" {
    public "/usr/share/secureboot/sb_cert.der" format="der"
}
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `format=` (optional) | `pem` or `der` | The format of the public half, which is PEM by default. |

<a id="key-private"></a>

### `private` (required)

The value is a plain filename, so it carries no `/` and does not start with a dot. The scaffolded `.gitignore` keeps `keys/private/` out of the repository.

```kdl
key "secureboot" {
    private "MOK.priv"
}
```

Accepts: *string*

<a id="secret"></a>

## `secret` (optional, repeatable)

Each name is the ID of a BuildKit secret that the component layer mounts at `/run/secrets/<name>`. The value comes from the build command, and a secret the build does not supply is not an error.

```kdl
secret "mok_privkey"
```

Accepts: *list of strings*

<a id="arg"></a>

## `arg` (optional, repeatable)

Each name becomes an environment variable in the component's layer script. The value comes from a build argument, and the manifest does not hold it.

```kdl
arg "KERNEL"
```

Accepts: *list of strings*

<a id="helpers"></a>

## `helpers` (optional, repeatable)

The path is relative to the component directory and the file must exist there. The basename is the mount name. Two enabled components therefore cannot share a basename.

```kdl
helpers "lib/packages.helper.sh"
```

Accepts: *list of strings*

<a id="allow-verify"></a>

## `allow-verify` (optional, repeatable)

The class must be one that `buildc validate-image` reports, and the same class on the same unit is accepted once.

```kdl
allow-verify "man-page-missing" unit="plasmalogin.service"
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `unit=` (optional) | *string* | The unit the exception applies to. |

<a id="refuses"></a>

## `refuses` (optional, unique)

The `because` reason states why the rule stays unsatisfied, and a refusal without one is reported. The same rule may be refused once in a component.

```kdl
refuses "grub2_nousb_argument" because="it removes the keyboard"
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `because=` (optional) | *string* | Why the component leaves the rule unsatisfied. |

> [!NOTE]
> Remediation does not set a refused rule. If the image's `conforms` holds `allow-remediation` for the rule, then remediation can set it.

<a id="collects"></a>

## `collects` (optional, repeatable)

The filename is claimed once across the image, and `into` must be an absolute path. `buildc check` reports a shipped file that no enabled collector claims.

```kdl
collects "flatpaks.list" into="/usr/share/flatpak-defaults/apps.list" priority=500
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `into=` (optional) | *string* | The absolute path that receives the assembled file. |
| `priority=` (optional) | *number* from 0 to 9999 | The position of a contribution that declares no priority. |

> [!NOTE]
> The build stages each contribution as `<into>.d/NNNN-<component>.part`. The finalize phase assembles the parts in that order, so the build order of the contributors does not change the assembled file.
>
> A component ships at most one copy of a collected file. The copy in the selected variant wins over the copy at the component root.

<a id="contributes"></a>

## `contributes` (optional, repeatable)

A file that this component ships for another component to collect.

```kdl
contributes "flatpaks.list"
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `priority=` (optional) | *number* from 0 to 9999 | The position that this file takes in the assembled file. |

<a id="fragment"></a>

## `fragment` (optional)

Shipping `Containerfile.inc` is what adds a fragment, so a component that ships none is refused. A `fragment` with `standard-layer #false` refuses `position`, because the fragment is then the whole layer.

```kdl
fragment position="after"
```

| Property | Accepts | Description |
| --- | --- | --- |
| `position=` (optional) | `before` or `after` or `tail` | Where the fragment goes. `before`, the default, puts it above the generated block. `after` puts it below the block. `tail` puts it below the finalize layer, where the lineage stage has ended and can be named. If the component ships no finalize hook, then a witness of an `after` component is checked after the fragment, and a witness of a `tail` component is checked at the end of its own layer. |
| `standard-layer=` (optional) | *boolean* | Whether the build emits the generated block. |

> [!NOTE]
> The build places the fragment verbatim and replaces `@COMPONENT@` with `/generated/<image>/components/<dir>`, the component's resolved directory in the build context. A `COPY --from=ctx` reaches a file that the component ships through that path.
>
> Every `RUN` bind-mounts over `/etc/hostname`, `/etc/hosts` and `/etc/resolv.conf`. A fragment writes those three files with a `COPY --from=ctx`.

<a id="option"></a>

## `option` (optional, unique)

The type decides the value the layer reads, and `buildc check` refuses a default that does not match it. A string value may hold none of `"`, `\`, `$`, a backtick or a newline, and a list value may hold no whitespace, because values reach the layer through a `RUN` env prefix.

```kdl
option "version" type="string" {
    default "128.0"
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#option-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `type=` (required) | `string` or `bool` or `list` | The type of the value. A `string` arrives verbatim, a `bool` arrives as `1` or `0`, and a `list` arrives as a bash array of its strings. |
| `optional=` (optional) | *boolean* | The option holds no value unless a setting or a flag gives one. An optional option declares no `default`. A `bool` option is never optional. |

<a id="option-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#option-description) (optional) | *string* | What the option does. |
| [`default`](#option-default) (optional) | *list of strings* | The value that the component builds with if no image sets one. A string default may read `{image-id}` alone. `buildc generate` writes the id in place of the `{image-id}` reference. |
| [`choices`](#option-choices) (optional) | *list of strings* | The values that the option accepts. |
| [`renovate`](#option-renovate) (optional) |  | What keeps the value of a `version` option current. |

> [!NOTE]
> Every declared option with a value reaches the layer of its component as `OPT_<NAME>`. `<NAME>` is the option name in upper case, and each dash becomes an underscore. A `finalize.sh` hook reads only its own component's options.
>
> A default reaches the layer too. `component.sh` reads an option with a default without testing whether it is set.
>
> An option without a value reaches the layer as no variable. The layer runs under `set -u` and a bare read of a missing variable stops the build. `component.sh` tests the variable with `[[ -v OPT_<NAME> ]]` or reads it as `${OPT_<NAME>-}`.
>
> A `string` option's value fills each `{<name>}` that names it in a `packages` or `package-groups` argument, as `packages "firefox={version}"` does. A `{<name>}` that names a `bool` or a `list` option, or no option, fails `buildc check`. So does a `{<name>}` that reads an option without a value.

<a id="option-description"></a>

### `description` (optional)

What the option does.

```kdl
option "version" type="string" {
    description "The Firefox release to install"
}
```

Accepts: *string*

<a id="option-default"></a>

### `default` (optional)

The value that the component builds with if no image sets one. A string default may read `{image-id}` alone. `buildc generate` writes the id in place of the `{image-id}` reference.

```kdl
option "version" type="string" {
    default "128.0"
}
```

Accepts: *list of strings*

<a id="option-choices"></a>

### `choices` (optional)

`buildc check` refuses a default, a variant's value or an image's value outside the list. A `list` option checks each of its values. A `bool` option takes no `choices`.

```kdl
option "version" type="string" {
    choices "stable" "beta"
}
```

Accepts: *list of strings*

<a id="option-renovate"></a>

### `renovate` (optional)

The block names the Renovate datasource and the dependency name that the datasource knows. Only an option named `version` of type `string` may carry it, because that is the value Renovate rewrites.

```kdl
option "version" type="string" {
    renovate datasource="repology" depName="fedora_rawhide/firefox"
}
```

| Property | Accepts | Description |
| --- | --- | --- |
| `datasource=` (required) | *string* | The Renovate datasource that publishes the versions. |
| `depName=` (required) | *string* | The name that the datasource knows the software by. |
| `extractVersion=` (optional) | *string* | The pattern that extracts the version from what the datasource reports. |

<a id="variant"></a>

## `variant` (optional, unique)

An image selects the variant by name with `variant=` on the component entry. Every option that a `set` child names must be declared in the same manifest, and a variant name may appear once.

```kdl
variant "wine-only"
```

Accepts: *string*, then optionally {&nbsp;[fields](#variant-fields)&nbsp;}

<a id="variant-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`description`](#variant-description) (optional) | *string* | What the variant is for. |
| [`set`](#variant-set) (optional,&nbsp;repeatable) | *option name*, then *its value* | One option that this variant sets, where the option value follows the option name. A string value may read `{image-id}` alone. |

> [!NOTE]
> An image can still set an option on an entry that selects a variant. The option that the image sets wins.

<a id="variant-description"></a>

### `description` (optional)

What the variant is for.

```kdl
variant "wine-only" {
    description "Skip the metadata and .NET payloads"
}
```

Accepts: *string*

<a id="variant-set"></a>

### `set` (optional, repeatable)

One option that this variant sets, where the option value follows the option name. A string value may read `{image-id}` alone.

```kdl
variant "wine-only" {
    set "dotnet" #false
}
```

Accepts: *option name*, then *its value*

<a id="default-variant"></a>

## `default-variant` (optional)

A component that declares variants names exactly one default. An entry that writes no `variant=` takes it, and the name must be a declared variant.

```kdl
default-variant "lean"
```

Accepts: *string*

<a id="asset"></a>

## `asset` (optional, unique)

The name becomes the `ASSET_<NAME>` prefix of the environment that the component layer reads. It takes lowercase letters, digits and dashes, and one component may hold one asset of each name.

```kdl
asset "starship" {
    pin {
        renovate datasource="github-tags" depName="owner/repo"
        version "v1.0.0"
        url "https://github.com/owner/repo/archive/refs/tags/{version}.tar.gz"
        sha256 "b7c232b0e8249d8e55a40beb79c5c43a7d370f3f9408bd215deb0170daeaadf3"
    }
}
```

Accepts: *string*, then {&nbsp;[fields](#asset-fields)&nbsp;}

The layer of the component gets three variables, where `<NAME>` is the asset name in upper case with each dash turned into an underscore:

- `ASSET_<NAME>_VERSION`;
- `ASSET_<NAME>_URL`, with `{version}` already expanded, so no shell code builds a URL;
- `ASSET_<NAME>_SHA256`.

<a id="asset-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`pin`](#asset-pin) (optional) | {&nbsp;[fields](#asset-pin-fields)&nbsp;} | Where content comes from, which version it is, what verifies it, and what keeps the version current. |

<a id="asset-pin"></a>

### `pin` (optional)

A pin fixes where a download comes from and which version it is, and says how the version stays current. `buildc` verifies each download against the pinned hash, so a changed upstream file is caught.

```kdl
asset "starship" {
    pin {
        renovate datasource="github-tags" depName="owner/repo"
        version "v1.0.0"
        url "https://github.com/owner/repo/archive/refs/tags/{version}.tar.gz"
        sha256 "b7c232b0e8249d8e55a40beb79c5c43a7d370f3f9408bd215deb0170daeaadf3"
    }
}
```

Accepts: {&nbsp;[fields](#asset-pin-fields)&nbsp;}

A pin holds exactly one of these, so every pin says how it stays current:

- `renovate`, if Renovate keeps the version current;
- `manual`, if nothing tracks the pin.

<a id="asset-pin-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`renovate`](#asset-pin-renovate) (optional) |  | The Renovate custom manager that keeps `version` current. |
| [`manual`](#asset-pin-manual) (optional) | *string* | Why nothing tracks this pin. |
| [`version`](#asset-pin-version) (required) | *string* | The version, tag or commit that `url` expands and Renovate rewrites. |
| [`url`](#asset-pin-url) (required) | *string* | Where the content comes from. |
| [`sha256`](#asset-pin-sha256) (optional) | *string* | The hash the fetched content must match. |

> [!NOTE]
> An `asset` holds a `pin`. A library in `libraries` declares its own `version`.
>
> A base reference holds no `pin`. Its image reference holds the location and the version, and `signed` records whether the base publishes a cosign signature. A base's `scap-content` holds a `pin`, whose `sha256` is the hash of the datastream file itself.
>
> Renovate matches `renovate` together with the line directly below it. Put `version` on that line.

<a id="asset-pin-renovate"></a>

#### `renovate` (optional)

The Renovate custom manager that keeps `version` current.

```kdl
asset "starship" {
    pin {
        renovate datasource="github-tags" depName="owner/repo"
    }
}
```

| Property | Accepts | Description |
| --- | --- | --- |
| `datasource=` (required) | `github-releases` or `github-tags` or `git-refs` | The Renovate datasource that tracks the pin. |
| `depName=` (required) | *string* | The name the datasource knows the dependency by. |
| `extractVersion=` (optional) | *string* | The pattern that extracts the version from a tag. |

<a id="asset-pin-manual"></a>

#### `manual` (optional)

Why nothing tracks this pin.

```kdl
asset "starship" {
    pin {
        manual "upstream publishes no releases"
    }
}
```

Accepts: *string*

<a id="asset-pin-version"></a>

#### `version` (required)

The version, tag or commit that `url` expands and Renovate rewrites.

```kdl
asset "starship" {
    pin {
        version "v1.0.0"
    }
}
```

Accepts: *string*

<a id="asset-pin-url"></a>

#### `url` (required)

Where the content comes from.

```kdl
asset "starship" {
    pin {
        url "https://github.com/owner/repo/archive/refs/tags/{version}.tar.gz"
    }
}
```

Accepts: *string*

<a id="asset-pin-sha256"></a>

#### `sha256` (optional)

The hash the fetched content must match.

```kdl
asset "starship" {
    pin {
        sha256 "b7c232b0e8249d8e55a40beb79c5c43a7d370f3f9408bd215deb0170daeaadf3"
    }
}
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `from=` (optional) | `asset` or `sidecar` or `manual` | Where the hash is refreshed from. `asset`, the default, hashes the payload itself. `sidecar` reads the `<url>.sha256` file that upstream publishes. `manual` means nothing recomputes the hash. |

> [!NOTE]
> If a pin names a download and no `sha256`, then `buildc check` reports an error. A pin whose `url` is a Git repository is cloned at its `version` and declares none.

<a id="permissions"></a>

## `permissions` (optional)

Each child is one build step, and its block holds what that step needs. The package step needs no declaration, because `packages` or a repo file already declares it.

```kdl
permissions {
    scripts {
        network #true
    }
}
```

Accepts: {&nbsp;[fields](#permissions-fields)&nbsp;}

<a id="permissions-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`scripts`](#permissions-scripts) (optional) | {&nbsp;[fields](#permissions-scripts-fields)&nbsp;} | What the script step of this component needs. |

<a id="permissions-scripts"></a>

### `scripts` (optional)

What the script step of this component needs.

```kdl
permissions {
    scripts {
        network #true
    }
}
```

Accepts: {&nbsp;[fields](#permissions-scripts-fields)&nbsp;}

<a id="permissions-scripts-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`network`](#permissions-scripts-network) (optional) | *boolean* | Whether the script step reaches the network. |

<a id="permissions-scripts-network"></a>

#### `network` (optional)

Only a `strict` script rule in `buildc.kdl` reads the value.

```kdl
permissions {
    scripts {
        network #true
    }
}
```

Accepts: *boolean*

<a id="packages"></a>

## `packages` (optional, repeatable)

A package name is a literal, or a string option reference that resolves to one. The resolved name takes letters, digits and `. _ + : -`, with at most one `=` before a version. The layer sources `/ctx/lib/packages.helper.sh` and calls its `install_packages` once for each batch. The build environment ships that file through `helpers`.

```kdl
packages "htop" "tmux"
```

Accepts: *list of strings*, or {&nbsp;[one name per line](#packages-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `enablerepo=` (optional) | *string* | A repository that is enabled for this install only. The image needs an enabled component that provides `build-environment/enablerepo`. |

<a id="packages-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#packages-name) (optional,&nbsp;repeatable) |  | One name in the block, which the node name names. |

<a id="packages-name"></a>

### `<name>` (optional, repeatable)

One name in the block, which the node name names.

```kdl
packages {
    "htop"
}
```

<a id="package-groups"></a>

## `package-groups` (optional, repeatable)

The image needs an enabled component that provides `build-environment/package-groups`. The layer calls `install_groups` from `/ctx/lib/packages.helper.sh` once for each batch.

```kdl
package-groups "kde-desktop"
```

Accepts: *list of strings*, or {&nbsp;[one name per line](#package-groups-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `enablerepo=` (optional) | *string* | A repository that is enabled for this install only. |

<a id="package-groups-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#packages-name) (optional,&nbsp;repeatable) |  | One name in the block, which the node name names. |

<a id="satisfies"></a>

## `satisfies` (optional)

Each child is one benchmark, and the child node name is the benchmark. Its string arguments are rule IDs, and a benchmark with none is refused.

```kdl
satisfies
```

Accepts: optionally {&nbsp;[fields](#satisfies-fields)&nbsp;}

`buildc generate` writes every claim into `generated/plan.json`. The compliance job in `.github/workflows/image-build.yml` then:

- resolves each number to an XCCDF rule ID through the SSG datastream;
- scans the pushed image and compares each claim with the scan result;
- reports a number that maps to no rule as a failed declaration;
- reports a rule that the image fails as a false claim;
- reports a failed rule as a composition failure, if the overlay of another component owns the final copy of a file that this component ships. `plan.json` carries `overlay_overridden` for that case;
- skips a target whose components declare nothing, and says so;
- reads `.components[]` only and never `.skipped[]`, because a skipped component adds no layer.

<a id="satisfies-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`<name>`](#satisfies-name) (optional,&nbsp;unique) | *list of strings* | One benchmark, which the node name names, with the rule numbers that it covers. The set of benchmarks is open. |

<a id="satisfies-name"></a>

### `<name>` (optional, unique)

One benchmark, which the node name names, with the rule numbers that it covers. The set of benchmarks is open.

```kdl
satisfies {
    stig "RHEL-09-232010"
}
```

Accepts: *list of strings*

<a id="on"></a>

## `on` (optional, repeatable)

A capability is present for a component when the base, a component that the base imports or a component earlier in build order provides it. A component that builds between that provider and the gated component and removes the capability makes the capability absent. `on "x" "y"` applies when one of the named capabilities is present. `on absent="x"` applies when `x` is absent. Every gate is read. A bad declaration is therefore reported even where the gate does not apply.

```kdl
on "docker"
```

Accepts: optionally a *list of strings*, then optionally {&nbsp;[fields](#on-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `absent=` (optional) | *string* | The capability whose absence applies the gate. |

<a id="on-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`packages`](#packages) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#packages-fields)&nbsp;} | The packages that this component installs. |
| [`package-groups`](#package-groups) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#package-groups-fields)&nbsp;} | The package groups that this component installs. |
| [`requires`](#requires) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#requires-fields)&nbsp;} | The node names a capability that a component of the image must provide. It also orders the build. |
| [`after`](#after) (optional,&nbsp;repeatable) | *list of strings*, or {&nbsp;[one name per line](#after-fields)&nbsp;} | A capability that this component builds after. The component does not require it. |
| [`satisfies`](#satisfies) (optional) | optionally {&nbsp;[fields](#satisfies-fields)&nbsp;} | An audit declaration of the benchmarks and rules that this component claims to harden. `buildc` records the claim and certifies nothing, and the scan checks it after the build. |
| [`repo-script`](#repo-script) (optional,&nbsp;repeatable) | *string* | A repository script beyond the root `repo.sh`. It runs before the packages install. |
| [`packages-script`](#packages-script) (optional,&nbsp;repeatable) | *string* | A script beyond the root `packages.sh`. It runs after the declared packages install. |
| [`script`](#script) (optional,&nbsp;repeatable) | *string* | A script beyond the root `component.sh`. It runs in the component's layer. |
| [`files`](#files) (optional,&nbsp;repeatable) | *string* | A file tree beyond the root `files/`. The layer copies it onto the image after the root tree. |
| [`finalize-script`](#finalize-script) (optional,&nbsp;repeatable) | *string* | A finalize hook beyond the root `finalize.sh`. |
| [`<name>`](#name) (optional,&nbsp;repeatable) |  | A node whose name is a component path. |

> [!NOTE]
> A declaration outside a gate applies wherever the component builds. A declaration inside a gate applies where the gate does.
>
> `provides` stays outside a gate. A gate never changes what the component provides.
>
> A gate reads the capabilities present before the component builds. A provider that the component brings in through its own imports never settles one of its gates. A capability that a later component provides is absent.
>
> `buildc` settles every gate when it composes the image. The build holds only the declarations that apply.

<a id="base"></a>

## `base` (optional)

The reference may carry a `{option}` placeholder and only a string option may fill it. A component with this node provides `base-image`. A second base in one image is therefore refused. A component that derives from a published image records the image's `digest=`, `signed=`, `key=`, `key-sha256=`, `identity=` and `issuer=` on this node. Every other node of the component keeps its meaning. The component's layer builds right after the base image and before every other component.

```kdl
base "quay.io/fedora/fedora-bootc:{version}"
```

Accepts: *string*, then optionally {&nbsp;[fields](#base-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `digest=` (optional) | *string* | The digest of the base image reference. |
| `signed=` (optional) | *boolean* | Whether the base image publishes a cosign signature. |
| `key=` (optional) | *string* | The repository path of the cosign public key that verifies the base. |
| `key-sha256=` (optional) | *string* | The sha256 that pins a local cosign public key's content. |
| `identity=` (optional) | *string* | The certificate identity that verifies a keyless signature of the base. |
| `issuer=` (optional) | *string* | The OIDC issuer of the certificate identity; it defaults to GitHub's. |

<a id="base-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`bootloader`](#base-bootloader) (optional) | *list of strings* | The bootloaders that an image on this base can install, with the default first. |
| [`scap-content`](#base-scap-content) (optional) | *string*, then optionally {&nbsp;[fields](#base-scap-content-fields)&nbsp;} | The SSG datastream file that remediates and measures an image on this base, and the pin it is fetched by. |
| [`filesystem`](#base-filesystem) (optional) | `xfs` or `ext4` or `btrfs` | The root filesystem that the installer formats. |
| [`composefs`](#base-composefs) (optional) | *boolean* | Whether the install seals the deployment. |
| [`generic-image`](#base-generic-image) (optional) | *boolean* | Whether the install skips the bootupd check. |
| [`admin-group`](#base-admin-group) (optional) | *string* | The group that the installer creates an administrator in. |

<a id="base-bootloader"></a>

### `bootloader` (optional)

Each name must be `grub2` or `systemd`, the two bootloaders the installer writes.

```kdl
base "quay.io/fedora/fedora-bootc:{version}" {
    bootloader "grub2"
}
```

Accepts: *list of strings*

<a id="base-scap-content"></a>

### `scap-content` (optional)

The value is a bare filename. The `pin` child states the `url` and the `sha256` that the fetched datastream must match.

```kdl
base "quay.io/fedora/fedora-bootc:{version}" {
    scap-content "ssg-fedora-ds.xml"
}
```

Accepts: *string*, then optionally {&nbsp;[fields](#base-scap-content-fields)&nbsp;}

<a id="base-scap-content-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`pin`](#asset-pin) (optional) | {&nbsp;[fields](#asset-pin-fields)&nbsp;} | Where content comes from, which version it is, what verifies it, and what keeps the version current. |

<a id="base-filesystem"></a>

### `filesystem` (optional)

The root filesystem that the installer formats.

```kdl
base "quay.io/fedora/fedora-bootc:{version}" {
    filesystem "btrfs"
}
```

Accepts: `xfs` or `ext4` or `btrfs`

<a id="base-composefs"></a>

### `composefs` (optional)

Whether the install seals the deployment.

```kdl
base "quay.io/fedora/fedora-bootc:{version}" {
    composefs #true
}
```

Accepts: *boolean*

<a id="base-generic-image"></a>

### `generic-image` (optional)

Whether the install skips the bootupd check.

```kdl
base "quay.io/fedora/fedora-bootc:{version}" {
    generic-image #false
}
```

Accepts: *boolean*

<a id="base-admin-group"></a>

### `admin-group` (optional)

The group that the installer creates an administrator in.

```kdl
base "quay.io/fedora/fedora-bootc:{version}" {
    admin-group "wheel"
}
```

Accepts: *string*

<a id="name"></a>

## `<name>` (optional, repeatable)

A node takes no argument. Its name is one or more component path segments joined by dots. A segment takes lowercase letters, digits and dashes, starts with a letter, and allows one `@<tag>` on the last segment. `parent.child` is the short form of `parent { child }`. Each segment lists the component at its path. A folder with no component of its own lists nothing. A quoted name with a slash is the explicit path form: `"/os-release"` reads from the library root and `"../component2"` steps from the current context. Every other setting is a child node. A child with an argument sets an option of the component. The option value may read `{image-id}` and `{base-url}`.

```kdl
desktop-environment
```

| Property | Accepts | Description |
| --- | --- | --- |
| `variant=` (optional) | *string* | The variant of the component that this path builds. |
| `library=` (optional) | *string* | The library that holds this path and every path below it. The value is a library name or the library's `https://` source. The library must be one that this repository's `buildc.kdl` declares. |
| `pin=` (optional) | *string* | The tag or full commit of a remote library that this path and every path below it read. |
| `digest=` (optional) | *string* | The digest of the base image reference. |
| `signed=` (optional) | *boolean* | Whether the base image publishes a cosign signature. |
| `key=` (optional) | *string* | The repository path of the cosign public key that verifies the base. |
| `key-sha256=` (optional) | *string* | The sha256 that pins a local cosign public key's content. |
| `identity=` (optional) | *string* | The certificate identity that verifies a keyless signature of the base. |
| `issuer=` (optional) | *string* | The OIDC issuer of the certificate identity; it defaults to GitHub's. |

> [!NOTE]
> In a manifest, a node inside an `on` block builds only where the gate applies.
>
> A node resolves in the directory of the component that writes it, then at the root of the library that holds the file. An image file at the repository root is in no library and reads the default library. buildc searches no other library. A component of another library needs `library=`. A node with `library=` reads the path as the file writes it, from the root of that library.
>
> `library=` and `pin=` on a dotted name belong to its first segment and every segment below inherits them. Every other property, the options and the block belong to the last segment.
>
> A name with a component body that no library holds is an inline component. If only another library holds the name, then a node with a component body is an inline component and `buildc check` refuses any other node.
>
> A file in a library uses the library names that the library's own `buildc.kdl` declares. buildc matches the source of that library to a library that this repository declares. A checkout whose `buildc.kdl` has that source as its `base-url` matches if no declared source does. `buildc check` refuses a library that this repository does not declare.
>
> If two components list one path from different libraries, then the listing nearer the build chooses the library. A listing is nearer if its component lists the other component directly or through other components. `buildc check` refuses the two listings if neither component lists the other.
>
> A build component's body tree starts at the library root. A library component's tree starts at its own path. An inline component has no library path and its key is the node path from the containing body.
>
> A dot always separates segments. A component directory name therefore may not contain a dot.
>
> A `{option}` segment reads a string option of the component that lists it, after the merged values.
>
> A component that another component defines inline must have no manifest file. `buildc check` refuses the pair and names both.
>
> `library=` and `pin=` hold for every path below the segment that sets them.
>
> `pin=` reads the component's own directory at the pin, and the paths that the component lists read at the library `version`. `buildc check` refuses `pin=` on a component of a local library and a pin that is neither a tag nor a full 40-character commit.
>
> If two components pin one path, then the pin of the component that lists the other wins.
>
> If two components set one option of a path, then the value of the component that lists the other wins. A list value appends to the value that it inherits, and the default is part of that value.
>
> A `remove` child of a list value takes a value out of what the list inherits, as in `flatpaks "a" { remove "b" }`. `buildc check` refuses a `remove` of a value that the list does not hold.
>
> `buildc check` refuses two components that set different values if neither component lists the other. `buildc why` reports each value that each component applies.
>
> The base is the component that declares `base`. A source-composed image lists it as a segment, and a base-derived component is the build's own component. Only a base entry takes `digest=`, `signed=`, `key=`, `key-sha256=`, `identity=` and `issuer=`.
>
> `key=` names a cosign public key at a repository path. `identity=` names a keyless certificate identity, and `issuer=` defaults to GitHub's OIDC issuer. Either one verifies the base's signature, and each needs `signed=#true`.
>
> `buildc add component` adds a reference to a library component. `buildc copy component` copies one into a local library and records where it came from in that library's `origins.kdl`.
