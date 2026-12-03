use candle_core::{Device, Result, Tensor};

pub(crate) fn nchw(hwc: Vec<f32>, side: usize, device: &Device) -> Result<Tensor> {
    Tensor::from_vec(hwc, (1, side, side, 3), device)?
        .permute((0, 3, 1, 2))?
        .contiguous()
}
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
    #[test]
    fn nchw_rejects_the_wrong_length() {
        assert!(nchw(vec![0.0; 5], 4, &Device::Cpu).is_err());
    }
}
