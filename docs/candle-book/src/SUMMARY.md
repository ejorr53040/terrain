# Summary

[Introduction](README.md)
[The Plan](plan.md)

# Part I: Groundwork

- [A Tensor Is a Vec With a Shape](ch01-first-tensor.md)
- [Weights Out of the ONNX File](ch02-weights.md)
- [An Oracle for Every Layer](ch03-oracle.md)

# Part II: The Palm Detector

- [The First Convolution](ch04-first-conv.md)
- [Depthwise, Pointwise, and the BlazeBlock](ch05-blazeblock.md)
- [Shrinking: Stride, Max Pool, and Channel Padding](ch06-shrinking.md)
- [Going Back Up: Bilinear Resize](ch07-going-up.md)
- [Heads: From Feature Maps to 2016 Rows](ch08-heads.md)
- [Too Slow](ch09-too-slow.md)
- [Swapping the Palm Detector](ch10-swap-palm.md)

# Part III: The Landmark Model

- [ReLU6 and the Inverted Residual](ch11-inverted-residual.md)
- [A Backbone From a Table](ch12-backbone-table.md)
- [Pooling and the Four Heads](ch13-pool-heads.md)
- [Swapping the Landmark Model, Deleting ort](ch14-swap-landmark.md)

# Part IV: Speed and the GPU

- [Measuring Against the Baseline](ch15-measuring.md)
- [CUDA](ch16-cuda.md)
