#!/usr/bin/env bash
# Put the example server apps on Cloudflare Workers for the project website, and
# write their addresses into the site's servers.json, where the galleries pass
# them to the games as ?server.NAME=URL. The Website workflow runs it
# (.github/workflows/website.yml); it works the same by hand.
#
#   scripts/website-servers.sh [--dry-run] [--resources FILE] [--var NAME:KEY=VALUE]...
#                              [--secret NAME:KEY=ENV]... SERVERS_JSON NAME=APP_DIR...
#
# Each app becomes the Worker gay-NAME (`gay-server build --target workers`),
# or the `worker` that --resources names.
# Its D1 database (and R2 bucket, when the app keeps blobs) is named after the
# Worker and made by `wrangler deploy` the first time (wrangler 4.45 or later
# makes a binding's missing resource), so there are no ids to keep, unless
# --resources names them. Every
# Worker whose app.yaml `env` lists KEEP_DAYS gets KEEP_DAYS=1 (it deletes
# what no one touched for a day, nightly), and every Worker has Workers Logs,
# which show each request's CPU time (gay-server build turns them on).
#
# --resources FILE (default website/workers.toml, when it exists) is a
# TOML table per app NAME with `d1` (the database id) and `r2` (the bucket
# name) of resources that already exist, so wrangler binds them as they are
# instead of looking them up or making them by name; the API token then needs
# no D1 permission (the Worker reaches its database through the binding). They
# reach `gay-server build` as GAY_WORKERS_D1 and GAY_WORKERS_R2, over the app's
# own app.yaml `workers`; an app neither names keeps making its resources by
# name. Two more keys: `worker`, the Worker's name in place of gay-NAME, and
# `servers`, a list of the names that games know the server by, which
# servers.json gets in place of NAME (one server can do several jobs).
#
# --var sets one more variable in app NAME's [vars] (repeatable), such as a
# leaderboard's BOARDS; it goes to `gay-server build --var`, which refuses a
# KEY the app.yaml `env` doesn't list.
#
# --secret puts the value of the environment variable ENV into app NAME's
# Worker as the secret KEY (repeatable; `wrangler secret bulk` right after its
# deploy), such as a GitHub OAuth app's client secret. The value never goes on
# a command line or into wrangler.toml. An app whose app.yaml `env` lists
# PUBLIC_URL also gets PUBLIC_URL, its workers.dev address, as a secret in the
# same step (the auth package's OAuth callbacks are built from it).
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
secrets=()
resources=website/workers.toml
while [ $# -gt 0 ]; do
  case $1 in
    --dry-run) dry=1; shift ;;
    --resources) [ $# -ge 2 ] || { echo "--resources needs FILE" >&2; exit 2; }; resources=$2; [ -f "$resources" ] || { echo "no $resources" >&2; exit 2; }; shift 2 ;;
    --var) [ $# -ge 2 ] || { echo "--var needs NAME:KEY=VALUE" >&2; exit 2; }; vars+=("$2"); shift 2 ;;
    --secret) [ $# -ge 2 ] || { echo "--secret needs NAME:KEY=ENV" >&2; exit 2; }; secrets+=("$2"); shift 2 ;;
    *) break ;;
  esac
