#!/bin/bash
# Runs every test on an invisible display (its own headless sway), so the window checks really run.
# Without a display `cargo test` skips them and still says "ok"; here that is a failure.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v sway >/dev/null || { echo "Nema programa sway, pa nema ni nevidljivog zaslona." >&2; exit 1; }

dir="$(mktemp -d /tmp/lhub-testovi.XXXXXX)"
sway_pid=
rest_pid=
cleanup() {
  if [ -n "$rest_pid" ]; then kill "$rest_pid" 2>/dev/null || true; fi
  if [ -n "$sway_pid" ]; then
    kill "$sway_pid" 2>/dev/null || true
    wait "$sway_pid" 2>/dev/null || true
  fi
  rm -rf "$dir"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

printf 'xwayland disable\noutput HEADLESS-1 resolution 1920x1080\n' > "$dir/sway.conf"
env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
  XDG_RUNTIME_DIR="$dir" sway -c "$dir/sway.conf" >"$dir/sway.log" 2>&1 &
sway_pid=$!

display=
for _ in $(seq 100); do
  for socket in "$dir"/wayland-*; do
    if [ -S "$socket" ]; then display="${socket##*/}"; fi
  done
  if [ -n "$display" ] || ! kill -0 "$sway_pid" 2>/dev/null; then break; fi
  sleep 0.1
done
if [ -z "$display" ]; then
  echo "Nevidljivi zaslon se nije pokrenuo:" >&2
  tail -n 20 "$dir/sway.log" >&2
  exit 1
fi

# Only this display: no way back to the one the person is using.
run_tests() {
  env -u DISPLAY XDG_RUNTIME_DIR="$dir" WAYLAND_DISPLAY="$display" GDK_BACKEND=wayland LHUB_TEST_NEEDS_DISPLAY=1 \
    cargo test --locked --offline "$@"
}

run_tests --no-run
# The window checks take most of the time, so the rest runs beside them. Together: all of `cargo test`.
{ run_tests --lib --test '*' && run_tests --doc; } >"$dir/rest.log" 2>&1 &
rest_pid=$!
failed=0
run_tests --bins 2>&1 | tee "$dir/windows.log" || failed=1
wait "$rest_pid" || failed=1
cat "$dir/rest.log"

# LHUB_TEST_NEEDS_DISPLAY fails a skipped check; this also notices one that is gone or renamed.
if ! grep -q '^test ui_tests::window_checks \.\.\. ok' "$dir/windows.log"; then
  echo "Test prozora (window_checks) nije prošao ili se nije izvršio." >&2
  failed=1
fi
if [ "$failed" != 0 ]; then
  echo "Testovi ne prolaze." >&2
  exit 1
fi
echo "Svi testovi prolaze, i test prozora na nevidljivom zaslonu."
