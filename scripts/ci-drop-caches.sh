#!/usr/bin/env bash
# scripts/ci-drop-caches.sh KIND KEEP: delete main's cargo caches whose key starts with KIND
# and that are older than the one saved as KEEP (.github/workflows/ci.yml and
# full-check.yml, after saving it; needs GH_TOKEN with actions: write).
#
# Each save is a new key (it ends in the commit), and main saves one on every push: a quick
# cache is about 4 GB and a full one about 3 GB, so two older quick ones already push the
# nightly's full cache out of the repository's 10 GB, and every full run started cold.
set -euo pipefail
kind=$1 keep=$2
# Only once the new one is there: a failed save keeps the older ones. Only caches made
# before it go, so a run that saved later (a newer push) keeps its own.
list=$(gh api "repos/$GITHUB_REPOSITORY/actions/caches?key=$kind&ref=refs/heads/main&per_page=100" --jq '.actions_caches[] | "\(.created_at) \(.key)"')
mine=$(awk -v k="$keep" '$2 == k { print $1 }' <<<"$list")
[ -n "$mine" ] || { echo "no cache saved as $keep; keeping the older ones"; exit 0; }
awk -v t="$mine" '$1 < t { print $2 }' <<<"$list" | while read -r k; do
  echo "dropping $k"
  gh api -X DELETE "repos/$GITHUB_REPOSITORY/actions/caches?key=$k&ref=refs/heads/main" || true
done
