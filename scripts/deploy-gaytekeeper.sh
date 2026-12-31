#!/usr/bin/env bash
# Update the GAYtekeeper Worker (apps/gaytekeeper) that is already on
# Cloudflare. The "GAYtekeeper: deploy" workflow runs it
# (.github/workflows/gaytekeeper.yml); it works the same by hand.
#
#   scripts/deploy-gaytekeeper.sh [--dry-run]
#
# Only the code changes: it asks Cloudflare which D1 database the Worker has and
# binds that one, and the Worker keeps its variables and secrets. So no
# wrangler.toml has to be kept anywhere. It never makes a new Worker: the first
# deploy is by hand (the app's README, "Deploy it"). REPOS ('ann/game,ann/tools') sets the
# repositories it serves (GITHUB_REPO); without it they stay as they are too.
#
# --dry-run asks the same and builds, but uploads nothing.
#
# CLOUDFLARE_API_TOKEN (the "Edit Cloudflare Workers" template is enough) and
# CLOUDFLARE_ACCOUNT_ID must be set. WORKER (gaytekeeper), GAY_SERVER
# (target/release/gay-server), OUT (target/gaytekeeper), WRANGLER
# (npx --yes wrangler@4) and CLOUDFLARE_API change where things are.
set -euo pipefail
cd "$(dirname "$0")/.."

dry=0
case ${1:-} in
  --dry-run) dry=1 ;;
  "") ;;
  *) echo "usage: $0 [--dry-run]" >&2; exit 2 ;;
esac
worker=${WORKER:-gaytekeeper}
out=$(realpath -m "${OUT:-target/gaytekeeper}")
api=${CLOUDFLARE_API:-https://api.cloudflare.com/client/v4}
read -r -a wrangler <<< "${WRANGLER:-npx --yes wrangler@4}"
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
fail() { if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::error::$*"; else echo "error: $*" >&2; fi; exit 1; }

[ -n "${CLOUDFLARE_API_TOKEN:-}" ] && [ -n "${CLOUDFLARE_ACCOUNT_ID:-}" ] ||
  fail "Set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID first (in GitHub: repository secrets, see the top of .github/workflows/website.yml)."

# The Worker as it is. curl reads the token from stdin, so no process list shows it.
rm -rf "$out"
mkdir -p "$out"
now=$out/settings.json
status=$(curl -sS -m 30 -o "$now" -w '%{http_code}' -K - \
  "$api/accounts/$CLOUDFLARE_ACCOUNT_ID/workers/scripts/$worker/settings" \
  <<< "header = \"Authorization: Bearer $CLOUDFLARE_API_TOKEN\"") || fail "Cloudflare's API didn't answer."
case $status in
  200) ;;
  401|403) fail "The API token can't read the Worker $worker (HTTP $status): it needs \"Workers Scripts: Edit\" on this account, for this Worker too if it is limited to some." ;;
  404) fail "There is no Worker $worker on this account. The first deploy is by hand: apps/gaytekeeper/README.md, \"Deploy it\"." ;;
  *) fail "Cloudflare answered HTTP $status about the Worker $worker." ;;
esac
d1=$(python3 - "$now" <<'EOF'
import json, sys
bindings = json.load(open(sys.argv[1]))["result"]["bindings"]
print(next((b.get("database_id") or b.get("id") or "" for b in bindings if b["type"] == "d1" and b["name"] == "DB"), ""))
EOF
)
rm -f "$now"
[ -n "$d1" ] || fail "The Worker $worker has no D1 database bound as DB, so its queue would be lost. Nothing was deployed."

GAY_WORKERS_NAME=$worker GAY_WORKERS_D1=$d1 \
  "${GAY_SERVER:-target/release/gay-server}" build apps/gaytekeeper --target workers --out "$out" ${REPOS:+--var "GITHUB_REPO=$REPOS"}
cd "$out"

# --keep-vars: the variables set on the Worker stay (secrets always do).
if [ "$dry" = 1 ]; then
  "${wrangler[@]}" deploy --keep-vars --dry-run --outdir "$out/.dry-run"
  echo "$worker builds, and its database was found. Nothing was deployed (dry run)." | tee -a "$summary"
  exit 0
fi
"${wrangler[@]}" deploy --keep-vars 2>&1 | tee "$out/deploy.log"
url=$(grep -oE 'https://[^ ]+\.workers\.dev' "$out/deploy.log" | head -1 || true)
if [ -z "$url" ]; then
  echo "$worker deployed." | tee -a "$summary"
  exit 0
fi
for _ in 1 2 3 4 5 6; do
  if [ "$(curl -s -m 20 -o /dev/null -w '%{http_code}' "$url/" || true)" = 200 ]; then
    echo "$worker deployed, and its page answers: $url" | tee -a "$summary"
    exit 0
  fi
  sleep 5
done
fail "$worker deployed, but $url/ doesn't answer 200. The Worker's logs are in the Cloudflare dashboard; \`npx wrangler rollback --name $worker\` brings the version before back."
