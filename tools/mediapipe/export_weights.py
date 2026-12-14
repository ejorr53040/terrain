# /// script
# requires-python = "==3.12.*"
# dependencies = ["onnx==1.16.*", "numpy<2.3", "safetensors==0.4.*"]
# ///

"""Dev-only: copy the hand models' weights out of the ONNX files into
safetensors files, under the names terrain's candle networks load.

    uv run tools/mediapipe/export_weights.py

Writes models/<name>.safetensors and adds its hash to models/SOURCES.json.
"""

import hashlib
import json
from pathlib import Path

import numpy as np
import onnx
from onnx import numpy_helper
from safetensors.numpy import save_file

ROOT = Path(__file__).resolve().parents[2]
MODELS = ROOT / "models"


def blaze(prefix):
    return [f"{prefix}.dw", f"{prefix}.pw", f"{prefix}.prelu"]


# all weight holding nodes in each graph in order
PALM = (
    ["stem.conv", "stem.prelu"]
    + [n for i in range(24) for n in blaze(f"blocks.{i}")]
    + ["up12.conv", "up12.prelu"]
    + blaze("fpn12.0")
    + blaze("fpn12.1")
    + ["head12.boxes", "head12.scores"]
    + ["up24.conv", "up24.prelu"]
    + blaze("fpn24.0")
    + blaze("fpn24.1")
    + ["head24.boxes", "head24.scores"]
)
LANDMARK = (
    ["stem.conv", "blocks.0.dw", "blocks.0.project"]
    + [f"blocks.{i}.{p}" for i in range(1, 15) for p in ("expand", "dw", "project")]
    + ["tail.expand", "tail.dw"]
)

# The landmark model's dense layers, by the graph output each one feeds.
LANDMARK_HEADS = {
    "Identity": "image",
    "Identity_1": "presence",
    "Identity_2": "handedness",
    "Identity_3": "world",
}


def export(model, names, heads=None):
    graph = model.graph
    init = {i.name: numpy_helper.to_array(i) for i in graph.initializer}
    weighted = [n for n in graph.node if n.op_type in ("Conv", "PRelu")]

    assert len(weighted) == len(names), (len(weighted), len(names))
    out, taken = {}, set()
    for node, name in zip(weighted, names):
        taken.update(node.input[1:])
        kind = name.rsplit(".", 1)[1]
        if node.op_type == "PRelu":
            assert kind == "prelu", name
            out[f"{name}.weight"] = init[node.input[1]].reshape(-1)  # [1,C,1,1] -> [C]
        else:
            assert kind != "prelu", name
            out[f"{name}.weight"] = init[node.input[1]]
            out[f"{name}.bias"] = init[node.input[2]]
    if heads:
        producer = {o: n for n in graph.node for o in n.output}
        for output, name in heads.items():
            node = producer[output]
            if node.op_type == "Sigmoid":
                node = producer[node.input[0]]
            assert node.op_type == "Gemm", node.op_type
            taken.update(node.input[1:])
            out[f"{name}.weight"] = init[node.input[1]].T
            out[f"{name}.bias"] = init[node.input[2]]
    used = {
        i
        for n in graph.node
        if n.op_type in ("Conv", "PRelu", "Gemm")
        for i in n.input[1:]
    }
    assert used == taken, used ^ taken
    return {k: np.ascontiguousarray(v, dtype=np.float32) for k, v in out.items()}


def main():
    sources = json.loads((MODELS / "SOURCES.json").read_text())
    for name, names, heads in [
        ("palm_detection_full", PALM, None),
        ("hand_landmark_full", LANDMARK, LANDMARK_HEADS),
    ]:
        tensors = export(onnx.load(MODELS / f"{name}.onnx"), names, heads)
        path = MODELS / f"{name}.safetensors"
        save_file(tensors, path)
        sources[name]["safetensors_sha256"] = hashlib.sha256(
            path.read_bytes()
        ).hexdigest()
        print(f"{path.name}: {len(tensors)} tensors")
    (MODELS / "SOURCES.json").write_text(json.dumps(sources, indent=2) + "\n")


if __name__ == "__main__":
    main()
