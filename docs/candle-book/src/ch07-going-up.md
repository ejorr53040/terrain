# Going Back Up: Bilinear Resize

The backbone ends at 6×6. That's good for knowing *what* is in the image,
and bad for knowing *where*: one cell covers a 32×32-pixel patch of the
input. A palm far from the camera might be smaller than that.

So the network goes **back up**. It doubles the 6×6 map to 12×12 and adds
in the backbone's own 12×12 map from before it shrank further, then
doubles again to 24×24 and adds the backbone's 24×24 map. The result has
both the coarse "a palm is around here" from the deep layers and the fine
"exactly here" from the early ones. This shape is a **feature pyramid**,
and the arrows from the backbone into it are long skip connections.

Look at the right-hand side of the palm architecture picture in
chapter 4: `up12`, `fpn12`, `up24`, `fpn24`.

## Bilinear resize

Doubling a feature map means inventing values between the ones you have.
**Bilinear** interpolation takes each new pixel as a weighted average of
the four nearest old ones, weighted by distance. Simple, but "nearest" to
*where*? There are two conventions for where a resized pixel sits, and
the ONNX graph tells us which one this model uses:

```text
Resize ['…/p_re_lu_24/mul1', [0], [4]] -> [1, 256, 12, 12]
       {mode: linear, coordinate_transformation_mode: half_pixel}
```

![half_pixel maps pixel centres to pixel centres; align_corners pins the first and last pixels together](img/ch07-bilinear.svg)

- **`half_pixel`** treats pixels as squares and lines up their **centres**:
  output pixel `x` samples input position `(x + 0.5) / scale − 0.5`.
  Doubling, output pixels 0 and 1 sit at input positions −0.25 and 0.25:
  either side of input pixel 0's centre.
- **`align_corners`** lines up the **first and last pixel centres** of
  input and output, and spaces the rest evenly between them.

candle's `upsample_bilinear2d(h, w, align_corners)` takes a bool. With
`false`, it should be `half_pixel` (PyTorch, whose conventions candle
follows, does the same). "Should be" is a claim; the oracle will check it.

## `Up`

From the graph, after the resize there's a 1×1 conv, a PReLU, and the add:

```text
Resize -> Conv 1×1 256→256 -> PRelu -> Add(skip12, ·)
```

Note: **no** PReLU after the add, unlike a BlazeBlock. The two pyramid
blocks that follow start from the sum directly.

In `palm.rs`:

```rust,ignore
/// Twice as big, a 1x1 convolution and PReLU, then added to the bigger
/// feature map from the backbone.
struct Up {
    conv: Conv,
    prelu: PReLU,
}

impl Up {
    fn new(vb: VarBuilder, c_in: usize, c_out: usize) -> Result<Self> {
        Ok(Self {
            conv: conv(vb.pp("conv"), c_in, c_out, 1, 1, 1)?,
            prelu: prelu(Some(c_out), vb.pp("prelu"))?,
        })
    }

    fn forward(&self, x: &Tensor, skip: &Tensor) -> Result<Tensor> {
        let (_, _, h, w) = skip.dims4()?;
        let x = x.upsample_bilinear2d(h, w, false)?;
        self.prelu.forward(&self.conv.forward(&x)?)? + skip
    }
}
```

`Up` doesn't implement `Module`: its `forward` takes two tensors, and
`Module::forward` takes one. A plain method is fine. Traits are for when
code needs to treat different types the same way, and nothing does here.

`dims4()` returns the four dimensions as a tuple, or an error if the
tensor isn't 4-D. Taking the target size from `skip` instead of computing
`2 * h` means the two can never disagree.

The last line returns `Result<Tensor>` straight from `+`: no `Ok(…)`
needed, because the addition already produces the `Result` we're
returning.

## The pyramid

`PalmNet` grows four fields:

```rust,ignore
pub(crate) struct PalmNet {
    stem: Stem,
    blocks: Vec<BlazeBlock>,
    up12: Up,
    fpn12: [BlazeBlock; 2],
    up24: Up,
    fpn24: [BlazeBlock; 2],
}
```

