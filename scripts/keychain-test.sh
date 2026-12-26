#!/usr/bin/env bash
# scripts/keychain-test.sh: the secret effect's stores on Linux (#535,
# crates/gay-desktop/src/secrets.rs), with a real Secret Service: gnome-keyring in a private
# D-Bus session, and the game run under Xvfb against a local echo server.
#
#   1. no session bus      -> plain 0600 file, one "no OS keychain" log line
#   2. keyring locked      -> plain file; with a sealed file: "secrets are locked",
#                             the file left as it was
#   3. keyring unlocked    -> the key in the keyring, no plaintext in the file;
#                             a plain file from (1) is sealed once
#
# Every case runs with --record, and the logs and recordings are searched for
# the token. Needs gnome-keyring, libsecret-tools (secret-tool), dbus,
# xvfb-run and python3; skips with a SKIP line without them (fails under CI, GAY_CI).
# xtask check --full runs it.
set -uo pipefail
cd "$(dirname "$0")/.."
bin=${GAY_ENGINE:-target/release/gay}
# skip ID WHY: a SKIP line and exit 0; under CI (GAY_CI) exit 1 unless scripts/ci-skips.txt
# lists ID (as crates/gay-test-skip and web/test-skip.mjs do).
skip() {
  echo "SKIP $1: $2"
  if [ -n "${GAY_CI:-}" ] && [ "$GAY_CI" != 0 ] && ! sed 's/#.*//' scripts/ci-skips.txt | awk '$1 != "ignored" {print $1}' | grep -qxF "$1"; then
    echo "FAIL $1: $2: under CI (GAY_CI) a missing prerequisite fails instead of skipping (scripts/ci-skips.txt)"
    exit 1
  fi
  exit 0
}
for t in gnome-keyring-daemon secret-tool dbus-run-session xvfb-run python3; do
  command -v "$t" >/dev/null || skip keychain "no $t (apt-get install gnome-keyring libsecret-tools dbus xvfb)"
done
[ -x "$bin" ] || skip keychain "no $bin (cargo build --release)"

work=$(mktemp -d)
trap 'kill $server 2>/dev/null; rm -rf "$work"' EXIT
TOKEN=tok-SEKRIT-$RANDOM$RANDOM

