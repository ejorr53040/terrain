# Measuring Against the Baseline

Both networks run on candle, and terrain works. Now the question chapter
9 put off: how does it compare with what we replaced?

## Measure the baseline properly

The plan recorded ONNX Runtime's numbers before any of this started. When
this chapter was written, they were re-measured on `main`, twice, with
nothing else running, and came out much lower than the plan's: the
first measurement had shared the CPU with a compile. **A benchmark is only
as good as the quietest machine it ran on.** Close the compile, the
browser tab playing video, the other benchmark; run twice; trust numbers
that agree.

`main`, ONNX Runtime, `cargo run --release -p terrain-hands --example bench_track`:

```text
palm detect              median   5.70 ms   p90   6.97 ms
landmarks (one hand)     median   4.20 ms   p90   4.68 ms
track (steady state)     median   4.18 ms   p90  11.35 ms
```

and this branch at the end of chapter 14:

```text
palm detect              median  67.11 ms   p90  72.04 ms
landmarks (one hand)     median  59.22 ms   p90  66.55 ms
track (steady state)     median  63.26 ms   p90 131.63 ms
```

Twelve to fifteen times slower. Following a hand takes 63 ms, about two
camera frames, so tracking runs at under 16 frames a second. Chapter 9's
depthwise fix made the network usable, not fast.

