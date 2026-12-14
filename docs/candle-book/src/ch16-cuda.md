# CUDA

The last chapter. The laptop has an RTX 4080 sitting idle while the CPU
does all this arithmetic. candle has a CUDA backend, and everything we've
written goes through `Device`, so moving the networks there should be a
small change. It is. Whether it's *faster* is a different question, and
the answer is the most useful thing in this chapter.

## First: does it build?

candle's CUDA backend compiles its own GPU kernels with `nvcc` at build
time (in `candle-kernels`' build script) and talks to the driver through
the `cudarc` crate. Both have to agree with the CUDA toolkit installed.
Check what you have before changing any code:

```sh
nvcc --version            # release 13.4 on this laptop
nvidia-smi --query-gpu=name,compute_cap --format=csv
```

```text
NVIDIA GeForce RTX 4080 Laptop GPU, 8.9
```

candle 0.11.1 builds against CUDA 13.4. The first build takes a couple of
minutes more than usual while `nvcc` compiles every kernel.

## A feature, off by default

Not everyone who builds terrain has an NVIDIA GPU or the CUDA toolkit. So
CUDA is a **cargo feature**: off unless asked for. In
`crates/terrain-hands/Cargo.toml`:

```toml
[features]
# Synthetic hands, for other crates' tests.
synthetic = []
# Run the hand models on an NVIDIA GPU (building needs the CUDA toolkit).
cuda = ["candle-core/cuda", "candle-nn/cuda"]
```

A feature here does nothing but switch on features of dependencies.
`candle-nn/cuda` is needed too: some of its operations (`sigmoid`, for
one) are custom ops with GPU kernels of their own, compiled only with that
feature.

## `device()`

Chapter 10 gave every network one place that decides where it runs, and
made it return a `Result` "because picking a GPU can fail". Now it can:

```rust,ignore
/// Where the networks run: the first GPU when built with the `cuda`
/// feature, else the CPU.
pub(crate) fn device() -> Result<Device> {
    Device::cuda_if_available(0)
}
```

`cuda_if_available` checks whether candle was **compiled** with CUDA
(`cfg!(feature = "cuda")` inside candle), not whether a GPU is plugged in.
Built without the feature, it returns `Device::Cpu`. Built with it, it
opens GPU 0, or returns an error if there isn't one, which
`LiveTracker::start` reports.

That's the whole change to terrain. `PalmDetector` and `LandmarkModel` ask
`device()`; `weights` loads every tensor onto it; `nchw` makes the input
there; `to_vec1` copies results back. The `Conv` from chapter 15 already
sends depthwise convs to chapter 9's tensor-op version when the device
isn't the CPU, because the custom kernel only has a `cpu_fwd`. (A
`cuda_fwd` would be the next step: a hand-written CUDA kernel. That's
another book.)

## The oracle on the GPU

The tests should check the GPU too, every layer of it. Two small changes in
`net/oracle.rs`. `Oracle::load` puts its tensors on the networks' device:

```rust,ignore
    /// The saved tensors, on the device the networks run on.
    pub(crate) fn load(model: &str) -> Result<Self> {
        …
            tensors: candle_core::safetensors::load(path, &super::device()?)?,
```

and `assert_close` copies *both* sides back to the CPU before comparing
(chapter 3 already did it for `ours`):

```rust,ignore
        let theirs = theirs.to_device(&Device::Cpu)?.flatten_all()?.to_vec1::<f32>()?;
```

The two networks' `setup` functions load weights onto `device()` instead of
`Device::Cpu`:

```rust,ignore
    use crate::net::{device, oracle::Oracle, weights};
    …
        Ok((weights(crate::PALM_MODEL, &device()?)?, Oracle::load("palm")?))
```

(and the same with `LANDMARK_MODEL` in `landmark.rs`; `Device` is no
longer imported there). Without the feature nothing changes: `device()` is
the CPU.

## Timing a GPU

One more change, in the timing test. A GPU runs work **asynchronously**:
each candle operation queues a kernel and returns at once, long before the
GPU has run it. Time ten forward passes without waiting and you're timing
how fast the CPU can queue work. So wait for the queue to drain before
reading the clock:

```rust,ignore
        for _ in 0..10 {
            net.forward(&input)?;
        }
        input.device().synchronize()?; // a GPU queues work and returns at once
```

