#!/usr/bin/env bash
# scripts/ci-setup.sh [--full]: everything `cargo xtask check` needs on a GitHub runner
# (Ubuntu), so that under CI (GAY_CI) no test or step is skipped for a missing
# prerequisite. .github/workflows/ci.yml runs it; with --full (full-check.yml: the nightly,
# hand-started and release runs) also what only `check --full` uses. A skip CI can't avoid is listed,
# with why, in scripts/ci-skips.txt.
#
#   always   the build's and tests' packages (ALSA, udev, nasm, lavapipe, Xvfb, xdotool,
#            ImageMagick, the keychain's gnome-keyring, ffmpeg for `gay record`'s mp4,
#            a CJK font), stable Rust with clippy and wasm32, cargo-deny, wasm-bindgen-cli and the
#            browser package (scripts/build-web.sh engine), Playwright with
#            Chromium, wrangler (the gay-server apps as Workers)
#   --full        nightly with Miri and cargo-fuzz, and Kani
#   --build-only  only the packages and Rust (the job that makes the release commit)
set -euo pipefail
cd "$(dirname "$0")/.."

full=0 build_only=0
case "${1:-}" in
  --full) full=1 ;;
  --build-only) build_only=1 ;;
  "") ;;
  *) echo "usage: scripts/ci-setup.sh [--full | --build-only]" >&2; exit 2 ;;
esac

step() { echo "::group::$*"; }
end() { echo "::endgroup::"; }

step "apt packages"
sudo apt-get update
# audio (rodio) and gamepad (gilrs) need the first two, the video plugin's decoder nasm;
# lavapipe, Xvfb, xdotool and ImageMagick let the headless renderer and window tests run;
# winit loads libxkbcommon-x11 at run time to open a window under Xvfb; gnome-keyring,
# libsecret-tools and dbus are the keychain test's; ffmpeg the mp4 part of the record test
# (crates/gay/tests/cli.rs); fonts-wqy-zenhei the system-font tests (gay-desktop sysfont.rs).
sudo apt-get install -y libasound2-dev libudev-dev nasm mesa-vulkan-drivers xvfb xdotool imagemagick \
  libxkbcommon-x11-0 gnome-keyring libsecret-tools dbus ffmpeg fonts-wqy-zenhei
end

step "Rust"
rustup toolchain install stable --profile minimal -c clippy
rustup default stable
rustup target add wasm32-unknown-unknown
end
[ $build_only = 1 ] && exit 0

# The licences step (deny.toml): the release's own binary, since building it takes minutes.
step "cargo-deny"
v=0.22.3 sum=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c
n=cargo-deny-$v-x86_64-unknown-linux-musl d=$(mktemp -d)
curl -fsSL --retry 3 -o "$d/deny.tar.gz" "https://github.com/EmbarkStudios/cargo-deny/releases/download/$v/$n.tar.gz"
echo "$sum  $d/deny.tar.gz" | sha256sum -c -
tar xzf "$d/deny.tar.gz" -C "$d"
mkdir -p ~/.cargo/bin && install -m 755 "$d/$n/cargo-deny" ~/.cargo/bin/
rm -r "$d"
end

step "Browser package (scripts/build-web.sh: wasm-bindgen-cli, web/engine/pkg)"
scripts/build-web.sh engine
end

step "Playwright with Chromium, wrangler, TypeScript (web-types: tsc -p web/jsconfig.json)"
npm install -g playwright wrangler@4 typescript@7.1.2
playwright install --with-deps chromium
end

# web/*.e2e.ys drive the runner's own Chrome, and the driver takes only its own version of it.
step "Chrome and chromedriver"
google-chrome --version
chromedriver --version
end

if [ $full = 1 ]; then
  step "nightly with Miri, cargo-fuzz (fuzz and miri steps)"
  rustup toolchain install nightly --profile minimal --component miri
  cargo +nightly miri setup
  # Kept in the cargo cache (full-check.yml): installed only when missing.
  cargo fuzz --version >/dev/null 2>&1 || cargo install cargo-fuzz --locked
  end

  step "Kani (kani step)"
  cargo kani --version >/dev/null 2>&1 || cargo install --locked kani-verifier
  cargo kani setup
  end
fi
