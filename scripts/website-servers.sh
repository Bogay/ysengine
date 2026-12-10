#!/usr/bin/env bash
# Put the example server apps on Cloudflare Workers for the project website, and
# write their addresses into the site's servers.json, where the galleries pass
# them to the games as ?server.NAME=URL. The Website workflow runs it
# (.github/workflows/website.yml); it works the same by hand.
#
#   scripts/website-servers.sh [--dry-run] [--var NAME:KEY=VALUE]... SERVERS_JSON NAME=APP_DIR...
#
# Each app becomes the Worker gay-NAME (`gay-server build --target workers`).
# Its D1 database (and R2 bucket, when the app keeps blobs) is named after the
# Worker and made by `wrangler deploy` the first time (wrangler 4.45 or later
# makes a binding's missing resource), so there are no ids to keep. Every
# Worker gets KEEP_DAYS=1 (apps that read it delete what no one touched for a
# day, nightly) and Workers Logs, which show each request's CPU time.
#
# --var sets one more variable in app NAME's [vars] (repeatable), such as a
# leaderboard's BOARDS.
#
# --dry-run builds every Worker and checks it with `wrangler deploy --dry-run`,
# with no Cloudflare account. Otherwise CLOUDFLARE_API_TOKEN and
# CLOUDFLARE_ACCOUNT_ID must be set. An app that fails to build or deploy is a
# warning, not a failure: the site still deploys without it.
#
# GAY_SERVER (target/release/gay-server), OUT (target/website-servers) and
# WRANGLER (npx --yes wrangler@4) change where things are.
set -euo pipefail

dry=0
vars=()
while [ $# -gt 0 ]; do
  case $1 in
    --dry-run) dry=1; shift ;;
    --var) [ $# -ge 2 ] || { echo "--var needs NAME:KEY=VALUE" >&2; exit 2; }; vars+=("$2"); shift 2 ;;
    *) break ;;
  esac
done
[ $# -ge 2 ] || { echo "usage: $0 [--dry-run] [--var NAME:KEY=VALUE]... SERVERS_JSON NAME=APP_DIR..." >&2; exit 2; }
json=$(realpath -m "$1"); shift
gs=$(realpath "${GAY_SERVER:-target/release/gay-server}")
out=$(realpath -m "${OUT:-target/website-servers}")
read -r -a wrangler <<< "${WRANGLER:-npx --yes wrangler@4}"
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
warn() { if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::warning::$*"; else echo "warning: $*" >&2; fi; }

mkdir -p "$out"
wasm=""
for pair in "$@"; do
  name=${pair%%=*}
  app=${pair#*=}
  dir=$out/$name
  worker=gay-$name
  rm -rf "$dir"
  # The wasm module is the same for every app: build it once.
  if ! "$gs" build "$app" --target workers --out "$dir" ${wasm:+--wasm "$wasm"}; then
    warn "$name: gay-server build failed, so the site has no $name"
    continue
  fi
  [ -n "$wasm" ] || { wasm=$out/gay-server.wasm; cp "$dir/gay-server.wasm" "$wasm"; }

  # The Worker's name, its database and bucket named after it, with no ids.
  python3 - "$dir/wrangler.toml" "$worker" "$name" ${vars[@]+"${vars[@]}"} <<'EOF'
import json, re, sys
path, worker, name = sys.argv[1:4]
extra = {}
for v in sys.argv[4:]:
    app, _, kv = v.partition(':')
    key, eq, value = kv.partition('=')
    if app == name and eq and re.fullmatch(r'[A-Z_][A-Z0-9_]*', key):
        extra[key] = value
t = open(path).read()
t = re.sub(r'(?m)^name = ".*"$', f'name = "{worker}"', t, count=1)
t = re.sub(r'(?m)^database_name = ".*"$', f'database_name = "{worker}"', t)
t = re.sub(r'(?m)^database_id = ".*"\n', '', t)
t = re.sub(r'(?m)^bucket_name = ".*"$', f'bucket_name = "{worker}-blobs"', t)
# A public demo, cleaned nightly: KEEP_DAYS goes in the [vars] build wrote
# for app.yaml env, or a new one.
keep = 'KEEP_DAYS = "1"  # the website\'s copy (scripts/website-servers.sh)\n'
for key, value in extra.items():
    t = re.sub(rf'(?m)^# {key} = ""\n', '', t)
    keep += f'{key} = {json.dumps(value)}\n'
if re.search(r'(?m)^\[vars\]$', t):
    t = re.sub(r'(?m)^# KEEP_DAYS = ""\n', '', t)
    t = re.sub(r'(?m)^\[vars\]\n', lambda m: m.group(0) + keep, t, count=1)
else:
    t += '\n[vars]\n' + keep
t += '\n# Workers Logs: each request with its CPU time.\n[observability]\nenabled = true\n'
open(path, 'w').write(t)
EOF

  if [ "$dry" = 1 ]; then
    if (cd "$dir" && "${wrangler[@]}" deploy --dry-run --outdir "$dir/.dry-run") > "$dir/deploy.log" 2>&1; then
      echo "$name: $worker builds ($(du -sh "$dir/.dry-run" | cut -f1))." | tee -a "$summary"
    else
      cat "$dir/deploy.log"
      warn "$name: wrangler deploy --dry-run failed"
    fi
    continue
  fi

  if ! (cd "$dir" && "${wrangler[@]}" deploy) > "$dir/deploy.log" 2>&1; then
    cat "$dir/deploy.log"
    warn "$name: wrangler deploy failed (R2 needs to be turned on in the dashboard once for apps with blobs), so the site has no $name"
    continue
  fi
  cat "$dir/deploy.log"
  url=$(grep -oE 'https://[^ ]+\.workers\.dev' "$dir/deploy.log" | head -1 || true)
  if [ -z "$url" ]; then
    warn "$name: deployed, but its workers.dev address wasn't in wrangler's output, so the site has no $name"
    continue
  fi
  python3 - "$json" "$name" "$url" <<'EOF'
import json, os, sys
path, name, url = sys.argv[1:]
servers = json.load(open(path)) if os.path.exists(path) else {}
servers[name] = url
open(path, 'w').write(json.dumps(servers, indent=2, sort_keys=True) + '\n')
EOF
  # A first look: a new workers.dev address can take a few seconds to answer.
  look="no answer"
  for _ in 1 2 3 4 5 6; do
    look=$(curl -s -o /dev/null -w '%{http_code} in %{time_total} s' "$url/" || true)
    case $look in 2*|3*|4*) break ;; esac
    sleep 5
  done
  case $look in 000*|"") look="no answer yet (a new address can take a minute)" ;; *) look="GET / answered $look" ;; esac
  echo "$name: $url ($look)." | tee -a "$summary"
done
