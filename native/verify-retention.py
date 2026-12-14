"""Check browser, Android and Electron recovery inputs before qualifying a preview."""
import argparse
import ast
from configparser import ConfigParser
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
import tarfile

root = Path(__file__).resolve().parents[1]
browser = [
    "index.html", "src/main.tsx", "src/embed/embed-app.tsx", "src/embed/embed-protocol.ts",
    "src/io/file-format.ts", "bun.lock", "package.json", "vite.config.ts",
]
capacitor = [
    "capacitor.config.ts", "android/app/build.gradle", "android/app/src/main/AndroidManifest.xml",
    "android/app/src/main/java/com/crossdraw/app/MainActivity.java", "android/gradlew",
    "android/gradle/wrapper/gradle-wrapper.jar",
]
electron = [
    "electron/main.ts", "electron/preload.ts", "electron/artwork-file.ts",
    "electron/tsconfig.json", "electron-builder.yml",
]
# The browser suite reads native projects directly, including after restoring a source archive.
fixtures = ["native/fixtures/" + name + ".crow" for name in (
    "pressure", "layers", "paint", "animation", "shapes", "independent",
)]
inputs = browser + capacitor + electron + fixtures


def check():
    missing = [p for p in inputs if not (root / p).is_file() or not (root / p).stat().st_size]
    if missing:
        raise ValueError(f"Missing recovery inputs: {missing}")
    scripts = json.loads((root / "package.json").read_bytes())["scripts"]
    steps = {
        "build": ("vite build",),
        "mobile:android:build": ("cap sync android", "gradlew assembleRelease"),
        "electron:build": ("tsc -p electron/tsconfig.json",),
        "electron:pack:linux": ("electron-builder", "--linux"),
        "electron:pack": ("electron-builder",),
    }
    for name, parts in steps.items():
        if not all(part in scripts.get(name, "") for part in parts):
            raise ValueError(f"Missing legacy build command: {name}")

    def identity(path, pattern):
        matches = re.findall(pattern, (root / path).read_text(), re.MULTILINE)
        if len(matches) != 1:
            raise ValueError(f"Ambiguous application identity in {path}")
        return matches[0]

    application = r"""^\s*applicationId\s+['"]([^'"]+)['"]"""
    android = identity("android/app/build.gradle", application)
    cap = identity("capacitor.config.ts", r"""^\s*appId:\s*['"]([^'"]+)['"]""")
    desktop = identity("electron-builder.yml", r"^appId:\s*(\S+)$")
    product = identity("electron-builder.yml", r"^productName:\s*(.+)$")
    # Updating all three launchers together can still orphan the installed user profile.
    if (cap, android, desktop) != ("com.crossdraw.app",) * 3 or product != "Crossdraw":
        raise ValueError("Review a change to the installed Crossdraw identity before migration")
    preview = identity("native/android/build.gradle", application)
    linux = ConfigParser(interpolation=None)
    with (root / "native/linux/desktop" / f"{preview}.desktop").open() as file:
        linux.read_file(file)
    installer = ast.parse((root / "native/windows/installer/package.py").read_text())
    windows, = [ast.literal_eval(node.value) for node in installer.body
                if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "PRODUCT_NAME"
                                                       for t in node.targets)]
    # The installer path must still derive from the separate preview product name.
    directories = [node.elts[2] for node in ast.walk(installer)
                   if isinstance(node, ast.Tuple) and len(node.elts) == 3
                   and isinstance(node.elts[0], ast.Constant) and node.elts[0].value == "AppDir"]
    if len(directories) != 1 or not any(
        isinstance(expr, ast.Name) and expr.id == "PRODUCT_NAME" for expr in ast.walk(directories[0])
    ):
        raise ValueError("Review the Windows preview installation folder")
    if preview == android or product.casefold() in {
        linux["Desktop Entry"]["Name"].casefold(), windows.casefold(),
    }:
        raise ValueError("Preview collides with a legacy application")
    return {"legacy": android, "preview": preview, "desktop_preview": windows,
            "inputs": {p: sha256((root / p).read_bytes()).hexdigest() for p in inputs}}


def archive(destination, report):
    # Archive only tracked inputs from one revision. Exclude personal runtime profiles and signing state.
    pin = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    paths = ("src", "android", "electron", "public", "tests", "native/fixtures", "scripts",
             "packages", "server", "index.html", "bun.lock", "package.json", "bunfig.toml",
             "tsconfig.json", "vite.config.ts", "vitest.config.ts", "electron-builder.yml",
             "capacitor.config.ts", ".gitignore", ".prettierrc", ".prettierignore")
    subprocess.run(["git", "diff", "--exit-code", "--quiet", pin, "--", *paths], cwd=root, check=True)
    data = subprocess.check_output(["git", "archive", "--format=tar.gz", pin, "--", *paths], cwd=root)
    with tarfile.open(fileobj=BytesIO(data), mode="r:gz") as source:
        for member in source:
            if member.name.endswith((".jks", ".keystore", ".p12", ".key", ".pem", ".env")):
                raise ValueError(f"Review sensitive archive member {member.name}")
        for name, digest in report["inputs"].items():
            if sha256(source.extractfile(name).read()).hexdigest() != digest:
                raise ValueError(f"Archived source mismatch for {name}")
    with destination.open("xb") as out:
        out.write(data)
    report.update(revision=pin, archive_sha256=sha256(data).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", type=Path, help="new .tar.gz file for committed recovery inputs")
    args = parser.parse_args()
    result = check()
    if args.archive:
        archive(args.archive, result)
    print(json.dumps(result, indent=2))