On the CPU, `synchronize` does nothing. `bench_track` doesn't need it:
`to_vec1` has to wait for the results anyway.

## Running it

```sh
cargo test -p terrain-hands --features cuda
```

```text
test result: ok. 14 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

Every oracle checkpoint matches ONNX Runtime within the same 1e-4, on a
different processor running different kernels, and the goldens pass.

```sh
cargo test --release -p terrain-hands --features cuda --lib palm::tests::time -- --ignored --nocapture
cargo run --release -p terrain-hands --features cuda --example bench_track
```

```text
palm network: 14.4 ms
palm detect              median  11.39 ms   p90  14.49 ms
landmarks (one hand)     median   6.30 ms   p90   6.95 ms
track (steady state)     median   7.35 ms   p90  21.46 ms
```

(A second run measured 15.2, 8.3 and 7.8 ms: GPU clocks ramp up and down,
so GPU timings wander more than CPU ones.)

## The answer

| | ONNX Runtime (CPU) | candle CPU (ch. 15) | candle CUDA |
| --- | --- | --- | --- |
| palm detect | 5.7 ms | 20.3 ms | 11.4 ms |
| landmarks | 4.2 ms | 14.6 ms | 6.3 ms |
| track (steady) | 4.2 ms | 16.8 ms | 7.4 ms |

The GPU is about twice as fast as candle on the CPU, and still slower than
ONNX Runtime was on the CPU. `nvidia-smi` right after the benchmark said
the GPU was **30% busy**. Why?

![One frame on the GPU: the input is copied up, many small kernels are launched, the results are copied back](img/ch16-cpu-gpu.svg)

- **These models are tiny.** The palm detector has about 1.1 million
  weights; the work per frame is a few hundred million multiply-adds, a
  fraction of a millisecond of GPU arithmetic. Everything else is
  overhead.
- **Launches.** Every candle operation is at least one kernel launch, a
  few microseconds of CPU and driver time each, whatever the kernel does.
  Chapter 9's depthwise conv is about 75 operations for a 5×5 kernel, and
  the palm network has 28 depthwise convs: over two thousand launches per
  frame, before the rest of the network.
- **Copies.** The input goes up and the results come down every frame,
  each a trip across PCIe and a wait for the GPU to finish.

GPUs win when each launch does a lot of work: big images, big batches, big
models. terrain runs two small networks on one image at a time, the case
where a GPU helps least. The fix, if it's ever wanted, is the GPU version
of chapter 15: one custom CUDA kernel per depthwise conv instead of 75
operations, then fusing convs with their activations.

## So which one?

Leave the feature off by default, as it is. The CPU path tracks at camera
rate without needing a GPU or a toolkit. `--features cuda` is there for
when the CPU is busy with something else (Bevy rendering, say) and the GPU
isn't: it moves the networks off the CPU, which can matter even when it's
not faster. Measure on the real app before deciding.

## What you built

Look back at `crates/terrain-hands/src/net/`:

- two networks, every layer Rust you wrote, matching ONNX Runtime to 1e-4
  at a dozen checkpoints each, on CPU and GPU;
- a convolution that pads like TensorFlow; a depthwise conv three ways
  (candle's, whole-tensor operations, a custom kernel), each tested against
  the others; 1×1 convs as matrix products;
- an oracle, and the tools that make its fixtures and the weights;
- no ONNX Runtime.

## Done

```sh
cargo test --workspace
cargo test -p terrain-hands --features cuda
cargo fmt
git commit -am "candle ch16: CUDA behind a feature"
```

## Try this

1. Run `nsys profile cargo run --release -p terrain-hands --features cuda
   --example bench_track` (NVIDIA Nsight Systems) and count the kernel
   launches in one palm detection.
2. Batch: run the landmark model on both hands at once (a `[2, 3, 224,
   224]` input). Does the GPU time double?
3. Try `DType::F16` for the weights and input on the GPU. Do the goldens
   still pass? Is it faster?

## Read next

- The candle book, [Installation](https://huggingface.github.io/candle/guide/installation.html), the CUDA section.
- The Cargo Book, [Features](https://doc.rust-lang.org/cargo/reference/features.html).
- NVIDIA's [CUDA C++ Best Practices Guide](https://docs.nvidia.com/cuda/cuda-c-best-practices-guide/).
