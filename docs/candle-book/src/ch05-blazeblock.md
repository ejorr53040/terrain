# Depthwise, Pointwise, and the BlazeBlock

After the stem, the palm detector is mostly one building block repeated:
the **BlazeBlock**, 24 times in the backbone and 4 more in the pyramid.
This chapter builds it and runs the first four.

## Splitting a convolution in two

The stem's convolution mixes everything: each output value looks at a
5×5 patch of **every** input channel. That's expensive. A 5×5 conv from
128 channels to 128 channels has 5 × 5 × 128 × 128 = 409,600 weights, and
does that many multiply-adds **per pixel**.

MobileNet's insight was that this does two jobs at once, and they can be
split:

1. **Depthwise**: look around in space, but one channel at a time. Each
   channel gets its own 5×5 kernel and never sees the others.
2. **Pointwise**: mix channels, but at one pixel at a time: a 1×1
   convolution, a weighted sum across channels.

![Depthwise and pointwise convolutions, and the BlazeBlock built from them](img/ch05-depthwise-blazeblock.svg)

Together: 5 × 5 × 128 + 128 × 128 = 19,584 weights, about 21 times fewer,
and about 21 times less arithmetic. The network loses a little expressive
power and gains a lot of speed. That's the trade every mobile vision model
since 2017 makes.

### `groups`

How do you ask a convolution to keep channels apart? With **groups**.
`groups = g` splits the input channels into `g` groups and convolves each
group only with its own slice of kernels. `groups = 1` is an ordinary
conv. `groups = C` (one channel per group) is a depthwise conv.

The ONNX graph says it plainly:

```text
Conv ['…/p_re_lu/mul1', [32, 1, 5, 5], [32]] -> [1, 32, 96, 96]  {group: 32, pads: [2, 2, 2, 2]}
Conv ['…/depthwise1',   [32, 32, 1, 1], [32]] -> [1, 32, 96, 96]  {group: 1}
```

Look at the first weight's shape, `[32, 1, 5, 5]`: 32 kernels, each only
**1** channel deep. That's the `in / groups` in ONNX's (and candle's)
weight layout from chapter 2. Our `conv` already passes `groups` through,
so a depthwise conv is just `conv(vb, c, c, 5, 1, c)`.

## The BlazeBlock

From the graph, one block is:

```text
x ──► depthwise 5×5 ──► pointwise 1×1 ──► (+) ──► PReLU ──► out
│                                          ▲
└──────────────────────────────────────────┘
```

The arrow around the side is a **residual connection** (or skip): the
block's input is added back to what the convolutions computed. The convs
only have to learn a *change* to their input, not rebuild it. That makes
deep stacks much easier to train, because a block that has nothing useful
to add can learn to output roughly zero and pass its input through.

Note the order: add first, **then** PReLU. Hold on to that.

## The test

In `palm.rs`'s tests module. Two tests now need the weights and the oracle,
so pull that into a helper:

```rust,ignore
fn setup() -> Result<(VarBuilder<'static>, Oracle)> {
    Ok((weights(PALM_WEIGHTS, &Device::Cpu)?, Oracle::load("palm")?))
}

#[test]
fn the_stem_matches_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let stem = Stem::new(vb.pp("stem"))?;
    oracle.assert_close(&stem.forward(&oracle.input()?)?, "stem")
}

#[test]
fn the_first_four_blocks_match_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let blocks = (0..4)
        .map(|i| BlazeBlock::new(vb.pp("blocks").pp(i), 32))
        .collect::<Result<Vec<_>>>()?;
    let x = Stem::new(vb.pp("stem"))?.forward(&oracle.input()?)?;
    let x = blocks.iter().try_fold(x, |x, block| block.forward(&x))?;
    oracle.assert_close(&x, "blocks3")
}
```

Two iterator tricks worth knowing well:

- **`collect::<Result<Vec<_>>>()`**: the `map` yields a
  `Result<BlazeBlock>` per block. Collecting an iterator of `Result`s into a
  `Result<Vec<_>>` gives `Ok(vec)` if every one was `Ok`, or the **first**
  `Err`, and stops there. One `?` handles all four.
- **`try_fold`**: like `fold`, threading an accumulator (here, the tensor)
  through each element, but the closure returns a `Result` and the fold
  stops at the first `Err`. It's "for each block, `x = block.forward(&x)?`"
  as an expression.

The `<'static>` in `setup`'s return type: chapter 2's `weights` returns
`VarBuilder<'static>`, and a function signature has to spell it out.

## Writing it

Above the tests in `palm.rs`:

```rust,ignore
/// A BlazeBlock: depthwise 5x5, pointwise 1x1, plus the input, then PReLU.
struct BlazeBlock {
    dw: Conv,
    pw: Conv,
    prelu: PReLU,
}

impl BlazeBlock {
    fn new(vb: VarBuilder, c: usize) -> Result<Self> {
        Ok(Self {
            dw: conv(vb.pp("dw"), c, c, 5, 1, c)?,
            pw: conv(vb.pp("pw"), c, c, 1, 1, 1)?,
            prelu: prelu(Some(c), vb.pp("prelu"))?,
        })
    }
}

impl Module for BlazeBlock {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let y = self.pw.forward(&self.dw.forward(x)?)?;
        self.prelu.forward(&(y + x)?)
    }
}
```

`y + x` adds a `Tensor` and a `&Tensor`. candle implements `Add` for all
four combinations of owned and borrowed, each returning `Result<Tensor>`
(the shapes might not match). We own `y` and only borrow `x`, so this is
the combination that copies nothing it doesn't have to.

```text
test net::palm::tests::the_first_four_blocks_match_onnx_runtime ... ok
```

## Getting the order wrong

What if PReLU came before the add? It's an easy slip, since many residual
blocks in other networks are drawn that way. Try it:

```rust,ignore
(self.prelu.forward(&y)? + x)
```

```text
blocks3: element 278286 is -48.13903 but ONNX Runtime has -6.0719376 (off by 42.067093)
```

Badly off, and in a way that compounds: four blocks each letting through
negative values PReLU should have squashed. The oracle doesn't tell you
*what* you got wrong, only *where* it first went wrong. But "where" is
usually enough: there are only three lines in this block. Put it back.

## About `clone`

You'll see `x.clone()` on tensors in the next chapters, and it looks
expensive. It isn't. A candle `Tensor` is an `Arc` (a reference-counted
pointer) to its storage plus a layout. Cloning it bumps a counter; the
numbers aren't copied. Operations make new tensors, but no operation
changes one in place. So sharing is always safe, and `clone` is how you
share.

## Done

```sh
cargo fmt
cargo test -p terrain-hands --lib net
git commit -am "candle ch5: the BlazeBlock"
```

```text
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured
```

## Try this

1. Count the weights in one 32-channel BlazeBlock (dw weight and bias, pw
   weight and bias, PReLU slopes) and compare with a single dense 5×5
   32 → 32 conv.
2. Use the oracle on a single block: add a `blocks0` checkpoint to the
   dump tool (`prelus[1]`) and test just block 0.
3. Time the four-block test with `cargo test --release` against a debug
   `cargo test`. Remember the number; chapter 9 is about it.

## Read next

- Howard et al., [MobileNets](https://arxiv.org/abs/1704.04861), §3.1 on depthwise separable convolutions.
- Bazarevsky et al., [BlazeFace](https://arxiv.org/abs/1907.05047), §2: the BlazeBlock, designed for this family of detectors.
- He et al., [Deep Residual Learning](https://arxiv.org/abs/1512.03385), the residual connection.

Next: [shrinking: stride, max pool, and channel padding](ch06-shrinking.md).
