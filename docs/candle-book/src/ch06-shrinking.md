# Shrinking: Stride, Max Pool, and Channel Padding

The first four blocks keep the image at 96×96 with 32 channels. The
backbone's job is to turn that into **fewer pixels with more channels**:
96×96×32 → 48×48×64 → 24×24×128 → 12×12×256 → 6×6×256. Each step down, a
pixel of the feature map stands for a bigger patch of the photo (its
**receptive field** grows), and the channels have room to describe more
complex things than "edge here": "knuckle-shaped here".

This chapter builds the whole backbone: all 24 blocks.

## The down block

Every stage after the first starts with a block that halves the image.
From the graph, block 4:

```text
MaxPool ['…/p_re_lu_4/mul1'] -> [1, 32, 48, 48]   {kernel_shape: [2, 2], strides: [2, 2]}
Pad     ['…/MaxPool', [8]]   -> [1, 64, 48, 48]
Conv    ['…/p_re_lu_4/mul1', [32, 1, 5, 5], [32]] -> [1, 32, 48, 48]  {strides: [2, 2], group: 32, pads: [1, 1, 2, 2]}
Conv    ['…/depthwise2', [64, 32, 1, 1], [64]]    -> [1, 64, 48, 48]
Add     ['…/channel_padding/Pad', '…/conv2d_5/Conv2D1'] -> [1, 64, 48, 48]
PRelu   …
```

![The stride-2 BlazeBlock: the main path convolves with stride 2 and widens; the skip path max-pools and pads with zero channels](img/ch06-down-block.svg)

Three changes from chapter 5's block:

1. **The depthwise conv has stride 2.** It halves the image, with the same
   lopsided `[1, 1, 2, 2]` padding as the stem. Our `conv` already handles
   it.
2. **The pointwise conv widens**, 32 → 64 channels.
3. **The skip path has to match.** You can't add a 32×96×96 tensor to a
   64×48×48 one. So the input is **max-pooled** (each 2×2 square becomes
   its largest value: half the size, nothing learned) and then **padded
   with 32 channels of zeros**: the new channels start from nothing, and
   the convolutions fill them in.

That `Pad` node's `[8]` input is its pads list, 8 numbers for a 4-D
tensor: zeros added after channel 32 up to 64. Block 19 is the odd one
out: 256 → 256, so it pools but doesn't pad.

## Changing the block

`BlazeBlock` needs to know its stride and how many channels it widens by:

```rust,ignore
/// A BlazeBlock: depthwise 5x5, pointwise 1x1, plus the input, then PReLU.
/// With stride 2 it halves the image; the input then takes a 2x2 max pool,
/// and zero channels if the block widens.
struct BlazeBlock {
    dw: Conv,
    pw: Conv,
    prelu: PReLU,
    stride: usize,
    widen: usize,
}

impl BlazeBlock {
    fn new(vb: VarBuilder, c_in: usize, c_out: usize, stride: usize) -> Result<Self> {
        Ok(Self {
            dw: conv(vb.pp("dw"), c_in, c_in, 5, stride, c_in)?,
            pw: conv(vb.pp("pw"), c_in, c_out, 1, 1, 1)?,
            prelu: prelu(Some(c_out), vb.pp("prelu"))?,
            stride,
            widen: c_out - c_in,
        })
    }
}

impl Module for BlazeBlock {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let mut skip = if self.stride == 2 {
            x.max_pool2d(2)?
        } else {
            x.clone()
        };
        if self.widen > 0 {
            skip = skip.pad_with_zeros(1, 0, self.widen)?;
        }
        let y = self.pw.forward(&self.dw.forward(x)?)?;
        self.prelu.forward(&(y + skip)?)
    }
}
```

`if` is an expression in Rust, so `let mut skip = if … { … } else { … };`
picks one tensor or the other. That's where chapter 5's cheap `clone`
earns its keep: the stride-1 skip *is* the input, shared, not copied.

`max_pool2d(2)` is a 2×2 window with stride 2 (candle uses the window size
as the stride when you pass one number). `pad_with_zeros(1, 0, widen)` is
chapter 4's function on dimension 1, channels this time.

Build it, and the compiler finds the old call for you:

```text
error[E0061]: this function takes 4 arguments but 2 arguments were supplied
  --> crates/terrain-hands/src/net/palm.rs:88:22
   |
88 |             .map(|i| BlazeBlock::new(vb.pp("blocks").pp(i), 32))
   |                      ^^^^^^^^^^^^^^^--------------------------- two arguments of type `usize` and `usize` are missing
```

That test is about to be replaced anyway.

## The backbone as data

24 blocks, five stages. Writing out 24 constructor calls would work, and
would hide the structure. The structure is small enough to state as data,
at the top of `palm.rs`:

