#!/usr/bin/env bash
# Print the CHANGELOG.md section of one version (without the heading), e.g. scripts/changelog-section.sh 0.1.0
set -euo pipefail
version="${1:?usage: changelog-section.sh VERSION}"
file="${2:-CHANGELOG.md}"
awk -v v="$version" '
  /^## \[/ { if (found) exit; if (index($0, "## [" v "]") == 1) { found = 1; next } }
  found { print }
  END { if (!found) exit 1 }
' "$file" | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}'
