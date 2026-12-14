# ReLU6 and the Inverted Residual

Part III: the second network. The landmark model takes the 224×224 crop
of one hand that the palm detector's region gives it, and says where the
21 landmarks are, in the image and in 3-D, plus whether there's a hand at
all and which hand it is.

![The hand landmark model: a stem, fifteen inverted residual blocks, a tail, global pooling and four heads](img/landmark-architecture.svg)

It's a different family from the palm detector, MobileNetV2 rather than
BlazeFace, so it has a different building block. Most of chapter 4's and
5's machinery carries over unchanged: our `conv` with TensorFlow padding,
the oracle, and the depthwise conv from chapter 9 (which this model needs
even more: its widest depthwise layers have 1152 channels).

## ReLU6

The landmark model has no PReLU. Its nonlinearity is the ONNX `Clip`
node, with bounds the graph stores as constants:

```text
Clip ['…/conv2d/Conv2D', min, max] -> [1, 24, 112, 112]      min = 0, max = 6
```

That's **ReLU6**: `min(max(x, 0), 6)`. ReLU with a ceiling. MobileNet uses
the ceiling because the models were meant to run in 8-bit integers on
phones, and a known range (0 to 6) quantizes well. For us it's one candle
call:

```rust,ignore
fn relu6(x: &Tensor) -> Result<Tensor> {
    x.clamp(0f32, 6f32)
}
```

`clamp` takes the bounds as `f32` here because the tensor is `f32`; candle
checks they match.

## The inverted residual

A BlazeBlock (chapter 5) keeps the same width all the way through. A
MobileNetV2 block does the opposite of what you might expect:

1. **Expand**: a 1×1 conv makes the tensor *wider*, often 6× (24 → 144
   channels), then ReLU6.
2. **Depthwise**: a 3×3 or 5×5 depthwise conv at that width, then ReLU6.
3. **Project**: a 1×1 conv back down to narrow (144 → 24), and **no**
   activation.
4. Add the input, if the shapes match (stride 1 and same width).

![BlazeBlock is wide to wide; the inverted residual goes narrow to wide to narrow, with no activation after the projection](img/ch11-inverted-residual.svg)

It's "inverted" because classic residual blocks (ResNet) go
wide → narrow → wide; this goes narrow → wide → narrow, with the skip
connections between the narrow ends. The narrow tensors are what pass
between blocks and get stored, so memory stays small, and the depthwise
conv, cheap per channel, gets to work on many channels.

Step 3's "no activation" has a name: the **linear bottleneck**. The paper's
argument: squeezing 144 channels into 24 and then applying ReLU throws
away information that can't be recovered, so the narrow end stays linear.
We'll see what it does to the numbers in a moment.

## Reading the blocks from the graph

Block 1 in the ONNX dump:

```text
Conv [64, 16, 1, 1]   -> [1, 64, 112, 112]                  expand 16 → 64
Clip                                                       ReLU6
Conv [64, 1, 3, 3]    -> [1, 64, 56, 56]   {group: 64, strides: [2, 2], pads: [0, 0, 1, 1]}
Clip                                                       ReLU6
Conv [24, 64, 1, 1]   -> [1, 24, 56, 56]                    project 64 → 24
```

No `Add`: stride 2 changes the shape. Block 0 is different again. It has
no expand conv at all (the stem's 24 channels go straight into the
depthwise), and projects 24 → 16. So the expand step is optional. Rust has
a type for "optional": `Option`.

## The code

A new file, `crates/terrain-hands/src/net/landmark.rs`:

```rust,ignore
//! MediaPipe's hand landmark model (full): a MobileNetV2-style backbone.

use candle_core::{Module, Result, Tensor};
use candle_nn::VarBuilder;

use super::{Conv, conv};

/// One inverted residual block of the backbone.
struct Spec {
    /// Channels the block expands to first (0: no expansion).
    expand: usize,
    kernel: usize,
    stride: usize,
    out: usize,
}

const fn spec(expand: usize, kernel: usize, stride: usize, out: usize) -> Spec {
    Spec {
        expand,
        kernel,
        stride,
        out,
    }
}

fn relu6(x: &Tensor) -> Result<Tensor> {
    x.clamp(0f32, 6f32)
}

/// Expand (1x1, ReLU6), depthwise (k x k, ReLU6), project (1x1, no
/// activation), plus the input when the shapes match.
struct InvertedResidual {
    expand: Option<Conv>,
    dw: Conv,
    project: Conv,
    residual: bool,
}

impl InvertedResidual {
    fn new(vb: VarBuilder, c_in: usize, spec: &Spec) -> Result<Self> {
        let (expand, wide) = match spec.expand {
            0 => (None, c_in),
            e => (Some(conv(vb.pp("expand"), c_in, e, 1, 1, 1)?), e),
        };
        Ok(Self {
            expand,
            dw: conv(vb.pp("dw"), wide, wide, spec.kernel, spec.stride, wide)?,
            project: conv(vb.pp("project"), wide, spec.out, 1, 1, 1)?,
            residual: spec.stride == 1 && c_in == spec.out,
        })
    }
}

impl Module for InvertedResidual {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let mut y = x.clone();
        if let Some(expand) = &self.expand {
            y = relu6(&expand.forward(&y)?)?;
        }
        y = self.project.forward(&relu6(&self.dw.forward(&y)?)?)?;
        if self.residual { y + x } else { Ok(y) }
    }
}
```

