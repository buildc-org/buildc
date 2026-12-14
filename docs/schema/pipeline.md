<a id="pipeline.kdl"></a>

# `pipeline.kdl`

Location: `pipelines/<name>/pipeline.kdl` in a library, and `pipelines/<name>/<fragment>/pipeline.kdl` for a fragment. The `library` block in `buildc.kdl` can name another folder in place of `pipelines/`. A root file such as `nightly.pipeline.kdl` is a pipeline when the `pipelines` block names it as `"./nightly.pipeline"`.

A pipeline is a directory in the pipelines folder of a library, and `pipeline.kdl` is its manifest. A directory below it that holds its own `pipeline.kdl` is a fragment. A fragment adds steps to the pipeline when `buildc.kdl` names the fragment. A fragment in another library sits at the same path under the pipelines folder of that library. An executor plugin translates the ordered steps from `plan.json`.

```kdl
schema-version 1
description "Check, build, publish and promote each build"
```

| Field | Accepts | Description |
| --- | --- | --- |
| [`schema-version`](#schema-version) (required) | *number* | The schema release that this file is written against. |
| [`description`](#description) (optional) | *string* | One line that names the pipeline when `buildc set pipelines` lists it. |
| [`trigger`](#trigger) (optional) | {&nbsp;[fields](#trigger-fields)&nbsp;} | The events that start the pipeline. |
| [`requires`](#requires) (optional,&nbsp;repeatable) | *list of strings* | Capabilities that the pipeline or the fragment needs as a whole. |
| [`provides`](#provides) (optional,&nbsp;repeatable) | *list of strings* | Capabilities that every step of this file provides. |
| [`after`](#after) (optional,&nbsp;repeatable) | *list of strings* | Capabilities whose steps run before every step of this file. A capability that no step provides adds no order. |
| [`step`](#step) (optional,&nbsp;unique) | *string*, then {&nbsp;[fields](#step-fields)&nbsp;} | One `buildc` command that the pipeline runs. |
| [`<name>`](#name) (optional,&nbsp;repeatable) |  | Another pipeline, named by its directory, whose steps join this one. |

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

One line that names the pipeline when `buildc set pipelines` lists it.

```kdl
description "Check, build, publish and promote each build"
```

Accepts: *string*

<a id="trigger"></a>

## `trigger` (optional)

A pipeline runs on its own triggers unless `buildc.kdl` writes a `trigger` block under its node. The written block replaces the pipeline's own. A written `schedule` takes a property that it leaves out from the pipeline's own schedule. A fragment declares no trigger.

```kdl
trigger {
    push
}
```

Accepts: {&nbsp;[fields](#trigger-fields)&nbsp;}

<a id="trigger-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`push`](#trigger-push) (optional) |  | A push to `main`. |
| [`pr`](#trigger-pr) (optional) |  | A pull request to `main`. |
| [`schedule`](#trigger-schedule) (optional) |  | A run at a set time. |
| [`tag`](#trigger-tag) (optional) |  | A git tag whose name matches a pattern. |
| [`manual`](#trigger-manual) (optional) |  | A run that the user starts by hand. |

<a id="trigger-push"></a>

### `push` (optional)

A push to `main`.

```kdl
trigger {
    push
}
```

<a id="trigger-pr"></a>

### `pr` (optional)

A pull request to `main`.

```kdl
trigger {
    pr
}
```

<a id="trigger-schedule"></a>

### `schedule` (optional)

A run at a set time.

```kdl
trigger {
    schedule frequency="daily" time="04:00"
}
```

| Property | Accepts | Description |
| --- | --- | --- |
| `frequency=` (optional) | `daily` or `weekly` | How often the schedule runs. `weekly` runs on Monday. |
| `time=` (optional) | *string* | The hour and minute in UTC that the schedule runs at. |

<a id="trigger-tag"></a>

### `tag` (optional)

A git tag whose name matches a pattern.

```kdl
trigger {
    tag pattern="v*"
}
```

| Property | Accepts | Description |
| --- | --- | --- |
| `pattern=` (required) | *string* | A glob over git tag names. `v*` starts the pipeline for `v1.2.0`. |

<a id="trigger-manual"></a>

### `manual` (optional)

A run that the user starts by hand.

```kdl
trigger {
    manual
}
```

<a id="requires"></a>

## `requires` (optional, repeatable)

A fragment requires the `plugin:` name of the plugin that runs its steps. An included pipeline requires what the pipeline that includes it must provide.

```kdl
requires "plugin:sbom"
```

Accepts: *list of strings*

<a id="provides"></a>

## `provides` (optional, repeatable)

Capabilities that every step of this file provides.

```kdl
provides "gate"
```

Accepts: *list of strings*

<a id="after"></a>

## `after` (optional, repeatable)

Capabilities whose steps run before every step of this file. A capability that no step provides adds no order.

```kdl
after "built"
```

Accepts: *list of strings*

<a id="step"></a>

## `step` (optional, unique)

A step runs after every step that provides what it requires. A step whose `run` names `{build}` runs once for each build.

```kdl
step "build" {
    run "build" "{build}"
}
```

Accepts: *string*, then {&nbsp;[fields](#step-fields)&nbsp;}

| Property | Accepts | Description |
| --- | --- | --- |
| `when=` (optional) | `publish` or `pr` | Runs the step only in a run that publishes or only in a pull request. |

<a id="step-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`run`](#step-run) (required) | *list of strings* | The `buildc` command and its arguments, without `buildc` itself. |
| [`requires`](#step-requires) (optional,&nbsp;repeatable) | *list of strings* | Capabilities that a step before this one provides. |
| [`provides`](#step-provides) (optional,&nbsp;repeatable) | *list of strings* | Capabilities that this step provides to the steps after it. |
| [`after`](#step-after) (optional,&nbsp;repeatable) | *list of strings* | Capabilities whose steps run before this one, if any step provides them. |
| [`permissions`](#step-permissions) (optional) | optionally {&nbsp;[fields](#step-permissions-fields)&nbsp;} | What the step needs from the executor. |
| [`secret`](#step-secret) (optional,&nbsp;repeatable) | *list of strings* | The secrets that the step reads, by name. |

<a id="step-run"></a>

### `run` (required)

A plugin's command runs as any other command. `{build}` stands for the build that one run of the step takes.

```kdl
step "build" {
    run "build" "{build}"
}
```

Accepts: *list of strings*

<a id="step-requires"></a>

### `requires` (optional, repeatable)

A `plugin:` name is met by an enabled plugin and adds no order.

```kdl
step "build" {
    requires "built"
}
```

Accepts: *list of strings*

<a id="step-provides"></a>

### `provides` (optional, repeatable)

Capabilities that this step provides to the steps after it.

```kdl
step "build" {
    provides "built"
}
```

Accepts: *list of strings*

<a id="step-after"></a>

### `after` (optional, repeatable)

`after` adds order and asks for nothing. If no step provides the capability, then it adds no order.

```kdl
step "build" {
    after "gate"
}
```

Accepts: *list of strings*

<a id="step-permissions"></a>

### `permissions` (optional)

What the step needs from the executor.

```kdl
step "build" {
    permissions
}
```

Accepts: optionally {&nbsp;[fields](#step-permissions-fields)&nbsp;}

<a id="step-permissions-fields"></a>

| Field | Accepts | Description |
| --- | --- | --- |
| [`id-token`](#step-permissions-id-token) (optional) |  | An identity token for keyless signing. |
| [`registry-write`](#step-permissions-registry-write) (optional) |  | Writes to the image registry. |
| [`repo-write`](#step-permissions-repo-write) (optional) |  | Writes to the repository. |

<a id="step-permissions-id-token"></a>

#### `id-token` (optional)

An identity token for keyless signing.

```kdl
step "build" {
    permissions {
        id-token
    }
}
```

<a id="step-permissions-registry-write"></a>

#### `registry-write` (optional)

Writes to the image registry.

```kdl
step "build" {
    permissions {
        registry-write
    }
}
```

<a id="step-permissions-repo-write"></a>

#### `repo-write` (optional)

Writes to the repository.

```kdl
step "build" {
    permissions {
        repo-write
    }
}
```

<a id="step-secret"></a>

### `secret` (optional, repeatable)

The secrets that the step reads, by name.

```kdl
step "build" {
    secret "REGISTRY_TOKEN"
}
```

Accepts: *list of strings*

<a id="name"></a>

## `<name>` (optional, repeatable)

All the steps order by one capability graph. The triggers of this file replace the triggers of the included pipeline. If this file has none, then the included pipeline's triggers start it. A pipeline that two includes reach adds its steps once.

```kdl
image-build
```

| Property | Accepts | Description |
| --- | --- | --- |
| `library=` (optional) | *string* | The library that holds the pipeline. If it is absent, then the pipeline resolves from the one library that holds it, or from the default library when several do. |
