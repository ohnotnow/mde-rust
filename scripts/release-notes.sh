#!/usr/bin/env bash
#
# release-notes.sh: print what CHANGELOG.md says about one release.
#
# Usage:  scripts/release-notes.sh 1.2.3
#
# The release workflow publishes this as the release's notes, which
# "mde self-update" prints before it installs an update. Fails if the
# changelog has nothing for that release.
#
set -euo pipefail

tag="${1:?usage: release-notes.sh <version>}"
cd "$(dirname "$0")/.."

# The lines under this release's heading, up to the next heading or the links at the foot.
notes="$(awk -v tag="$tag" '
    index($0, "## [") == 1 { printing = (index($0, "## [" tag "]") == 1); next }
    index($0, "[") == 1 && index($0, "]: ") > 0 { printing = 0 }
    printing { print }
' CHANGELOG.md)"

if [[ -z "${notes//[[:space:]]/}" ]]; then
    echo "release-notes: CHANGELOG.md has nothing under \"## [$tag]\"" >&2
    exit 1
fi
printf '%s\n' "$notes"
