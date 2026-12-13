<a id="config.kdl"></a>

# `config.kdl`

Location: `$XDG_CONFIG_HOME/buildc/config.kdl`, or `~/.config/buildc/config.kdl` when `XDG_CONFIG_HOME` is unset or empty. No repository holds it.

The file holds what belongs to the machine and not to a repository. Every repository on the machine reads it.

```kdl
container "docker"
```

| Field | Accepts | Description |
| --- | --- | --- |
| [`container`](#container) (optional) | `podman` or `docker` | The container tool that runs plugins. |

<a id="container"></a>

## `container` (optional)

If the file names none, then buildc runs plugins with podman if podman is on `PATH` and with docker otherwise. `BUILDC_CONTAINER` overrides the file for one call.

```kdl
container "docker"
```

Accepts: `podman` or `docker`