(The plan's "Baseline to beat" section now has the re-measured numbers.)

## Where the time goes

Chapter 9 timed one layer in isolation. This time, time the parts of a
real forward pass. A throwaway test inside `net/landmark.rs` (it can reach
the private fields) runs the backbone block by block and adds up the time
spent in each kind of step:

```rust,ignore
let s = Instant::now();
let y = match &b.expand { Some(c) => c.forward(&xi)?, None => xi.clone() };
expand += s.elapsed().as_secs_f64();
// … the same around the ReLU6s, the depthwise conv and the projection
```

Single-threaded (`RAYON_NUM_THREADS=1`), one landmark forward pass:

| Step | ms |
| --- | --- |
| depthwise convs | 22.5 |
| project (1×1) | 5.2 |
| expand (1×1) | 4.9 |
| stem | 2.2 |
| ReLU6s | 1.6 |
| **whole network** | **35.6** |

Two things stand out. The depthwise convs are still most of it, even after
chapter 9. And the 1×1 convs, plain matrix multiplies that should be what
any ML library does best, cost 10 ms between them.

## Fix 1: a 1×1 convolution is a matrix product

How does candle run a 1×1 conv? The same way as any conv: it copies the
input into a big matrix of patches ("im2col") and multiplies that by the
weights. For a 1×1 kernel each patch is a single pixel's channels, so the
"patch matrix" is the input itself, reshaped. The copy is pure waste.

A 1×1 conv on `[1, C, H, W]` with weights `[out, C, 1, 1]` *is*
`[out, C] × [C, H·W]`. Both reshapes are free (the tensors are
contiguous), and the result reshapes to `[1, out, H, W]` for free too.

`Conv` gets a third kind, in `net/mod.rs`:

```rust,ignore
    /// One kernel per channel: done by `depthwise`, not candle's conv2d.
    depthwise: bool,
    /// 1x1, stride 1: done by `pointwise`, as a matrix product.
    pointwise: bool,
}
```

```rust,ignore
        depthwise: groups > 1 && groups == c_in && c_out == c_in,
        pointwise: kernel == 1 && stride == 1 && groups == 1,
```

```rust,ignore
    /// A 1x1 convolution as the matrix product it is:
    /// `[out, in]` times `[in, h * w]`, for each image in the batch.
    fn pointwise(&self, x: &Tensor) -> Result<Tensor> {
        let (b, c, h, w) = x.dims4()?;
        let out = self.conv.weight().dim(0)?;
        let weight = self.conv.weight().reshape((out, c))?;
        let y = weight
            .broadcast_matmul(&x.reshape((b, c, h * w))?)?
            .reshape((b, out, h, w))?;
        match self.conv.bias() {
            Some(bias) => y.broadcast_add(&bias.reshape((1, out, 1, 1))?),
            None => Ok(y),
        }
    }
```

`broadcast_matmul` multiplies `[out, C]` by each of the `b` matrices in
`[b, C, H·W]`, broadcasting the weight across the batch. We only ever have
one image, but it costs nothing to be right for more.

The test, in the style of chapter 9's: candle's own conv2d is the
reference. A non-square image and a batch of 2 make sure the reshapes
don't mix up height, width or images:

```rust,ignore
#[test]
fn pointwise_matches_candles_conv2d() -> Result<()> {
    let device = Device::Cpu;
    let tensors = [
        ("weight".to_string(), Tensor::randn(0f32, 1., (6, 4, 1, 1), &device)?),
        ("bias".to_string(), Tensor::randn(0f32, 1., 6, &device)?),
    ];
    let vb = VarBuilder::from_tensors(tensors.into(), DType::F32, &device);
    let pw = conv(vb, 4, 6, 1, 1, 1)?;
    let x = Tensor::randn(0f32, 1., (2, 4, 5, 3), &device)?;
    let (ours, theirs) = (pw.pointwise(&x)?, pw.conv2d(&x)?);
    assert_eq!(ours.dims(), theirs.dims());
    let worst = (ours - theirs)?.abs()?.flatten_all()?.max(0)?.to_scalar::<f32>()?;
    assert!(worst < 1e-5, "off by {worst}");
    Ok(())
}
```

Single-threaded, per conv:

| 1×1 conv | conv2d | matmul |
| --- | --- | --- |
| 32 → 32 at 96×96 | 0.90 ms | 0.20 ms |
| 144 → 144 at 56×56 | 2.06 ms | 0.99 ms |
| 1152 → 1152 at 7×7 | 1.27 ms | 1.20 ms |

Big wins on big images, where the im2col copy was big; nothing lost on
small ones.

## Fix 2: write the depthwise conv as a kernel

Chapter 9's depthwise conv is about 75 whole-tensor operations for a 5×5
kernel, and each one allocates a new tensor, walks a strided view, and
writes the result out. On a 7×7 image the arithmetic is almost nothing and
those fixed costs are everything. On a 96×96 one, the shifted views'
strides make every element access more expensive than it needs to be.

The way out is the oldest one: a loop. Read each channel's image once,
add each kernel position's contribution straight into the output, in
place. candle lets you add operations of your own through the
**`CustomOp1`** trait: you're handed the input's raw storage and its
layout, you return new storage and a shape. `Tensor::apply_op1_no_bwd`
runs it ("no bwd": there's no backward pass, which only training needs).

A new file, `crates/terrain-hands/src/net/depthwise.rs`:

```rust,ignore
//! A depthwise convolution as a candle custom op, for the CPU: plain loops
//! over each channel's image, channels in parallel.

use candle_core::{CpuStorage, CustomOp1, Layout, Result, Shape};
use rayon::prelude::*;

/// One `k x k` kernel per channel, `[C, 1, k, k]` flattened, and one bias
/// per channel; the input padded by `pad` before and as much as it takes
/// after (TensorFlow's "same", for even sizes).
pub(crate) struct Depthwise<'a> {
    pub weight: &'a [f32],
    pub bias: &'a [f32],
    pub k: usize,
    pub stride: usize,
    pub pad: usize,
}

impl CustomOp1 for Depthwise<'_> {
    fn name(&self) -> &'static str {
        "depthwise"
    }

    fn cpu_fwd(&self, storage: &CpuStorage, layout: &Layout) -> Result<(CpuStorage, Shape)> {
        let (Some((start, end)), CpuStorage::F32(data)) = (layout.contiguous_offsets(), storage)
        else {
            candle_core::bail!("depthwise wants a contiguous f32 tensor")
        };
        let x = &data[start..end];
        let (b, c, h, w) = layout.shape().dims4()?;
        let (k, s, pad) = (self.k, self.stride, self.pad);
        let (out_h, out_w) = (h / s, w / s);
        // The outputs whose input row (or column) `o * s + kk - pad` is on
        // the image; the rest read padding, which is zero.
        let on_image = |kk: usize, len: usize, out_len: usize| {
            let first = pad.saturating_sub(kk).div_ceil(s);
            let end = (len + pad).saturating_sub(kk).div_ceil(s).min(out_len);
            first..end.max(first)
        };
        let mut out = vec![0f32; b * c * out_h * out_w];
        out.par_chunks_mut(out_h * out_w)
            .enumerate()
            .for_each(|(i, out)| {
                let ch = i % c;
                let x = &x[i * h * w..(i + 1) * h * w];
                out.fill(self.bias[ch]);
                for ky in 0..k {
                    for kx in 0..k {
                        let weight = self.weight[(ch * k + ky) * k + kx];
                        let cols = on_image(kx, w, out_w);
                        for oy in on_image(ky, h, out_h) {
                            let row = &x[(oy * s + ky - pad) * w..][..w];
                            let out = &mut out[oy * out_w..][..out_w];
                            if s == 1 {
                                // Slices, not indices: no bounds checks, so it vectorizes.
                                let (first, end) = (cols.start, cols.end);
                                let input = &row[first + kx - pad..end + kx - pad];
                                for (o, v) in out[first..end].iter_mut().zip(input) {
                                    *o += weight * v;
                                }
                            } else {
                                for ox in cols.clone() {
                                    out[ox] += weight * row[ox * s + kx - pad];
                                }
                            }
                        }
                    }
                }
            });
        Ok((CpuStorage::F32(out), Shape::from((b, c, out_h, out_w))))
    }
}
```

Going through it:

- **`let (Some(…), CpuStorage::F32(data)) = … else { bail!(…) };`** is
  `let`-`else`: destructure, or run the `else` block, which must leave the
  function. Two things must hold: the layout is contiguous (so the
  numbers are `data[start..end]` in plain NCHW order), and the storage
  holds `f32`s (`CpuStorage` is an enum over every dtype).
- **No padding is ever made.** Instead, `on_image` works out, for each
  kernel offset, which output rows (and columns) read a real input pixel.
  The others would read a padded zero and add nothing, so they're skipped.
  `saturating_sub` stops at 0 instead of underflowing, and `div_ceil` rounds
  up.
- **`par_chunks_mut(out_h * out_w)`**: each chunk of the output is one
  channel's image. [rayon](https://docs.rs/rayon)'s parallel iterator hands
  the chunks to a pool of threads. Rust's borrow rules are what make this
  safe without locks: each closure call gets a `&mut` to its own chunk,
  and only shared `&` to the input and weights. A data race isn't possible
  to write. candle already depends on rayon, so adding it costs no build
  time: `cargo add -p terrain-hands rayon@1`.
- **`&x[…][..w]`** slices twice: from the row's start, then its first `w`
  elements. It's the same as `&x[a..a + w]`, without writing `a` twice.
- **The stride-1 branch.** The first version of this kernel had only the
  loop in the `else` branch, and it was *six times slower* on the first
  palm block than with the branch. Indexing `out[ox]` and
  `row[ox * s + kx - pad]` makes the compiler check both indices on every
  step, and those checks stop it from using SIMD instructions (doing 8
  multiply-adds in one). Zipping two slices of equal length needs no
  checks inside the loop, and the compiler vectorizes it. Stride 2 is rare
  enough to stay simple.

Then `Conv` uses it on the CPU, and keeps chapter 9's version for any other
device (it's made of ordinary tensor operations, so it runs anywhere
candle does):

```rust,ignore
        if self.depthwise && x.device().is_cpu() {
            self.depthwise_cpu(x)
        } else if self.depthwise {
            self.depthwise(x)
        } else if self.pointwise {
            self.pointwise(x)
        } else {
            self.conv2d(x)
        }
```

```rust,ignore
    /// `depthwise` as one custom op with a loop per channel, for the CPU.
    fn depthwise_cpu(&self, x: &Tensor) -> Result<Tensor> {
        let weight = self.conv.weight().flatten_all()?.to_vec1::<f32>()?;
        let bias = match self.conv.bias() {
            Some(bias) => bias.to_vec1::<f32>()?,
            None => vec![0.0; x.dim(1)?],
        };
        let Conv2dConfig { padding, stride, .. } = *self.conv.config();
        x.contiguous()?.apply_op1_no_bwd(&depthwise::Depthwise {
            weight: &weight,
            bias: &bias,
            k: self.conv.weight().dim(3)?,
            stride,
            pad: padding,
        })
    }
```

with `mod depthwise;` in `net/mod.rs`. Copying the weights out to a `Vec`
on every call looks wasteful: it's 29 thousand floats at most, against
millions of multiply-adds. Measure before caching it.

`x.contiguous()` is free when `x` already is (it returns a clone of the
`Arc`), which it always is here; the custom op would refuse otherwise.

The test from chapter 9 now checks both depthwise versions against
candle's conv2d:

```rust,ignore
            let theirs = dw.conv2d(&x)?;
            for ours in [dw.depthwise(&x)?, dw.depthwise_cpu(&x)?] {
                assert_eq!(ours.dims(), theirs.dims());
                let worst = (ours - &theirs)?.abs()?.flatten_all()?.max(0)?.to_scalar::<f32>()?;
                assert!(worst < 1e-5, "kernel {kernel}, stride {stride}: off by {worst}");
            }
```

(`ours - &theirs`, borrowing `theirs`, because it's used again on the next
iteration.)

Single-threaded, per depthwise conv:

| Depthwise conv | chapter 9 | kernel |
| --- | --- | --- |
| 32 ch, 96×96, 5×5 | 2.93 ms | 0.85 ms |
| 144 ch, 56×56, 3×3 | 1.89 ms | 0.50 ms |
| 1152 ch, 7×7, 5×5 | 1.18 ms | 0.69 ms |
| 64 ch, 112×112, 3×3, stride 2 | 1.90 ms | 0.91 ms |

All the oracle tests still pass, which is the point of having them: two
rewrites of the most-used layer in both networks, checked end to end by
running `cargo test`.

## Fix 3: fewer threads

Run the benchmark with these two fixes:

```text
palm detect              median  53.95 ms   p90  63.38 ms
landmarks (one hand)     median  49.14 ms   p90  64.14 ms
```

Hardly better. But try what chapter 9's "Try this" suggested:

```sh
RAYON_NUM_THREADS=6 cargo run --release -p terrain-hands --example bench_track
```

| `RAYON_NUM_THREADS` | palm | landmarks | track |
| --- | --- | --- | --- |
| unset (14) | 53.95 ms | 49.14 ms | 54.04 ms |
| 4 | 19.97 ms | 17.50 ms | 18.07 ms |
| 6 | 20.43 ms | 15.08 ms | 16.09 ms |
| 8 | 19.38 ms | 14.15 ms | 15.81 ms |

**Fewer threads, almost three times faster.** candle's default is one
thread per physical core: 14 on this i9-13900H. But six of those are
performance cores and eight are efficiency cores, and a matrix multiply
split 14 ways waits for its slowest piece. On these small matrices the
splitting and waiting cost more than the extra cores save. Read the
comment at the top of the old `model.rs` (it's in git history): ONNX
Runtime had exactly this problem, and terrain fixed it with `THREADS = 4`.
Same lesson, learned again.

candle reads the thread count from the environment variable
`RAYON_NUM_THREADS` (`candle_core::utils::get_num_threads`), and there's no
other way to set it. So terrain sets the variable, in `net/mod.rs`:

```rust,ignore
/// Threads candle's CPU matrix products (and `depthwise_cpu`) use. Its
/// default, one per physical core, is less than half as fast on these
/// small models on a hybrid CPU, where the efficiency cores straggle; six
/// is this laptop's performance cores.
const THREADS: &str = "6";

/// Has candle use `THREADS` threads, unless `RAYON_NUM_THREADS` already
/// says how many.
///
/// # Safety
///
/// It sets an environment variable, which is only sound while no other
/// thread could be reading the environment: call it first thing in `main`.
pub unsafe fn limit_threads() {
    if std::env::var_os("RAYON_NUM_THREADS").is_none() {
        // SAFETY: the caller promises no other thread is running yet.
        unsafe { std::env::set_var("RAYON_NUM_THREADS", THREADS) };
    }
}
```

re-exported from `lib.rs` (`pub use net::limit_threads;`), and called
first thing in every `main` that tracks hands: `terrain-app`,
`terrain-desktop`, and the `bench_track` and `replay_clip` examples:

```rust,ignore
    // SAFETY: no other thread has started yet.
    unsafe { terrain_hands::limit_threads() };
```

### Why `unsafe`?

Since the 2024 edition, `std::env::set_var` is an `unsafe fn`. The
environment is one global table per process, and on Linux, C code (which
Rust programs link plenty of) reads it with no lock. One thread writing it
while another reads it is undefined behaviour, and the compiler can't see
which threads exist. So the standard library makes the caller promise.

`limit_threads` can't keep that promise itself, because it can't know who
calls it when. So it's an `unsafe fn` too, passing the promise up to
its caller, with a `# Safety` section saying exactly what the promise is.
Each `main` makes the promise in an `unsafe` block, with a `// SAFETY:`
comment saying why it's true there (the same convention `capture.rs`
already follows). That's how `unsafe` is meant to work: not "dangerous code
here", but "a fact the compiler can't check, written down where it's
relied on".

An environment variable set by a user still wins: anyone who wants 8
threads can run `RAYON_NUM_THREADS=8 cargo run …`.

## Where it ends up

```text
palm detect              median  20.33 ms   p90  24.28 ms
landmarks (one hand)     median  14.64 ms   p90  17.76 ms
track (steady state)     median  16.76 ms   p90  37.25 ms
```

| | ONNX Runtime | chapter 14 | now |
| --- | --- | --- | --- |
| palm detect | 5.7 ms | 67.1 ms | 20.3 ms |
| landmarks | 4.2 ms | 59.2 ms | 14.6 ms |
| track (steady) | 4.2 ms | 63.3 ms | 16.8 ms |

Following a hand now fits in half a frame. It's still three to four times
ONNX Runtime. Why, after all this?

- **Fusion.** ONNX Runtime fuses a conv, its bias and its activation into
  one pass over memory. candle runs each as a separate operation with its
  own output tensor: conv, then add the bias, then ReLU6, each reading and
  writing the whole tensor.
- **Layout.** ONNX Runtime's CPU kernels reorder channels into blocks of 8
  or 16 ("NCHWc") so that SIMD instructions work across channels. We stay
  in plain NCHW.
- **Allocation.** Every candle operation allocates its output. ONNX
  Runtime plans all of a graph's memory once, up front.

Each is fixable, at a cost in code. For now the CPU path is fast enough to
use, and the next chapter takes a different road.

## Done

```sh
cargo test --workspace
cargo fmt
git commit -am "candle ch15: faster 1x1 and depthwise convs, fewer threads"
```

## Try this

1. Fold the ReLU6 into `Depthwise` (clamp each output when its channel is
   done) and call it from `InvertedResidual` when the next step is a
   ReLU6. Measure the landmark model before and after.
2. Profile with `perf record --call-graph dwarf` and
   [`inferno`](https://github.com/jonhoo/inferno) or `cargo flamegraph`:
   which candle functions show up at the top now?
3. Try `THREADS` of 4 and 8 on the real app, with Bevy rendering at the
   same time. Is the benchmark's best still the best?

## Read next

- [The Rust Performance Book](https://nnethercote.github.io/perf-book/), "Benchmarking", "Profiling" and "Bounds Checks".
- The [candle `CustomOp1` docs](https://docs.rs/candle-core/0.11.1/candle_core/trait.CustomOp1.html).
- The Rust 2024 edition guide on [`set_var` becoming `unsafe`](https://doc.rust-lang.org/edition-guide/rust-2024/newly-unsafe-functions.html).

Next: [CUDA](ch16-cuda.md).
