#!/bin/bash

# A version is dotted numbers. Each segment compares as a number and a missing segment is zero.
version_cmp() {
    local one="$1" other="$2" left right
    local -a a b
    IFS=. read -r -a a <<< "$one"
    IFS=. read -r -a b <<< "$other"
    local at
    for ((at = 0; at < ${#a[@]} || at < ${#b[@]}; at++)); do
        left="${a[at]:-0}"
        right="${b[at]:-0}"
        left="${left#"${left%%[!0]*}"}"
        right="${right#"${right%%[!0]*}"}"
        if [ "${#left}" -ne "${#right}" ]; then
            if [ "${#left}" -gt "${#right}" ]; then
                echo 1
            else
                echo -1
            fi
            return
        fi
        if [ "$left" != "$right" ]; then
            if [ "$left" \> "$right" ]; then
                echo 1
            else
                echo -1
            fi
            return
        fi
    done
    echo 0
}

dotted_version() {
    case "$1" in
        "" | .* | *. | *..* | *[!0-9.]*) return 1 ;;
        *) return 0 ;;
    esac
}

# The Debian version policy adds an epoch and a revision to the upstream version.
upstream_version() {
    local version="$1"
    version="${version#*:}"
    version="${version%-*}"
    printf '%s\n' "$version"
}

query_installed() {
    local package="$1" version
    # An image can hold both rpm and dpkg. A query that fails for an unknown package falls through to the next package database.
    if command -v rpm > /dev/null && version="$(rpm -q --qf '%{VERSION}' -- "$package" 2> /dev/null)"; then
        :
    elif command -v dpkg-query > /dev/null && version="$(dpkg-query -W -f='${Version}' -- "$package" 2> /dev/null)"; then
        version="$(upstream_version "$version")"
    else
        return 1
    fi
    [ -n "$version" ] || return 1
    printf '%s\n' "$version"
}

query_version() {
    local package="$1" version
    if version="$(query_installed "$package")"; then
        printf '%s\n' "$version"
        return
    fi
    # A package that no repository offers is an expected answer. Such a package leaves the version empty or `(none)` and the function returns 1.
    if command -v dnf5 > /dev/null; then
        version="$(dnf5 -q repoquery --latest-limit 1 --qf '%{version}' -- "$package" 2> /dev/null | sed -n '1p')"
    elif command -v dnf > /dev/null; then
        version="$(dnf -q repoquery --latest-limit 1 --qf '%{version}' -- "$package" 2> /dev/null | sed -n '1p')"
    elif command -v apt-cache > /dev/null; then
        version="$(apt-cache policy -- "$package" 2> /dev/null \
            | awk '$1 == "Candidate:" { candidate = $2 } END { print candidate }')"
        case "$version" in
            "" | "(none)") return 1 ;;
        esac
        version="$(upstream_version "$version")"
    else
        return 1
    fi
    [ -n "$version" ] || return 1
    printf '%s\n' "$version"
}

refresh_metadata() {
    # dnf refreshes stale metadata on its own. apt-cache reads only the package lists that apt-get update fetched.
    if command -v apt-get > /dev/null; then
        apt-get update -qq
    fi
}

measured_version() {
    local file="$1" name="$2"
    # A measured capability below `name`, such as `name/child`, also answers for `name`.
    awk -F'|' -v name="$name" '$2 == name || index($2, name "/") == 1 { print $4; exit }' "$file"
}
