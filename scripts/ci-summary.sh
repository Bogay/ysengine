#!/usr/bin/env bash
# scripts/ci-summary.sh TITLE: the step times of a `cargo xtask check` that ran on CI, and
# what it skipped, as Markdown, in the log and on the run's summary page.
# .github/workflows/ci.yml and full-check.yml run it after the check.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -s out/check/timings.tsv ] || exit 0
{
  echo "### $1"; echo
  echo "| step | result | time |"; echo "|---|---|---:|"
  sort -t$'\t' -k3,3nr out/check/timings.tsv | awk -F'\t' '{
    t = ($3 == "") ? "" : ($3 >= 60 ? sprintf("%dm %02ds", $3 / 60, $3 % 60) : $3 "s")
    printf "| %s | %s | %s |\n", $1, $2, t }'
  # What was skipped (out/check/skips.tsv: ID, steps, why): each is listed in
  # scripts/ci-skips.txt, or the skips step failed.
  if [ -s out/check/skips.tsv ]; then
    echo; echo "#### Skipped"; echo
    echo "| id | step | why |"; echo "|---|---|---|"
    awk -F'\t' '{ gsub(/\|/, "\\|"); printf "| %s | %s | %s |\n", $1, $2, $3 }' out/check/skips.tsv
  elif grep -q '^skips'$'\t' out/check/timings.tsv; then
    echo; echo "Nothing was skipped."
  else
    echo; echo "The skips step didn't run (the build failed), so skips weren't collected."
  fi
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
