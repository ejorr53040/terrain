# Too Slow

The palm network matches ONNX Runtime number for number. Before it
replaces ONNX Runtime in the app, measure it. A camera frame arrives every
33 ms, and the plan recorded what ONNX Runtime takes today: 5.7 ms
for the palm detector.

## A timing test

We want a number for the network alone, without the letterbox or anchor
decoding around it. A test is a convenient harness: it already has
`setup()`. Add this to `palm.rs`'s tests:

```rust,ignore
/// How long the network takes. Run it optimized:
/// `cargo test --release -p terrain-hands --lib palm::tests::time -- --ignored --nocapture`
#[test]
#[ignore]
fn time() -> Result<()> {
    let (vb, oracle) = setup()?;
    let (net, input) = (PalmNet::new(vb)?, oracle.input()?);
    net.forward(&input)?; // warm up
    let start = std::time::Instant::now();
    for _ in 0..10 {
        net.forward(&input)?;
    }
    println!("palm network: {:.1} ms", start.elapsed().as_secs_f64() * 100.0);
    Ok(())
}
```

- **`#[ignore]`**: a plain `cargo test` skips it (it's slow and it isn't
  a pass/fail check); `-- --ignored` runs only ignored tests.
- **`--release`**: timing a debug build measures the debug build. (This
  workspace compiles dependencies optimized even in debug, see the root
  `Cargo.toml`, but our own code wouldn't be.)
- **`--nocapture`**: the test harness swallows a passing test's output
  unless asked not to.
- **The warm-up run**: the first call pays one-time costs (allocating
  buffers, spinning up threads) that every later frame doesn't.
- **`* 100.0`**: seconds for 10 runs, times 1000 ms, divided by 10.

```sh
cargo test --release -p terrain-hands --lib palm::tests::time -- --ignored --nocapture
```

```text
palm network: 1076.6 ms
```

**A second per frame.** Nearly two hundred times slower than ONNX Runtime, and
thirty times over the whole frame budget. Swapping it in now would make
terrain unusable.

## Where does the time go?

Don't guess, measure. A quick experiment (put it in a scratch test; it
needn't stay) times one block's pieces on 32×96×96:

```rust,ignore
let x = Tensor::randn(0f32, 1., (1, 32, 96, 96), &Device::Cpu)?;
let w_dw = Tensor::randn(0f32, 1., (32, 1, 5, 5), &Device::Cpu)?;
let w_pw = Tensor::randn(0f32, 1., (32, 32, 1, 1), &Device::Cpu)?;
// time each of these in a loop, as in `time`:
x.conv2d(&w_dw, 2, 1, 1, 32)?;  // depthwise: groups = 32
x.conv2d(&w_pw, 0, 1, 1, 1)?;   // pointwise
```

On this laptop:

| Conv | Multiply-adds | Time |
| --- | --- | --- |
| depthwise 5×5, 32 channels, 96×96 | 7.4 M | **25 ms** |
| pointwise 1×1, 32 → 32, 96×96 | 9.4 M | 2.5 ms |

The depthwise conv does *less* arithmetic and takes *ten times* longer.
At 1152 channels on 7×7 (the landmark model's tail) it's 184 ms for one
layer. Something in candle is wrong for this case.

## Reading the source

When a library is slow, read it. The source of every crate you depend on
is on your disk, under `~/.cargo/registry/src/`. candle's `conv2d`, in
`candle-core-0.11.1/src/conv.rs`:

```rust,ignore
if groups == 1 {
    self.conv2d_single_group(kernel, &params)
} else {
    let blocks = self.chunk(groups, 1)?;
    let kernel = kernel.chunk(groups, 0)?;
    let blocks = blocks
        .iter()
        .zip(&kernel)
        .map(|(block, kernel)| block.conv2d_single_group(kernel, &params))
        .collect::<Result<Vec<_>>>()?;
    Tensor::cat(&blocks, 1)
}
```

There it is. With `groups = 32` it splits the input into 32 one-channel
tensors and runs **32 separate convolutions**, then glues them back
together. Each of those is a full general-purpose conv (copy the input
into a matrix, call a matrix multiply, copy out), doing almost no work per
call. The fixed cost per call is paid 32 times per layer, 1152 times for
the widest. ONNX Runtime has a dedicated depthwise kernel; candle doesn't.

That's not a bug as such. Grouped convolutions are rarer in the models
candle is mostly used for (transformers), and correctness came first. But
it means we need our own.

## A depthwise conv from whole-tensor operations

A depthwise conv computes, for every channel `c` and output pixel
`(y, x)`:

```text
out[c, y, x] = bias[c] + Σ over ky, kx of  w[c, ky, kx] · in[c, y·s + ky, x·s + kx]
```

(`in` padded, `s` the stride.) Swap the order: instead of "for each pixel,
sum over the kernel", do "for each of the k × k kernel positions, multiply
the **whole image**, shifted by `(ky, kx)`, by that position's weights,
and add it on". For a 5×5 kernel that's 25 multiply-adds of entire
tensors: a handful of big operations instead of thousands of tiny ones.
Big operations are what tensor libraries are fast at.

For stride 1, "the image shifted by `(ky, kx)`" is a `narrow` (chapter 1's
view: no copy) of the padded input: rows `ky .. ky + out_h`, columns
`kx .. kx + out_w`.

### Stride 2 is a reshape

With stride 2 we want every *other* row: `ky, ky + 2, ky + 4, …`. candle's
`narrow` has no step. But a reshape can give us one.

Split the row index `r` into `(r / 2, r % 2)`, which is reshaping a
dimension of length `2n` into `(n, 2)`. Then rows `ky, ky + 2, ky + 4, …`
are the rows with `r % 2 == ky % 2` and `r / 2` running from `ky / 2`. Two
`narrow`s:

```text
row r:      0  1  2  3  4  5  6  7          reshape (8) → (4, 2)
            ↓                                
(r/2, r%2): (0,0) (0,1) (1,0) (1,1) (2,0) (2,1) (3,0) (3,1)

ky = 1, stride 2  →  want rows 1, 3, 5   =   r%2 == 1, r/2 = 0, 1, 2
                  →  narrow(r%2 axis, 1, 1) then narrow(r/2 axis, 0, 3)
```

The same reshape works for stride 1 (split `r` into `(r, 0)`: a no-op),
so one piece of code handles both. The row count has to divide by the
stride, so the input is padded up to a multiple of it first. The extra
zeros are never read.

### The code

In `net/mod.rs`, `Conv` learns which kind it is:

```rust,ignore
pub(crate) struct Conv {
    conv: Conv2d,
    extra: usize,
    /// One kernel per channel: done by `depthwise`, not candle's conv2d.
    depthwise: bool,
}
```

```rust,ignore
    Ok(Conv {
        conv: candle_nn::conv2d(c_in, c_out, kernel, config, vb)?,
        extra: total % 2,
        depthwise: groups > 1 && groups == c_in && c_out == c_in,
    })
```

`Module::forward` picks the path, and chapter 4's body moves into a method
of its own so the test below can still call it:

```rust,ignore
impl Module for Conv {
    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        if self.depthwise {
            self.depthwise(x)
        } else {
            self.conv2d(x)
        }
    }
}

impl Conv {
    /// The convolution through candle's conv2d.
    fn conv2d(&self, x: &Tensor) -> Result<Tensor> {
        if self.extra == 0 {
            return self.conv.forward(x);
        }
        let x = x
            .pad_with_zeros(2, 0, self.extra)?
            .pad_with_zeros(3, 0, self.extra)?;
        self.conv.forward(&x)
    }

    /// A depthwise convolution as kernel x kernel shifted multiply-adds
    /// over the whole image. candle's conv2d runs a separate convolution
    /// for each group, and these models have up to 1152 of them.
    fn depthwise(&self, x: &Tensor) -> Result<Tensor> {
        let (_, c, h, w) = x.dims4()?;
        let (_, _, k, _) = self.conv.weight().dims4()?;
        let Conv2dConfig { padding, stride, .. } = *self.conv.config();
        let (out_h, out_w) = (h / stride, w / stride);
        // Pad as conv2d would, then on to a multiple of the stride, so a
        // reshape can split each row index into (row / stride, row % stride).
        let pad = |x: &Tensor, dim: usize, len: usize| {
            let padded = len + 2 * padding + self.extra;
            x.pad_with_zeros(dim, padding, padded.next_multiple_of(stride) - len - padding)
        };
        let x = pad(&pad(x, 2, h)?, 3, w)?;
        let (_, _, hp, wp) = x.dims4()?;
        let x = x.reshape((1, c, hp / stride, stride, wp / stride, stride))?;
        let mut sum = match self.conv.bias() {
            Some(bias) => bias.reshape((1, c, 1, 1))?,
            None => Tensor::zeros((1, c, 1, 1), x.dtype(), x.device())?,
        };
        for ky in 0..k {
            for kx in 0..k {
                // Padded pixel (y * stride + ky, x * stride + kx), for every output (y, x).
                let shifted = x
                    .narrow(2, ky / stride, out_h)?
                    .narrow(3, ky % stride, 1)?
                    .narrow(4, kx / stride, out_w)?
                    .narrow(5, kx % stride, 1)?
                    .squeeze(5)?
                    .squeeze(3)?;
                let weight = self
                    .conv
                    .weight()
                    .narrow(2, ky, 1)?
                    .narrow(3, kx, 1)?
                    .reshape((1, c, 1, 1))?;
                sum = shifted.broadcast_mul(&weight)?.broadcast_add(&sum)?;
            }
        }
        Ok(sum)
    }
}
```

Reading it:

- **`let Conv2dConfig { padding, stride, .. } = *self.conv.config();`**
  destructures a struct in a `let`, keeping two fields and ignoring the
  rest (`..`). The `*` copies the config out of the reference; it's
  `Copy`, so that's free.
- **The padding** is chapter 4's rule (`padding` before, `padding + extra`
  after), plus the round-up to a multiple of the stride.
  `usize::next_multiple_of` is in the standard library.
- **The reshape** turns `[1, C, H', W']` into `[1, C, H'/s, s, W'/s, s]`:
  the row and column splits. The padded input is contiguous, so this is a
  view, no copy.
- **The four `narrow`s** pick the shifted, strided window, and the two
  `squeeze`s drop the size-1 phase dimensions (squeezing removes a
  dimension of size 1). Still views: nothing has been copied yet.
- **`broadcast_mul`** multiplies `[1, C, out_h, out_w]` by `[1, C, 1, 1]`:
  **broadcasting** stretches the size-1 dimensions to match, so each
  channel is multiplied by its own weight. This is the first operation that
  produces new numbers.
- **`sum` starts as the bias**, shaped `[1, C, 1, 1]`, and becomes full
  size at the first `broadcast_add`. One less tensor to make than starting
  from zeros.

### Testing it against candle's own

The oracle tests cover the real layers. A direct comparison with candle's
grouped conv covers every kernel size and stride the models use, on
random weights, and checks the stride trick on its own. In `net/mod.rs`'s
tests:

```rust,ignore
#[test]
fn depthwise_matches_candles_conv2d() -> Result<()> {
    let device = Device::Cpu;
    let c = 4;
    for (kernel, stride) in [(3, 1), (3, 2), (5, 1), (5, 2)] {
        let tensors = [
            ("weight".to_string(), Tensor::randn(0f32, 1., (c, 1, kernel, kernel), &device)?),
            ("bias".to_string(), Tensor::randn(0f32, 1., c, &device)?),
        ];
        let vb = VarBuilder::from_tensors(tensors.into(), DType::F32, &device);
        let dw = conv(vb, c, c, kernel, stride, c)?;
        let x = Tensor::randn(0f32, 1., (1, c, 8, 8), &device)?;
        let (ours, theirs) = (dw.depthwise(&x)?, dw.conv2d(&x)?);
        assert_eq!(ours.dims(), theirs.dims());
        let worst = (ours - theirs)?.abs()?.flatten_all()?.max(0)?.to_scalar::<f32>()?;
        assert!(worst < 1e-5, "kernel {kernel}, stride {stride}: off by {worst}");
    }
    Ok(())
}
```

This is why `conv2d` stayed a method: the slow, obviously-correct path is
now the reference for the fast one.

```sh
cargo test -p terrain-hands --lib net
```

```text
test result: ok. 10 passed; 0 failed; 1 ignored; 0 measured
```

Every oracle test still passes, so the palm network is still right to
1e-4. Now:

```sh
cargo test --release -p terrain-hands --lib palm::tests::time -- --ignored --nocapture
```

```text
palm network: 63.4 ms
```

**17 times faster**, from one function. Still about eleven times ONNX
Runtime's 5.7 ms, and still over the frame budget on its own. But terrain
only runs the palm detector on every third frame while it's following a
hand (`SEARCH_EVERY` in `hand_tracker.rs`), and chapter 15 comes back for
the rest. It's fast enough to swap in and test with a real camera.

## Done

```sh
cargo fmt
git commit -am "candle ch9: a depthwise conv that isn't one conv per channel"
```

## Try this

1. Count the candle operations in one call of `depthwise` for a 5×5
   kernel. At, say, 10 µs of fixed cost per operation, what's the floor
   for a 6×6 feature map, where the arithmetic is almost nothing?
2. Run the timing test with `RAYON_NUM_THREADS=1`, `4` and `8` in front.
   Does more threads mean faster? (Chapter 15.)
3. Remove the round-up (`padded` instead of `padded.next_multiple_of(stride)`).
   Which `(kernel, stride)` case fails, and with what error?

## Read next

- The [candle-core source](https://github.com/huggingface/candle/blob/main/candle-core/src/conv.rs): `conv2d_with_algo` and `conv2d_single_group`.
- [NumPy's broadcasting rules](https://numpy.org/doc/stable/user/basics.broadcasting.html), which candle's `broadcast_*` operations follow.

Next: [swapping the palm detector](ch10-swap-palm.md).
