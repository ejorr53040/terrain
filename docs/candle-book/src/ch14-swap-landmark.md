# Swapping the Landmark Model, Deleting ort

The second swap, and the last chapter that changes what terrain does.
It's chapter 10 again, with one difference: at the end, ONNX Runtime goes.

## The new `LandmarkModel`

`crates/terrain-hands/src/landmarks.rs`. As before: the constant's value,
the imports, the struct, `new`, and the top of the method that runs the
model. Everything that maps the outputs back onto the image stays.

```rust,ignore
use std::path::Path;

use candle_core::{Device, Result};
use glam::Vec2;

use crate::net::{self, landmark::LandmarkNet};
use crate::{Hand, HandRegion, Handedness, RgbaImage};

/// The bundled hand landmark model's weights (see `models/SOURCES.json`).
pub const LANDMARK_MODEL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../models/hand_landmark_full.safetensors"
);
```

Delete the four `…_OUTPUT` name constants. Then:

```rust,ignore
pub struct LandmarkModel {
    net: LandmarkNet,
    device: Device,
}

impl LandmarkModel {
    pub fn new(model: impl AsRef<Path>) -> Result<Self> {
        let device = net::device()?;
        Ok(Self {
            net: LandmarkNet::new(net::weights(model, &device)?)?,
            device,
        })
    }
```

```rust,ignore
    ) -> Result<Option<Hand>> {
        let input = net::nchw(crop(image, region), INPUT_SIDE, &self.device)?;
        let out = self.net.forward(&input)?;
        let presence = out.presence.flatten_all()?.to_vec1::<f32>()?[0];
        if presence < MIN_PRESENCE {
            return Ok(None);
        }
        let left = out.handedness.flatten_all()?.to_vec1::<f32>()?[0];
        let raw_image = out.image.flatten_all()?.to_vec1::<f32>()?;
        let raw_world = out.world.flatten_all()?.to_vec1::<f32>()?;
```

`raw_image` and `raw_world` were slices; now they're `Vec<f32>`s.
The code below indexes them (`raw_image[3 * i]`) and indexing works the
same on both, so nothing else changes. Note the order: presence first, and
return early before copying the 126 landmark values out if there's no hand.

In `net/mod.rs`, the module becomes visible to the crate, and its
`allow(dead_code)` goes:

```rust,ignore
pub(crate) mod landmark;
```

## What the compiler says, and what it doesn't

```sh
cargo build -p terrain-hands --all-targets
```

```text
warning: constant `THREADS` is never used
  --> crates/terrain-hands/src/model.rs:11:7
   |
11 | const THREADS: usize = 4;
   |       ^^^^^^^

warning: function `load` is never used
  --> crates/terrain-hands/src/model.rs:15:15
   |
15 | pub(crate) fn load(model: impl AsRef<Path>) -> ort::Result<Session> {
```

No errors at all. `model.rs`, the ONNX Runtime loader, has no callers
left, and the dead-code lint says so. That's the compiler's half of
"delete with confidence".

Here's what it *doesn't* say. Chapter 10's two shims in `hand_tracker.rs`
still compile:

```rust,ignore
landmarks: LandmarkModel::new(landmark_model).map_err(candle_core::Error::wrap)?,
```

`LandmarkModel::new` returns a candle error now, and `Error::wrap` accepts
anything printable, including a candle error. So this wraps a candle error
inside another candle error: harmless, pointless, and invisible to the
compiler. That's why chapter 10 marked them with a comment pointing at this
chapter. When you leave a shim, leave a way to find it: `grep -rn
"chapter 14" crates/`. Back to plain `?`:

```rust,ignore
            landmarks: LandmarkModel::new(landmark_model)?,
```

```rust,ignore
            let Some(mut hand) = self.landmarks.landmarks(image, &region)? else {
```

## Deleting ort

Now the deletions, smallest to largest:

1. `LANDMARK_WEIGHTS` in `net/mod.rs`: like chapter 10's `PALM_WEIGHTS`,
   the tests use `crate::LANDMARK_MODEL` instead (in `landmark.rs`'s
   `setup` and the weights test).
2. `crates/terrain-hands/src/model.rs`: `git rm` it, and `mod model;` in
   `lib.rs`.
