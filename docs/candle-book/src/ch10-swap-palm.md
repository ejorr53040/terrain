# Swapping the Palm Detector

The palm network is right (the oracle says so) and fast enough to try
(chapter 9). Time to put it in charge. This chapter changes no network
code at all: it changes `PalmDetector` to use the network, and then
follows the compiler around the crate until everything agrees.

The plan's rule for this chapter: the goldens in `tests/it/` don't change,
and they pass. They were written against Python MediaPipe, long before
candle was involved, which makes them the best judge of whether the swap
worked.

## The new `PalmDetector`

In `crates/terrain-hands/src/palm.rs`, the module comment first, since it
would now be wrong:

```rust,ignore
//! Palm detection: MediaPipe's full palm detector, run with candle,
```

`PALM_MODEL` is public, used by `HandTracker`'s callers, tests and
examples. Its *value* changes; its name and type don't, so none of them
need touching:

```rust,ignore
/// The bundled palm detection model's weights (see `models/SOURCES.json`).
pub const PALM_MODEL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../models/palm_detection_full.safetensors"
);
```

The output names (`BOXES_OUTPUT`, `SCORES_OUTPUT`) were for looking up
ONNX Runtime's outputs by name. Delete them: our network returns a tuple.

The imports swap `ort` for candle and our network:

```rust,ignore
use std::path::Path;

use candle_core::{Device, Result};
use glam::Vec2;

use crate::net::{self, palm::PalmNet};
use crate::{HandRegion, RgbaImage};
```

`use crate::net::{self, palm::PalmNet}` imports the module `net` itself
(for `net::nchw`, `net::weights`) and one item from inside it, in one
line.

The struct keeps the network and the device its tensors live on:

```rust,ignore
pub struct PalmDetector {
    net: PalmNet,
    device: Device,
    anchors: Vec<Vec2>,
}

impl PalmDetector {
    pub fn new(model: impl AsRef<Path>) -> Result<Self> {
        let device = net::device()?;
        Ok(Self {
            net: PalmNet::new(net::weights(model, &device)?)?,
            device,
            anchors: anchors(),
        })
    }
```

And the top of `detect`, where the model runs:

```rust,ignore
    pub fn detect(&mut self, image: RgbaImage) -> Result<Vec<HandRegion>> {
        let letterbox = Letterbox::fit(image.width, image.height);
        let input = net::nchw(letterbox.sample(image), INPUT_SIDE, &self.device)?;
        let (boxes, scores) = self.net.forward(&input)?;
        let boxes = boxes.flatten_all()?.to_vec1::<f32>()?;
        let scores = scores.flatten_all()?.to_vec1::<f32>()?;
```

Everything after that line (sigmoid, decoding, weighted NMS) is
untouched. `flatten_all` makes `[1, 2016, 18]` one-dimensional, and
`to_vec1` copies it into a `Vec<f32>` the rest of the function can index,
as it did ort's slices.

`PalmNet` has to be reachable from `crate::palm` now, so in `net/mod.rs`:

```rust,ignore
pub(crate) mod palm;
```

## Following the compiler

```sh
cargo build -p terrain-hands
```

Four errors. They're the to-do list for this chapter, so read all of them
before fixing any.

```text
error[E0425]: cannot find function `device` in module `net`
  --> crates/terrain-hands/src/palm.rs:53:27
```

Right: the plan gives `net/mod.rs` one place that decides where networks
run, and we haven't written it. CPU for now; chapter 16 makes it choose:

```rust,ignore
/// Where the networks run.
pub(crate) fn device() -> Result<Device> {
    Ok(Device::Cpu)
}
```

It returns a `Result` though it can't fail yet, because picking a GPU can,
and this way no caller changes in chapter 16.

```text
error[E0308]: mismatched types
  --> crates/terrain-hands/src/palm.rs:73:43
   |
73 |             .filter_map(|((&anchor, raw), &score)| {
   |                          -----------------^^^^^^-
   |                          |                |
   |                          |                expected `f32`, found `&_`
```

A small one, and very Rust. The old `scores` was a slice, `&[f32]`, and
iterating a slice yields `&f32`, which the pattern `&score` unpacks. Ours is
a `Vec<f32>`, and `.zip(scores)` iterates it *by value*, yielding `f32`.
The fix is to zip a reference, so the items are references again:

```rust,ignore
            .zip(&scores)
```

(Look at the line above it: `boxes.as_chunks::<ROW>()` still works on a
`Vec` without changes, because a `Vec<f32>` dereferences to `&[f32]` and
`as_chunks` is a slice method.)

