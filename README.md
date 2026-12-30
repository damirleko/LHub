# LHub

A GTK4/libadwaita app ("LHub") for the Logitech G502 HERO mouse and G733 headset on Linux,
in place of G HUB. Written in Rust, made for Omarchy (Arch, Hyprland). The interface is in Croatian.

## What it does

- **G502 HERO:** DPI levels, report rate, buttons, lighting and the 5 on-board profiles.
- **G733:** 10-band equalizer, sidetone, lighting, auto power-off and battery level.
- **Battery in the background:** `lhub --pozadina` sends low and full notifications, a short card
  when the headset is switched on, and feeds a battery widget for the Omarchy bar
  (`traka/damir.lhub`). It also sends a card when the G733 microphone button is pressed. The
  headset does not report its mute state, so presses are counted since it was switched on.
- **Microphone light:** in the wide window the drawn microphone has a sign under it, red when the
  G733 microphone is muted and green when it is live (heard from the microphone itself, only while
  the page is seen; nothing is stored).
- **Clean microphone:** removes keyboard and fan noise from the G733 microphone through PipeWire.
- Mouse changes are written only after "Primijeni". A first copy of the settings is saved before
  the first write and can be restored.

## Requirements

- Rust, GTK 4, libadwaita and librsvg
- `libratbag` (ratbagd) for the mouse, `headsetcontrol` for the headset battery percentage
- Optional: `noise-suppression-for-voice` for the clean microphone

## Build and run

```bash
cargo build --locked
target/debug/lhub
```

Without real devices (saves a picture of the window and closes):

```bash
LHUB_DEMO_SLUSALICE=1 target/debug/lhub --demo-mis --screenshot /tmp/lhub.png
```

`--demo-mis` works only with `--screenshot`: otherwise an LHub that is already open would come to
the front instead, and that one writes to the real mouse. Add `--tab slusalice` for the headset page.

## Install for the current user

```bash
tools/instaliraj.sh
```

This copies the program to `~/.local/bin`, with the menu entry, the icon, the background service and
the bar widget. Run it again after an update: an open window keeps the old version until it is
closed.

The app reads the active profile and DPI level straight from the mouse. That needs access to its
hidraw device:

```bash
sudo cp data/70-moji-uredjaji-mis.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

Battery notifications and the bar widget (Omarchy) are switched on once:

```bash
systemctl --user enable --now lhub.service
omarchy bar put damir.lhub --section right
```

What was already notified is kept in `~/.local/state/lhub`, so a new login repeats nothing.

The first copy of the mouse settings stays in `~/.local/share/moji-uredjaji`, and the udev rules
file keeps its name too: both predate the rename to LHub, and moving the folder would lose the copy.

## Tests

```bash
tools/testovi.sh
```

This runs every test side by side, the window checks on invisible displays and the bar widget's
tests (`traka/test`), and fails if any of them did not run. It needs `sway`, `dbus-daemon`,
`python3` and Qt's `qmltestrunner` (`qt6-declarative`). The tests use fake devices. With `cargo test --locked` alone the window
checks open real windows, and without a display they are skipped but still reported as `ok`.
`real_mouse_read` is ignored by default; it only reads the connected mouse.

## Limits

- DPI values 1050, 2950, 4750, 7050 and 6400 are locked until unlocked by hand: libratbag cannot
  write them back once they are changed.
- No firmware updates, macros or per-game profiles.
