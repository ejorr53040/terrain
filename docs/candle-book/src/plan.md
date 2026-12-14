# The Plan

This page is the contract for the whole project. Chapters follow it; if a
chapter needs to break it, change this page first, in the same commit, and
say why.

Every chapter's code was run while the book was written, in a scratch copy
of the repo on top of your chapter 1 commit: the compiler errors and test
output quoted in the chapters are real, and every chapter ends with
`cargo test` passing. Timings are from this laptop and will differ a little
on a busy machine.

## Where we start

Everything ML-shaped lives in `crates/terrain-hands`:

| File | Today | After the port |
| --- | --- | --- |
| `src/model.rs` | builds an `ort::Session`, 4 threads | deleted (ch. 14) |
| `src/palm.rs` | `PalmDetector`: letterbox → **ort** → anchors, NMS | letterbox → **`net::palm`** → anchors, NMS |
| `src/landmarks.rs` | `LandmarkModel`: crop → **ort** → landmarks | crop → **`net::landmark`** → landmarks |
| `src/hand_tracker.rs` | returns `ort::Result` | returns `candle_core::Result` |
| `src/net/` | (doesn't exist) | the networks, the shared `Conv`, the oracle (tests only) |
| `Cargo.toml` | `ort = "2.0.0-rc.13"` | `candle-core`, `candle-nn` 0.11.1, `rayon`; a `cuda` feature; no `ort` |

Only the network in the middle changes. Letterbox, crop, anchors, weighted
NMS and everything after them stay exactly as they are.

Callers of `PalmDetector::new`, `LandmarkModel::new` and `HandTracker::new`
outside `src/`: the tests in `tests/it/` and the examples
`bench_track.rs` and `replay_clip.rs`. They `unwrap()`, and `live.rs`
formats the error with `{e}`, so the error type change costs them nothing.
`PALM_MODEL` and `LANDMARK_MODEL` keep their names and change their values
(to the safetensors files), so their users don't change either.

## The two networks

Read from the `.onnx` graphs (`onnx` + shape inference). Shapes are NCHW.

### Palm detector (`palm_detection_full.onnx`, 1.13 M weights)

A BlazePalm SSD: a stack of **BlazeBlocks**, then a small feature pyramid
going back up, with detection heads at 12×12 and 24×24.

![The palm detector](img/palm-architecture.svg)

```text
input 1×192×192×3 (NHWC) ─ transpose → 1×3×192×192
stem      pad(t1,l1,b2,r2) conv5×5 s2 3→32, PReLU            → 32×96×96
blocks 0-3    BlazeBlock 32                                   → 32×96×96
block  4      BlazeBlock down 32→64                           → 64×48×48
blocks 5-8    BlazeBlock 64
block  9      down 64→128                                     → 128×24×24  ┐ skip24
blocks 10-13  BlazeBlock 128                                               ┘
block  14     down 128→256                                    → 256×12×12  ┐ skip12
blocks 15-18  BlazeBlock 256                                               ┘
block  19     down 256→256 (no channel pad)                   → 256×6×6
blocks 20-23  BlazeBlock 256
up12      bilinear ×2, conv1×1 256→256, PReLU, + skip12       → 256×12×12
fpn12 0-1 BlazeBlock 256          ── head12: conv1×1 →108 (boxes), →6 (scores)
up24      bilinear ×2, conv1×1 256→128, PReLU, + skip24       → 128×24×24
fpn24 0-1 BlazeBlock 128          ── head24: conv1×1 →36 (boxes),  →2 (scores)
heads     → NHWC → reshape → concat [head24, head12]  → boxes 1×2016×18, scores 1×2016×1
```

- **BlazeBlock:** `x → dw5×5 (groups = C) → pw1×1 → + x → PReLU`.
- **Down BlazeBlock:** the main path's depthwise conv has stride 2 and the
  asymmetric padding below; the skip path is `maxpool 2×2` then zero
  channels padded on to match (32→64 etc.).
- **Up:** no PReLU after its add; the pyramid's blocks start from the sum.
- Head order: 24×24 rows first, then 12×12, matching `anchors()` in
  `palm.rs` (stride 8 first).

### Landmark model (`hand_landmark_full.onnx`, 2.72 M weights)

A MobileNetV2-style stack of **inverted residuals** with ReLU6, global
average pooling, then four dense heads.

![The hand landmark model](img/landmark-architecture.svg)

```text
input 1×224×224×3 (NHWC) ─ transpose → 1×3×224×224
stem   pad(t0,l0,b1,r1) conv3×3 s2 3→24, ReLU6                → 24×112×112
block  expand  dw   stride  out   residual
  0     none   3×3   1       16    no        112×112
  1     64     3×3   2       24    no         56×56
  2     144    3×3   1       24    yes
  3     144    5×5   2       40    no         28×28
  4     240    5×5   1       40    yes
  5     240    3×3   2       80    no         14×14
  6     480    3×3   1       80    yes
  7     480    3×3   1       80    yes
  8     480    5×5   1      112    no
  9     672    5×5   1      112    yes
  10    672    5×5   1      112    yes
  11    672    5×5   2      192    no          7×7
  12-14 1152   5×5   1      192    yes
tail   expand 192→1152 ReLU6, dw3×3 ReLU6 (no projection)     → 1152×7×7
pool   mean over H, W                                         → 1152
heads  four dense layers: image 63, presence 1 (sigmoid), handedness 1 (sigmoid), world 63
```

- **Inverted residual:** `x → expand 1×1, ReLU6 → dw k×k, ReLU6 → project 1×1 (no activation) → + x if shapes match`.
- Which dense layer feeds which output name (`Identity`…`Identity_3`) is
  found from the graph by chapter 2's export tool, not guessed.

### Asymmetric padding, the trap in both models

The models came from TensorFlow, whose `SAME` padding on a stride-2 conv
pads **more at the bottom/right** than at the top/left: `kernel − stride`
zeros in all, the odd one last. In ONNX `pads` is
`[top, left, bottom, right]`, so `[1, 1, 2, 2]` (5×5) and `[0, 0, 1, 1]`
(3×3). candle's `Conv2dConfig.padding` is one number for all sides, so
`net::conv` pads the odd zero on the bottom and right by hand and gives
the conv the even part.

### candle's grouped convolution

candle 0.11.1 runs a convolution with `groups = g` as `g` separate
convolutions. Every depthwise conv in both models has `groups` equal to its
channel count (up to 1152), which makes the networks nearly 200 times slower
than ONNX Runtime. `net::Conv` does depthwise convs itself (chapters 9
and 15).

## Fixed decisions

| Decision | Choice |
| --- | --- |
| Crate versions | `candle-core` and `candle-nn` **0.11.1**; `rayon` 1 (already in candle's dependency tree) from ch. 15 |
| Code layout | `src/net/mod.rs` (device, input, weights, the shared `Conv`), `src/net/palm.rs`, `src/net/landmark.rs`, `src/net/oracle.rs` (tests only), `src/net/depthwise.rs` (ch. 15). `palm.rs`/`landmarks.rs` keep the glue. |
| Weights | `models/palm_detection_full.safetensors` and `models/hand_landmark_full.safetensors`, exported by `tools/mediapipe/export_weights.py` (uv script, like `convert_models.py`), hashes in `models/SOURCES.json`, committed |
| Loading | `candle_core::safetensors::load` into `VarBuilder::from_tensors`: read once, no `unsafe` mmap |
| The `.onnx` files | stay in `models/` after `ort` is gone: they are the tools' source of truth |
| Not `candle-onnx` | 0.11.1 has no `GlobalAveragePool` (the landmark model needs it), and its graph interpreter would run the same slow grouped convs; we write the layers ourselves |
| Oracle | `tests/fixtures/activations/{palm,landmark}.safetensors`, written by `tools/mediapipe/dump_activations.py` with onnxruntime; one seeded random input plus the checkpoint tensors below; committed (about 8 MB) |
| Oracle tolerance | `|ours − theirs| ≤ 1e-4 + 1e-4·|theirs|` per element; every checkpoint fits, the worst (palm boxes) using about 60% of it |
| Test-only weight paths | `PALM_WEIGHTS`, `LANDMARK_WEIGHTS` (`#[cfg(test)]`, `net/mod.rs`) until each swap, then the tests use `PALM_MODEL`, `LANDMARK_MODEL` |
| Error type | `candle_core::Result` replaces `ort::Result` in every public signature |
| Device | one `fn device() -> candle_core::Result<Device>` in `net/mod.rs`: `Device::Cpu` from ch. 10, `Device::cuda_if_available(0)` from ch. 16 |
| dtype | `f32` throughout |
| CPU threads | `RAYON_NUM_THREADS=6` unless set, by `terrain_hands::limit_threads()` first thing in each `main` (ch. 15) |
| GPU | a `cuda` feature on `terrain-hands`, off by default (ch. 16) |
| Swap order | palm detector first (ch. 10), landmark model second (ch. 14); `ort` keeps running the landmark model in between |
| Speed before swapping | the palm network is made fast enough to use (ch. 9) before it replaces ONNX Runtime, so the app never becomes unusable |
| Style | `cargo fmt` before each commit |
| Git | one branch, `candle`, one commit per chapter with the chapter number in the message; you commit |

### Weight names in the safetensors files

Chapter 2 writes these names; every later chapter loads them with
`VarBuilder::pp`. Conv weights keep ONNX's layout
`[out, in / groups, kh, kw]`, which is candle's. PReLU slopes are stored
as `[C]` (ONNX has `[1, C, 1, 1]`). Dense weights are stored transposed
to `[out, in]` (ONNX's `Gemm` has `[in, out]`), which is what
`candle_nn::Linear` wants.

```text
palm:      stem.conv.{weight,bias}  stem.prelu.weight
           blocks.{0..23}.{dw,pw}.{weight,bias}  blocks.{0..23}.prelu.weight
           up12.conv.{weight,bias}  up12.prelu.weight   fpn12.{0,1}.…  (as blocks)
           up24.conv.{weight,bias}  up24.prelu.weight   fpn24.{0,1}.…
           head12.{boxes,scores}.{weight,bias}   head24.{boxes,scores}.{weight,bias}
landmark:  stem.conv.{weight,bias}
           blocks.{0..14}.{expand,dw,project}.{weight,bias}   (block 0 has no expand)
           tail.{expand,dw}.{weight,bias}
           {image,presence,handedness,world}.{weight,bias}
```

157 tensors for the palm detector, 102 for the landmark model.

### Oracle checkpoints

Each name is a tensor in the activations file, taken at the end of that
stage (after its PReLU/ReLU6 or residual add). `input` is the NHWC input;
`nchw` is ONNX Runtime's own transpose of it, the networks' input.

```text
palm:      input nchw stem blocks3 blocks8 blocks13 blocks18 blocks23 fpn12 fpn24 boxes scores
landmark:  input nchw stem block1 block4 block7 block11 block14 tail pooled image presence handedness world
```

## Baseline to beat

`cargo run --release -p terrain-hands --example bench_track` with ort, on
the i9-13900H laptop, `thumb_up.jpg` (382×406), 2 Dec 2026, nothing else
running (two runs agreed to within 0.3 ms):

```text
palm detect              median   5.70 ms   p90   6.97 ms
landmarks (one hand)     median   4.20 ms   p90   4.68 ms
track (steady state)     median   4.18 ms   p90  11.35 ms
```

An earlier measurement, taken while a compile was running, was twice as
slow; chapter 15 says why that matters. A camera frame comes every 33 ms.
Chapter 15 compares candle on CPU with these numbers; chapter 16 with
CUDA.

## The chapters

Each chapter: **goal**, what you **build**, the **test** that proves it,
the **Rust** and **ML/candle** ideas it teaches, and what to **read**.

### Part I: Groundwork

**1. [A Tensor Is a Vec With a Shape](ch01-first-tensor.md)**
- Goal: candle in the build; the model input as a candle tensor.
- Build: `net/mod.rs` with `nchw(hwc, side, device)`; the `candle-core` dependency.
- Test: every value lands where ONNX's Transpose node puts it; a wrong-length buffer is an error.
- Rust: `Result` and `?`, traits must be in scope (`IndexOp`), moving a `Vec` into a value, `#[cfg(test)]`, `#[allow]`.
- Candle: `Tensor`, `Device`, shape, stride, `permute` is a view, `contiguous` copies.

**2. [Weights Out of the ONNX File](ch02-weights.md)**
- Goal: both models' weights as safetensors under our names, loaded in Rust.
- Build: `tools/mediapipe/export_weights.py`; `SOURCES.json` entries; `net::weights(path, device)` returning a `VarBuilder`.
- Test: named weights load with the shapes the graph says; a wrong shape is an error.
- Rust: `env!`/`concat!`, `impl AsRef<Path>`, lifetimes on `VarBuilder<'static>`, why mmap would need `unsafe`.
- Candle: safetensors, `VarBuilder`, `pp` prefixes, `candle-nn` arrives.

**3. [An Oracle for Every Layer](ch03-oracle.md)**
- Goal: a way to compare any candle tensor against ONNX Runtime's at the same point.
- Build: `tools/mediapipe/dump_activations.py`; `net/oracle.rs` with `Oracle::assert_close`.
- Test: chapter 1's `nchw` equals ONNX Runtime's transpose.
- Rust: test-only modules, iterator `zip`/`enumerate`/`fold`, `bail!`, good assertion messages.
- ML: why float results differ across engines, absolute vs relative tolerance; differential testing; when the oracle itself is wrong.

### Part II: The Palm Detector

**4. [The First Convolution](ch04-first-conv.md)**
- Goal: the stem: asymmetric pad, 5×5 stride-2 conv, PReLU.
- Build: `net::Conv` and `conv(vb, in, out, k, stride, groups)` with TensorFlow padding; `Stem`.
- Test: matches oracle `stem`; a hand-checkable padding test.
- Rust: structs, `impl Module for …`, struct update syntax, privacy by module.
- ML: what a convolution computes, stride, padding arithmetic; why the wrong padding is wrong everywhere; PReLU.

**5. [Depthwise, Pointwise, and the BlazeBlock](ch05-blazeblock.md)**
- Goal: blocks 0–3.
- Build: `BlazeBlock` (dw, pw, add, PReLU).
- Test: matches oracle `blocks3`.
- Rust: `collect::<Result<Vec<_>>>()`, `try_fold`, `Add` on `Tensor`/`&Tensor`, cheap `clone`.
- ML: `groups`, depthwise-separable convs and why they're cheap; residual connections.

**6. [Shrinking: Stride, Max Pool, and Channel Padding](ch06-shrinking.md)**
- Goal: the whole backbone, blocks 0–23.
- Build: stride and widening in `BlazeBlock`; `STAGES` and `PalmNet::new`.
- Test: matches oracle `stem`, `blocks3` … `blocks23`.
- Rust: `if` as an expression, destructuring in `for`, two-phase borrows, `pub(crate)`.
- ML: receptive field, downsampling, why the skip needs the same shape.

**7. [Going Back Up: Bilinear Resize](ch07-going-up.md)**
- Goal: `up12` + `fpn12`, `up24` + `fpn24`.
- Build: `Up`; `run`; `PalmNet::features`.
- Test: matches oracle `fpn12`, `fpn24`; flipping `align_corners` fails it.
- Rust: methods that aren't trait methods, arrays vs `Vec`, slices and unsized coercion, closures capturing.
- ML: feature pyramids; `half_pixel` vs `align_corners`.

**8. [Heads: From Feature Maps to 2016 Rows](ch08-heads.md)**
- Goal: the full palm network.
- Build: `Head`, `PalmNet::forward`.
- Test: matches oracle `boxes`, `scores`; two right-shaped wrong answers.
- Rust: shape holes `()`, `reshape` copying a permuted tensor.
- ML: SSD anchors; why the row order is part of the contract.

**9. [Too Slow](ch09-too-slow.md)**
- Goal: the palm network fast enough to put in the app.
- Build: an `#[ignore]`d timing test; a depthwise conv from whole-tensor operations in `Conv`.
- Test: the depthwise conv matches candle's grouped conv for every kernel and stride in the models; every oracle test still passes.
- Rust: `#[ignore]`, `--release`, struct destructuring in `let`, reading a dependency's source.
- ML: why a grouped conv as `g` convs is slow; reordering a sum; a stride as a reshape; broadcasting.

**10. [Swapping the Palm Detector](ch10-swap-palm.md)**
- Goal: `PalmDetector` runs on candle.
- Build: `PalmDetector` on `PalmNet`; `net::device()`; `HandTracker`'s error type; shims for the landmark model's errors.
- Test: the goldens unchanged and green; the app on a live camera.
- Rust: following compiler errors as a to-do list, what `?` does, `map_err`, functions as closures.

### Part III: The Landmark Model

**11. [ReLU6 and the Inverted Residual](ch11-inverted-residual.md)**
- Goal: stem plus blocks 0–1.
- Build: `Spec`, `relu6`, `InvertedResidual` in `net/landmark.rs`.
- Test: matches oracle `stem`, `block1`.
- Rust: `Option<T>` in a struct, `if let`, `match` binding, `const fn`.
- ML: ReLU6, inverted residuals, linear bottlenecks.

**12. [A Backbone From a Table](ch12-backbone-table.md)**
- Goal: blocks 0–14 and the tail.
- Build: `BLOCKS`, `LandmarkNet::new`, `features`.
- Test: matches oracle `block4` … `block14`, `tail`.
- Rust: `const` arrays of structs, shadowing.
- ML: expansion ratios; checkpoints as a binary search.

**13. [Pooling and the Four Heads](ch13-pool-heads.md)**
- Goal: the full landmark network.
- Build: `mean` over H and W, four `Linear`s, `sigmoid`, `Outputs`.
- Test: matches oracle `pooled`, `image`, `presence`, `handedness`, `world`.
- Rust: a struct of results instead of a tuple.
- ML: global average pooling, dense layers, logits vs probabilities.

**14. [Swapping the Landmark Model, Deleting ort](ch14-swap-landmark.md)**
- Goal: no `ort` left.
- Build: `LandmarkModel` on candle; delete `model.rs`, the `ort` dependency and the shims; update `models/README.md`, `README.md`, `CLAUDE.md`; ADR 0011.
- Test: `cargo test --workspace`; `cargo tree -p terrain-hands -i ort` finds nothing.
- Rust: what the compiler tells you about dead code and what it doesn't.

### Part IV: Speed and the GPU

**15. [Measuring Against the Baseline](ch15-measuring.md)**
- Goal: candle on CPU fast enough to track at camera rate.
- Build: 1×1 convs as matrix products; the depthwise conv as a `CustomOp1` kernel with rayon; `limit_threads`.
- Test: both new paths against candle's conv2d; every oracle test; `bench_track` numbers.
- Rust: `CustomOp1`, `let`-`else`, rayon and why the borrow checker makes it safe, bounds checks and vectorization, `unsafe fn` and `# Safety`.
- ML: im2col, fusion, memory layout, thread counts on hybrid CPUs.

**16. [CUDA](ch16-cuda.md)**
- Goal: the same two networks on the laptop's RTX 4080.
- Build: a `cuda` feature; `device()` picks `Device::cuda_if_available(0)`; the oracle runs on that device.
- Test: every oracle test and the goldens pass with `--features cuda`; `bench_track` numbers on GPU.
- Rust: cargo features, `cfg!`, crates whose build needs `nvcc`.
- ML: host↔device copies, asynchronous kernels and synchronizing, launch overhead on small models.
