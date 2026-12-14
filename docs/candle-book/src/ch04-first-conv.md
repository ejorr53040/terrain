# The First Convolution

Time for the first real layer: the palm detector's **stem**, the
convolution that every pixel passes through first. It's three ideas in one
small layer (a convolution, TensorFlow's padding, and PReLU), and the
padding is where this whole port could quietly go wrong, so we'll go
slowly.

![The palm detector, from the 192×192 input to 2016 rows of boxes and scores](img/palm-architecture.svg)

That's the whole network we're building over the next five chapters. The
stem is the first box after the transpose.

## What a convolution computes

A 2D convolution slides a small **kernel** over the image. At each
position, it multiplies the kernel's weights with the pixels under it and
adds everything up, plus a **bias**. One kernel makes one output channel.

The stem's weight is `[32, 3, 5, 5]`: 32 kernels, each 5×5 and 3 channels
deep (R, G, B). So each output value is a sum of 5 × 5 × 3 = 75 products,
plus one bias, and there are 32 output channels.

Its **stride** is 2: the kernel moves 2 pixels at a time, so the output is
half as wide and half as tall: 192 → 96.

## Padding, and the TensorFlow trap

At the edge of the image a 5×5 kernel hangs off the side. The usual fix is
to **pad**: add a border of zeros so the kernel has something to sit on.
How much, and on which sides?

The ONNX graph is explicit about it:

```text
Conv … {strides: [2, 2], kernel_shape: [5, 5], pads: [1, 1, 2, 2]}
```

ONNX's `pads` is `[top, left, bottom, right]`. **One** zero on top and
left, **two** on the bottom and right. Lopsided. Why?

These models were trained in TensorFlow with `padding="SAME"`, which means
"output size = input size / stride, rounded up; pad whatever that takes".
For a stride-2, 5×5 conv on an even-sized input, that takes
`kernel − stride = 3` zeros per dimension. Three doesn't split evenly, and
TensorFlow puts the odd one **at the end**.

![TensorFlow "same" padding for a 5×5 stride-2 convolution: one zero before, two after](img/ch04-same-padding.svg)

candle's `Conv2dConfig` has a single `padding: usize`, the same on every
side. There's no way to ask it for 1-before-2-after directly.

### What if we just use 2?

The obvious guess is `padding: 2`, which is what a 5×5 kernel "normally"
gets. The output shape is even right: (192 + 4 − 5) / 2 + 1 = 96 (integer
division). Let's see what the oracle thinks. A first `Stem`, in a new file
`crates/terrain-hands/src/net/palm.rs`:

```rust,ignore
//! MediaPipe's palm detector (BlazePalm, full).

use candle_core::{Module, Result, Tensor};
use candle_nn::{Conv2d, Conv2dConfig, PReLU, VarBuilder, conv2d, prelu};

/// The stem: a 5x5 convolution that halves the image, then PReLU.
struct Stem {
    conv: Conv2d,
    prelu: PReLU,
}

impl Stem {
    fn new(vb: VarBuilder) -> Result<Self> {
        let config = Conv2dConfig {
            padding: 2,
            stride: 2,
            ..Default::default()
        };
        Ok(Self {
            conv: conv2d(3, 32, 5, config, vb.pp("conv"))?,
            prelu: prelu(Some(32), vb.pp("prelu"))?,
        })
    }
}

impl Module for Stem {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        self.prelu.forward(&self.conv.forward(x)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{PALM_WEIGHTS, oracle::Oracle, weights};
    use candle_core::Device;

    #[test]
    fn the_stem_matches_onnx_runtime() -> Result<()> {
        let vb = weights(PALM_WEIGHTS, &Device::Cpu)?;
        let oracle = Oracle::load("palm")?;
        let stem = Stem::new(vb.pp("stem"))?;
        oracle.assert_close(&stem.forward(&oracle.input()?)?, "stem")
    }
}
```

and in `net/mod.rs`, next to `mod oracle;`:

```rust,ignore
mod palm;
```

New things:

- **`Conv2dConfig { padding: 2, stride: 2, ..Default::default() }`** is
  struct update syntax: set two fields, take the rest (`dilation: 1`,
  `groups: 1`, …) from `Default`. You'll see it everywhere in Rust
  configuration code.
- **`conv2d(3, 32, 5, config, vb.pp("conv"))`** is `candle_nn`'s
  constructor. It asks the `VarBuilder` for `weight` with shape
  `[32, 3, 5, 5]` and `bias` with shape `[32]`. With `vb.pp("stem")`
  passed in from the test and `.pp("conv")` here, those are
  `stem.conv.weight` and `stem.conv.bias`: the names chapter 2 wrote.
- **`prelu(Some(32), …)`** builds a PReLU with one slope per channel,
  loading `stem.prelu.weight` as `[32]`.
- **`impl Module for Stem`**: `Module` is candle's one-method trait for
  "a thing with `forward`". `Conv2d` and `PReLU` implement it, which is why
  we can call `.forward` on them (with `Module` imported, the same rule as
  `IndexOp` in chapter 1). Implementing it for our own layers lets them
  compose the same way.
- **`use crate::net::PALM_WEIGHTS`**: a private item of `net` is visible
  to `net`'s child modules. Privacy in Rust is about *where you are*, not
  *who you are*.

```text
stem: element 189172 is -2.9685037 but ONNX Runtime has 3.8068657 (off by 6.7753696)
```

Not close. Where is element 189172? The tensor is `[1, 32, 96, 96]`, so
divide by 96 × 96 = 9216: channel 20, remainder 4852; 4852 = 50 × 96 + 52,
so row 50, column 52. That's the **middle** of the image, not the edge.

That's the lesson of this chapter. Padding 2-and-2 instead of 1-and-2
doesn't only change the border: it moves where *every* window starts by
one pixel. Output (50, 52) looks at input rows 98 to 102 instead of 99 to
103. The shape is right and every number is wrong. A shape check would
never have caught this; the oracle does at once.

## A `Conv` that pads like TensorFlow

We need "pad `kernel − stride` in all, the odd one last". We can get it
from two pieces candle *does* have:

- `Conv2dConfig.padding = total / 2` on both sides, and
- `Tensor::pad_with_zeros(dim, before, after)` to add the odd one at the
  end first, when there is one.

For the stem, `total = 3`: pad the extra 1 on the bottom and right by
hand, then let the conv pad 1 all round. That's 1 before and 2 after. For a
5×5 stride-1 conv, `total = 4`: no extra, padding 2 all round, as usual.
For 1×1 convs, nothing at all. Every conv in both models fits this one
rule, so it goes in `net/mod.rs`, shared:

```rust,ignore
/// A convolution padded the way TensorFlow's "same" pads it, as both
/// models were trained: `kernel - stride` zeros in all, the odd one (if
/// any) at the bottom and right.
pub(crate) struct Conv {
    conv: Conv2d,
    extra: usize,
}

pub(crate) fn conv(
    vb: VarBuilder,
    c_in: usize,
    c_out: usize,
    kernel: usize,
    stride: usize,
    groups: usize,
) -> Result<Conv> {
    let total = kernel - stride;
    let config = Conv2dConfig {
        padding: total / 2,
        stride,
        groups,
        ..Default::default()
    };
    Ok(Conv {
        conv: candle_nn::conv2d(c_in, c_out, kernel, config, vb)?,
        extra: total % 2,
    })
}

impl Module for Conv {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        if self.extra == 0 {
            return self.conv.forward(x);
        }
        let x = x
            .pad_with_zeros(2, 0, self.extra)?
            .pad_with_zeros(3, 0, self.extra)?;
        self.conv.forward(&x)
    }
}
```

with the imports at the top of `net/mod.rs` growing to:

```rust,ignore
use candle_core::{DType, Device, Module, Result, Tensor};
use candle_nn::{Conv2d, Conv2dConfig, VarBuilder};
```

Dimensions 2 and 3 are height and width in NCHW. `pad_with_zeros(2, 0, 1)`
means "along dimension 2, add 0 rows before and 1 row after".

`groups` is in the signature now even though the stem doesn't need it
(it's 1): chapter 5 does, and every conv will go through this function.

`kernel - stride` would underflow if a kernel were smaller than its stride
(a `usize` can't go negative, so in a debug build it panics, which is what
we'd want). No layer in these models does that.

Then `Stem` uses it. In `palm.rs` the imports become

```rust,ignore
use candle_nn::{PReLU, VarBuilder, prelu};

use super::{Conv, conv};
```

and `Stem` becomes

```rust,ignore
struct Stem {
    conv: Conv,
    prelu: PReLU,
}

impl Stem {
    fn new(vb: VarBuilder) -> Result<Self> {
        Ok(Self {
            conv: conv(vb.pp("conv"), 3, 32, 5, 2, 1)?,
            prelu: prelu(Some(32), vb.pp("prelu"))?,
        })
    }
}
```

```text
test net::palm::tests::the_stem_matches_onnx_runtime ... ok
```

## A test for the padding rule itself

The oracle test proves the stem right, but it proves the padding rule only
for 5×5 stride 2. A tiny test with numbers you can work out on paper pins
down the rule in general. In `net/mod.rs`'s tests:

```rust,ignore
#[test]
fn same_padding_puts_the_odd_zero_last() -> Result<()> {
    let device = Device::Cpu;
    // A 3x3 kernel of ones but for a 10 at its top left, on a 2x2
    // image of ones. Stride 2 pads 0 before and 1 after, so the one
    // output window starts on the image's top-left pixel: 10 + 1 + 1 + 1.
    let weight = Tensor::new(&[[[[10f32, 1., 1.], [1., 1., 1.], [1., 1., 1.]]]], &device)?;
    let tensors = [
        ("weight".to_string(), weight),
        ("bias".to_string(), Tensor::zeros(1, DType::F32, &device)?),
    ];
    let vb = VarBuilder::from_tensors(tensors.into(), DType::F32, &device);
    let c = conv(vb, 1, 1, 3, 2, 1)?;
    let y = c.forward(&Tensor::ones((1, 1, 2, 2), DType::F32, &device)?)?;
    assert_eq!(y.flatten_all()?.to_vec1::<f32>()?, [13.0]);
    Ok(())
}
```

Work it through: a 2×2 image padded 0-before, 1-after is 3×3, with the
image in the top-left corner. The one window covers all of it: the 10 lands
on a pixel, and so do three of the ones (the other five land on padding).
10 + 1 + 1 + 1 = 13. Had the padding been 1 before, the 10 would land on a
zero and the answer would be 4.

Two candle things here: `Tensor::new` builds a tensor from nested arrays,
taking the shape from the nesting (`[1, 1, 3, 3]`); and
`tensors.into()` turns an array of `(String, Tensor)` pairs into the
`HashMap` that `from_tensors` wants, because `HashMap` implements
`From<[(K, V); N]>`. Handy for building a `VarBuilder` by hand in a test.

## PReLU

The stem ends with **PReLU**, the "parametric rectified linear unit":

```text
prelu(x) = x          if x ≥ 0
           a_c · x    if x < 0     (a_c learned, one per channel)
```

Plain ReLU throws negatives away (`a = 0`). PReLU lets the network learn
how much of them to keep, per channel. candle computes it as
`max(x, 0) + a · min(x, 0)`, the same thing without a branch.

Without some nonlinearity like this between them, stacked convolutions
would collapse into a single convolution: a linear function of a linear
function is linear. The nonlinearities are what make depth worth having.

## Done

```sh
cargo fmt
cargo test -p terrain-hands --lib net
git commit -am "candle ch4: the palm stem, padded like TensorFlow"
```

```text
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured
```

## Try this

1. In the padding test, swap `conv`'s padding so the odd zero goes
   *first* (pad `extra` before instead of after). Do you get 4?
2. Work out the output size of a 3×3 stride-2 conv on a 224×224 image with
   `pads = [0, 0, 1, 1]`. (The landmark model's stem, chapter 11.)
3. Use `Tensor::i` from chapter 1 to print the stem's output at channel
   20, row 50, column 52 next to the oracle's.

## Read next

- Dumoulin and Visin, [A guide to convolution arithmetic for deep learning](https://arxiv.org/abs/1603.07285), chapter 2: every padding and stride case, with pictures.
- ONNX operators: [Conv](https://onnx.ai/onnx/operators/onnx__Conv.html), [PRelu](https://onnx.ai/onnx/operators/onnx__PRelu.html).
- He et al., [Delving Deep into Rectifiers](https://arxiv.org/abs/1502.01852), the paper that introduced PReLU.

Next: [depthwise, pointwise, and the BlazeBlock](ch05-blazeblock.md).
