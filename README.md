# open-8bitdo

An open-source manager for 8BitDo controllers on Linux. It shows connected
controllers and their battery level; button mapping, profiles, stick and
trigger settings are planned. Community project, **not affiliated with 8BitDo**.

> Status: early skeleton. Controller detection works; the Ultimate 2 vendor
> protocol is being reverse-engineered (see [docs/protocol/ultimate2.md](docs/protocol/ultimate2.md)).
> Battery levels appear today only where the Linux kernel already exposes them.

## Supported controllers

| Controller | Detect | Battery | Mapping |
|---|---|---|---|
| Ultimate 2 | ✅ | 🚧 | 🚧 |

## Install

| Distro | Package |
|---|---|
| Debian, Ubuntu, Mint, Pop!_OS | `.deb` from Releases |
| Fedora, openSUSE | `.rpm` from Releases |
| Arch, Manjaro | AUR `open-8bitdo`, or `.pkg.tar.zst` from Releases |
| Alpine | `.apk` from Releases |
| Any distro | `.AppImage`, Flatpak, or `.tar.gz` |

The `.deb`, `.rpm`, Arch and Alpine packages set up controller access for you.
With the AppImage, Flatpak or tarball, the app shows a **Set up access** button
the first time; it asks for your password once.

## Command line

```sh
o8 list               # one line per controller
o8 list --interfaces  # every HID interface (useful for bug reports)
o8 battery
```

Protocol diagnostics for the Ultimate 2 (read-only, nothing is written to the
controller):

```sh
o8 probe battery                  # raw reply to the vendor battery query
o8 probe config --save u2.bin     # read the profiles and keep a copy
o8 config show u2.bin             # decode a saved copy, no controller needed
```

In the app, open a file saved with `o8 probe config --save` (or start
`open-8bitdo u2.bin`), then edit the name, button map, sticks, triggers and
vibration of each of the 3 profiles, and save. It edits the file only; nothing is sent to the
controller yet. The first save over a file keeps a `.bak` copy.

## Build from source

Needs Rust (stable) plus the fontconfig and xkbcommon development files:

| Distro | Command |
|---|---|
| Fedora | `sudo dnf install fontconfig-devel libxkbcommon-devel` |
| Debian/Ubuntu | `sudo apt install libfontconfig-dev libxkbcommon-dev` |
| Arch | `sudo pacman -S fontconfig libxkbcommon` |

On immutable systems (Bluefin, Silverblue, Bazzite), build inside a toolbox.

```sh
make run        # debug build of the app
make test lint
make packages   # .deb .rpm .pkg.tar.zst .apk in dist/ (uses nfpm or podman)
make appimage   # needs appimagetool
make tarball
make flatpak    # needs flatpak-builder and packaging/flatpak/cargo-sources.json
```

No usable OpenGL (VMs, remote sessions)? The app restarts itself with the CPU
renderer; force it with `SLINT_BACKEND=winit-software open-8bitdo`.

## Layout

```
crates/core       domain types and the Transport port (no I/O)
crates/protocol   per-model HID commands, backed by documented captures
crates/hid        hidraw adapter + kernel battery fallback
crates/service    workflows shared by CLI and GUI
crates/cli        `o8`
app/              Slint GUI (ui/*.slint)
packaging/        udev rule, desktop entry, nfpm, AppImage, Flatpak, AUR
docs/protocol/    protocol notes
```

Dependencies point inward: `core` ← `protocol`/`hid` ← `service` ← `cli`/`app`.

## Legal

The protocol is studied for interoperability. This repository contains no
code, images or firmware from 8BitDo; do not add any. "8BitDo" is a trademark
of its owner and is used only to say which hardware this works with.

## License

GPL-3.0-or-later.
