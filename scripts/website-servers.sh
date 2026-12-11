#!/usr/bin/env bash
# Put the example server apps on Cloudflare Workers for the project website, and
# write their addresses into the site's servers.json, where the galleries pass
# them to the games as ?server.NAME=URL. The Website workflow runs it
# (.github/workflows/website.yml); it works the same by hand.
#
#   scripts/website-servers.sh [--dry-run] [--resources FILE] [--var NAME:KEY=VALUE]...
#                              [--secret NAME:KEY=ENV]... SERVERS_JSON NAME=APP_DIR...
#
# Each app becomes the Worker gay-NAME (`gay-server build --target workers`).
# Its D1 database (and R2 bucket, when the app keeps blobs) is named after the
# Worker and made by `wrangler deploy` the first time (wrangler 4.45 or later
# makes a binding's missing resource), so there are no ids to keep, unless
# --resources names them. Every
# Worker gets KEEP_DAYS=1 (apps that read it delete what no one touched for a
# day, nightly) and Workers Logs, which show each request's CPU time.
#
# --resources FILE (default backend/website/workers.toml, when it exists) is a
# TOML table per app NAME with `d1` (the database id) and `r2` (the bucket
# name) of resources that already exist, so wrangler binds them as they are
# instead of looking them up or making them by name; the API token then needs
# no D1 permission (the Worker reaches its database through the binding). An
# app it doesn't name keeps making its resources by name.
#
# --var sets one more variable in app NAME's [vars] (repeatable), such as a
# leaderboard's BOARDS.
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
resources=backend/website/workers.toml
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
  worker=gay-$name
  rm -rf "$dir"
  # The wasm module is the same for every app: build it once.
  if ! "$gs" build "$app" --target workers --out "$dir" ${wasm:+--wasm "$wasm"}; then
    warn "$name: gay-server build failed, so the site has no $name"
    continue
  fi
  [ -n "$wasm" ] || { wasm=$out/gay-server.wasm; cp "$dir/gay-server.wasm" "$wasm"; }

  # The Worker's name, its database and bucket named after it, with no ids
  # (or the ones --resources gives).
  python3 - "$dir/wrangler.toml" "$worker" "$name" "$resources" ${vars[@]+"${vars[@]}"} <<'EOF'
import json, os, re, sys, tomllib
path, worker, name, resources = sys.argv[1:5]
known = {}
if os.path.exists(resources):
    with open(resources, 'rb') as f:
        known = tomllib.load(f).get(name, {})
    # They go into wrangler.toml as quoted strings: ids and bucket names only.
    if known.get('d1') and not re.fullmatch(r'[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}', str(known['d1'])):
        sys.exit(f'{resources}: [{name}] d1 should be a database id (a UUID)')
    if known.get('r2') and not re.fullmatch(r'[a-z0-9][a-z0-9-]{1,61}[a-z0-9]', str(known['r2'])):
        sys.exit(f'{resources}: [{name}] r2 should be a bucket name')
extra = {}
for v in sys.argv[5:]:
    app, _, kv = v.partition(':')
    key, eq, value = kv.partition('=')
    if app == name and eq and re.fullmatch(r'[A-Z_][A-Z0-9_]*', key):
        extra[key] = value
t = open(path).read()
t = re.sub(r'(?m)^name = ".*"$', f'name = "{worker}"', t, count=1)
t = re.sub(r'(?m)^database_name = ".*"$', f'database_name = "{worker}"', t)
if known.get('d1'):
    t = re.sub(r'(?m)^database_id = ".*"$', f'database_id = "{known["d1"]}"', t)
else:
    t = re.sub(r'(?m)^database_id = ".*"\n', '', t)
t = re.sub(r'(?m)^bucket_name = ".*"$', f'bucket_name = "{known.get("r2") or worker + "-blobs"}"', t)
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