```rust,ignore
/// The backbone, stage by stage: channels, and blocks at that width. Every
/// stage after the first starts with a block that halves the image.
const STAGES: [(usize, usize); 5] = [(32, 4), (64, 4), (128, 4), (256, 4), (256, 4)];
```

and a loop that turns it into blocks, in the network type the rest of the
book will grow:

```rust,ignore
pub(crate) struct PalmNet {
    stem: Stem,
    blocks: Vec<BlazeBlock>,
}

impl PalmNet {
    pub(crate) fn new(vb: VarBuilder) -> Result<Self> {
        let mut blocks = Vec::new();
        let mut c_in = 32;
        for (stage, (c_out, n)) in STAGES.into_iter().enumerate() {
            if stage > 0 {
                blocks.push(BlazeBlock::new(vb.pp("blocks").pp(blocks.len()), c_in, c_out, 2)?);
            }
            for _ in 0..n {
                blocks.push(BlazeBlock::new(vb.pp("blocks").pp(blocks.len()), c_out, c_out, 1)?);
            }
            c_in = c_out;
        }
        Ok(Self {
            stem: Stem::new(vb.pp("stem"))?,
            blocks,
        })
    }
}
```

Check it against the plan: stage 0 gives blocks 0 to 3 (no down block),
stage 1 gives block 4 (down, 32 → 64) and 5 to 8, and so on, ending at
block 23. `blocks.len()` *is* the next block's number, so the weight names
come out right without a counter to keep in step.

Rust notes:

- **`for (stage, (c_out, n)) in …enumerate()`** destructures the
  `(index, (a, b))` pairs in the loop header itself.
- **`STAGES.into_iter()`** iterates the array by value (the tuples are
  `Copy`, so nothing is moved out of the constant).
- **`blocks.push(BlazeBlock::new(vb.pp("blocks").pp(blocks.len()), …)?)`**
  reads `blocks.len()` while `push` is borrowing `blocks` mutably. That's
  allowed: Rust's "two-phase borrows" evaluate the arguments before the
  mutable borrow starts.
- **`pub(crate)`**: `PalmNet` will be used from `crate::palm` in chapter
  10, so it's visible to the crate. Its fields stay private: only `net::palm`
  and its tests reach inside.

## The test

Replace both of `palm.rs`'s tests with one that walks the whole backbone
and checks every checkpoint on the way:

```rust,ignore
#[test]
fn the_backbone_matches_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let net = PalmNet::new(vb)?;
    let mut x = net.stem.forward(&oracle.input()?)?;
    oracle.assert_close(&x, "stem")?;
    for (i, block) in net.blocks.iter().enumerate() {
        x = block.forward(&x)?;
        if [3, 8, 13, 18, 23].contains(&i) {
            oracle.assert_close(&x, &format!("blocks{i}"))?;
        }
    }
    Ok(())
}
```

The test sits in a child module of `net::palm`, so it can read
`net.stem` and `net.blocks` even though they're private. Tests that check
a network's insides are the one place that's exactly what you want.

```text
test net::palm::tests::the_backbone_matches_onnx_runtime ... ok
```

## Forgetting the zero channels

Comment out the widening (`if false && self.widen > 0`) to see what the
`Pad` node was protecting:

```text
Error: shape mismatch in add, lhs: [1, 64, 48, 48], rhs: [1, 32, 48, 48]
```

Not an oracle failure this time: candle refuses outright. Elementwise
operations demand equal shapes (or explicit broadcasting, chapter 9), and
the error says which shapes met. Put it back.

## Done

```sh
cargo fmt
cargo test -p terrain-hands --lib net
git commit -am "candle ch6: the palm backbone"
```

```text
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured
```

## Try this

1. Work out the receptive field of one 6×6 cell at the end of the backbone
   (how many input pixels can influence it). Start with: the stem's 5×5
   stride-2 kernel sees 5 input pixels per output; each later 5×5 conv adds
   4 × (current stride) pixels.
2. Replace `max_pool2d(2)` with `avg_pool2d(2)`. Which checkpoint fails
   first?
3. Print `x.dims()` after every block in the backbone test
   (`cargo test … -- --nocapture` to see it) and check each line against
   the architecture picture in chapter 4.

## Read next

- ONNX operators: [MaxPool](https://onnx.ai/onnx/operators/onnx__MaxPool.html), [Pad](https://onnx.ai/onnx/operators/onnx__Pad.html).
- Araujo et al., [Computing Receptive Fields of Convolutional Neural Networks](https://distill.pub/2019/computing-receptive-fields/) (Distill).

Next: [going back up: bilinear resize](ch07-going-up.md).
