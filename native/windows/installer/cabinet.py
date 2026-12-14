"""Single file cabinet for the Windows Installer's embedded media stream."""

import struct
from pathlib import Path


def write_cab(output_path: Path, file_id: str, payload: bytes) -> None:
    # The Windows Installer resolves cabinet members by File table key.
    name = file_id.encode("ascii") + b"\0"
    block_size = 32768
    blocks = (len(payload) + block_size - 1) // block_size
    if not 1 <= blocks <= 65535:
        raise ValueError("The preview executable does not fit in one cabinet folder")
    header = struct.Struct("<4s5IBB5H")
    folder = struct.Struct("<IHH")
    entry = struct.Struct("<IIHHHH")
    data = struct.Struct("<IHH")
    files_offset = header.size + folder.size
    data_offset = files_offset + entry.size + len(name)
    size = data_offset + data.size * blocks + len(payload)
    with output_path.open("xb") as out:
        out.write(header.pack(b"MSCF", 0, size, 0, files_offset, 0, 3, 1, 1, 1, 0, 1, 0))
        out.write(folder.pack(data_offset, blocks, 0))
        # Fixed DOS epoch date keeps the payload independent of the build clock.
        out.write(entry.pack(len(payload), 0, 0, 0x21, 0, 0x20))
        out.write(name)
        for offset in range(0, len(payload), block_size):
            part = payload[offset : offset + block_size]
            # MS-CAB 3.1 checks both length words. The final partial
            # word reverses its remaining bytes before zero padding.
            end = len(part) - len(part) % 4
            parity = len(part) | len(part) << 16
            for (word,) in struct.iter_unpack("<I", part[:end]):
                parity ^= word
            parity ^= int.from_bytes(part[end:], "big")
            out.write(data.pack(parity, len(part), len(part)))
            out.write(part)