3. The dependency. In `crates/terrain-hands/Cargo.toml`, delete
   `ort = "2.0.0-rc.13"`.

```sh
cargo build -p terrain-hands --all-targets
cargo test -p terrain-hands
```

```text
test result: ok. 13 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The goldens pass with both networks on candle.

Did it really go? `cargo tree` shows the dependency graph; `-i` inverts it
to ask "who depends on this?":

```sh
cargo tree -p terrain-hands -i ort
```

```text
error: package ID specification `ort` did not match any packages
```

An error is the answer we want: there's no `ort` anywhere in the graph,
not even indirectly. The ONNX Runtime shared library it downloaded at build
time is gone with it.

And the rest of the workspace, since `terrain-app` and `terrain-desktop`
use `terrain-hands`:

```sh
cargo test --workspace
```

## The paperwork

Three things in the repo still describe the old engine:

- **`models/README.md`** says the models are "converted from TFLite to ONNX
  for `ort`". Rewrite it to say what each file is for now: the `.onnx`
  files are the export source and the oracle's model, the `.safetensors`
  files are what terrain runs, and how to regenerate each
  (`convert_models.py`, then `export_weights.py`, then
  `dump_activations.py`).
- **`README.md`**'s opening paragraph says the models are "run locally
  through ONNX Runtime", and `CLAUDE.md` says "MediaPipe hand models
  (ONNX)". Say candle.
- **An ADR.** Moving to a different inference engine is the kind of
  hard-to-reverse decision `docs/adr/` exists for (see `docs/agents/domain.md`).
  Add `docs/adr/0011-run-the-hand-models-on-candle.md` (0010 is taken,
  and 0009 belongs to the unmerged `terrain-head` branch), in the style of
  the others: one paragraph of decision, the options considered (keep
  ONNX Runtime; candle-onnx), and the consequences: the oracle fixtures to
  regenerate when the models change, the hand-written depthwise conv, and
  that candle on CPU is slower than ONNX Runtime was.

Here's a starting point for the ADR. Edit it to say what *you* concluded:

```markdown
# Run the hand models on candle

The palm detector and the landmark model run as candle networks written out layer by layer in `crates/terrain-hands/src/net/`, with their weights in safetensors files, instead of as ONNX graphs in ONNX Runtime. Every layer is Rust in this repo, the models can run on the GPU through candle's CUDA backend, and the C++ ONNX Runtime library is no longer a dependency.

## Considered options

- Keep ONNX Runtime (`ort`): fastest on CPU, and no code to own. But the models are black boxes, and its GPU path brings CUDA libraries of its own.
- candle-onnx, running the `.onnx` files in candle: little code, but 0.11.1 lacks `GlobalAveragePool`, which the landmark model needs, and its graph interpreter would hide the same slow grouped convolutions.

## Consequences

- Each layer is checked against ONNX Runtime's output at checkpoints saved in `crates/terrain-hands/tests/fixtures/activations/`; regenerate them with `tools/mediapipe/dump_activations.py` when the models change.
- candle runs a grouped convolution as one convolution per group, far too slow for these models' depthwise layers, so `net::Conv` does depthwise convolutions itself.
- On CPU, candle is slower than ONNX Runtime was on these small models.
- The `.onnx` files stay in `models/`: the weights are exported from them.
```

## Done

```sh
cargo fmt
git add -A
git commit -m "candle ch14: the landmark model runs on candle; ort is gone"
```

Now run the app with a camera and see how it feels. It works, but it may
feel slower than it did on `main`. The next chapter finds out by how much,
and does something about it.

## Try this

1. `grep -rn "onnx\|ONNX" crates/terrain-hands/src` and read every hit. Which
   ones are still true?
2. Compare the size of the release binary before and after:
   `ls -l target/release/terrain-app` on `main` and on this branch.
3. Run `cargo tree -p terrain-hands --depth 1` and compare with `main`.

## Read next

- [The Cargo Book: `cargo tree`](https://doc.rust-lang.org/cargo/commands/cargo-tree.html).
- Michael Nygard, [Documenting Architecture Decisions](https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions), the post ADRs come from.

Next: [measuring against the baseline](ch15-measuring.md).
