"""Make PNG previews of CNF/larp stage captures, keeping the original DDS files."""
import argparse
from pathlib import Path
import struct

import numpy as np
from PIL import Image


def unsigned_float(bits, mantissa_bits):
    exponent = (bits >> mantissa_bits).astype(np.int32)
    mantissa = (bits & ((1 << mantissa_bits) - 1)).astype(np.float32) / (1 << mantissa_bits)
    return np.where(exponent == 0, np.ldexp(mantissa, -14),
                    np.where(exponent == 31, np.inf, np.ldexp(1 + mantissa, exponent - 15)))


def preview(path):
    data = path.read_bytes()
    if data[:4] != b"DDS " or data[84:88] != b"DX10":
        raise ValueError(f"invalid DDS header in {path.name}")
    height, width = struct.unpack_from("<II", data, 12)
    fmt, = struct.unpack_from("<I", data, 128)
    pixels = memoryview(data)[148:]
    if fmt in (27, 28, 29, 87, 88, 90, 91, 92, 93):
        rgb = np.frombuffer(pixels, np.uint8).reshape(height, width, 4)[:, :, :3]
        if fmt >= 87:
            rgb = rgb[:, :, ::-1]
    else:
        if fmt in (1, 2, 9, 10, 11):
            dtype = "<f4" if fmt in (1, 2) else "<u2" if fmt == 11 else "<f2"
            color = np.frombuffer(pixels, dtype).reshape(height, width, 4)[:, :, :3].astype(np.float32)
            if fmt == 11:
                color /= 65535
        elif fmt in (23, 24, 26):
            word = np.frombuffer(pixels, "<u4").reshape(height, width)
            if fmt == 26:
                channels = (unsigned_float(word & 2047, 6), unsigned_float((word >> 11) & 2047, 6),
                            unsigned_float(word >> 22, 5))
            else:
                channels = [((word >> shift) & 1023).astype(np.float32) / 1023 for shift in (0, 10, 20)]
            color = np.stack(channels, axis=-1)
        else:
            raise ValueError(f"no PNG decoder for DXGI format {fmt} in {path.name}")
        # A common exposure and hue-preserving shoulder for both scene-linear images.
        color = np.nan_to_num(color, nan=0, posinf=65504).clip(0, None)
        color /= 1 + color.max(axis=-1, keepdims=True)
        srgb = np.where(color <= 0.0031308, color * 12.92, 1.055 * color ** (1 / 2.4) - 0.055)
        rgb = np.rint(srgb.clip(0, 1) * 255).astype(np.uint8)
    Image.fromarray(rgb).save(path.with_suffix(".png"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    files = sorted(parser.parse_args().folder.glob("frame-*.dds"))
    if not files:
        parser.exit(1, "No stage images were captured.\n")
    for file in files:
        preview(file)
    print(f"Saved {len(files)} PNG previews in {files[0].parent}")
