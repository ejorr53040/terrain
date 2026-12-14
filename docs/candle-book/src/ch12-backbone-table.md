# A Backbone From a Table

Fifteen inverted residual blocks, each with its own expansion, kernel,
stride and width. Chapter 11 built two by hand. This chapter writes the
other thirteen down as a table, in the plan's order, and lets a loop build
them, plus the tail that ends the backbone.

## The table

Read off the graph, one row per block, as `spec(expand, kernel, stride,
out)`. At the top of `landmark.rs`, below `spec`:

```rust,ignore
/// The backbone, block by block, as the graph has it.
const BLOCKS: [Spec; 15] = [
    spec(0, 3, 1, 16),
    spec(64, 3, 2, 24),
    spec(144, 3, 1, 24),
    spec(144, 5, 2, 40),
    spec(240, 5, 1, 40),
    spec(240, 3, 2, 80),
    spec(480, 3, 1, 80),
    spec(480, 3, 1, 80),
    spec(480, 5, 1, 112),
    spec(672, 5, 1, 112),
    spec(672, 5, 1, 112),
    spec(672, 5, 2, 192),
    spec(1152, 5, 1, 192),
    spec(1152, 5, 1, 192),
    spec(1152, 5, 1, 192),
];
```

This is why `spec` is a `const fn`: a `const` is evaluated at compile
time, so everything in its initializer has to be computable then. Calling
an ordinary `fn` there is a compile error.

The table is the architecture, and it reads like the MobileNetV2 paper's
Table 2: the image halves at blocks 1, 3, 5 and 11 (112 → 56 → 28 → 14 →
7), width grows from 16 to 192, and the expansion ratio is mostly 6
(24 × 6 = 144, 40 × 6 = 240, 80 × 6 = 480, 112 × 6 = 672, 192 × 6 = 1152).
Block 1 is the exception at 4 (16 × 4 = 64), and block 0 doesn't expand at
all. The `residual` flag isn't in the table: `InvertedResidual::new` works
it out from stride and width, which is the rule the graph follows (an
`Add` exactly where the shapes allow one).

## The tail

After block 14 the graph has one more expand and depthwise conv, each with
a ReLU6, and **no** projection:

```text
Conv [1152, 192, 1, 1] -> [1, 1152, 7, 7]    Clip
Conv [1152, 1, 3, 3]   -> [1, 1152, 7, 7]    Clip      {group: 1152}
GlobalAveragePool …
```

It's an inverted residual with its last third missing: the 1152 channels
go straight to pooling (chapter 13). Two fields, not worth a type.

## `LandmarkNet`

```rust,ignore
pub(crate) struct LandmarkNet {
    stem: Conv,
    blocks: Vec<InvertedResidual>,
    tail_expand: Conv,
    tail_dw: Conv,
}

impl LandmarkNet {
    pub(crate) fn new(vb: VarBuilder) -> Result<Self> {
        let mut blocks = Vec::new();
        let mut c_in = 24;
        for (i, spec) in BLOCKS.iter().enumerate() {
            blocks.push(InvertedResidual::new(vb.pp("blocks").pp(i), c_in, spec)?);
            c_in = spec.out;
        }
        Ok(Self {
            stem: conv(vb.pp("stem.conv"), 3, 24, 3, 2, 1)?,
            blocks,
            tail_expand: conv(vb.pp("tail.expand"), 192, 1152, 1, 1, 1)?,
            tail_dw: conv(vb.pp("tail.dw"), 1152, 1152, 3, 1, 1152)?,
        })
    }

    /// The backbone's output: 1152x7x7.
    fn features(&self, x: &Tensor) -> Result<Tensor> {
        let x = relu6(&self.stem.forward(x)?)?;
        let x = self.blocks.iter().try_fold(x, |x, block| block.forward(&x))?;
        let x = relu6(&self.tail_expand.forward(&x)?)?;
        relu6(&self.tail_dw.forward(&x)?)
    }
}
```

Each block's input width is the previous block's `out`, which is all the
loop has to carry. `BLOCKS.iter()` borrows the specs (each `&Spec`), which
is what `InvertedResidual::new` takes. (`Spec` isn't `Copy`, unlike
chapter 6's tuples, so iterating by value would mean moving out of a
`const`. It works, since a `const` is copied fresh wherever it's used, but
borrowing says what we mean.)

`let x = …; let x = …;` **shadows** `x` each line: a new binding with
the same name, so each step reads top to bottom without
`x1, x2, x3`. The old value is dropped when nothing refers to it.

## The test

Replace chapter 11's test with one over the whole backbone, as for the
palm detector in chapter 6:

```rust,ignore
#[test]
fn the_backbone_matches_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let net = LandmarkNet::new(vb)?;
    let mut x = relu6(&net.stem.forward(&oracle.input()?)?)?;
    oracle.assert_close(&x, "stem")?;
    for (i, block) in net.blocks.iter().enumerate() {
        x = block.forward(&x)?;
        if [1, 4, 7, 11, 14].contains(&i) {
            oracle.assert_close(&x, &format!("block{i}"))?;
        }
    }
    oracle.assert_close(&net.features(&oracle.input()?)?, "tail")
}
```

```text
test net::landmark::tests::the_backbone_matches_onnx_runtime ... ok
```

## A typo in the table

Tables are easy to read and easy to mistype. Make block 3's stride 1
instead of 2:

```text
assertion `left == right` failed: block4: shapes differ
  left: [1, 40, 56, 56]
 right: [1, 40, 28, 28]
```

The oracle's `assert_eq!` on shapes fires before any number is compared,
and the checkpoint name says the fault is somewhere up to block 4. Not
block 3 exactly: there's no checkpoint there. Checkpoints are a binary
search you've done in advance: more of them, smaller search. Five across
fifteen blocks has been enough so far. Put the 2 back.

## Done

```sh
cargo test -p terrain-hands --lib net
cargo fmt
git commit -am "candle ch12: the landmark backbone"
```

```text
test result: ok. 11 passed; 0 failed; 1 ignored; 0 measured
```

## Try this

1. Add a `Spec` field `residual: bool` and check it against
   `InvertedResidual::new`'s rule with an `assert_eq!` in a test. Then
   delete it again: which is the better single source of truth?
2. Print how much time each block takes (an `Instant` around each
   `forward` in the test, run with `--release --nocapture`). Do the wide
   blocks at 7×7 or the narrow ones at 112×112 cost more?
3. Count the weights per block from the table alone and sum them. Compare
   with the plan's 2.72 M for the whole model.

## Read next

- MobileNetV2, Table 2: the architecture as a table, same idea.
- The Rust reference on [constant evaluation](https://doc.rust-lang.org/reference/const_eval.html).

Next: [pooling and the four heads](ch13-pool-heads.md).