done
[ $# -ge 2 ] || { echo "usage: $0 [--dry-run] [--resources FILE] [--var NAME:KEY=VALUE]... [--secret NAME:KEY=ENV]... SERVERS_JSON NAME=APP_DIR..." >&2; exit 2; }
resources=$(realpath -m "$resources")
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
  rm -rf "$dir"
  # The resources --resources names for it (empty: app.yaml's `workers`, or
  # made by name on the first deploy).
  if ! known=$(python3 - "$resources" "$name" <<'EOF'
import os, sys, tomllib
path, name = sys.argv[1:]
known = {}
if os.path.exists(path):
    with open(path, 'rb') as f:
        known = tomllib.load(f).get(name, {})
print(known.get('d1') or '-', known.get('r2') or '-', known.get('worker') or f'gay-{name}', ' '.join(known.get('servers') or [name]), sep='\t')
EOF
  ); then
    warn "$name: can't read $resources, so the site has no $name"
    continue
  fi
  IFS=$'\t' read -r d1 r2 worker called <<< "$known"
  # A tab is whitespace to read, so an empty field needs a mark.
  [ "$d1" != - ] || d1=
  [ "$r2" != - ] || r2=
  # Its [vars]: KEEP_DAYS=1 when app.yaml `env` lists it (a public demo,
  # cleaned nightly), and its --var settings.
  build_vars=()
  env_names=" $(python3 - "$app/app.yaml" <<'EOF'
import re, sys
text = open(sys.argv[1]).read()
# env: [A, B] or a block list (env: then - A lines).
flow = re.search(r'(?ms)^env:\s*\[([^\]]*)\]', text)
block = re.search(r'(?m)^env:[ \t]*(?:#.*)?\n((?:[ \t]*-[ \t]*\S+[^\n]*\n?)+)', text)
names = re.split(r'[\s,]+', flow.group(1).strip()) if flow else re.findall(r'(?m)^[ \t]*-[ \t]*([A-Za-z_][A-Za-z0-9_]*)', block.group(1)) if block else []
print(' '.join(names))
EOF
  ) "
  case $env_names in *" KEEP_DAYS "*) build_vars+=(--var KEEP_DAYS=1) ;; esac
  for v in ${vars[@]+"${vars[@]}"}; do
    if [ "${v%%:*}" = "$name" ]; then build_vars+=(--var "${v#*:}"); fi
  done
  # The Worker's name, its database named after it and its bucket
  # <name>-blobs, or the ids and bucket given (gay-server build checks them).
  # The build writes the whole wrangler.toml, Workers Logs included.
  # The wasm module is the same for every app: build it once.
  if ! GAY_WORKERS_NAME=$worker GAY_WORKERS_D1=$d1 GAY_WORKERS_R2=$r2 \
      "$gs" build "$app" --target workers --out "$dir" ${wasm:+--wasm "$wasm"} ${build_vars[@]+"${build_vars[@]}"}; then
    warn "$name: gay-server build failed, so the site has no $name"
    continue
  fi
  [ -n "$wasm" ] || { wasm=$out/gay-server.wasm; cp "$dir/gay-server.wasm" "$wasm"; }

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
    # Name the likely cause from what wrangler said.
    why="see the log above"
    if grep -q 'd1/database.*failed' "$dir/deploy.log" && grep -q 'code: 10000' "$dir/deploy.log"; then
      why="the API token has no \"D1: Edit\" permission"
    elif grep -qi 'r2/buckets\|enable R2\|code: 10042' "$dir/deploy.log"; then
      why="R2 needs to be turned on in the dashboard once, and the token needs \"R2: Edit\""
    elif grep -q 'code: 10000' "$dir/deploy.log"; then
      why="the API token can't edit the Worker $worker; add it to the token"
    fi
    warn "$name: wrangler deploy failed ($why), so the site has no $name"
    continue
  fi
  cat "$dir/deploy.log"
  url=$(grep -oE 'https://[^ ]+\.workers\.dev' "$dir/deploy.log" | head -1 || true)
  if [ -z "$url" ]; then
    warn "$name: deployed, but its workers.dev address wasn't in wrangler's output, so the site has no $name"
    continue
  fi
  # Secrets (--secret, and PUBLIC_URL when app.yaml lists it), from a file
  # only this user can read, gone right after.
  sfile=$dir/.secrets.json
  if ! (umask 077; python3 - "$sfile" "$app/app.yaml" "$name" "$url" ${secrets[@]+"${secrets[@]}"} <<'EOF'
import json, os, re, sys
path, app_yaml, name, url = sys.argv[1:5]
out = {}
env = re.search(r'(?ms)^env:\s*\[([^\]]*)\]', open(app_yaml).read())
if env and 'PUBLIC_URL' in re.split(r'[\s,]+', env.group(1)):
    out['PUBLIC_URL'] = url
for s in sys.argv[5:]:
    app, _, kv = s.partition(':')
    key, eq, var = kv.partition('=')
    if app != name or not eq:
        continue
    if not os.environ.get(var):
        sys.exit(f'{var} is empty, so {name} has no {key}')
    out[key] = os.environ[var]
if out:
    open(path, 'w').write(json.dumps(out))
    print(', '.join(sorted(out)))
EOF
  ) > "$dir/secrets.log" 2>&1; then
    rm -f "$sfile"
    warn "$name: $(cat "$dir/secrets.log")"
  elif [ -f "$sfile" ]; then
    if (cd "$dir" && "${wrangler[@]}" secret bulk .secrets.json) > "$dir/secret.log" 2>&1; then
      echo "$name: secrets set ($(cat "$dir/secrets.log"))." | tee -a "$summary"
    else
      cat "$dir/secret.log"
      warn "$name: wrangler secret bulk failed, so $name has no $(cat "$dir/secrets.log")"
    fi
    rm -f "$sfile"
  fi

  python3 - "$json" "$url" $called <<'EOF'
import json, os, sys
path, url, *names = sys.argv[1:]
servers = json.load(open(path)) if os.path.exists(path) else {}
servers.update({n: url for n in names})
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
