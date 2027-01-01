<a id="buildc.lock.kdl"></a>

# `buildc.lock.kdl`

Location: The root of the repository.

`buildc update` moves each unpinned remote component to the commit of its library `version` and records the commit. `buildc generate` records an entry that is missing and moves no entry. Every other command reads a remote component at the commit its entry records. If the cache lacks that commit, as in a new clone, then the command fetches it.

```kdl
build "build-name" {
    component "hardware/nvidia/cuda" library="stable" source="https://github.com/buildc-org/library" pin="v2" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…"
}
plugin "plugin-name" library="buildc" source="https://github.com/buildc-org/library" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…"
```

| Field | Accepts | Description |
| --- | --- | --- |
| [`build`](#build) (required,&nbsp;unique) | *string*, then {&nbsp;[fields](#build-fields)&nbsp;} | The remote components of one build. |
| [`plugin`](#plugin) (required,&nbsp;unique) | *string*, then optionally {&nbsp;[fields](#plugin-fields)&nbsp;} | One plugin from a remote library, or one local plugin that names an image by its tag. The lock names a backend from another library by its path under the plugin, as `disk/bootc-anywhere`. |

> [!NOTE]
> The user does not edit the file. `buildc update` and `buildc generate` rewrite it from the builds.
>
> If a component's content at its commit no longer matches its entry, then every command that reads the build refuses it.
>
> A component that `pin=` names at a commit stays at that commit. `buildc update` reads a tag that `pin=` names again, and every other command reads the commit its entry records.
>
> An entry recorded under another `pin=` does not apply, so the component counts as unlocked until `buildc generate` records it.
>
> If a library's remote does not answer, then `buildc update` keeps the commit that the cache holds and says so.
>
> A component of a local library has no entry, because the user edits it in place.
>
> A plugin entry applies to every build. Its `image` entries name the images that the plugin and its enabled children run.
>
> `buildc update` resolves each image tag again and moves its digest when the tag has moved. `buildc generate` resolves only a tag that the lock does not record. An image that `plugin.kdl` names by its digest keeps that digest.
>
> If `buildc update` moves a remote plugin that asks for access outside its `access` list, then `buildc update` asks the user to agree before writing the lock. Without a terminal, `--agree` agrees. Without it, `buildc update --all` keeps that plugin at its entry and moves the rest. `buildc update plugin` then refuses and changes nothing.
>
> `buildc generate` records a missing remote plugin entry with no `access` list. A remote plugin runs no hook and no command while its `access` list lacks an entry that its manifest asks for.
>
> A local plugin has an entry only when it names an image by its tag. The entry holds no commit, content or access because the user edits a local plugin in place.

<a id="build"></a>

## `build` (required, unique)

The remote components of one build.

```kdl
build "build-name" {
    component "hardware/nvidia/cuda" library="stable" source="https://github.com/buildc-org/library" pin="v2" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…"
}
```

Accepts: *string*, then {&nbsp;[fields](#build-fields)&nbsp;}

<a id="build-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`component`](#build-component) (required,&nbsp;unique) | *string* | One remote component that the build reads, by its path in its library. |

<a id="build-component"></a>

### `component` (required, unique)

One remote component that the build reads, by its path in its library.

```kdl
build "build-name" {
    component "hardware/nvidia/cuda" library="stable" source="https://github.com/buildc-org/library" pin="v2" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…"
}
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `library=` (required) | *string* | The library the build reads the component from, as `libraries` in `buildc.kdl` names it. |
| `source=` (required) | *string* | The Git repository that holds the component. |
| `pin=` (optional) | *string* | The `pin=` that the build's tree sets on the component. The entry applies only while the tree sets this pin. |
| `commit=` (required) | *string* | The commit the build reads the component at. |
| `content=` (required) | *string* | The hash of the component directory at that commit. |

<a id="plugin"></a>

## `plugin` (required, unique)

One plugin from a remote library, or one local plugin that names an image by its tag. The lock names a backend from another library by its path under the plugin, as `disk/bootc-anywhere`.

```kdl
plugin "plugin-name" library="buildc" source="https://github.com/buildc-org/library" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…"
```

Accepts: *string*, then optionally {&nbsp;[fields](#plugin-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `library=` (optional) | *string* | The library that holds the plugin, as `libraries` in `buildc.kdl` names it. A plugin in the plugins folder of the repository has none. |
| `source=` (optional) | *string* | The Git repository that holds a remote plugin. |
| `commit=` (optional) | *string* | The commit that a remote plugin is read at. |
| `content=` (optional) | *string* | The hash of a remote plugin's directory at that commit, child plugins included. |

<a id="plugin-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`image`](#plugin-image) (optional,&nbsp;repeatable) | *string* | One image that the plugin or an enabled child runs. |
| [`access`](#plugin-access) (optional) | *list of strings* | The access of a remote plugin that the user agreed to. |

<a id="plugin-image"></a>

### `image` (optional, repeatable)

One image that the plugin or an enabled child runs.

```kdl
plugin "plugin-name" library="buildc" source="https://github.com/buildc-org/library" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…" {
    image "ghcr.io/example/tool:1" digest="sha256:…"
}
```

Accepts: *string*

| Property | Accepts | Description |
| --- | --- | --- |
| `digest=` (optional) | *string* | The digest that the tag named when buildc last resolved it. Every run uses this digest. |

<a id="plugin-access"></a>

### `access` (optional)

A child's entry starts with the child's name.

```kdl
plugin "plugin-name" library="buildc" source="https://github.com/buildc-org/library" commit="0123456789abcdef0123456789abcdef01234567" content="sha256:…" {
    access "writes out/" "kvm" "child: root"
}
```

Accepts: *list of strings*
