#!/usr/bin/env bash
# Prepare a release on the current branch: run the full checks, turn CHANGELOG's
# Unreleased section into the new version, bump every version number, build the
# engine and the browser REPL bundle, and commit. It never tags or pushes: you
# read the commit, push it and open its pull request (the commands are printed at the
# end); merging that pull request publishes (.github/workflows/release-publish.yml).
#
#   scripts/release.sh 0.2.0            # or: patch | minor | major
#   scripts/release.sh minor --dry-run  # show what would change; run, write and build nothing
#
# Options:
#   --dry-run       print the plan and the file diffs, then stop
#   --skip-checks   don't build the wasm packages and run cargo xtask check --full first
#   --no-build      don't build the engine and out/artifact/ afterwards
#   --no-commit     leave the changes in the working tree
#   --date DATE     the release date in CHANGELOG (default: today, YYYY-MM-DD)
#   --allow-dirty   run on a working tree with uncommitted changes
#
# Version numbers it changes (all in-repo packages share the engine's version):
# every Cargo.toml [package] version and its entry in each Cargo.lock (the browser
# takes its version from web/engine's; a Rust test checks it matches), editors/vscode's
# package.json and package-lock.json, and the `since` of config keys added since the last
# release (crates/gay-formats/src/config_keys.rs), and the `engine:` of the built-in plugins (plugins/*,
# editor/plugins/*) and of the built-in editor (editor/main.ys) to the new major.minor. File formats (crates/gay-formats/src/version.rs FILE_FORMAT, RECORDING_FORMAT)
# are separate numbers and stay as they are.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() { sed -n '2,/^[^#]/s/^# \{0,1\}//p' "$0"; }

target=""
dry=0 checks=1 build=1 commit=1 dirty=0
date=$(date +%Y-%m-%d)
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) dry=1 ;;
    --skip-checks) checks=0 ;;
    --no-build) build=0 ;;
    --no-commit) commit=0 ;;
    --allow-dirty) dirty=1 ;;
    --date) date="${2:?--date needs YYYY-MM-DD}"; shift ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "unknown option: $1" >&2; exit 2 ;;
    *) [ -z "$target" ] || { echo "one version only (got $target and $1)" >&2; exit 2; }
       target="$1" ;;
  esac
  shift
done
[ -n "$target" ] || { usage >&2; exit 2; }
[[ "$date" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || { echo "--date must be YYYY-MM-DD, not $date" >&2; exit 2; }

say() { printf '\n== %s\n' "$*"; }
# timed NAME COMMAND...: run COMMAND and add its seconds to out/release/timings.tsv
# (NAME, ok/FAIL, seconds), printed as a table at the end. xtask check keeps its own steps'
# times in out/check/timings.tsv.
timings=out/release/timings.tsv
timed() {
  local name="$1" start=$SECONDS rc=0; shift
  "$@" || rc=$?
  printf '%s\t%s\t%s\n' "$name" "$([ $rc = 0 ] && echo ok || echo FAIL)" $((SECONDS - start)) >>"$timings"
  return $rc
}
die() { echo "release: $*" >&2; exit 1; }

current=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
[ -n "$current" ] || die "no version in Cargo.toml"

# The new version: given outright, or the next patch/minor/major one.
IFS=. read -r ma mi pa <<<"$current"
case "$target" in
  patch) new="$ma.$mi.$((pa + 1))" ;;
  minor) new="$ma.$((mi + 1)).0" ;;
  major) new="$((ma + 1)).0.0" ;;
  *) new="${target#v}" ;;
esac
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version must look like 1.2.3 (or patch, minor, major), not $target"
# Newer than the current one, compared number by number.
[ "$(printf '%s\n%s\n' "$current" "$new" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1)" = "$new" ] \
  && [ "$new" != "$current" ] || die "$new is not newer than the current version $current"

echo "release: $current -> $new ($date)$([ $dry = 1 ] && echo ', dry run')"
mkdir -p "$(dirname "$timings")" && : >"$timings"

