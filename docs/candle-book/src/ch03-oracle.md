# An Oracle for Every Layer

Chapter 4 builds the first real layer. How will we know it's right?

The goldens in `tests/it/` compare *hands found in photos* with Python
MediaPipe's. That's the final exam, but it can only run once the whole
network exists, and when it fails it says "the thumb tip is 30 pixels off",
not *which of 140 layers* is wrong.

We want something that can check **one layer at a time**. The idea is
called **differential testing**: run the same input through a trusted
implementation and through ours, and compare. The trusted implementation
is the one terrain runs today: ONNX Runtime. We make it write down what it
computes at a dozen points inside each network, and every chapter compares
against the next point.

![One fixed input goes through ONNX Runtime once, saving checkpoints, and through our candle layers on every test run, compared at each checkpoint](img/ch03-oracle.svg)

## Dumping the oracle

ONNX Runtime only returns a graph's **outputs**. But in ONNX every value
between nodes has a name, and any name can be made an output. So the tool
finds the names at our checkpoints, adds them as outputs, runs the model
once, and saves everything.

Create `tools/mediapipe/dump_activations.py`:

```python
# /// script
# requires-python = "==3.12.*"
# dependencies = ["onnx==1.16.*", "onnxruntime==1.20.*", "numpy<2.3", "safetensors==0.4.*"]
# ///
"""Dev-only: run the hand models in ONNX Runtime on a fixed random input
and save what they compute at chosen points inside, so each candle layer
can be checked against them.

    uv run tools/mediapipe/dump_activations.py

Writes crates/terrain-hands/tests/fixtures/activations/{palm,landmark}.safetensors.
"""

from pathlib import Path

import numpy as np
import onnx
import onnxruntime
from safetensors.numpy import save_file

ROOT = Path(__file__).resolve().parents[2]
MODELS = ROOT / "models"
OUT = ROOT / "crates" / "terrain-hands" / "tests" / "fixtures" / "activations"


def palm_checkpoints(graph):
    prelus = [n.output[0] for n in graph.node if n.op_type == "PRelu"]
    points = {"nchw": graph.node[0].output[0], "stem": prelus[0]}
    for k in (3, 8, 13, 18, 23):
        points[f"blocks{k}"] = prelus[k + 1]
    points |= {"fpn12": prelus[27], "fpn24": prelus[30], "boxes": "Identity", "scores": "Identity_1"}
    return points


def landmark_checkpoints(graph):
    consumers = {}
    for n in graph.node:
        for i in n.input:
            consumers.setdefault(i, []).append(n)
    clips = [n.output[0] for n in graph.node if n.op_type == "Clip"]
    # A block ends at its projection (a 1x1 conv not followed by ReLU6), or
    # at the add of that and the block's input. (A projection also feeds
    # the next block's add, as that block's input: not its own end.)
    ends, end = [], clips[0]
    for n in graph.node:
        if n.op_type == "Conv" and all(c.op_type != "Clip" for c in consumers[n.output[0]]):
            add = [c for c in consumers[n.output[0]] if c.op_type == "Add" and end in c.input]
            end = add[0].output[0] if add else n.output[0]
            ends.append(end)
    assert len(ends) == 15, len(ends)
    squeeze = next(n.output[0] for n in graph.node if n.op_type == "Squeeze")
    points = {"nchw": graph.node[0].output[0], "stem": clips[0]}
    for k in (1, 4, 7, 11, 14):
        points[f"block{k}"] = ends[k]
    points |= {"tail": clips[-1], "pooled": squeeze}
    points |= {"image": "Identity", "presence": "Identity_1", "handedness": "Identity_2", "world": "Identity_3"}
    return points


def dump(model_file, side, checkpoints, out_file):
    model = onnx.load(MODELS / model_file)
    points = checkpoints(model.graph)
    outputs = {o.name for o in model.graph.output}
    for name in points.values():
        if name not in outputs:
            model.graph.output.append(onnx.ValueInfoProto(name=name))
    session = onnxruntime.InferenceSession(model.SerializeToString(), providers=["CPUExecutionProvider"])
    image = np.random.default_rng(0).random((1, side, side, 3), dtype=np.float32)
    values = session.run(list(points.values()), {"input_1": image})
    tensors = {"input": image} | {k: np.ascontiguousarray(v) for k, v in zip(points, values)}
    save_file(tensors, OUT / out_file)
    for k, v in tensors.items():
        print(f"{out_file}: {k:10} {list(v.shape)}")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    dump("palm_detection_full.onnx", 192, palm_checkpoints, "palm.safetensors")
    dump("hand_landmark_full.onnx", 224, landmark_checkpoints, "landmark.safetensors")


if __name__ == "__main__":
    main()
```

