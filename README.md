# LHub

A GTK4/libadwaita app ("LHub") for the Logitech G502 HERO mouse and G733 headset on Linux,
in place of G HUB. Written in Rust, made for Omarchy (Arch, Hyprland). The interface is in Croatian.

## What it does

- **G502 HERO:** DPI levels, report rate, buttons, lighting and the 5 on-board profiles.
- **G733:** 10-band equalizer, sidetone, lighting, auto power-off and battery level.
- **Battery in the background:** `lhub --pozadina` sends low and full notifications and feeds a
  battery widget for the Omarchy bar (`traka/damir.lhub`).
- **Clean microphone:** removes keyboard and fan noise from the G733 microphone through PipeWire.
- Mouse changes are written only after "Primijeni". A first copy of the settings is saved before
  the first write and can be restored.

## Requirements

- Rust, GTK 4, libadwaita and librsvg
- `libratbag` (ratbagd) for the mouse, `headsetcontrol` for the headset battery
- Optional: `noise-suppression-for-voice` for the clean microphone

## Build and run

```bash
cargo build --locked
target/debug/lhub
```

Without real devices:

```bash
LHUB_DEMO_SLUSALICE=1 target/debug/lhub --demo-mis
```

## Install for the current user

```bash
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/scalable/apps
ln -sfn "$PWD/target/debug/lhub" ~/.local/bin/lhub
cp data/*.desktop ~/.local/share/applications/
cp data/*.svg ~/.local/share/icons/hicolor/scalable/apps/
```

The app reads the active profile and DPI level straight from the mouse. That needs access to its
hidraw device:

```bash
sudo cp data/70-moji-uredjaji-mis.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

Battery notifications and the bar widget (Omarchy):

```bash
cp data/lhub.service ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now lhub.service
cp -r traka/damir.lhub ~/.config/omarchy/plugins/
omarchy bar put damir.lhub --section right
```

The first copy of the mouse settings stays in `~/.local/share/moji-uredjaji`, and the udev rules
file keeps its name too: both predate the rename to LHub, and moving the folder would lose the copy.

## Tests

```bash
cargo test --locked
```

The tests use fake devices. The window checks need a display and are skipped without one.
`real_mouse_read` is ignored by default; it only reads the connected mouse.

## Limits

- DPI values 1050, 2950, 4750, 7050 and 6400 are locked until unlocked by hand: libratbag cannot
  write them back once they are changed.
- No firmware updates, macros or per-game profiles.
