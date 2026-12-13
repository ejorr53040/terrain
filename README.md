# terrain

**Winner of UVM CS Fair 2026**

Move things on screen with your real hands. A plain webcam sees your hands, MediaPipe's hand
models (run locally through ONNX Runtime) find 21 points on each, and terrain turns them into
3D hand positions and gestures. Rust, with Bevy and avian3d for the cube world.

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
| `terrain-desktop` | Drives the desktop through virtual input devices (uinput) |

## Run

```sh
cargo run --release -p terrain-app                      # webcam at /dev/video0
cargo run --release -p terrain-app -- --camera /dev/video2
cargo run --release -p terrain-app -- --replay crates/terrain-app/fixtures/demo-drag.json
```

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

```sh
cargo run --release -p terrain-desktop -- --dry-run     # track and print, touch nothing
cargo run --release -p terrain-desktop                  # needs write access to /dev/uinput
```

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

## Windows and macOS

Download `terrain-windows-x64.zip` or `terrain-macos-arm64.zip` from the
[releases](https://github.com/ejorr53040/terrain/releases), or build from source as above. The
programs find their models in the `models` folder beside them.

- **Windows**: unzip and run `terrain-app.exe` or `terrain-desktop.exe`. Cameras are numbered:
  `--camera 0` (the default), `--camera 1`.
- **macOS**: unzip and open `terrain.app`. It isn't notarized, so the first time right-click it and
  choose Open. Allow camera access when asked. Desktop control is
  `terrain.app/Contents/MacOS/terrain-desktop`; allow it (or your terminal) under System Settings >
  Privacy & Security > Accessibility.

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
