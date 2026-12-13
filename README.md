# terrain

**Winner of UVM CS Fair 2026**

Move things on screen with your real hands. A plain webcam sees your hands, MediaPipe's hand
models (run locally through ONNX Runtime) find 21 points on each, and terrain turns them into
3D hand positions and gestures. Rust, with Bevy and avian3d for the cube world.

Runs on **Linux, Windows and macOS**.

Two ways to use it:

- **Cube world** (`terrain-app`): a row of cubes you pinch to pick up, move and turn; with
  gravity on they fall, bounce and tumble.
  Pinch one cube with both hands to stretch it.
- **Desktop control** (`terrain-desktop`): your hand becomes the mouse for the whole desktop.

## Crates

| Crate | What it does |
| --- | --- |
| `terrain-hands` | Webcam capture, palm detection + hand landmarks, tracking, camera calibration, 3D hand state |
| `terrain-gestures` | Poses (pinch, fist, Vee, finger counts) and the gesture file that maps them to actions |
| `terrain-app` | The cube world (Bevy) |
| `terrain-desktop` | Drives the desktop: virtual input devices (uinput) on Linux, enigo on Windows and macOS |

## Install and run

### Linux

Needs Rust ([rustup.rs](https://rustup.rs)) and Bevy's system libraries.

```sh
# Debian/Ubuntu; on Arch: sudo pacman -S alsa-lib systemd-libs wayland libxkbcommon
sudo apt install libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev
git clone https://github.com/ejorr53040/terrain && cd terrain
cargo run --release -p terrain-app                      # webcam at /dev/video0
cargo run --release -p terrain-app -- --camera /dev/video2
cargo run --release -p terrain-desktop                  # needs write access to /dev/uinput
```

Desktop control writes to `/dev/uinput`: run it as a user in the `input` group (or with a udev
rule giving you that device). While the camera is open terrain turns off its dynamic framerate
and gives it back on exit; set `TERRAIN_CAMERA_KEEP_SETTINGS=1` to leave the camera alone.

### Windows

Download `terrain-windows-x64.zip` from the
[releases](https://github.com/ejorr53040/terrain/releases), unzip it, and run from that folder:

```powershell
.\terrain-app.exe                  # first camera
.\terrain-app.exe --camera 1       # cameras are numbered from 0
.\terrain-desktop.exe
```

Or build from source with Rust and the Visual Studio C++ build tools:

```powershell
git clone https://github.com/ejorr53040/terrain; cd terrain
cargo run --release -p terrain-app
```

### macOS (Apple silicon)

Download `terrain-macos-arm64.zip` from the
[releases](https://github.com/ejorr53040/terrain/releases) and unzip it. The app isn't notarized,
so open it the first time with right-click > Open (or `xattr -dr com.apple.quarantine terrain.app`).

```sh
open terrain.app                                         # the cube world
terrain.app/Contents/MacOS/terrain-app --camera 1        # cameras are numbered from 0
terrain.app/Contents/MacOS/terrain-desktop               # desktop control
```

Allow camera access when asked. Desktop control needs the Accessibility permission: System
Settings > Privacy & Security > Accessibility, for `terrain-desktop` or the terminal you run it
from. To build from source, install Rust and the Xcode command line tools
(`xcode-select --install`), then `cargo run --release -p terrain-app` in a clone.

The release zips carry the hand models in a `models` folder beside the programs; keep it there.

### Flags

| Flag | Program | Does |
| --- | --- | --- |
| `--camera <device>` | both | the webcam: a path like `/dev/video2` on Linux, a number like `1` on Windows and macOS (default `/dev/video0` or `0`) |
| `--replay <fixture.json>` | `terrain-app` | hands from a recorded fixture, looped, e.g. `crates/terrain-app/fixtures/demo-drag.json` |
| `--dry-run` | `terrain-desktop` | track hands and print what it would do, touching nothing |
| `--probe` | `terrain-desktop` | skip the camera and sweep the pointer, to check the desktop takes input |

In the cube world:

| Do | What happens |
| --- | --- |
| Pinch | grab the nearest cube; move and turn your hand to move it |
| Pinch with a second hand | stretch the cube along the line between your hands |
| Rest a hand at the top centre | opens the notch: **gravity**, **calibrate**, **reset**, **preview** |
| `G` `C` `R` `V` | the same four from the keyboard; `O` pins the notch open |
| `=` / `-` | zoom in / out (three / four fingers do it while desktop control runs) |

Calibrate (`C`) once per camera: after a 3 s countdown, hold a hand upright 50 cm from the lens.
The result is saved as `calibration.json` in `~/.config/terrain` (Linux), `%APPDATA%\terrain`
(Windows) or `~/Library/Application Support/terrain` (macOS), and desktop control uses it too.

Desktop control: raise an open hand, palm to the camera, and hold it a moment to take control.
Lower it to give control back.

| Gesture | Does |
| --- | --- |
| Open hand | points |
| Pinch tap / hold / move | click / right click / drag |
| Fist and move | drag the window under the pointer |
| Vee (two fingers) | scroll |
| Quick pinch or fist flick | herdr tabs, workspaces and panes |
| Two open hands together, then apart | toggle full screen |
| Two Vees together, then apart | toggle dictation (voxtype) |
| Three / four fingers up | zoom in / out |

The keys above are Linux's (Omarchy, herdr). On Windows and macOS a fist drags a window by its
title bar; full screen is F11 (Windows) or Ctrl+Cmd+F (macOS), dictation Win+H (Windows only),
and macOS zooms with Cmd.

## Test

```sh
cargo test --workspace
```

Tests drive the real app headless from synthetic or recorded hands, so they need no webcam.

## Docs

Terms are defined in [CONTEXT.md](CONTEXT.md), decisions in [docs/adr](docs/adr), and background
research in [docs/research](docs/research). The models and their sources are in
[models](models/README.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
