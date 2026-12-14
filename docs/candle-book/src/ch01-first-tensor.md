# A Tensor Is a Vec With a Shape

Here's how the palm detector feeds its model today, in `palm.rs`:

```rust,ignore
let input = Tensor::from_array(([1, INPUT_SIDE, INPUT_SIDE, 3], letterbox.sample(image)))?;
let outputs = self.session.run(ort::inputs![input])?;
```

`letterbox.sample(image)` is a plain `Vec<f32>`: 192 × 192 pixels, three
floats each (R, G, B), one row after another. ort wraps it with a shape,
`[1, 192, 192, 3]`, and hands it to the model.

What does the model do with it first? Open the graph (the plan has the
whole thing) and the very first node in **both** models is:

```text
Transpose ['input_1'] -> [1, 3, 192, 192]   {perm: [0, 3, 1, 2]}
```

The model was trained in TensorFlow, which likes images as **NHWC**
(batch, height, width, channels). Convolutions in ONNX, and in candle, want
**NCHW**: all the red values, then all the green, then all the blue. So
the first thing the network does is reshuffle.

That's our first job too, and it's the whole of this chapter: take the same
`Vec<f32>` the letterbox already gives us and turn it into the NCHW tensor
the rest of the candle network will eat. Small, but every later chapter
stands on it.

## Before you touch anything

Make the branch the plan asks for:

```sh
git switch -c candle
```

The plan also records ort's speed on this laptop. Once ort is gone those
numbers can't be measured again, so if you'd like your own copy, run this
now and keep the output:

```sh
cargo run --release -p terrain-hands --example bench_track
```

## Where the code goes

The plan puts every network layer under `src/net/`. Make the directory and
an empty `crates/terrain-hands/src/net/mod.rs`, then tell the crate about it
in `lib.rs`, next to the other private modules:

```rust,ignore
mod live;
mod model;
mod net;
mod palm;
```

## Adding candle

```sh
cargo add -p terrain-hands candle-core@0.11.1
```

That adds `candle-core = "0.11.1"` to `crates/terrain-hands/Cargo.toml`.
Two notes:

- **Pinned.** Candle is pre-1.0 and moves fast; every API this book uses was
  checked against 0.11.1. Upgrades are a separate job, done on purpose.
- **Only `candle-core` for now.** It holds `Tensor` and `Device`, which is
  all this chapter needs. `candle-nn` (layers, weight loading) comes in
  chapter 2, when we have weights to load.

The first build pulls in a few dozen crates (candle's matrix-multiply and
half-precision code). Let it run.

## The first test

We write the test first, so we know what "done" means before writing the
code. Put this in `net/mod.rs`:

```rust,ignore
//! The hand models as candle networks.

use candle_core::{Device, Result, Tensor};

#[cfg(test)]
mod tests {
    use super::*;
    use candle_core::IndexOp;

    #[test]
    fn nchw_puts_each_value_where_the_transpose_does() -> Result<()> {
        let side = 4;
        let hwc: Vec<f32> = (0..side * side * 3).map(|v| v as f32).collect();
        let t = nchw(hwc.clone(), side, &Device::Cpu)?;
        assert_eq!(t.dims(), &[1, 3, side, side]);
        for y in 0..side {
            for x in 0..side {
                for c in 0..3 {
                    let want = hwc[(y * side + x) * 3 + c];
                    assert_eq!(t.i((0, c, y, x))?.to_scalar::<f32>()?, want);
                }
            }
        }
        Ok(())
    }
}
```

A few choices in there are worth saying out loud:

- **A 4×4 "image", not 192×192.** The code doesn't care about the size, and
  a test that fails on 48 numbers is far easier to read than one that fails
  on 110,592.
- **Every value is different** (0, 1, 2, … 47). If we put a value in the
  wrong place, it can't land on an equal value by luck and slip through.
- **`hwc[(y * side + x) * 3 + c]`** is exactly how `Letterbox::sample`
  writes the buffer (`let at = (row * INPUT_SIDE + col) * 3;`), so the
  test encodes what the existing code does, not what we hope it does.
