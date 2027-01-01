#!/bin/bash

# buildc runs the component scripts under `set -x`.
# `local -` turns tracing back on when each function returns.

WITNESS_LIST=/usr/share/buildc/witnesses

check_witness() {
    local -
    set +x
    local component=$1 capability=$2 path=$3
    if [ ! -e "$path" ]; then
        echo "component $component provides $capability, and its witness $path is missing" >&2
        exit 1
    fi
}

keep_witness() {
    local -
    set +x
    check_witness "$@"
    mkdir -p "$(dirname "$WITNESS_LIST")"
    printf '%s\t%s\n' "$1" "$3" >> "$WITNESS_LIST"
}

recheck_witnesses() {
    local -
    set +x
    local layer=$1 component path missing=0
    # A component script that calls `exit 0` ends before its keep_witness calls.
    [ -f "$WITNESS_LIST" ] || return 0
    while IFS=$'\t' read -r component path; do
        if [ ! -e "$path" ]; then
            echo "$layer removed $path, which $component provides" >&2
            missing=1
        fi
    done < "$WITNESS_LIST"
    if [ "$missing" -ne 0 ]; then
        exit 1
    fi
}
