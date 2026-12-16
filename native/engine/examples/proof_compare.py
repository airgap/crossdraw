"""Build --release --features color --example proof_roundtrip first.
Run with its path, an Adobe RGB ICC and a CMYK output ICC. Requires Pillow with
LittleCMS and ImageMagick 7. Creates only temporary test files.
ICC, alpha, sampling, serialization and cold reopen are exact integrity checks.
LittleCMS differences are descriptive measurements without an acceptance limit.
"""
from hashlib import sha256
from io import BytesIO
from itertools import product
from pathlib import Path
from subprocess import check_call, check_output
from tempfile import TemporaryDirectory
import sys

from PIL import Image, ImageCms


def transform(image, source, target, mode):
    return ImageCms.profileToProfile(
        image, BytesIO(source), BytesIO(target), outputMode=mode,
        renderingIntent=ImageCms.Intent.RELATIVE_COLORIMETRIC,
        flags=ImageCms.Flags.NOOPTIMIZE,
    )


def compare(label, actual, expected):
    reference = expected.tobytes()
    assert len(actual) == len(reference)
    errors = [abs(a - b) for a, b in zip(actual, reference)]
    worst = max(errors)
    i = errors.index(worst)
    count = len(expected.getbands())
    print("Measurement", label, "MAE", round(sum(errors) / len(errors), 5),
          "p99", sorted(errors)[len(errors) * 99 // 100], "max", worst,
          "at", (i // count % expected.width, i // count // expected.width),
          expected.getbands()[i % count], "native", actual[i], "LittleCMS", reference[i])


def main(folder, binary, adobe, printer):
    print("LittleCMS", ImageCms.core.littlecms_version)
    for file in (binary, adobe, printer):
        print(file.name, sha256(file.read_bytes()).hexdigest())
    colors = list(product([round(i * 255 / 32) for i in range(33)], repeat=3))
    rgb = Image.new("RGB", (33 * 33, 66))
    rgb.putdata(colors * 2)
    alpha = bytes([255]) * len(colors) + bytes(i % 256 for i in range(len(colors)))
    rgba = rgb.convert("RGBA")
    rgba.putalpha(Image.frombytes("L", rgb.size, alpha))
    source = folder / "source.png"
    rgba.save(source, icc_profile=adobe.read_bytes())
    initial, cold = folder / "initial", folder / "cold"
    check_call([binary, source, printer, adobe, initial])
    check_call([binary, initial / "mixed.crow", printer, adobe, cold])
    assert {f.name for f in cold.iterdir()} == {f.name for f in initial.iterdir()}
    # Save updates metadata.modified. The Rust driver compares the decoded project on both saves.
    print("Reopened mixed.crow with identical project content and pixels")
    for file in sorted(set(cold.iterdir()) - {cold / "mixed.crow"}):
        assert file.read_bytes() == (initial / file.name).read_bytes(), file.name
        print("Reopened", file.name, sha256(file.read_bytes()).hexdigest())

    def read(name):
        path = cold / name
        image = Image.open(path)
        assert image.size == rgb.size
        assert image.mode == "RGBA" and image.getchannel("A").getextrema() == (255, 255)
        profile = image.info["icc_profile"]
        assert check_output(["magick", path, "icc:-"]) == profile
        desc = ImageCms.getProfileDescription(ImageCms.ImageCmsProfile(BytesIO(profile)))
        print(name, desc.strip(), sha256(profile).hexdigest())
        return image, profile

    paper, srgb = read("paper.png")
    preview, display = read("proof.png")
    assert srgb == display
    plain = Image.open(cold / "ordinary.png")
    assert "icc_profile" not in plain.info
    assert plain.convert("RGBA").tobytes() == paper.tobytes()
    wide, p3 = read("wide.png")
    output, adobe_out = read("adobe.tiff")
    custom, profile = read("custom.png")
    assert profile == adobe.read_bytes()
    assert len({srgb, p3, adobe_out}) == 3
    paint = Image.frombytes("RGBA", rgb.size, (cold / "paint.rgba").read_bytes())
    assert paint.getchannel("A").tobytes() == alpha
    compare("Tagged import", paint.convert("RGB").tobytes(),
            transform(rgb, adobe.read_bytes(), srgb, "RGB"))
    samples = (cold / "samples.bin").read_bytes()
    assert len(samples) == 8 * rgb.width * rgb.height
    for channel in range(4):
        assert samples[channel::8] == paper.tobytes()[channel::4]
        assert samples[4 + channel::8] == preview.tobytes()[channel::4]

    rgb = paper.convert("RGB")
    compare("P3 export", wide.convert("RGB").tobytes(), transform(rgb, srgb, p3, "RGB"))
    compare("Adobe export", output.convert("RGB").tobytes(), transform(rgb, srgb, adobe_out, "RGB"))
    compare("Custom export", custom.convert("RGB").tobytes(), transform(rgb, srgb, profile, "RGB"))
    tiff = cold / "print.tiff"
    icc = printer.read_bytes()
    assert check_output(["magick", tiff, "icc:-"]) == icc
    data = check_output(["magick", tiff, "-depth", "8", "cmyka:-"])
    assert data == (cold / "print.cmyka").read_bytes()
    assert data[4::5] == bytes([255]) * (rgb.width * rgb.height)
    inks = Image.frombytes("CMYK", rgb.size, bytes(c for i, c in enumerate(data) if i % 5 != 4))
    reference = transform(rgb, srgb, icc, "CMYK")
    compare("Printer separation", inks.tobytes(), reference)
    pixels = preview.convert("RGB").tobytes()
    compare("Printer return", pixels, transform(inks, icc, srgb, "RGB"))
    compare("Two-pass proof", pixels, transform(reference, icc, srgb, "RGB"))
    print("INTEGRITY PASS for ICC and alpha preservation, sampler readback, TIFF codec and cold reopen")
    print("Color accuracy is ungraded. LittleCMS results describe absolute channel errors on 0–255.")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Integrity checks require Python assertions")
    with TemporaryDirectory() as directory:
        main(Path(directory), *map(Path, sys.argv[1:]))
