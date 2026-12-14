# Introduction

terrain finds hands with two of Google MediaPipe's neural networks: a palm
detector and a hand landmark model. Today they run on ONNX Runtime through
the `ort` crate, which treats them as black boxes: load a `.onnx` file,
pass in a buffer, read back a buffer.

This book replaces that black box with [candle](https://github.com/huggingface/candle),
Hugging Face's Rust ML framework, and does it the slow way, on purpose: we
rebuild both networks layer by layer with `candle-nn` and load the same
weights into them. At the end the `ort` dependency is gone, every layer is
Rust code you wrote and understand, and the models can run on the GPU.

It is written in the style of
[Learning Rust With Entirely Too Many Linked Lists](https://rust-unofficial.github.io/too-many-lists/):
each chapter builds one small, working thing, starts from a test, shows
you the compiler errors along the way, and explains the Rust and the ML
ideas as they turn up. You write the code. The book tells you what to
write and why.

## The one rule

**Every chapter ends with `cargo test` green.** The app keeps working the
whole way through: `ort` stays in charge until the candle version of a
model matches it and is fast enough to use, and only then does the swap
happen (chapters 10 and 14).

## How we know we got it right

You can't eyeball a convolution. Three layers of checks keep us honest:

1. **Unit tests** for small pieces with known answers (from chapter 1 on).
2. **The oracle** (chapter 3): ONNX Runtime's output at chosen layers
   inside each network, saved to a file. Each candle layer we build is
   compared, number by number, against the oracle at that point.
3. **The goldens** that already exist in `crates/terrain-hands/tests/it/`:
   Python MediaPipe's answers on real photos of hands. These must still
   pass after each swap.

## Reading the book

```sh
mdbook serve docs/candle-book --open
```

Start with [The Plan](plan.md): it fixes every decision for the whole
project (file layout, names, error types, tolerances) so later chapters
can't drift. Then [chapter 1](ch01-first-tensor.md).

Stuck, or something reads wrong? Ask. That's what the agent is for.
