#!/usr/bin/env bash
# Native plugins from outside this repository (#489, docs/plugins.md "A plugin
# of your own"): prints the cargo flag that builds this checkout with the app's
# own `gay-extra` crate in place of crates/gay-extra, when GAY_PLUGINS names
# that crate's folder, and nothing when it is unset. It also hands that folder to
# the build scripts, whose third-party notices then list the app's plugin crates. scripts/build.sh and
# scripts/build-web.sh use it; by hand:
#
#   cargo build --release $(scripts/plugins.sh)      # (no spaces in the paths)
#
# The engine's files stay as they are; cargo writes the plugins' crates into
# Cargo.lock (and web/engine/Cargo.lock) while it builds with them.
set -euo pipefail
[ -n "${GAY_PLUGINS:-}" ] || exit 0
root=$(cd "$(dirname "$0")/.." && pwd -P)
dir=$(cd "$GAY_PLUGINS" 2>/dev/null && pwd -P) || { echo "GAY_PLUGINS=$GAY_PLUGINS: no such folder" >&2; exit 1; }
if ! grep -qE '^name *= *"gay-extra"' "$dir/Cargo.toml" 2>/dev/null; then
  echo "GAY_PLUGINS=$GAY_PLUGINS: needs a Cargo.toml for a crate named gay-extra (docs/plugins.md)" >&2
  exit 1
fi
printf '%s\n' --config "patch.\"file://$root/crates/gay-extra\".gay-extra.path=\"$dir\""
# Tells the build scripts too (cargo's [env]), so the third-party notices list the
# app's plugin crates (build/notices.rs).
printf '%s\n' --config "env.GAY_PLUGINS_DIR=\"$dir\""
