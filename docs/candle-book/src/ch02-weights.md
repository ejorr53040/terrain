# Weights Out of the ONNX File

A neural network is two things: a **graph** (which operations run, in what
order, with what shapes) and **weights** (the millions of numbers training
found). Chapters 4 to 13 rebuild the graph by hand in Rust. This chapter
gets the weights.

Both are inside `models/palm_detection_full.onnx` today, but candle can't
read that format without `candle-onnx`, and we're not using it (the plan
says why). So we copy the weights out, once, into a format candle reads
natively: [safetensors](https://github.com/huggingface/safetensors).

By the end, this works in a test:

```rust,ignore
let palm = weights(PALM_WEIGHTS, &Device::Cpu)?;
palm.get((32, 3, 5, 5), "stem.conv.weight")?;
```

## What's in an ONNX file

An ONNX file is a protobuf with a `graph` inside. The graph has:

- **nodes**, in order: `Conv`, `PRelu`, `Add`, … each naming its input
  and output tensors by string;
- **initializers**: the constant tensors (the weights), also named by
  string.

A `Conv` node has three inputs: the activation coming in, then the name of
its weight initializer, then the name of its bias. Here's the stem of the
palm detector, from the dump the plan was built from:

```text
Conv  ['…/Conv2D1__70:0', [32, 3, 5, 5], [32]]  -> [1, 32, 96, 96]  {strides: [2, 2], pads: [1, 1, 2, 2]}
PRelu ['…/conv2d/Conv2D1', [1, 32, 1, 1]]       -> [1, 32, 96, 96]
```

The initializer names TensorFlow left behind (`model_1/model/conv2d/…`) are
long and tell us little. We want names that say where each tensor goes in
**our** network: `stem.conv.weight`, `blocks.7.dw.bias`. The plan fixes
these names; this chapter is where they're written.

## The export tool

Python is the right tool on this side: the `onnx` package reads the file in
three lines. The script is a [uv script](https://docs.astral.sh/uv/guides/scripts/),
like `convert_models.py` next to it, so its dependencies live in its
header and nothing is installed globally.

Create `tools/mediapipe/export_weights.py`:

```python
# /// script
# requires-python = "==3.12.*"
# dependencies = ["onnx==1.16.*", "numpy<2.3", "safetensors==0.4.*"]
# ///
"""Dev-only: copy the hand models' weights out of the ONNX files into
safetensors files, under the names terrain's candle networks load.

    uv run tools/mediapipe/export_weights.py

Writes models/<name>.safetensors and adds its hash to models/SOURCES.json.
"""

import hashlib
import json
from pathlib import Path

import numpy as np
import onnx
from onnx import numpy_helper
from safetensors.numpy import save_file

ROOT = Path(__file__).resolve().parents[2]
MODELS = ROOT / "models"


def blaze(prefix):
    return [f"{prefix}.dw", f"{prefix}.pw", f"{prefix}.prelu"]


# Every weight-holding node in each graph, in graph order.
PALM = (
    ["stem.conv", "stem.prelu"]
    + [n for i in range(24) for n in blaze(f"blocks.{i}")]
    + ["up12.conv", "up12.prelu"] + blaze("fpn12.0") + blaze("fpn12.1")
    + ["head12.boxes", "head12.scores"]
    + ["up24.conv", "up24.prelu"] + blaze("fpn24.0") + blaze("fpn24.1")
    + ["head24.boxes", "head24.scores"]
)
LANDMARK = (
    ["stem.conv", "blocks.0.dw", "blocks.0.project"]
    + [f"blocks.{i}.{p}" for i in range(1, 15) for p in ("expand", "dw", "project")]
    + ["tail.expand", "tail.dw"]
)
# The landmark model's dense layers, by the graph output each one feeds.
LANDMARK_HEADS = {
    "Identity": "image",
    "Identity_1": "presence",
    "Identity_2": "handedness",
    "Identity_3": "world",
}


def export(model, names, heads=None):
    graph = model.graph
    init = {i.name: numpy_helper.to_array(i) for i in graph.initializer}
    weighted = [n for n in graph.node if n.op_type in ("Conv", "PRelu")]
    assert len(weighted) == len(names), (len(weighted), len(names))
    out, taken = {}, set()
    for node, name in zip(weighted, names):
        taken.update(node.input[1:])
        kind = name.rsplit(".", 1)[1]
        if node.op_type == "PRelu":
            assert kind == "prelu", name
            out[f"{name}.weight"] = init[node.input[1]].reshape(-1)  # [1,C,1,1] -> [C]
        else:
            assert kind != "prelu", name
            out[f"{name}.weight"] = init[node.input[1]]
            out[f"{name}.bias"] = init[node.input[2]]
    if heads:
        producer = {o: n for n in graph.node for o in n.output}
        for output, name in heads.items():
            node = producer[output]
            if node.op_type == "Sigmoid":
                node = producer[node.input[0]]
            assert node.op_type == "Gemm", node.op_type
            taken.update(node.input[1:])
            out[f"{name}.weight"] = init[node.input[1]].T  # [in,out] -> [out,in]
            out[f"{name}.bias"] = init[node.input[2]]
    # Every weight in the graph was taken (some biases are shared, so
    # names can outnumber initializers).
    used = {i for n in graph.node if n.op_type in ("Conv", "PRelu", "Gemm") for i in n.input[1:]}
    assert used == taken, used ^ taken
    return {k: np.ascontiguousarray(v, dtype=np.float32) for k, v in out.items()}


def main():
    sources = json.loads((MODELS / "SOURCES.json").read_text())
    for name, names, heads in [
        ("palm_detection_full", PALM, None),
        ("hand_landmark_full", LANDMARK, LANDMARK_HEADS),
    ]:
        tensors = export(onnx.load(MODELS / f"{name}.onnx"), names, heads)
        path = MODELS / f"{name}.safetensors"
        save_file(tensors, path)
        sources[name]["safetensors_sha256"] = hashlib.sha256(path.read_bytes()).hexdigest()
        print(f"{path.name}: {len(tensors)} tensors")
    (MODELS / "SOURCES.json").write_text(json.dumps(sources, indent=2) + "\n")


if __name__ == "__main__":
    main()
```

### How it names things

The trick is in `PALM` and `LANDMARK`: a list of our names, **one per
weight-holding node, in graph order**. The palm graph has 63 `Conv` and 31
`PRelu` nodes; walk them in order and they come out as stem conv, stem
PReLU, then for each of 24 blocks a depthwise conv, a pointwise conv and a
PReLU, and so on: exactly the order in the plan's architecture map. `zip`
pairs each node with its name.

That's a strong claim to make about someone else's graph, so the script
checks it three ways rather than trusting it:

1. **The counts match**: `len(weighted) == len(names)`. Miss one block and
   this fails before anything is written.
2. **PReLUs land on PReLU names**, convs on the rest. A list shifted by one
   would put a conv's weights under `….prelu` and trip this.
3. **Every weight in the graph is taken.** `used == taken` compares the set
   of initializer names the graph's nodes use with the set we copied.

The comment on that last check is there because of a real surprise: the
first version compared *counts*, 157 names written against 133
initializers, and failed. tf2onnx had merged identical bias tensors (all
zeros, for instance) into one initializer used by several nodes. Comparing
**sets** of initializer names is the check that's actually true.

### The layouts that change

Most tensors are copied as they are, because ONNX and candle agree:

| Tensor | ONNX | Ours | Why |
| --- | --- | --- | --- |
| Conv weight | `[out, in / groups, kh, kw]` | same | candle's `conv2d` wants exactly this |
| Conv bias | `[out]` | same | |
| PReLU slope | `[1, C, 1, 1]` | `[C]` | `candle_nn::prelu` asks for `[C]` and reshapes it itself |
| Dense (`Gemm`) weight | `[in, out]` | `[out, in]`, transposed | `candle_nn::Linear` wants PyTorch's layout |

The `Gemm` heads get their names differently: by following each **graph
output** (`Identity`, `Identity_1`, …) back to the node that made it,
stepping over a `Sigmoid` if there is one. Their names in the plan
(`image`, `presence`, …) come from `landmarks.rs`, which already says
which output is which:

```rust,ignore
const IMAGE_OUTPUT: &str = "Identity";
const PRESENCE_OUTPUT: &str = "Identity_1";
```

Run it:

```sh
uv run tools/mediapipe/export_weights.py
```

```text
palm_detection_full.safetensors: 157 tensors
hand_landmark_full.safetensors: 102 tensors
```

`models/SOURCES.json` gains a `safetensors_sha256` line per model, so
anyone can check the file in git is the one this script makes.

## What's in a safetensors file

![The layout of a safetensors file, and how VarBuilder names find a tensor in it](img/ch02-safetensors.svg)

Simple enough to read by eye: 8 bytes saying how long the header is, a JSON
header mapping each name to its dtype, shape and byte range, then all the
tensors' raw bytes. Nothing in it can run code (unlike Python's pickle
files), and a reader can jump straight to any tensor. That's why the
Hugging Face world settled on it.

## Loading in Rust

The Rust side needs `candle-nn`, the layer library on top of `candle-core`:

```sh
cargo add -p terrain-hands candle-nn@0.11.1
```

### The test

In `net/mod.rs`'s test module:

```rust,ignore
#[test]
fn weights_load_under_the_plans_names() -> Result<()> {
    let palm = weights(PALM_WEIGHTS, &Device::Cpu)?;
    palm.get((32, 3, 5, 5), "stem.conv.weight")?;
    palm.get(32, "stem.prelu.weight")?;
    palm.pp("blocks").pp(23).get((256, 1, 5, 5), "dw.weight")?;
    palm.pp("head24.boxes").get((36, 128, 1, 1), "weight")?;
    let landmark = weights(LANDMARK_WEIGHTS, &Device::Cpu)?;
    landmark.get((63, 1152), "world.weight")?;
    Ok(())
}

#[test]
fn weights_check_the_shape_asked_for() -> Result<()> {
    let landmark = weights(LANDMARK_WEIGHTS, &Device::Cpu)?;
    // ONNX's layout for this dense layer, not candle's.
    assert!(landmark.get((1152, 63), "world.weight").is_err());
    Ok(())
}
```

`get(shape, name)` is how every layer will ask for its weights: "give me
the tensor called this, and it had better be this shape." The second test
proves the "had better" part, and also that the transpose in the export
happened.

```text
error[E0425]: cannot find value `PALM_WEIGHTS` in this scope
  --> crates/terrain-hands/src/net/mod.rs:35:28
   |
35 |         let palm = weights(PALM_WEIGHTS, &Device::Cpu)?;
   |                            ^^^^^^^^^^^^ not found in this scope
…
error[E0425]: cannot find function `weights` in this scope
```

### The paths

Where are the files? Next to the `.onnx` ones. At the top of `net/mod.rs`:

```rust,ignore
use std::path::Path;

use candle_core::{DType, Device, Result, Tensor};
use candle_nn::VarBuilder;

/// Where `tools/mediapipe/export_weights.py` puts each model's weights.
/// Only tests load them by path until each model's swap.
#[cfg(test)]
const PALM_WEIGHTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../models/palm_detection_full.safetensors"
);
#[cfg(test)]
const LANDMARK_WEIGHTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../models/hand_landmark_full.safetensors"
);
```

Same pattern as `PALM_MODEL` in `palm.rs`: `env!` reads an environment
variable **at compile time** (Cargo sets `CARGO_MANIFEST_DIR` to the
crate's folder), and `concat!` glues string literals at compile time, so
the result is a plain `&'static str`. `#[cfg(test)]` because nothing but
tests needs these until chapter 10, when `PALM_MODEL` itself will point at
the safetensors file and this constant goes away.

### `weights`

```rust,ignore
/// A model's weights, by name, on `device`.
pub(crate) fn weights(path: impl AsRef<Path>, device: &Device) -> Result<VarBuilder<'static>> {
    let tensors = candle_core::safetensors::load(path, device)?;
    Ok(VarBuilder::from_tensors(tensors, DType::F32, device))
}
```

`candle_core::safetensors::load` reads the whole file into a
`HashMap<String, Tensor>`, every tensor already on `device`.
`VarBuilder::from_tensors` wraps that map in the type every `candle_nn`
layer constructor takes.

Some Rust worth slowing down for:

- **`impl AsRef<Path>`** accepts anything that can be viewed as a path:
  `&str`, `String`, `PathBuf`, `&Path`. It's the same signature
  `PalmDetector::new` already has, and `std::fs::read` uses it too.
- **`VarBuilder<'static>`**: `VarBuilder` has a lifetime parameter because
  some ways of making one *borrow* their data (a memory-mapped file, for
  instance). Ours owns its map outright, so it borrows nothing and can live
  as long as it likes: `'static`.
- **Why not memory-map?** candle also has
  `VarBuilder::from_mmaped_safetensors`, which avoids reading the file into
  memory. It's `unsafe`, because if another process changes the file while
  it's mapped, the "immutable" tensors change under you: a promise the
  compiler can't check. Our files are 4 and 11 MB, read once at start-up.
  Reading them is fast and needs no `unsafe`.

```sh
cargo test -p terrain-hands --lib net
```

```text
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured
```

### `pp`: names as paths

Look at the third `get` again:

```rust,ignore
palm.pp("blocks").pp(23).get((256, 1, 5, 5), "dw.weight")?;
```

`pp` ("push prefix") returns a new `VarBuilder` that puts its argument in
front of every name, joined by dots, so this asks for
`blocks.23.dw.weight`. It's cheap (the tensors are shared, not copied) and
it's how the network code will read: the code building block 23 gets
`vb.pp("blocks").pp(23)` and asks for `"dw.weight"` without knowing it's
block 23. `pp` takes anything that implements `ToString`, which is why a
bare `23` works.

If you print the error from the second test (`println!("{err}")` instead
of the `assert!`), candle says exactly what's wrong:

```text
shape mismatch for world.weight, expected: [1152, 63], got: [63, 1152]
```

## Done

```sh
cargo fmt
cargo test -p terrain-hands
git add tools/mediapipe/export_weights.py models/ crates/terrain-hands/
git commit -m "candle ch2: weights as safetensors, loaded by name"
```

## Try this

1. Open `models/palm_detection_full.safetensors` in a hex viewer
   (`xxd models/palm_detection_full.safetensors | head -20`). Read the
   first 8 bytes as a little-endian number, then find the JSON.
2. Shift the `PALM` list by one (put `"stem.prelu"` before `"stem.conv"`)
   and run the export. Which of the three checks catches it?
3. Count: how many floats does each model have? (`sum(v.size for v in
   tensors.values())` in the script.) Compare with the plan's numbers.

## Read next

- [safetensors format](https://github.com/huggingface/safetensors#format)
- ONNX: [graphs, nodes and initializers](https://onnx.ai/onnx/intro/concepts.html)
- [`VarBuilder` docs](https://docs.rs/candle-nn/0.11.1/candle_nn/var_builder/type.VarBuilder.html)

Next: [an oracle for every layer](ch03-oracle.md).