There's a lot of Rust in a small space here:

- **`Spec` and `const fn spec`**: a block's shape as plain data. A
  `const fn` can run at compile time, which chapter 12 needs to build a
  `const` table of specs. The four-argument function is shorter to read in
  a table than struct literals. (`Spec { expand, kernel, stride, out }` is
  field init shorthand: a field and a variable with the same name.)
- **`match spec.expand { 0 => …, e => … }`**: the second arm binds
  whatever isn't 0 to `e`. The `match` returns a tuple: the optional
  expand conv, and how wide the depthwise conv is either way.
- **`Option<Conv>`**: `Some(conv)` or `None`. The type makes "block 0 has
  no expand conv" impossible to forget. You can't call `forward` on an
  `Option<Conv>`; you have to say what happens when it's `None`.
- **`if let Some(expand) = &self.expand`** is that "saying": run this only
  if there is one, with `expand` bound to a reference to the `Conv` inside.
  Matching on `&self.expand` borrows rather than moving the `Conv` out of
  `self`, which we couldn't do through `&self`.
- **`residual: spec.stride == 1 && c_in == spec.out`**: worked out once at
  construction, not on every frame.
- **`if self.residual { y + x } else { Ok(y) }`**: both arms must be the
  same type. `y + x` is a `Result<Tensor>`, so the other arm wraps `y` in
  `Ok`.

`conv` and the depthwise path come from `net/mod.rs` unchanged: block 1's
`pads: [0, 0, 1, 1]` is `kernel − stride = 1` zero, after. Chapter 4's
rule again.

In `net/mod.rs`, declare the module. Nothing outside the tests uses it
until chapter 14, and chapter 10 removed the crate-wide `allow`, so this
one gets its own:

```rust,ignore
#[allow(dead_code)] // Until the landmark model runs on candle (chapter 14).
mod landmark;
```

## The test

The landmark model's stem is a plain 3×3 stride-2 conv and a ReLU6,
simple enough to build inline in the test. In `landmark.rs`:

```rust,ignore
#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{LANDMARK_WEIGHTS, oracle::Oracle, weights};
    use candle_core::Device;

    fn setup() -> Result<(VarBuilder<'static>, Oracle)> {
        Ok((weights(LANDMARK_WEIGHTS, &Device::Cpu)?, Oracle::load("landmark")?))
    }

    #[test]
    fn the_stem_and_first_two_blocks_match_onnx_runtime() -> Result<()> {
        let (vb, oracle) = setup()?;
        let stem = conv(vb.pp("stem.conv"), 3, 24, 3, 2, 1)?;
        let x = relu6(&stem.forward(&oracle.input()?)?)?;
        oracle.assert_close(&x, "stem")?;
        let block0 = InvertedResidual::new(vb.pp("blocks.0"), 24, &spec(0, 3, 1, 16))?;
        let block1 = InvertedResidual::new(vb.pp("blocks.1"), 16, &spec(64, 3, 2, 24))?;
        let x = block1.forward(&block0.forward(&x)?)?;
        oracle.assert_close(&x, "block1")
    }
}
```

`vb.pp("blocks.0")` works as well as `vb.pp("blocks").pp(0)`: the prefix
is just text joined with dots.

```text
test net::landmark::tests::the_stem_and_first_two_blocks_match_onnx_runtime ... ok
```

## What the linear bottleneck is for

Put a ReLU6 after the projection too, as a "normal" block would have it:

```rust,ignore
y = relu6(&self.project.forward(&relu6(&self.dw.forward(&y)?)?)?)?;
```

```text
block1: element 47033 is 0 but ONNX Runtime has -7.8865147 (off by 7.8865147)
```

ONNX Runtime's value is **negative**. The narrow tensors between blocks
carry negative values, and a ReLU there would zero them, which is exactly
the information loss the paper's argument is about. A 0 where the oracle
has a negative number is a pattern worth recognizing: something clipped
what shouldn't be clipped. Put it back.

## Done

```sh
cargo test -p terrain-hands --lib net
cargo fmt
git commit -am "candle ch11: the inverted residual"
```

```text
test result: ok. 11 passed; 0 failed; 1 ignored; 0 measured
```

## Try this

1. Write block 0's and block 1's weight shapes from the `Spec`s by hand
   (expand, dw, project), then check them against the safetensors header
   (chapter 2's "Try this" 1).
2. Count multiply-adds for block 2 (24 → 144 → 24, 3×3, at 56×56). Which
   of its three convs costs the most?
3. Replace `x.clamp(0f32, 6f32)` with `x.relu()?.minimum(6f32)`. Same
   result?

## Read next

- Sandler et al., [MobileNetV2: Inverted Residuals and Linear Bottlenecks](https://arxiv.org/abs/1801.04381), §3.2 and §3.3.
- ONNX [Clip](https://onnx.ai/onnx/operators/onnx__Clip.html).
- The Rust book, [`if let`](https://doc.rust-lang.org/book/ch06-03-if-let.html).

Next: [a backbone from a table](ch12-backbone-table.md).
