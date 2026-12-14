# Heads: From Feature Maps to 2016 Rows

Two feature maps, 128×24×24 and 256×12×12. The rest of terrain wants
something else entirely: `palm.rs` reads the model's output as **2016
rows**, one per **anchor**, each with 18 numbers and a score:

```rust,ignore
.zip(boxes.as_chunks::<ROW>().0)   // ROW = 4 + 2 * NUM_KEYPOINTS = 18
.zip(scores)
```

This chapter turns feature maps into exactly those rows, in exactly that
order, and finishes the palm network.

## Anchors

The palm detector is an **SSD** ("single-shot detector"). Instead of
searching the image for palms, it places a fixed grid of **anchors** over
it and, for each anchor, answers two questions at once: *is there a palm
here* (a score), and *if so, where exactly* (a box and 7 keypoints, as
offsets from the anchor's centre). `anchors()` in `palm.rs` lays them out:

```rust,ignore
for (stride, per_cell) in [(8, 2), (16, 6)] {
    let cells = INPUT_SIDE / stride;   // 24, then 12
    for y in 0..cells {
        for x in 0..cells {
            …
            anchors.extend(std::iter::repeat_n(center, per_cell));
```

24×24 cells with 2 anchors each (1152), then 12×12 cells with 6 each
(864): 2016. Row *i* of the network's output must describe anchor *i*,
so the order matters as much as the numbers. That code is the
specification for this chapter.

## Heads are 1×1 convolutions

A **head** reads a feature map and produces those answers. Here each is a
1×1 conv (a per-pixel dense layer, chapter 5's pointwise conv), with one
output channel per number wanted:

| Map | Anchors per cell | Box conv | Score conv |
| --- | --- | --- | --- |
| 24×24 | 2 | 128 → 2 × 18 = 36 | 128 → 2 |
| 12×12 | 6 | 256 → 6 × 18 = 108 | 256 → 6 |

So the box conv on the 12×12 map gives `[1, 108, 12, 12]`: at each cell,
108 channels, which are 6 anchors' 18 numbers back to back.

![From a 108×12×12 head output to 864 rows of 18, and the two heads' rows concatenated](img/ch08-heads.svg)

To make rows, the channels have to be **last**, so each cell's 108 values
are next to each other: `permute((0, 2, 3, 1))` gives `[1, 12, 12, 108]`.
Then `reshape((1, (), 18))` reads that as rows of 18. Row-major over
cells, then anchor by anchor within a cell: the same order as the loops in
`anchors()`. ONNX does exactly this (Transpose, then Reshape) in the
graph.

## `Head`

```rust,ignore
/// Two 1x1 convolutions over a feature map: one box (18 values) and one
/// score per anchor, `anchors` anchors per cell.
struct Head {
    boxes: Conv,
    scores: Conv,
}

impl Head {
    fn new(vb: VarBuilder, c_in: usize, anchors: usize) -> Result<Self> {
        Ok(Self {
            boxes: conv(vb.pp("boxes"), c_in, anchors * 18, 1, 1, 1)?,
            scores: conv(vb.pp("scores"), c_in, anchors, 1, 1, 1)?,
        })
    }

    /// Boxes `[1, cells * anchors, 18]` and scores `[1, cells * anchors, 1]`,
    /// row-major over cells, then by anchor.
    fn forward(&self, x: &Tensor) -> Result<(Tensor, Tensor)> {
        let rows = |conv: &Conv, width: usize| -> Result<Tensor> {
            conv.forward(x)?
                .permute((0, 2, 3, 1))?
                .reshape((1, (), width))
        };
        Ok((rows(&self.boxes, 18)?, rows(&self.scores, 1)?))
    }
}
```

**`(1, (), width)`**: the `()` is a hole in the shape that candle fills in
("whatever makes the element count work"), like `-1` in NumPy. For the
12×12 boxes that's 12 × 12 × 108 / 18 = 864.

**`reshape` after `permute`**: chapter 1 showed that `permute` doesn't
move data, it only changes strides. `reshape` needs the data really in the
new order, so on a permuted tensor it copies (candle checks
`is_contiguous()` and makes a contiguous copy when it isn't). We don't
have to call `.contiguous()` ourselves.

## `forward`

Add the heads to `PalmNet`:

```rust,ignore
    up12: Up,
    fpn12: [BlazeBlock; 2],
    head12: Head,
    up24: Up,
    fpn24: [BlazeBlock; 2],
    head24: Head,
```

```rust,ignore
    head12: Head::new(vb.pp("head12"), 256, 6)?,
    …
    head24: Head::new(vb.pp("head24"), 128, 2)?,
```

and the method the detector will call:

```rust,ignore
/// Boxes `[1, 2016, 18]` and raw scores `[1, 2016, 1]`, one row per
/// anchor in `anchors()` order, for an NCHW `[1, 3, 192, 192]` input.
pub(crate) fn forward(&self, x: &Tensor) -> Result<(Tensor, Tensor)> {
    let (x24, x12) = self.features(x)?;
    let (boxes24, scores24) = self.head24.forward(&x24)?;
    let (boxes12, scores12) = self.head12.forward(&x12)?;
    Ok((
        Tensor::cat(&[boxes24, boxes12], 1)?,
        Tensor::cat(&[scores24, scores12], 1)?,
    ))
}
```

`Tensor::cat` joins tensors along a dimension: 1152 rows then 864 rows
along dimension 1 gives 2016. The 24×24 rows go **first**, because
`anchors()` does stride 8 first.

## The test

```rust,ignore
#[test]
fn the_whole_network_matches_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let (boxes, scores) = PalmNet::new(vb)?.forward(&oracle.input()?)?;
    oracle.assert_close(&boxes, "boxes")?;
    oracle.assert_close(&scores, "scores")
}
```

```text
test net::palm::tests::the_whole_network_matches_onnx_runtime ... ok
```

The whole palm detector, 140-odd ONNX nodes, in about 200 lines of Rust,
matching ONNX Runtime to 1e-4.

## Two ways to be wrong with the right shape

Both of these give `[1, 2016, 18]`, and both are wrong. Try them.

**Concatenate in the other order** (`boxes12` first):

```text
boxes: element 29252 is 28.458738 but ONNX Runtime has 129.18753 (off by 100.72879)
```

**Leave out the permute** (`reshape` the NCHW output directly): every
row is now 18 numbers from *one channel* at 18 neighbouring pixels,
instead of 18 channels at one pixel:

```text
boxes: element 34207 is 127.78753 but ONNX Runtime has -22.020908 (off by 149.80844)
```

Neither is a crash; both would have reached `Palm::decode` and produced
palms in nonsense places. This is why the plan made the oracle a
chapter of its own.

## Done

```sh
cargo fmt
cargo test -p terrain-hands --lib net
git commit -am "candle ch8: the whole palm network"
```

```text
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured
```

The palm network is complete, but nothing in terrain uses it yet. Before
it replaces ONNX Runtime, there's a question we haven't asked: how
**fast** is it?

## Try this

1. Find the anchor of row 1200 by hand (which map, which cell, which of the
   cell's anchors), then check with `anchors()[1200]`.
2. Print the 18 numbers of the row with the highest score for the oracle's
   random input. Do any look like a palm? (They shouldn't: it's noise.)
3. Why are there 6 anchors per cell at 12×12 but only 2 at 24×24? (Hint:
   MediaPipe's anchor options have several anchor layers at stride 16,
   merged; see the comment on `anchors()`.)

## Read next

- Liu et al., [SSD: Single Shot MultiBox Detector](https://arxiv.org/abs/1512.02325), §2.1.
- `anchors()`, `Palm::decode` and `weighted_nms` in `crates/terrain-hands/src/palm.rs`: the code that consumes these rows.

Next: [too slow](ch09-too-slow.md).
