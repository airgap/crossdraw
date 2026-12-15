"""Reject same-version and out-of-order local Android preview updates."""

import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path


def inspect(source, apk):
    # Use a private snapshot so both tools inspect the bytes named in the receipt.
    data = Path(source).read_bytes()
    apk.write_bytes(data)
    result = subprocess.run(
        ["apksigner", "verify", "--verbose", "--print-certs", apk],
        capture_output=True, text=True, timeout=120,
    )
    if result.returncode:
        raise SystemExit(f"{source}: signature verification failed\n{result.stdout}{result.stderr}")
    signature = result.stdout + result.stderr
    signers = re.findall(r"^Signer #\d+ certificate SHA-256 digest: ([0-9a-f]{64})$", signature, re.M)
    if signers != [expected] or "Number of signers: 1" not in signature.splitlines():
        raise SystemExit(f"{source}: expected one trusted preview signer")
    if "Verified using v2 scheme (APK Signature Scheme v2): true" not in signature.splitlines():
        raise SystemExit(f"{source}: v2 signature required")

    manifest = subprocess.check_output(["aapt2", "dump", "badging", apk], text=True, timeout=120)
    packages = re.findall(r"^package: name='([^']+)' versionCode='([0-9]+)'", manifest, re.M)
    if len(packages) != 1 or packages[0][0] != "app.crossdraw.inkpreview":
        raise SystemExit(f"{source}: expected the native preview package")
    if "application-debuggable" not in manifest.splitlines():
        raise SystemExit(f"{source}: expected a debuggable preview")
    # A high word would make a comparison of the lower versionCode alone incomplete.
    tree = subprocess.check_output(
        ["aapt2", "dump", "xmltree", "--file", "AndroidManifest.xml", apk], text=True, timeout=120,
    )
    if ":versionCodeMajor(" in tree:
        raise SystemExit(f"{source}: unsupported split version code")
    code = int(packages[0][1])
    if not 0 < code <= 2_100_000_000:
        raise SystemExit(f"{source}: invalid preview versionCode")
    return {"sha256": hashlib.sha256(data).hexdigest(), "versionCode": code}


if len(sys.argv) != 3:
    raise SystemExit("usage: verify-update.py <previous-preview.apk> <candidate-preview.apk>")
expected = os.environ.get("CROSSDRAW_PREVIEW_CERT_SHA256", "").lower()
if not re.fullmatch("[0-9a-f]{64}", expected):
    raise SystemExit("Set CROSSDRAW_PREVIEW_CERT_SHA256 to the trusted preview signer SHA-256 digest")
with tempfile.TemporaryDirectory() as directory:
    previous, candidate = [inspect(path, Path(directory) / "preview.apk") for path in sys.argv[1:]]
if candidate["versionCode"] <= previous["versionCode"]:
    raise SystemExit(f"versionCode must increase from {previous['versionCode']}, got {candidate['versionCode']}")
print(json.dumps({"previous": previous, "candidate": candidate, "signer_sha256": expected}, indent=2))