```text
error[E0277]: `?` couldn't convert the error to `ort::Error`
  --> crates/terrain-hands/src/hand_tracker.rs:67:49
   |
67 |             palms: PalmDetector::new(palm_model)?,
   |                    -----------------------------^ the trait `From<candle_core::Error>` is not implemented for `ort::Error`
   |
   = note: the question mark operation (`?`) implicitly performs a conversion on the error value using the `From` trait
```

The important one. `HandTracker::new` returns `ort::Result`, and `?` on a
candle error tries to turn it into an `ort::Error` with `From`, which
doesn't exist. Read the note: that's all `?` is. `expr?` means "if `Err(e)`,
return `Err(From::from(e))`".

The plan already decided: candle's `Result` becomes the error type of
every public signature. So `HandTracker` changes:

```rust,ignore
    pub fn new(
        palm_model: impl AsRef<Path>,
        landmark_model: impl AsRef<Path>,
    ) -> candle_core::Result<Self> {
        Ok(Self {
            palms: PalmDetector::new(palm_model)?,
            // Until the landmark model runs on candle too (chapter 14).
            landmarks: LandmarkModel::new(landmark_model).map_err(candle_core::Error::wrap)?,
```

```rust,ignore
    pub fn track(&mut self, image: RgbaImage) -> candle_core::Result<Vec<TrackedHand>> {
```

and the landmark call inside `track`:

```rust,ignore
            let Some(mut hand) = self
                .landmarks
                .landmarks(image, &region)
                .map_err(candle_core::Error::wrap)?
            else {
```

`LandmarkModel` still returns `ort::Result` for four more chapters, so
its errors need converting by hand. `map_err` transforms the `Err` side of
a `Result`, and `candle_core::Error::wrap` builds a candle error from
anything that implements `Display`. The function's *name* can be passed
where a closure is expected: `map_err(candle_core::Error::wrap)` is
`map_err(|e| candle_core::Error::wrap(e))` without the noise. Chapter 14
deletes both of these.

Who calls `HandTracker`? `live.rs` turns the error into a `String` with
`{e}`; the tests and examples `unwrap()`. None of them name the error
type, so none of them change. That's the payoff of `Result<T, E>` being an
ordinary generic type: code that only passes errors along doesn't care
which `E`.

## Tidying up

Two leftovers from earlier chapters:

- `#[allow(dead_code)]` on `mod net` in `lib.rs`. Chapter 1 promised it
  would go now, and now everything in `net` is used. Delete it and check
  there are no warnings. If there are, something was built that nothing
  uses.
- `PALM_WEIGHTS` in `net/mod.rs`. `PALM_MODEL` now holds the same path,
  so the tests use that instead: in `palm.rs`'s `setup`,
  `weights(crate::PALM_MODEL, &Device::Cpu)?`, likewise in the weights
  test in `net/mod.rs`, and drop `PALM_WEIGHTS` from the `use` line and its
  definition. (`LANDMARK_WEIGHTS` stays until chapter 14.)

## The real test

```sh
cargo test -p terrain-hands
```

```text
test result: ok. 11 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The second line is the integration tests: `palm_detection.rs`,
`hand_landmarks.rs` and `saved_camera.rs`, unchanged, comparing against Python MediaPipe's
answers on MediaPipe's own test photos. They pass with candle finding the
palms.

And the timing, over the whole tracker:

```sh
cargo run --release -p terrain-hands --example bench_track
```

```text
palm detect              median  65.34 ms   p90  72.42 ms
landmarks (one hand)     median   4.78 ms   p90   5.68 ms
track (steady state)     median   5.63 ms   p90  72.72 ms
```

"Steady state" is following a hand already found, mostly landmarks
(still ONNX Runtime); the p90 is the frames where the palm detector runs
too.

Now the test no harness can do. Run the app and wave:

```sh
cargo run --release -p terrain-app
```

Hands should be found as before, a little slower to appear when they first
come into view (the palm detector is what finds them).

## Done

```sh
cargo fmt
git commit -am "candle ch10: the palm detector runs on candle"
```

## Try this

1. Make `device()` return an error (`candle_core::bail!("no device")`)
   and run the app. Where does the message come out, and who formatted it?
2. Replace `map_err(candle_core::Error::wrap)` with a closure that adds
   context: `|e| candle_core::Error::wrap(format!("landmark model: {e}"))`.
3. Run `replay_clip` (see its doc comment) on a recording, if you have one,
   and compare dropouts against `main`.

## Read next

- The Rust book, [Recoverable Errors with `Result`](https://doc.rust-lang.org/book/ch09-02-recoverable-errors-with-result.html), especially "Where the `?` Operator Can Be Used".
- candle's [`Error`](https://docs.rs/candle-core/0.11.1/candle_core/error/enum.Error.html), and `Error::wrap`.

Next: [ReLU6 and the inverted residual](ch11-inverted-residual.md).
