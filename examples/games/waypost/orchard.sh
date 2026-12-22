#!/usr/bin/env bash
# examples/games/waypost/orchard.sh VERSION: bundle the Orchard world as
# orchard.example would publish it, signed, into /tmp/waypost (or $OUT),
# beside its release statement and the DID document that checks it.
#
#   orchard.sh 1    worlds/orchard as 1.0.0
#   orchard.sh 2    worlds/orchard-2 as 2.0.0, taking 1.0.0's state over
#
# Serve the folder on port 8765 and run Waypost with GAY_DID_WEB pointing
# at it (examples/games/waypost/main.ys). The key is a demo key that anyone
# can read here: never sign anything of yours with it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
gay=${GAY_ENGINE:-gay}
out=${OUT:-/tmp/waypost}
GAY_SIGNING_KEY=$(python3 -c 'import base64; print(base64.urlsafe_b64encode(bytes([42] * 32)).decode().rstrip("="))')
export GAY_SIGNING_KEY
mkdir -p "$out/did/orchard.example"
case "${1:-}" in
  1) "$gay" bundle "$here/worlds/orchard" --out "$out/orchard-1.0.0.gay" --sign
     cp "$out/orchard-1.0.0.gay" "$out/orchard.gay" ;;
  2) "$gay" bundle "$here/worlds/orchard-2" --out "$out/orchard-2.0.0.gay" --sign --migrates-from 1.0.0 ;;
  *) echo "usage: orchard.sh 1|2" >&2; exit 2 ;;
esac
"$gay" pkg key show orchard.example > "$out/did/orchard.example/did.json"
echo "orchard: $(ls "$out" | tr '\n' ' ')"
