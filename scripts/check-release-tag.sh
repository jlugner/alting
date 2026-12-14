#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <tag>" >&2
  exit 2
fi

tag="$1"
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(
  awk '
    $0 == "[workspace.package]" { in_ws = 1; next }
    in_ws && $0 ~ /^\[/ { in_ws = 0 }
    in_ws && $1 == "version" {
      gsub(/"/, "", $3)
      print $3
      exit
    }
  ' "$root/Cargo.toml"
)"

if [[ -z "$version" ]]; then
  echo "error: no version in [workspace.package] of Cargo.toml" >&2
  exit 1
fi

if [[ "${tag#v}" != "$version" || "$tag" != v* ]]; then
  echo "error: release tag $tag does not match Cargo.toml workspace version $version (expected v$version)." >&2
  echo "Tag v$version, or land cargo run -p xtask -- bump-version <patch|minor|major|X.Y.Z> first and tag that commit." >&2
  exit 1
fi

echo "$version"
