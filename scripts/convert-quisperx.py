#!/usr/bin/env python3
"""Prepare the publisher's CTranslate2 QuisperX Medium weights for convert-whisper.py."""

import argparse
import json
from math import prod
from pathlib import Path
import shutil
from struct import unpack

import numpy as np
from safetensors.numpy import save_file


CT2_DTYPES = tuple(np.dtype(code) for code in ("<f4", "i1", "<i2", "<i4", "<f2"))


def read_ct2(path):
    """Read offsets in CTranslate2's serialized WhisperSpec without copying weights."""
    variables = {}
    end = path.stat().st_size
    with path.open("rb") as source:

        def number(code, size):
            return unpack("<" + code, source.read(size))[0]

        def name():
            size = number("H", 2)
            value = source.read(size)
            if not value.endswith(b"\0"):
                raise ValueError("Invalid CTranslate2 variable name")
            return value[:-1].decode()

        if (
            number("I", 4) not in (5, 6)
            or name() != "WhisperSpec"
            or number("I", 4) != 3
        ):
            raise ValueError("Expected a CTranslate2 WhisperSpec revision 3 model")

        for _ in range(number("I", 4)):
            key = name()
            shape = tuple(number("I", 4) for _ in range(number("B", 1)))
            kind = number("B", 1)
            size = number("I", 4)
            offset = source.tell()
            if kind >= len(CT2_DTYPES):
                raise ValueError(f"Unsupported CTranslate2 dtype for {key}")
            dtype = CT2_DTYPES[kind]
            if size != prod(shape) * dtype.itemsize or offset + size > end:
                raise ValueError(f"Invalid tensor extent for {key}")
            variables[key] = (dtype, offset, shape)
            source.seek(size, 1)

        aliases = {name(): name() for _ in range(number("I", 4))}
        if source.tell() != end:
            raise ValueError("Unexpected trailing bytes in the CTranslate2 model")

    variables.update({alias: variables[target] for alias, target in aliases.items()})
    return variables


def convert_weights(model, hf_config):
    variables = read_ct2(model)
    tensors = {}

    def read(key):
        dtype, offset, shape = variables[key]
        if dtype.kind != "f":
            raise ValueError(f"Expected floating weights for {key}")
        return np.memmap(model, dtype=dtype, mode="r", offset=offset, shape=shape)

    def pair(hf, ct2, names=("weight", "bias")):
        for target, source in zip(("weight", "bias"), names):
            tensors[hf + "." + target] = read(ct2 + "/" + source)

    def attention(hf, ct2, cross=False):
        norm = "encoder_attn_layer_norm" if cross else "self_attn_layer_norm"
        layer = hf + (".encoder_attn" if cross else ".self_attn")
        pair(hf + "." + norm, ct2 + "/layer_norm", ("gamma", "beta"))
        for index, projections in enumerate(("q", "kv") if cross else ("qkv",)):
            fused = ct2 + f"/linear_{index}"
            weights = np.split(read(fused + "/weight"), len(projections))
            biases = np.split(read(fused + "/bias"), len(projections))
            for projection, weight, bias in zip(projections, weights, biases):
                prefix = f"{layer}.{projection}_proj"
                tensors[prefix + ".weight"] = weight
                if projection != "k":
                    tensors[prefix + ".bias"] = bias
                elif np.any(bias):
                    raise ValueError(f"Unexpected key projection bias in {fused}")
        pair(layer + ".out_proj", ct2 + ("/linear_2" if cross else "/linear_1"))

    vocab = "decoder/embeddings/weight"
    output = "decoder/projection/weight"
    if variables[vocab] != variables[output] and not np.array_equal(
        read(vocab), read(output)
    ):
        raise ValueError("This converter requires Whisper's tied output projection")
    tensors["model.decoder.embed_tokens.weight"] = read(vocab)
    for conv in ("conv1", "conv2"):
        pair(f"model.encoder.{conv}", f"encoder/{conv}")

    for side in ("encoder", "decoder"):
        prefix = f"model.{side}"
        tensors[f"{prefix}.embed_positions.weight"] = read(
            f"{side}/position_encodings/encodings"
        )
        pair(f"{prefix}.layer_norm", f"{side}/layer_norm", ("gamma", "beta"))
        for index in range(hf_config[f"{side}_layers"]):
            hf = f"{prefix}.layers.{index}"
            ct2 = f"{side}/layer_{index}"
            attention(hf, f"{ct2}/self_attention")
            if side == "decoder":
                attention(hf, f"{ct2}/attention", cross=True)
            pair(f"{hf}.fc1", f"{ct2}/ffn/linear_0")
            pair(f"{hf}.fc2", f"{ct2}/ffn/linear_1")
            pair(f"{hf}.final_layer_norm", f"{ct2}/ffn/layer_norm", ("gamma", "beta"))

    return tensors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "model", type=Path, help="Extracted official QuisperX Medium directory"
    )
    parser.add_argument(
        "metadata", type=Path, help="OpenAI Whisper Medium configuration directory"
    )
    parser.add_argument(
        "output", type=Path, help="New directory for the upstream GGUF converter"
    )
    args = parser.parse_args()

    config = json.loads((args.metadata / "config.json").read_text())
    generation = json.loads((args.metadata / "generation_config.json").read_text())
    original = json.loads((args.model / "config.json").read_text())
    for target, source in (
        ("suppress_tokens", "suppress_ids"),
        ("begin_suppress_tokens", "suppress_ids_begin"),
    ):
        if original.get(source) is not None:
            generation[target] = original[source]

    args.output.mkdir()
    shutil.copyfile(args.metadata / "config.json", args.output / "config.json")
    shutil.copyfile(args.model / "tokenizer.json", args.output / "tokenizer.json")
    shutil.copyfile(
        args.model / "preprocessor_config.json",
        args.output / "preprocessor_config.json",
    )
    (args.output / "generation_config.json").write_text(json.dumps(generation) + "\n")
    save_file(
        convert_weights(args.model / "model.bin", config),
        args.output / "model.safetensors",
    )


if __name__ == "__main__":
    main()
