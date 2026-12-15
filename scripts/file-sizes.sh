#!/usr/bin/env bash
# Keep source files small enough to read: no code file (.rs .ys .js .mjs .py .sh, vendored
# code aside) may have more than LIMIT lines, except the ones listed in
# scripts/file-sizes.txt, which may not grow past the number written there.
#
# A line of the list is `LINES PATH`, or `LINES PATH  # why` for an exception: a file
# that is one thing and reads better whole (a parser's state machine, say). An exception's
# number may be raised in a pull request that says why. A line without a reason is a file
# waiting to be split: a small fix may raise its number by a few lines (say so in the pull
# request), but new features in it go in a new file instead.
#
#   scripts/file-sizes.sh            # check; exits 1 on a file over its limit
#   scripts/file-sizes.sh --update   # lower the listed numbers to the files' sizes now
#                                    # and drop the entries that are back under LIMIT
#
# A file over its limit usually wants splitting by topic (a folder module in Rust, more
# numbered files in the prelude). A new exception gets a line with its reason.
set -uo pipefail
cd "$(dirname "$0")/.."

LIMIT=1500
list=scripts/file-sizes.txt
update=0
case "${1:-}" in
  --update) update=1 ;;
  "") ;;
  -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
  *) echo "unknown argument: $1" >&2; exit 2 ;;
esac

declare -A allowed=() why=()
while read -r n path rest; do
  [ -z "${n:-}" ] || [ "${n:0:1}" = "#" ] && continue
  allowed[$path]=$n
  why[$path]=$rest
done <"$list"

declare -A size=()
while read -r n path; do
  [ "$path" = total ] && continue
  size[$path]=$n
done < <(git ls-files -z '*.rs' '*.ys' '*.js' '*.mjs' '*.py' '*.sh' \
           | grep -zvE '(^|/)vendor/' | xargs -0 wc -l)

if [ $update = 1 ]; then
  {
    sed -n '/^#/p' "$list"
    for path in "${!allowed[@]}"; do
      n=${size[$path]:-0}
      [ "$n" -gt $LIMIT ] || continue
      [ "$n" -lt "${allowed[$path]}" ] || n=${allowed[$path]}
      echo "$n $path${why[$path]:+  ${why[$path]}}"
    done | sort -k2
  } >"$list.new" && mv "$list.new" "$list"
  echo "updated $list"
  exit 0
fi

bad=0
for path in "${!size[@]}"; do
  n=${size[$path]}
  if [ -n "${allowed[$path]:-}" ]; then
    if [ "$n" -gt "${allowed[$path]}" ]; then
      if [ -n "${why[$path]}" ]; then
        echo "$path: $n lines, more than the ${allowed[$path]} allowed in $list (an exception: ${why[$path]#\# }); raise its number in the list if it still reads better whole, and say why in the pull request"
      else
        echo "$path: $n lines, more than the ${allowed[$path]} allowed in $list: put new code in a file of its own; for a small fix, raise the number in the list and say so in the pull request"
      fi
      bad=1
    fi
  elif [ "$n" -gt $LIMIT ]; then
    echo "$path: $n lines, over the $LIMIT-line limit: split it by topic, or list it in $list with a reason (\`LINES PATH  # why\`) if it is one thing that reads better whole"
    bad=1
  fi
done
for path in "${!allowed[@]}"; do
  n=${size[$path]:-0}
  if [ "$n" -le $LIMIT ]; then
    echo "$path: $n lines, back under $LIMIT: run scripts/file-sizes.sh --update to drop it from $list"
    bad=1
  fi
done
[ $bad = 0 ] && echo "every code file is within its limit (${#allowed[@]} bigger files listed in $list)"
exit $bad