# --- preconditions -------------------------------------------------------------
# The CHANGELOG and version edits, in Python. $1: check (only find problems), dry (print
# the diffs) or write. The paths it changes go to $changed.
changed=$(mktemp) edited=0
# A failure after the edits leaves them in the working tree, and a rerun would bump from
# the new version, so say how to start over.
on_exit() {
  local rc=$?
  if [ $rc != 0 ] && [ $edited = 1 ]; then
    echo "release: stopped with the edits in the working tree; to start over:" >&2
    echo "  git checkout -- $(tr '\n' ' ' <"$changed")" >&2
  fi
  rm -f "$changed"
}
trap on_exit EXIT
apply_edits() { python3 - "$current" "$new" "$date" "$1" "$changed" <<'PY'
import difflib, json, pathlib, re, subprocess, sys

old, new, date, mode, changed = sys.argv[1:6]
edits = {}  # path -> new text

def edit(path, text):
    p = pathlib.Path(path)
    if p.read_text() != text:
        edits[path] = text

def fail(msg):
    sys.exit(f"release: {msg}")

# CHANGELOG: "## Unreleased" keeps its place, empty, and its entries move under
# "## <new> (<date>)".
log = pathlib.Path("CHANGELOG.md").read_text()
m = re.search(r"^## Unreleased[ \t]*\n(.*?)(?=^## )", log, re.M | re.S)
if not m:
    fail("CHANGELOG.md has no '## Unreleased' section followed by an older version")
if not m.group(1).strip():
    fail("CHANGELOG.md's Unreleased section is empty: nothing to release")
if re.search(rf"^## {re.escape(new)}\b", log, re.M):
    fail(f"CHANGELOG.md already has a {new} section")
edit("CHANGELOG.md",
     log[:m.start()] + f"## Unreleased\n\n## {new} ({date})\n\n" + m.group(1).strip("\n") + "\n\n" + log[m.end():])

# Every in-repo Cargo package (tracked Cargo.toml files) at the old version.
tomls = subprocess.run(["git", "ls-files", "*Cargo.toml", "Cargo.toml"],
                       capture_output=True, text=True, check=True).stdout.split()
names = []
for path in tomls:
    text = pathlib.Path(path).read_text()
    pkg = re.search(r"^\[package\]\n(.*?)(?=^\[|\Z)", text, re.M | re.S)
    if not pkg:
        continue
    name = re.search(r'^name = "([^"]+)"', pkg.group(1), re.M)
    ver = re.search(r'^version = "([^"]+)"', pkg.group(1), re.M)
    if not (name and ver):
        continue
    if ver.group(1) != old:
        if ver.group(1) != "0.0.0":  # fuzz/ is 0.0.0 on purpose
            mode == "check" or print(f"note: {path} is at {ver.group(1)}, not {old}; left alone")
        continue
    names.append(name.group(1))
    s = pkg.start(1) + ver.start()
    e = pkg.start(1) + ver.end()
    edit(path, text[:s] + f'version = "{new}"' + text[e:])

# Their entries in every Cargo.lock: path packages have no `source` line.
for path in subprocess.run(["git", "ls-files", "*Cargo.lock", "Cargo.lock"],
                           capture_output=True, text=True, check=True).stdout.split():
    text = pathlib.Path(path).read_text()
    def bump(b):
        block = b.group(0)
        n = re.search(r'^name = "([^"]+)"', block, re.M)
        if n and n.group(1) in names and "\nsource = " not in block:
            block = re.sub(rf'^version = "{re.escape(old)}"$', f'version = "{new}"', block, flags=re.M)
        return block
    edit(path, re.sub(r"^\[\[package\]\]\n.*?(?=^\[\[package\]\]|\Z)", bump, text, flags=re.M | re.S))

# The VS Code extension ships with the engine.
for path in ["editors/vscode/package.json", "editors/vscode/package-lock.json"]:
    p = pathlib.Path(path)
    if not p.exists():
        continue
    text = p.read_text()
    data = json.loads(text)
    # Only the package's own version lines: the top one, and packages[""] in the lock.
    spots = [data.get("version")]
    if "packages" in data:
        spots.append(data["packages"].get("", {}).get("version"))
    if old not in spots:
        mode == "check" or print(f"note: {path} is not at {old}; left alone")
        continue
    count = (data.get("version") == old) + (data.get("packages", {}).get("", {}).get("version") == old)
    text = re.sub(rf'^(  |      )"version": "{re.escape(old)}"', rf'\1"version": "{new}"', text,
                  count=count, flags=re.M)
    edit(path, text)

# The built-in plugins name the engine's release line (a Rust test checks they do).
for path in subprocess.run(["git", "ls-files", "plugins/*/plugin.yaml", "editor/plugins/*/plugin.yaml"],
                           capture_output=True, text=True, check=True).stdout.split():
    text = pathlib.Path(path).read_text()
    edit(path, re.sub(r'^engine: "[0-9.]+"$', 'engine: "' + ".".join(new.split(".")[:2]) + '"', text, flags=re.M))
# So does the built-in editor's config, or `gay edit` warns about the editor itself (#646).
text = pathlib.Path("editor/main.ys").read_text()
edit("editor/main.ys", re.sub(r'^  engine: "[0-9.]+"$', '  engine: "' + ".".join(new.split(".")[:2]) + '"', text, count=1, flags=re.M))

# Config keys added since the last release arrive in this one (crates/gay-formats/src/config_keys.rs).
# Rows read key("name", Type::X, UNRELEASED, "doc").
keys = pathlib.Path("crates/gay-formats/src/config_keys.rs").read_text()
edit("crates/gay-formats/src/config_keys.rs", re.sub(r'(key\("[a-z-]+", Type::\w+, )UNRELEASED\b', rf'\g<1>"{new}"', keys))

if mode == "check":
    sys.exit(0)
for path, text in edits.items():
    if mode == "dry":
        before = pathlib.Path(path).read_text().splitlines(keepends=True)
        diff = list(difflib.unified_diff(before, text.splitlines(keepends=True), f"a/{path}", f"b/{path}", n=1))
        # A Cargo.lock diff is one line per package; the CHANGELOG one shows only its heading.
        sys.stdout.writelines(diff[:40])
        if len(diff) > 40:
            print(f"... ({len(diff) - 40} more diff lines)")
    else:
        pathlib.Path(path).write_text(text)
        print(f"updated {path}")
pathlib.Path(changed).write_text("".join(f"{p}\n" for p in edits))
print(f"{len(edits)} files {'would change' if mode == 'dry' else 'changed'}; packages: {', '.join(names)}")
PY
}