and `new` builds them, after the backbone loop:

```rust,ignore
let pair = |name: &str, c: usize| -> Result<[BlazeBlock; 2]> {
    Ok([
        BlazeBlock::new(vb.pp(name).pp(0), c, c, 1)?,
        BlazeBlock::new(vb.pp(name).pp(1), c, c, 1)?,
    ])
};
Ok(Self {
    stem: Stem::new(vb.pp("stem"))?,
    blocks,
    up12: Up::new(vb.pp("up12"), 256, 256)?,
    fpn12: pair("fpn12", 256)?,
    up24: Up::new(vb.pp("up24"), 256, 128)?,
    fpn24: pair("fpn24", 128)?,
})
```

`[BlazeBlock; 2]`, an array, not a `Vec`: there are always exactly two,
and the type says so. The closure `pair` borrows `vb` from the enclosing
function; closures capture what they use.

Running the network now needs the two skips. They're the backbone's
outputs after block 13 (24×24) and block 18 (12×12). A small free function
makes the slicing read well:

```rust,ignore
/// `x` through each of `blocks` in turn.
fn run(x: Tensor, blocks: &[BlazeBlock]) -> Result<Tensor> {
    blocks.iter().try_fold(x, |x, block| block.forward(&x))
}
```

and a method on `PalmNet`:

```rust,ignore
/// The two feature maps the heads read: 128x24x24 and 256x12x12.
fn features(&self, x: &Tensor) -> Result<(Tensor, Tensor)> {
    let skip24 = run(self.stem.forward(x)?, &self.blocks[..14])?;
    let skip12 = run(skip24.clone(), &self.blocks[14..19])?;
    let x = run(skip12.clone(), &self.blocks[19..])?;
    let x12 = run(self.up12.forward(&x, &skip12)?, &self.fpn12)?;
    let x24 = run(self.up24.forward(&x12, &skip24)?, &self.fpn24)?;
    Ok((x24, x12))
}
```

`&self.blocks[..14]` is a slice of the first 14 blocks (0 to 13);
`&self.fpn12` is a `&[BlazeBlock; 2]`, which Rust turns into a
`&[BlazeBlock]` for `run` without being asked ("unsized coercion").

Each `clone` is a skip being kept for later: the `Arc` from chapter 5, not
a copy.

## The test

```rust,ignore
#[test]
fn the_pyramid_matches_onnx_runtime() -> Result<()> {
    let (vb, oracle) = setup()?;
    let (x24, x12) = PalmNet::new(vb)?.features(&oracle.input()?)?;
    oracle.assert_close(&x12, "fpn12")?;
    oracle.assert_close(&x24, "fpn24")
}
```

```text
test net::palm::tests::the_pyramid_matches_onnx_runtime ... ok
```

So `align_corners = false` **is** ONNX's `half_pixel`, at least to 1e-4
after two resizes and four blocks. Now check that the test would have
noticed if it weren't. Flip it to `true`:

```text
fpn12: element 14135 is 0.41076094 but ONNX Runtime has 2.3287132 (off by 1.9179523)
```

Good: a test that can't fail proves nothing. Put it back.

## Done

```sh
cargo fmt
cargo test -p terrain-hands --lib net
git commit -am "candle ch7: the feature pyramid"
```

```text
test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured
```

## Try this

1. Try `upsample_nearest2d(h, w)` instead. How far off is nearest
   neighbour from bilinear here?
2. By hand: with `half_pixel`, which two input pixels does output pixel 5
   of a 6 → 12 resize blend, with what weights?
3. Change `features` to return the skips too and check `blocks13` and
   `blocks18` against them.

## Read next

- Lin et al., [Feature Pyramid Networks for Object Detection](https://arxiv.org/abs/1612.03144), §3.
- ONNX [Resize](https://onnx.ai/onnx/operators/onnx__Resize.html): the `coordinate_transformation_mode` table lists every convention with its formula.

Next: [heads: from feature maps to 2016 rows](ch08-heads.md).
