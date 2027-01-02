#!/usr/bin/env bash
# gpubench.sh GAY SCRIPTS_DIR EXAMPLES_STRIDEYARD OUT : GPU ms a frame of the fight, per variant and size
set -euo pipefail
gay=$1; sc=$2; src=$3; out=$4; mkdir -p "$out/games"
sed "s#^src=.*#src='$src'#" "$sc/mk.py" > "$out/mk.py"
for v in now ao gi giao two; do for h in 720 1080; do
  d=$out/games/$v-$h; python3 "$out/mk.py" "$d" fight $v
  sed -i "s/^  width: 960/  width: $((h*16/9))/;s/^  height: 540/  height: $h/" "$d/main.ys"
  sed -i "s/^SW =: 960/SW =: $((h*16/9))/;s/^SH =: 540/SH =: $h/" "$d/src/60-view.ys"
done; done
export GI_WARM=1  # no long first frame in the mean
for i in 1 2 3; do echo "round $i"; "$gay" bench --games "$out/games" --gpu --runs 1 --ticks "${TICKS:-120}" --warmup "${WARM:-60}" 2>&1 | sed -n '/^gpu (not/,$p'; done
