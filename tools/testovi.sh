#!/bin/bash
# Runs every test, side by side. The window checks are shared out over several processes, each on an
# invisible display of its own (headless sway), so no window opens on the person's screen.
# The bar widget's tests (traka/test) run with Qt's offscreen platform.
# With --popis it also lists the window checks and how long each took.
# Without a display `cargo test` skips the window checks and still says "ok"; here that is a failure.
set -euo pipefail
cd "$(dirname "$0")/.."
parts=6

command -v sway >/dev/null || { echo "Nema programa sway, pa nema ni nevidljivog zaslona." >&2; exit 1; }

dir="$(mktemp -d /tmp/lhub-testovi.XXXXXX)"
cleanup() {
  # Only what this script started: tests and displays still running, each with what it started itself
  # (setsid below gives each a process group of its own).
  local pid
  for pid in $(jobs -pr); do
    # The group is there once setsid has run; before that only the process itself.
    kill -- "-$pid" 2>/dev/null || kill "$pid" 2>/dev/null || true
  done
  wait 2>/dev/null || true
  rm -rf "$dir"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

cargo test --locked --offline --no-run --message-format=json-render-diagnostics >"$dir/build.json"
python3 - "$dir/build.json" >"$dir/binaries" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("executable") and m["profile"]["test"]:
        print(m["target"]["kind"][0], m["target"]["name"], m["executable"])
PY
window_tests="$(awk '$1 == "bin" { print $3 }' "$dir/binaries")"

printf 'xwayland disable\noutput HEADLESS-1 resolution 1920x1080\n' >"$dir/sway.conf"
for i in $(seq "$parts"); do
  mkdir -m 700 "$dir/$i"
  setsid env -u WAYLAND_DISPLAY -u DISPLAY -u SWAYSOCK WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 \
    XDG_RUNTIME_DIR="$dir/$i" sway -c "$dir/sway.conf" >"$dir/$i/sway.log" 2>&1 &
done

names=()
pids=()
# start <name> <runtime folder> <command...>: in the background, with its output in <name>.log.
start() {
  local name="$1" runtime="$2"
  shift 2
  mkdir -p -m 700 "$runtime"
  setsid env -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$runtime" "$@" >"$dir/$name.log" 2>&1 &
  names+=("$name")
  pids+=("$!")
}

while read -r kind name binary; do
  start "$kind-$name" "$dir/run-$kind-$name" "$binary" --skip ui_tests::window_checks
done <"$dir/binaries"
start doc "$dir/run-doc" cargo test --locked --offline --doc
start traka "$dir/run-traka" QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qmltestrunner -input traka/test

for i in $(seq "$parts"); do
  display=
  for _ in $(seq 100); do
    for socket in "$dir/$i"/wayland-*; do
      if [ -S "$socket" ]; then display="${socket##*/}"; fi
    done
    if [ -n "$display" ]; then break; fi
    sleep 0.1
  done
  if [ -z "$display" ]; then
    echo "Nevidljivi zaslon se nije pokrenuo:" >&2
    tail -n 20 "$dir/$i/sway.log" >&2
    exit 1
  fi
  start "prozori-$i" "$dir/$i" WAYLAND_DISPLAY="$display" GDK_BACKEND=wayland LHUB_TEST_NEEDS_DISPLAY=1 \
    LHUB_TEST_PART="$i/$parts" "$window_tests" --exact ui_tests::window_checks --nocapture
done

failed=0
for k in "${!pids[@]}"; do
  if ! wait "${pids[$k]}"; then
    failed=1
    echo "--- NE PROLAZI: ${names[$k]}" >&2
    tail -n 60 "$dir/${names[$k]}.log" >&2
  fi
done

# Every window check must have run once, in one of the parts.
cat "$dir"/prozori-*.log | grep -oE 'check [0-9]+/[0-9]+ .* [0-9]+ ms' | sort -t' ' -k2 -V >"$dir/checks" || true
total="$(sed -n '1s|^check [0-9]*/\([0-9]*\) .*|\1|p' "$dir/checks")"
ran="$(awk '{ print $2 }' "$dir/checks" | sort -u | wc -l)"
if [ -z "$total" ] || [ "$ran" != "$total" ] || [ "$(wc -l <"$dir/checks")" != "$total" ]; then
  echo "Provjere prozora nisu se izvršile sve: $ran od ${total:-?}." >&2
  failed=1
fi

# The parts of the window test are counted by their checks instead.
find "$dir" -maxdepth 1 -name '*.log' ! -name 'prozori-*' -exec grep -h '^test result' {} + | awk '
  { passed += $4; failed += $6; ignored += $8 }
  END { printf "Testovi bez prozora: %d prolazi, %d ne prolazi, %d preskočeno.\n", passed, failed, ignored }'
if [ "${1:-}" = --popis ]; then cat "$dir/checks"; fi
echo "Provjere prozora: $ran od ${total:-?}."
# The totals also count Qt's own setup and cleanup steps, so count the tests themselves.
widget="$(grep -c '^PASS .*::test_' "$dir/traka.log" || true)"
if [ "$widget" != 0 ] && grep -q '^Totals: .* 0 failed, 0 skipped' "$dir/traka.log"; then
  echo "Testovi widgeta za traku: $widget prolazi."
else
  echo "Testovi widgeta za traku nisu prošli ili se nisu izvršili." >&2
  failed=1
fi
if [ "$failed" != 0 ]; then
  echo "Testovi ne prolaze." >&2
  exit 1
fi
echo "Sve prolazi."