apply_edits check  # a bad CHANGELOG stops here, before 12 minutes of checks
problems=()
if [ -n "$(git status --porcelain --untracked-files=no)" ] && [ $dirty = 0 ]; then
  problems+=("the working tree has uncommitted changes (commit them, or pass --allow-dirty)")
fi
if git rev-parse -q --verify "refs/tags/v$new" >/dev/null; then
  problems+=("tag v$new already exists")
elif remote_tags=$(timeout 20 git ls-remote --tags origin "v$new" 2>/dev/null) && [ -n "$remote_tags" ]; then
  problems+=("tag v$new already exists on origin")
fi
if [ ${#problems[@]} -gt 0 ]; then
  for p in "${problems[@]}"; do echo "release: $p" >&2; done
  [ $dry = 1 ] && echo "(dry run: carrying on to show the plan)" >&2 || exit 1
fi

# --- 1. checks -------------------------------------------------------------------
say "1/4 checks: scripts/build-web.sh, cargo xtask check --full"
if [ $dry = 1 ]; then echo "would run scripts/build-web.sh and cargo xtask check --full"
elif [ $checks = 0 ]; then echo "skipped (--skip-checks)"
else
  # The browser steps of xtask check (web-e2e, net-physics) skip without the wasm packages.
  # build-web.sh reads each wasm crate's own target/, so not a shared CARGO_TARGET_DIR.
  timed build-web env -u CARGO_TARGET_DIR scripts/build-web.sh || die "scripts/build-web.sh failed; nothing was changed"
  timed check cargo xtask check --full || die "checks failed (logs in out/check/); nothing was changed"
fi

# --- 2. changelog and version numbers -------------------------------------------
say "2/4 CHANGELOG and version numbers"
if [ $dry = 1 ]; then apply_edits dry; else edited=1; apply_edits write; fi

# --- 3. build ----------------------------------------------------------------------
say "3/4 build: engine, version test, browser REPL bundle (out/artifact/)"
if [ $dry = 1 ]; then
  echo "would run: just notices; cargo build --release --locked; cargo test --locked --bin gay version::; web/build-artifact.sh"
elif [ $build = 0 ]; then
  echo "skipped (--no-build)"
else
  # The third-party notices every build and bundle ships (build/notices.rs): regenerate
  # them, and put notices.yaml in the release commit when the dependencies changed.
  timed notices env GAY_NOTICES_REGEN="$(date +%s%N)" cargo check --quiet --locked
  git diff --quiet -- notices.yaml || echo notices.yaml >>"$changed"
  timed build cargo build --release --locked
  # The version constants agree (crates/gay-formats/src/version.rs checks web/engine's crate and the prelude).
  timed version-test cargo test --locked --bin gay -q version::
  got=$("${CARGO_TARGET_DIR:-target}/release/gay" --version)
  [[ "$got" == *"$new"* ]] || die "gay --version says '$got', not $new"
  echo "$got"
  # build-web.sh reads each wasm crate's own target/, so not a shared CARGO_TARGET_DIR.
  timed repl-bundle env -u CARGO_TARGET_DIR web/build-artifact.sh
fi

# --- 4. commit -----------------------------------------------------------------------
say "4/4 commit"
mapfile -t files <"$changed"
if [ $dry = 1 ]; then echo "would commit the files above as \"Release $new\""
elif [ $commit = 0 ]; then echo "skipped (--no-commit); changed: ${files[*]}"
else
  git commit -q -m "Release $new" -- "${files[@]}"
  edited=0
  git log --oneline -1
fi

if [ -s "$timings" ]; then
  echo
  echo "step times (seconds; xtask check's own steps are in out/check/timings.tsv):"
  awk -F'\t' '{ printf "  %-14s %-4s %6s\n", $1, $2, $3 }' "$timings"
fi

cat <<EOF

Next, by hand (this script never tags or pushes):
  git push origin HEAD:release/v$new
  # open the pull request "Release $new" from release/v$new into main and merge it:
  # the Release: publish workflow then tags v$new and makes the GitHub Release
$([ $build = 1 ] && [ $dry = 0 ] && echo "The browser REPL bundle is in out/artifact/.")
EOF
