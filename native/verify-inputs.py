"""Inventory the locked native dependencies on a Linux build machine."""

import json
import os
from hashlib import sha256
from io import BytesIO
from pathlib import Path
from subprocess import check_output
import tarfile
import tomllib

native = Path(__file__).resolve().parent
gravity = Path(os.environ["GRAVITAS_ROOT"]).resolve()
targets = {
    "color": ("x86_64-unknown-linux-gnu",),
    "text": ("x86_64-unknown-linux-gnu",),
    "engine": ("x86_64-unknown-linux-gnu",),
    "gpu": ("x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-linux-android", "x86_64-linux-android"),
    "wasm": ("wasm32-unknown-unknown",),
    "android": ("aarch64-linux-android", "x86_64-linux-android"),
    "android/gpu-probe": ("aarch64-linux-android", "x86_64-linux-android"),
    "linux": ("x86_64-unknown-linux-gnu",),
    "windows": ("x86_64-pc-windows-msvc", "x86_64-pc-windows-gnu"),
}

# Cargo does not checksum local path dependencies. Include their parent manifest and license.
files = [
    gravity / "LICENSE",
    gravity / "shell/Cargo.toml",
    *(gravity / "shell/ui").rglob("*"),
    *(gravity / "shell/xdg").rglob("*"),
]
digest = sha256()
for path in sorted(files):
    if path.is_file():
        name = path.relative_to(gravity).as_posix()
        digest.update(name.encode() + b"\0" + sha256(path.read_bytes()).digest())

revision = "94b4b5e4927dc044160e5b33d02d5cf003193483"
if digest.hexdigest() != "d133481e7406edf415907bdf991b49416240978cb8fa5aee27469dcf94370c84":
    raise SystemExit(f"Gravitas inputs differ from {revision}. Check the toolkit and license.")


def verify_registry(directory, name, version, checksum):
    # Cargo compiles the unpacked tree. Checking only the download misses local edits.
    stem = f"{name}-{version}"
    cache = directory.parents[2] / "cache" / directory.parent.name
    data = (cache / f"{stem}.crate").read_bytes()
    if sha256(data).hexdigest() != checksum:
        raise SystemExit(f"Crate archive mismatch for {stem}")
    extracted = {}
    for path in directory.rglob("*"):
        if path.is_symlink() or not (path.is_file() or path.is_dir()):
            raise SystemExit(f"Unexpected registry source file type: {path}")
        if path.is_file() and path != directory / ".cargo-ok":
            extracted[path.relative_to(directory.parent).as_posix()] = path
    count = len(extracted)
    with tarfile.open(fileobj=BytesIO(data), mode="r:gz") as archive:
        for member in archive:
            if member.isdir():
                continue
            path = extracted.pop(member.name, None)
            if path is None or not member.isfile():
                raise SystemExit(f"Missing or invalid registry source in {stem}: {member.name}")
            if path.read_bytes() != archive.extractfile(member).read():
                raise SystemExit(f"Registry source differs from the locked archive: {path}")
    if extracted:
        raise SystemExit(f"Unexpected registry source: {next(iter(extracted.values()))}")
    return count


reports = {}
for host, triples in targets.items():
    root = native / host
    lock = (root / "Cargo.lock").read_bytes()
    packages = tomllib.loads(lock.decode())["package"]
    locked = {(p["name"], p["version"]): p for p in packages}
    cargo = "./linux-cargo" if host == "linux" else "cargo"
    pins = {f"crossdraw-{host}": root}
    if host in ("gpu", "linux", "windows", "android", "wasm"):
        pins["crossdraw-engine"] = native / "engine"
    if host == "android/gpu-probe":
        pins = {"gpu-probe": root, "crossdraw-gpu": native / "gpu", "crossdraw-engine": native / "engine"}
    if "crossdraw-engine" in pins:
        pins["crossdraw-text"] = native / "text"
    if host in ("engine", "wasm"):
        pins["crossdraw-color"] = native / "color"
    if host == "linux":
        pins["gravitas-ui"] = gravity / "shell/ui"
        pins["gravitas-xdg"] = gravity / "shell/xdg"
    features = ["--features", "illustration"] if host == "engine" else []
    for target in triples:
        result = check_output(
            [cargo, "metadata", "--frozen", "--format-version=1", "--filter-platform", target, *features],
            cwd=root,
        )
        inventory = []
        missing = set(pins)
        for package in json.loads(result)["packages"]:
            name, version = package["name"], package["version"]
            entry = locked[name, version]
            manifest = Path(package["manifest_path"])
            if manifest.is_symlink():
                raise SystemExit(f"Unexpected manifest link: {manifest}")
            directory = manifest.parent.resolve()
            item = {"name": name, "version": version}
            if name in pins:
                if package["source"] is not None or directory != pins[name] or "source" in entry:
                    raise SystemExit(f"Expected local {name} at {pins[name]} for {host}/{target}")
                missing.discard(name)
                if name.startswith("gravitas-"):
                    if (directory / package["license_file"]).resolve() != gravity / "LICENSE":
                        raise SystemExit(f"Unexpected license path for {name}")
                    item.update(source=revision, license="Gravitas LICENSE, restricted")
                else:
                    item.update(source=f"native/{directory.relative_to(native)}", license="local project")
            else:
                if not package["source"] or package["source"] != entry.get("source") or not package["license"]:
                    raise SystemExit(f"Check source or license metadata for {name} {version}")
                count = verify_registry(directory, name, version, entry["checksum"])
                item.update(
                    source=entry["source"], license=package["license"],
                    sha256=entry["checksum"], verified_files=count,
                )
            inventory.append(item)
        if missing:
            raise SystemExit(f"Missing local inputs for {host}/{target}: {sorted(missing)}")
        for crate in pins:
            if crate.startswith("crossdraw-") and not any(
                p["name"] == crate and p["version"] == "0.1.0" for p in inventory
            ):
                raise SystemExit(f"Expected {crate} 0.1.0 for {host} on {target}")
        reports[f"{host}/{target}"] = {"lock": sha256(lock).hexdigest(), "packages": inventory}

print(json.dumps({"gravitas_inputs": digest.hexdigest(), "targets": reports}, indent=2))
