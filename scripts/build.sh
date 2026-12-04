#!/usr/bin/env bash
# Build the engine (`just build`): cargo build --release, with an app's own
# native plugins when GAY_PLUGINS names its gay-extra crate (scripts/plugins.sh,
# docs/plugins.md "A plugin of your own"). Other arguments go to cargo.
set -euo pipefail
cd "$(dirname "$0")/.."
flags=$(scripts/plugins.sh)
extra=()
[ -z "$flags" ] || mapfile -t extra <<< "$flags"
exec cargo build --release "${extra[@]}" "$@"
