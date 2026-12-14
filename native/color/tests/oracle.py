"""Run with the color executable and explicit sRGB, P3, Adobe RGB, printer and input-only CMYK paths.

Needs Pillow with LittleCMS and ImageMagick 7. No profiles are bundled.
"""
from hashlib import sha256
from itertools import product
from pathlib import Path
from struct import pack
from subprocess import check_output, run
from tempfile import TemporaryDirectory
from zlib import crc32
import sys

from PIL import Image, ImageCms


def transform(image, source, target, mode):
    return ImageCms.profileToProfile(
        image, str(source), str(target), outputMode=mode,
        renderingIntent=ImageCms.Intent.RELATIVE_COLORIMETRIC,
        flags=ImageCms.Flags.NOOPTIMIZE,
    )


def compare(label, actual, expected):
    reference = expected.tobytes()
    assert len(actual) == len(reference)
    errors = sorted(abs(a - b) for a, b in zip(actual, reference))
    print(label, "MAE", round(sum(errors) / len(errors), 4),
          "p99", errors[len(errors) * 99 // 100], "max", errors[-1])


def main(folder, binary, srgb, p3, adobe, printer, scanner):
    print("LittleCMS", ImageCms.core.littlecms_version)
    for path in (binary, srgb, p3, adobe, printer, scanner):
        print(path.name, sha256(path.read_bytes()).hexdigest())
    patches = list(product([round(i * 255 / 16) for i in range(17)], repeat=3))
    alpha = bytes(i % 256 for i in range(len(patches)))
    rgb = Image.new("RGB", (17 * 17, 17))
    rgb.putdata(patches)
    rgba = rgb.convert("RGBA")
    rgba.putalpha(Image.frombytes("L", rgb.size, alpha))
    source = folder / "source.png"
    rgba.save(source, icc_profile=srgb.read_bytes())
    before = source.read_bytes()

    def verify(output, target, label, reference):
        with Image.open(output) as result:
            assert result.info["icc_profile"] == target.read_bytes()
            assert result.size == rgb.size
            assert result.getchannel("A").tobytes() == alpha
            compare(label, result.convert("RGB").tobytes(), reference)
            assert check_output([binary, "sample", output, "13", "14"], text=True).strip() == (
                f"RGBA {list(result.getpixel((13, 14)))}"
            )
            return result.convert("RGB")

    for profile in (p3, adobe):
        converted = folder / f"{profile.stem}.png"
        check_output([binary, "convert", source, profile, converted])
        output = verify(converted, profile, profile.name, transform(rgb, srgb, profile, "RGB"))
        back = folder / f"{profile.stem}-back.png"
        check_output([binary, "convert", converted, srgb, back])
        verify(back, srgb, profile.name + " to sRGB", transform(output, profile, srgb, "RGB"))

    tiff = folder / "output.tiff"
    check_output([binary, "convert", source, printer, tiff])
    assert check_output(["magick", tiff, "icc:-"]) == printer.read_bytes()
    all_ink = check_output(["magick", tiff, "-depth", "8", "cmyka:-"])
    assert all_ink[4::5] == alpha
    assert check_output([binary, "sample", tiff, "0", "0"], text=True).strip() == (
        f"CMYKA {list(all_ink[:5])}"
    )
    ink = Image.frombytes("CMYK", rgb.size, bytes(v for i, v in enumerate(all_ink) if i % 5 != 4))
    expected_ink = transform(rgb, srgb, printer, "CMYK")
    compare("CMYK", ink.tobytes(), expected_ink)
    proof = folder / "proof.png"
    back = folder / "output-back.png"
    check_output([binary, "proof", source, printer, srgb, proof])
    check_output([binary, "convert", tiff, srgb, back])
    assert back.read_bytes() == proof.read_bytes()
    actual = verify(back, srgb, "CMYK to sRGB", transform(ink, printer, srgb, "RGB"))
    compare("two-pass proof", actual.tobytes(), transform(expected_ink, printer, srgb, "RGB"))
    bad = folder / "rejected.png"
    result = run([binary, "proof", source, scanner, srgb, bad], capture_output=True)
    assert result.returncode != 0 and b"printer profile" in result.stderr
    assert not bad.exists()
    result = run([binary, "convert", source, p3, source], capture_output=True)
    assert result.returncode != 0
    assert source.read_bytes() == before

    def chunk(kind, data):
        return pack(">I", len(data)) + kind + data + pack(">I", crc32(kind + data))

    def exif(orientation):
        return bytes.fromhex("4d4d002a00000008 0001 0112 0003 00000001") + bytes([0, orientation]) + bytes(6)

    # Offset 33 follows IHDR. The IEND offset follows all image data.
    early, late = 33, before.rindex(b"IEND") - 4
    upright = folder / "upright.png"
    upright.write_bytes(before[:early] + chunk(b"eXIf", exif(1)) + before[early:])
    check_output([binary, "convert", upright, p3, folder / "upright-p3.png"])
    for name, extra, at in (
        ("early-cicp", chunk(b"cICP", bytes([1, 13, 0, 1])), early),
        ("late-cicp", chunk(b"cICP", bytes([1, 13, 0, 1])), late),
        ("early-exif", chunk(b"eXIf", exif(6)), early),
        ("late-exif", chunk(b"eXIf", exif(6)), late),
    ):
        path = folder / f"{name}.png"
        path.write_bytes(before[:at] + extra + before[at:])
        output = folder / f"{name}-p3.png"
        result = run([binary, "convert", path, p3, output], capture_output=True)
        assert result.returncode != 0 and not output.exists(), name


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        main(Path(tmp), *map(Path, sys.argv[1:]))