### Finding the checkpoints

The checkpoint names (`stem`, `blocks3`, …) are the plan's. The tool's job
is to find the ONNX value each one means, **by the graph's structure**, not
by copying TensorFlow's long names into a table:

- **Palm:** every BlazeBlock ends in a PReLU, and so does the stem and each
  `Up`. So "the output of block *k*" is PReLU number *k* + 1 (number 0 is
  the stem's). The pyramid's blocks are PReLUs 26 to 27 and 29 to 30.
- **Landmark:** no PReLUs here; blocks end in a 1×1 **projection** conv,
  and residual blocks then add their input. A projection is the only conv
  whose output doesn't go into a `Clip` (ReLU6).

The landmark case hides a trap, and the comment is there because the first
version of this tool fell into it. A residual block's input is the
previous block's output, so the previous block's projection *also* feeds an
`Add`: the next block's. "The add after my projection" isn't specific
enough; it has to be "the add of my projection **and my input**". The
first version checked `block1` against block 2's sum, and the Rust test
failed with a mismatch of 10.0. Nothing was wrong in the Rust; the oracle
was wrong. Worth remembering: when a differential test fails, either side
can be the bug.

### A random input?

The input is uniform noise in 0..1 from a seeded generator, so it's the
same on every run, and it has the shape and value range of a real image.
It's not a hand, which is fine: we're checking arithmetic, not detection.
Noise even makes a stronger test than a photo, since every pixel is
different and nothing is a flat area that a misplaced kernel could
average over unnoticed. The goldens check real hands.

```sh
uv run tools/mediapipe/dump_activations.py
```

```text
palm.safetensors: input      [1, 192, 192, 3]
palm.safetensors: nchw       [1, 3, 192, 192]
palm.safetensors: stem       [1, 32, 96, 96]
palm.safetensors: blocks3    [1, 32, 96, 96]
…
landmark.safetensors: world      [1, 63]
```

About 8 MB of fixtures, committed. They're how every future change to the
networks gets checked, so they belong in git with the tests.

## The oracle in Rust

A test-only module: `crates/terrain-hands/src/net/oracle.rs`.

```rust,ignore
//! What ONNX Runtime computes inside the hand models, saved by
//! `tools/mediapipe/dump_activations.py`, to check each layer against.

use std::collections::HashMap;

use candle_core::{Device, Result, Tensor};

/// How far ours may be from ONNX Runtime's: different engines add up the
/// same products in different orders, so the last bits differ.
const ABS: f32 = 1e-4;
const REL: f32 = 1e-4;

pub(crate) struct Oracle {
    tensors: HashMap<String, Tensor>,
}

impl Oracle {
    pub(crate) fn load(model: &str) -> Result<Self> {
        let path = format!(
            "{}/tests/fixtures/activations/{model}.safetensors",
            env!("CARGO_MANIFEST_DIR")
        );
        Ok(Self {
            tensors: candle_core::safetensors::load(path, &Device::Cpu)?,
        })
    }

    pub(crate) fn get(&self, name: &str) -> Result<Tensor> {
        match self.tensors.get(name) {
            Some(t) => Ok(t.clone()),
            None => candle_core::bail!("no {name} in the oracle"),
        }
    }

    /// The model input, as the networks take it.
    pub(crate) fn input(&self) -> Result<Tensor> {
        self.get("nchw")
    }

    /// Panics, naming the worst element, unless `ours` is `name` to within
    /// the tolerance.
    pub(crate) fn assert_close(&self, ours: &Tensor, name: &str) -> Result<()> {
        let theirs = self.get(name)?;
        assert_eq!(ours.dims(), theirs.dims(), "{name}: shapes differ");
        let ours = ours.to_device(&Device::Cpu)?.flatten_all()?.to_vec1::<f32>()?;
        let theirs = theirs.flatten_all()?.to_vec1::<f32>()?;
        let (worst, at) = ours
            .iter()
            .zip(&theirs)
            .map(|(a, b)| (a - b).abs() - REL * b.abs())
            .enumerate()
            .fold((f32::NEG_INFINITY, 0), |(w, at), (i, e)| if e > w { (e, i) } else { (w, at) });
        assert!(
            worst <= ABS,
            "{name}: element {at} is {} but ONNX Runtime has {} (off by {})",
            ours[at],
            theirs[at],
            (ours[at] - theirs[at]).abs(),
        );
        Ok(())
    }
}
```

and declare it in `net/mod.rs`, for tests only:

```rust,ignore
#[cfg(test)]
mod oracle;
```

### Reading `assert_close`

The check is `|ours − theirs| ≤ ABS + REL·|theirs|` for every element:
both an **absolute** and a **relative** allowance. Why both?

- Activations near zero need an absolute floor: 1e-7 against 3e-7 is a
  300% relative error and means nothing.
- Big activations need room proportional to their size: a box coordinate of
  130.0 off by 2e-4 is as good as float32 gets.

Rearranged, `|a − b| − REL·|b| ≤ ABS`, which is why the code computes that
"excess" per element and finds the largest. The iterator chain is worth
reading slowly, since you'll write ones like it again:

- `zip` walks both vectors together, as pairs.
- `map` turns each pair into its excess.
- `enumerate` pairs each excess with its index.
- `fold` keeps a running `(worst, index)`.

The message names the element and both values, so a failure tells you
*where* (chapter 4 shows how to turn the index back into a channel and a
pixel).

Why 1e-4? It's a starting guess, set in the plan, to be loosened only with
a measured reason. As it turned out, every checkpoint in this book stays
under it; the worst, the palm detector's raw box offsets, use about 60% of
the budget. Floating-point addition isn't associative, so `(a + b) + c`
and `a + (b + c)` can differ in the last bit. Two engines that sum a
convolution's 800 products in different orders disagree a little, and the
disagreement grows a little with every layer.

`to_device(&Device::Cpu)` does nothing today. In chapter 16 the network's
tensors will live on the GPU, and this is the one line that makes the
oracle work there too.

### `bail!`

`candle_core::bail!` is candle's version of the `anyhow` macro: it
returns early with an `Err` built from a format string. It saves writing
`return Err(candle_core::Error::Msg(format!(…)))`.

## The test: the plumbing first

Before any layer, check the thing we already built. The oracle stores the
NHWC `input` *and* ONNX Runtime's own transpose of it, `nchw`. Chapter 1's
function should match it exactly. In `net/mod.rs`'s tests:

```rust,ignore
#[test]
fn nchw_matches_onnx_runtimes_transpose() -> Result<()> {
    for model in ["palm", "landmark"] {
        let oracle = oracle::Oracle::load(model)?;
        let input = oracle.get("input")?;
        let side = input.dim(1)?;
        let ours = nchw(input.flatten_all()?.to_vec1()?, side, &Device::Cpu)?;
        oracle.assert_close(&ours, "nchw")?;
    }
    Ok(())
}
```

`to_vec1()` with no type annotation: Rust works out `Vec<f32>` from
`nchw`'s parameter type. Inference flows backwards from where a value is
used, not only forwards from where it's made.

It passes. Now break it on purpose to see what a failure looks like. Change
the assert to compare `&(ours + 1e-3)?`:

```text
nchw: element 91556 is 0.0010036359 but ONNX Runtime has 0.0000036358833 (off by 0.001)
```

That's the message every later chapter relies on. Put it back.

`ours + 1e-3` works because candle implements `Add<f64>` for `Tensor`: a
scalar is broadcast to every element. It returns a `Result`, like nearly
everything in candle, hence the `?`.

## Done

```sh
cargo fmt
cargo test -p terrain-hands --lib net
git add tools/mediapipe/dump_activations.py crates/terrain-hands/
git commit -m "candle ch3: an ONNX Runtime oracle for every layer"
```

## Try this

1. Change `ABS` to `0.0` and `REL` to `0.0`. The `nchw` test still passes:
   why can a transpose be compared exactly, when a convolution can't?
2. In Python, check that float addition isn't associative:
   `np.float32(1e8) + np.float32(1) - np.float32(1e8)` vs
   `np.float32(1e8) - np.float32(1e8) + np.float32(1)`.
3. Add a checkpoint of your own to `palm_checkpoints` (the output of block
   0, `prelus[1]`), rerun the tool and look it up with `oracle.get`.

## Read next

- Goldberg, [What Every Computer Scientist Should Know About Floating-Point Arithmetic](https://docs.oracle.com/cd/E19957-01/806-3568/ncg_goldberg.html), the sections on rounding error.
- [Differential testing](https://en.wikipedia.org/wiki/Differential_testing), and McKeeman's 1998 paper "Differential Testing for Software" that named it.

Next: [the first convolution](ch04-first-conv.md).