# A server that says whether the header matched, never what it was.
port=$((20000 + RANDOM % 20000))
cat > "$work/echo.py" <<EOF
import http.server, json, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps({"match": self.headers.get("X-Key") == sys.argv[2]}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
EOF
python3 "$work/echo.py" "$port" "$TOKEN" & server=$!

# The game: keeps the token (once), asks with it, logs whether it matched, quits.
mkdir -p "$work/game"
cat > "$work/game/main.ys" <<EOF
!ys-0
defn config():: {title: keychain-test, width: 64, height: 64, tick-rate: 30, http: {hosts: ["127.0.0.1:$port"]}}
defn init(env):: {t: 0}
defn view(s): vector()
defn update(s in):
  t =: s.t + 1
  cond:
    http-answer(in "k"):
      fx: s {"log" str("answer " http-ok?(in "k") " " get(http-body(in "k") "match") " " http-error(in "k"))} {"quit" true}
    (t == 2) && (s.set == "yes"): fx(assoc(s "t" t) secret-set("api" "$TOKEN"))
    t == 4: fx(assoc(s "t" t) http-get("k" "http://127.0.0.1:$port/" {"X-Key" http-secret("api")}))
    t > 300: fx(s {"log" "no answer"} {"quit" true})
    else: assoc(s "t" t)
EOF
# init can't read the environment: two versions of main.ys, one that sets the
# token, swapped into the one folder (the secrets follow the folder's path).
cp "$work/game/main.ys" "$work/get.ys"
sed 's/defn init(env):: {t: 0}/defn init(env):: {t: 0, set: yes}/' "$work/get.ys" > "$work/set.ys"

fails=0
pass() { echo "ok   $1"; }
fail() { echo "FAIL $1"; fails=$((fails + 1)); }
expect() { if grep -q -- "$2" "$3"; then pass "$1"; else fail "$1 (no \"$2\" in $3)"; sed 's/^/     | /' "$3"; fi; }
clean() {
  local f
  for f in "$@"; do if grep -rq -- "$TOKEN" "$f" 2>/dev/null; then fail "the token is in $f"; fi; done
}

# run NAME set|get [env...]: one run, under its own HOME, log in $work/NAME.log
run() {
  local name=$1 game=$2; shift 2
  cp "$work/$game.ys" "$work/game/main.ys"
  env "$@" timeout 60 xvfb-run -a -s "-screen 0 320x240x24" "$bin" run "$work/game" --mute --record "$work/$name.rec" >"$work/$name.log" 2>&1
  clean "$work/$name.log" "$work/$name.rec"
}

secrets_file() { ls "$1"/.local/share/GAY\ Engine/secrets/game*-*.json 2>/dev/null | head -1; }

# 1. No session bus: plain file.
H1=$work/home1; mkdir -p "$H1"
run nobus set HOME="$H1" XDG_DATA_HOME= DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
expect "no bus: answered with the secret" "answer true true" "$work/nobus.log"
expect "no bus: said once" "no OS keychain" "$work/nobus.log"
f=$(secrets_file "$H1")
if [ -n "$f" ] && grep -q "$TOKEN" "$f" && [ "$(stat -c %a "$f")" = 600 ]; then pass "no bus: plain 0600 file"; else fail "no bus: plain 0600 file ($f)"; fi

# 2 and 3 in one D-Bus session with gnome-keyring.
export bin work TOKEN port
export -f run clean pass fail expect secrets_file
dbus-run-session -- bash -c '
  fails=0
  pass() { echo "ok   $1"; }
  fail() { echo "FAIL $1"; fails=$((fails + 1)); }
  H=$work/home2; mkdir -p "$H/.local/share/keyrings"
  export HOME=$H XDG_DATA_HOME=
  # Locked: the daemon runs, but no collection is unlocked (and no prompter can ask).
  gnome-keyring-daemon --components=secrets --replace -d >/dev/null 2>&1
  sleep 1
  run locked set HOME=$H
  expect "locked keyring: answered with the secret" "answer true true" "$work/locked.log"
  expect "locked keyring: falls back to the file" "no OS keychain" "$work/locked.log"
  f=$(secrets_file "$H")
  grep -q "$TOKEN" "$f" && pass "locked keyring: plain file" || fail "locked keyring: plain file"
  # Unlocked: the plain file is sealed once, the key is in the keyring.
  echo -n test | gnome-keyring-daemon --unlock --components=secrets --replace -d >/dev/null 2>&1
  sleep 1
  run unlocked get HOME=$H
  expect "unlocked: answered with the secret" "answer true true" "$work/unlocked.log"
  expect "unlocked: sealed the plain file" "sealed .* with a key in the OS keychain" "$work/unlocked.log"
  id=$(basename "$f" .json)
  if grep -q "$TOKEN" "$f"; then fail "unlocked: plaintext left in $f"; else pass "unlocked: no plaintext in the file"; fi
  grep -q "\"nonce\"" "$f" && pass "unlocked: an envelope" || fail "unlocked: an envelope"
  [ -n "$(secret-tool lookup service "GAY Engine" username "$id")" ] && pass "unlocked: the key is in the keyring" || fail "unlocked: no key in the keyring"
  run again get HOME=$H
  expect "unlocked: a second run reads it" "answer true true" "$work/again.log"
  # Locked again with a sealed file: refused, the file left alone.
  sum=$(sha256sum "$f")
  gnome-keyring-daemon --components=secrets --replace -d >/dev/null 2>&1
  sleep 1
  run relocked set HOME=$H
  expect "relocked: requests answer locked" "secrets are locked" "$work/relocked.log"
  [ "$(sha256sum "$f")" = "$sum" ] && pass "relocked: the sealed file is left alone" || fail "relocked: the sealed file changed"
  # --secrets file with a sealed file: locked too.
  run forced get HOME=$H GAY_SECRETS=file
  expect "GAY_SECRETS=file: a sealed file stays locked" "secrets are locked" "$work/forced.log"
  # forget: the file and the key go.
  echo -n test | gnome-keyring-daemon --unlock --components=secrets --replace -d >/dev/null 2>&1
  sleep 1
  HOME=$H "$bin" secrets forget "$id" > "$work/forget.log" 2>&1
  expect "forget: removed the file" "removed" "$work/forget.log"
  expect "forget: removed the key" "removed the key" "$work/forget.log"
  [ -z "$(secret-tool lookup service "GAY Engine" username "$id")" ] && [ ! -e "$f" ] && pass "forget: nothing left" || fail "forget: something left"
  exit $fails
'
fails=$((fails + $?))
if [ "$fails" -gt 0 ]; then echo "$fails failed"; exit 1; fi
echo "keychain tests passed"
