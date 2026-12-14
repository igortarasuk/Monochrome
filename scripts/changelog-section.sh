#!/usr/bin/env bash
set -euo pipefail

version="${1:?usage: scripts/changelog-section.sh <version>}"
root="$(cd "$(dirname "$0")/.." && pwd)"

awk -v v="$version" '
  $0 ~ "^## \\[" v "\\]" { found = 1; next }
  found && /^## \[/ { exit }
  found && /^\[[^]]+\]: / { exit }
  found { print }
' "$root/CHANGELOG.md" | sed -e '/./,$!d' | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}'
