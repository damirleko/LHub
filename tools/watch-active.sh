#!/bin/bash
# Read-only helper: polls ratbagd for the active profile and active DPI level of the G502 HERO
# and prints a line whenever they change. Used to check whether ratbagd notices presses of the
# DPI / profile buttons on the mouse itself. Usage: tools/watch-active.sh [seconds] [hidrawN]
R=/org/freedesktop/ratbag1
DUR=${1:-300}
DEV=${2:-hidraw0}
last=""
end=$((SECONDS + DUR))
while [ $SECONDS -lt $end ]; do
  s="nema aktivnog profila"
  for p in 0 1 2 3 4; do
    a=$(busctl --system get-property org.freedesktop.ratbag1 $R/profile/$DEV/p$p org.freedesktop.ratbag1.Profile IsActive 2>&1)
    if [ "$a" = "b true" ]; then
      s="profil=p$p"
      for r in 0 1 2 3 4; do
        ra=$(busctl --system get-property org.freedesktop.ratbag1 $R/resolution/$DEV/p$p/r$r org.freedesktop.ratbag1.Resolution IsActive 2>&1)
        [ "$ra" = "b true" ] && s="$s dpi_razina=r$r"
      done
    fi
  done
  if [ "$s" != "$last" ]; then
    echo "$(date +%T) $s"
    last="$s"
  fi
  sleep 0.5
done
