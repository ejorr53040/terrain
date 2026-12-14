# Pooling and the Four Heads

The backbone ends with 1152 channels at 7×7. The model has to turn that
into four answers about the hand:

| Output | Size | Meaning |
| --- | --- | --- |
| `image` | 63 | 21 landmarks × (x, y, z), in input pixels |
| `presence` | 1 | is there a hand in this crop at all, 0..1 |
| `handedness` | 1 | is it a left hand, 0..1 |
| `world` | 63 | 21 landmarks × (x, y, z), in metres, centred on the hand |

`landmarks.rs` already consumes these (as ONNX Runtime's outputs); this
chapter produces them.

![Global average pooling turns 1152×7×7 into 1152 numbers; four dense layers read them](img/ch13-pool-heads.svg)

## Global average pooling

```text
GlobalAveragePool [1, 1152, 7, 7] -> [1, 1152, 1, 1]
Squeeze                           -> [1, 1152]
```

Each of the 1152 channels is averaged over all 49 positions, leaving one
number per channel: "how much of feature *c* is there, anywhere". It
throws away *where*, which sounds wrong for a model that outputs
positions. But by now each channel's meaning has absorbed position
already: the receptive field of a 7×7 cell is the whole crop, so a channel
can mean "fingertip, top left" by itself.

In candle that's the mean over dimensions 2 and 3:

```rust,ignore
let pooled = self.features(x)?.mean((2, 3))?;
```

`mean` removes the dimensions it averages, so this is `[1, 1152]`
directly: the Squeeze comes free. (`mean_keepdim` would keep them as
size 1, which is what `GlobalAveragePool` itself returns.)

This is the op `candle-onnx` 0.11.1 is missing, one of the plan's reasons
for not running the `.onnx` graphs through it. By hand it's one line.

## Dense layers

Each head is a `Gemm` node: a **dense** (fully connected) layer,
`y = x · W + b`, every output a weighted sum of all 1152 inputs.

```text
Gemm [1152, 1] [1]   -> [1, 1]  {transA: 0, transB: 0}
Gemm [1152, 63] [63] -> [1, 63]
```

`candle_nn::Linear` is the same thing, with the weight stored the other
way round, `[out, in]` (PyTorch's convention), computing
`y = x · Wᵀ + b`. That's why chapter 2's export transposed every `Gemm`
weight, and why its test asked for `world.weight` as `[63, 1152]`. Making
one is `candle_nn::linear(in, out, vb)`, which loads `weight` and `bias`.

### Which head is which

Chapter 2's export already named the dense layers, by tracing each graph
output back to its `Gemm`. That trace found that two outputs pass through
a `Sigmoid` on the way: `presence` and `handedness`. The other two are raw.

## Sigmoid: scores to probabilities

```text
sigmoid(x) = 1 / (1 + e^(−x))
```

Squeezes any number into 0..1: very negative → near 0, very positive →
near 1, 0 → 0.5. The dense layer's raw output (a **logit**) can be
anything; after the sigmoid it reads as a probability. `landmarks.rs`
compares it with 0.5 (`MIN_PRESENCE`, `LEFT_ABOVE`), which is the same as
asking whether the logit is positive.

`candle_nn::ops::sigmoid` computes it. The palm detector needed one too,
but there `palm.rs` applies it to the raw scores itself, after clipping
them, so `PalmNet` returns raw scores. Here the model includes it, so
`LandmarkNet` does.

## The code

Imports in `landmark.rs`:

```rust,ignore
use candle_nn::{Linear, VarBuilder, linear, ops::sigmoid};
```

Four tensors come out, so they get names. A tuple of four `Tensor`s would
work and would be easy to unpack in the wrong order:

```rust,ignore
/// What the landmark model says about one hand region.
pub(crate) struct Outputs {
    /// 21 landmarks, x y z, in input pixels: `[1, 63]`.
    pub image: Tensor,
    /// How sure it is there's a hand, 0..1: `[1, 1]`.
    pub presence: Tensor,
    /// How sure it is the hand is a left hand, 0..1: `[1, 1]`.
    pub handedness: Tensor,
    /// 21 landmarks, x y z, in meters: `[1, 63]`.
    pub world: Tensor,
}
```

The fields are `pub` (within a `pub(crate)` struct, so in practice
crate-visible): `landmarks.rs` will read them. Unlike `PalmNet`, there's
nothing to protect: it's a bundle of results.

`LandmarkNet` gets the four layers:

```rust,ignore
pub(crate) struct LandmarkNet {
    stem: Conv,
    blocks: Vec<InvertedResidual>,
    tail_expand: Conv,
    tail_dw: Conv,
    image: Linear,
    presence: Linear,
    handedness: Linear,
    world: Linear,
}
```

```rust,ignore
            image: linear(1152, 63, vb.pp("image"))?,
            presence: linear(1152, 1, vb.pp("presence"))?,
            handedness: linear(1152, 1, vb.pp("handedness"))?,
            world: linear(1152, 63, vb.pp("world"))?,
```

and `forward`:

```rust,ignore
/// The model's four outputs for an NCHW `[1, 3, 224, 224]` input.
pub(crate) fn forward(&self, x: &Tensor) -> Result<Outputs> {
    let pooled = self.features(x)?.mean((2, 3))?;
    Ok(Outputs {
        image: self.image.forward(&pooled)?,
        presence: sigmoid(&self.presence.forward(&pooled)?)?,
        handedness: sigmoid(&self.handedness.forward(&pooled)?)?,
        world: self.world.forward(&pooled)?,
    })
}
```

## The test

```rust,ignore
#[test]
fn the_whole_network_matches_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let (net, input) = (LandmarkNet::new(vb)?, oracle.input()?);
    oracle.assert_close(&net.features(&input)?.mean((2, 3))?, "pooled")?;
    let out = net.forward(&input)?;
    oracle.assert_close(&out.image, "image")?;
    oracle.assert_close(&out.presence, "presence")?;
    oracle.assert_close(&out.handedness, "handedness")?;
    oracle.assert_close(&out.world, "world")
}
```

```text
test net::landmark::tests::the_whole_network_matches_onnx_runtime ... ok
```

Both networks now match ONNX Runtime end to end.

## Forgetting a sigmoid

Leave the sigmoid off `presence`:

```text
presence: element 0 is -4.8664355 but ONNX Runtime has 0.0076418817 (off by 4.8740773)
```

A logit of −4.87 is a sigmoid of 0.0076: the model is quite sure this
random-noise crop holds no hand. In the app, the raw logit would be
compared with `MIN_PRESENCE = 0.5` where a probability belongs, so a hand
whose logit fell between 0 and 0.5 (probability 0.50 to 0.62) would be
dropped. Nearly right, which is the hardest kind of wrong to notice in the
app. Put it back.

## Done

```sh
cargo test -p terrain-hands --lib net
cargo fmt
git commit -am "candle ch13: the whole landmark network"
```

```text
test result: ok. 12 passed; 0 failed; 1 ignored; 0 measured
```

## Try this

1. Compute `1 / (1 + (4.8664355f32).exp())` and compare it with the
   oracle's 0.0076418817.
2. Replace `mean((2, 3))` with `sum((2, 3))? / 49.0`. Does the oracle
   notice any difference?
3. Which head has the most weights? How many of the model's 2.72 M weights
   are in the heads at all?

## Read next

- Lin et al., [Network In Network](https://arxiv.org/abs/1312.4400), §3.2: global average pooling.
- ONNX [Gemm](https://onnx.ai/onnx/operators/onnx__Gemm.html) and [GlobalAveragePool](https://onnx.ai/onnx/operators/onnx__GlobalAveragePool.html).

Next: [swapping the landmark model, deleting ort](ch14-swap-landmark.md).