- **The test returns `Result<()>`.** Almost every candle call can fail and
  returns `candle_core::Result<T>`. Returning a `Result` from a test lets us
  use `?` everywhere; an `Err` fails the test with the error printed.
- **`#[cfg(test)]`** means the `tests` module only exists when compiling
  tests. `use super::*` pulls in everything from the file above it.

Run it:

```sh
cargo test -p terrain-hands --lib net
```

```text
error[E0425]: cannot find function `nchw` in this scope
  --> crates/terrain-hands/src/net/mod.rs:14:17
   |
14 |         let t = nchw(hwc.clone(), side, &Device::Cpu)?;
   |                 ^^^^ not found in this scope
```

Good. That's the red step, and the compiler has just told us what to
write.

## Writing `nchw`

Above the tests module:

```rust,ignore
/// A model input built as HWC (what `Letterbox::sample` and `crop`
/// return), as the NCHW tensor candle's convolutions take.
pub(crate) fn nchw(hwc: Vec<f32>, side: usize, device: &Device) -> Result<Tensor> {
    Tensor::from_vec(hwc, (1, side, side, 3), device)?
        .permute((0, 3, 1, 2))?
        .contiguous()
}
```

Three lines. Let's go through them.

### `Tensor::from_vec(hwc, (1, side, side, 3), device)?`

This is the whole idea of a tensor: **a flat buffer plus a shape** that
says how to read it. `from_vec` takes the `Vec` **by value**: `hwc` is
moved into the tensor, no copy. That's why the signature takes
`Vec<f32>` and not `&[f32]`: the callers (`sample`, `crop`) build a fresh
`Vec` per frame and never use it again, so we take it. (There's a
`Tensor::from_slice` that borrows and copies, if you ever need to keep the
original.)

The shape is a tuple, `(1, side, side, 3)`: batch of 1, `side` rows,
`side` columns, 3 channels, the same as ort's `[1, 192, 192, 3]`.

`device` says **where** the buffer lives. Today that's always
`&Device::Cpu`; in chapter 16 the same function will put the tensor on the
GPU without changing a line, which is why it's a parameter and not
hard-coded.

The `?`: if the buffer's length isn't `1 × side × side × 3`, `from_vec`
returns an error, and `?` returns it from `nchw` straight away.

### `.permute((0, 3, 1, 2))?`

Same numbers as ONNX's `perm: [0, 3, 1, 2]`, and the same meaning: new
dimension 0 is old 0 (batch), new 1 is old 3 (channels), new 2 is old 1
(height), new 3 is old 2 (width).

Here's the interesting bit: **`permute` doesn't move any data.** It returns a
new *view* of the same buffer with the shape and the **strides** shuffled.
A stride is how far to jump in the flat buffer to take one step along a
dimension. For our 4×4 test image:

| | dims | strides | contiguous? |
| --- | --- | --- | --- |
| after `from_vec` | `[1, 4, 4, 3]` | `[48, 12, 3, 1]` | yes |
| after `permute` | `[1, 3, 4, 4]` | `[48, 1, 12, 3]` | **no** |
| after `contiguous` | `[1, 3, 4, 4]` | `[48, 16, 4, 1]` | yes |

![The same buffer read two ways by permute, and a new buffer from contiguous](img/ch01-strides.svg)

Read the middle row: to step one channel you jump 1 float (R → G → B sit
side by side); to step one row you jump 12; one column, 3. The numbers are
still in HWC order in memory; only the instructions for reading them
changed.

### `.contiguous()`

This one **does** copy: it writes a new buffer in NCHW order so the
strides become the plain `[48, 16, 4, 1]` again. Why pay for it?

- ONNX's Transpose node produces a real NCHW buffer. Copying here means
  our tensor is the same thing as ONNX's, which matters in chapter 3,
  when we start comparing them number by number.
- One copy at the very edge of the network means every layer after it sees
  a plain layout. Whether that copy costs anything that matters (it's
  110,592 floats per frame) is a question for chapter 15 to measure, not
  for us to guess now.

Run the tests again:

```text
error[E0599]: no method named `i` found for struct `candle_core::Tensor` in the current scope
    --> crates/terrain-hands/src/net/mod.rs:27:34
     |
  27 |                     assert_eq!(t.i((0, c, y, x))?.to_scalar::<f32>()?, want);
     |                                  ^
     = help: items from traits can only be used if the trait is in scope
```

You'll only see this if you skipped the `use candle_core::IndexOp;` line
in the test module. It's a very Rust error, and worth understanding:
`.i(…)` isn't a method of `Tensor`. It belongs to the **trait** `IndexOp`,
which `Tensor` implements. In Rust, a trait's methods can only be called
when the trait is imported, even if the type implements it. Put the `use`
back.

`.i((0, c, y, x))` indexes one element, giving a 0-dimensional tensor, and
`.to_scalar::<f32>()` pulls the number out. Slow for real work, fine for a
test.

```text
test net::tests::nchw_puts_each_value_where_the_transpose_does ... ok
```

Green.

## The second test: the wrong buffer

What should happen if someone hands `nchw` a buffer of the wrong size? Say
`INPUT_SIDE` changes in `palm.rs` but a `vec!` somewhere doesn't. Silently
reading garbage would give a model full of nonsense and no hint why. We
want an error. Add a second test inside `mod tests`:

```rust,ignore
#[test]
fn nchw_rejects_the_wrong_length() {
    assert!(nchw(vec![0.0; 5], 4, &Device::Cpu).is_err());
}
```

It passes straight away, because `from_vec` checks the length for us. Is
a test that passes first time worth keeping? Here, yes: it **pins down**
behavior we're relying on, so if a future candle stopped checking, we'd
hear about it. If you print the error instead (`println!("{}", …unwrap_err())`),
candle says:

```text
Shape mismatch, got buffer of size 5 which is compatible with shape [1, 4, 4, 3]
```

(The wording is odd, "compatible" where it means "incompatible", but the
error is the right one.)

## One warning left

Build without `--lib net` and the compiler warns that `nchw` is never
used. That's true: nothing outside the tests calls it until the palm
detector swaps over in chapter 10. Rather than ignore the warning for nine
chapters, say so on the module in `lib.rs`:

```rust,ignore
#[allow(dead_code)] // Until the palm detector runs on candle (chapter 10).
mod net;
```

An attribute on a `mod` applies to everything inside it. Chapter 10 deletes
this line, which is how we'll know nothing was left unused.

## Done

```sh
cargo test -p terrain-hands --lib net
```

```text
running 2 tests
test net::tests::nchw_rejects_the_wrong_length ... ok
test net::tests::nchw_puts_each_value_where_the_transpose_does ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured
```

Then the whole crate, to check nothing else moved:

```sh
cargo test -p terrain-hands
```

Commit `Cargo.toml`, `Cargo.lock`, `lib.rs` and `net/mod.rs`:

```sh
git add crates/terrain-hands/src/net/mod.rs
git commit -am "candle ch1: the model input as an NCHW tensor"
```

## Try this

Optional, but each one takes a minute and makes the chapter stick.

1. **Take out `.contiguous()`** and print `t.stride()` and
   `t.is_contiguous()` in the first test. The test still passes. Why does
   `.i(…)` still find the right values? (Hint: what does it read the
   strides for?)
2. **Change the permute to `(0, 3, 2, 1)`**, swapping height and width. The
   `dims` assert still passes on a square image, `[1, 3, 4, 4]` either way.
   Which line catches the bug? What does that tell you about checking
   shapes alone?
3. **Make the test image 4×5** (non-square). What would you have to change
   in `nchw`'s signature, and why don't the real models need it?

## Read next

- The candle book's [Hello world!](https://huggingface.github.io/candle/guide/hello_world.html), for a first look at the `Module` trait that chapter 4 uses.
- ONNX's [Transpose](https://onnx.ai/onnx/operators/onnx__Transpose.html) operator, the node we just reproduced.
- The [`Tensor`](https://docs.rs/candle-core/0.11.1/candle_core/struct.Tensor.html) and [`IndexOp`](https://docs.rs/candle-core/0.11.1/candle_core/trait.IndexOp.html) docs for 0.11.1.

Next: [weights out of the ONNX file](ch02-weights.md). Questions about
anything here? Ask.
