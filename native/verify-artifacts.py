"""Check local preview archives against expected identities, package layouts and native imports."""

import gzip
import json
import os
import re
import stat
import subprocess
import sys
import tempfile
import tarfile
import zipfile
import zlib
from collections import Counter
from hashlib import sha256
from io import BytesIO
from pathlib import Path

native = Path(__file__).resolve().parent
desktop = native / "linux/desktop"
java_root = native / "android/src/main/java"

APP_ID = "app.crossdraw.inkpreview"
# Generous for the ~20 MiB binaries, small enough to refuse before reading into memory.
MAX_ARTIFACT = 256 << 20
MAX_UNPACKED = 512 << 20
MAX_MEMBERS = 64

APK_MEMBERS = {
    "META-INF/com/android/build/gradle/app-metadata.properties",
    "AndroidManifest.xml",
    "classes.dex",
    "classes2.dex",
    "classes3.dex",
    "resources.arsc",
    "res/drawable/command_feedback.xml",
    "res/drawable/layer_control.xml",
    "res/layout/lettering.xml",
    "res/xml/data_extraction_rules.xml",
    "lib/arm64-v8a/libcrossdraw_android.so",
    "lib/x86_64/libcrossdraw_android.so",
}
APK_IDENTITY = {
    "package": APP_ID,
    "label": "Crossdraw Ink Preview",
    "activity": f"{APP_ID}.MainActivity",
    "min_sdk": "26",
    "target_sdk": "36",
}
ABIS = {"arm64-v8a": "AArch64", "x86_64": "Advanced Micro Devices X86-64"}
# Storage goes through the system file picker, so the app needs no permissions at all.
ALLOWED_PERMISSIONS = set()
# Android 15+ devices may use 16 KiB pages; smaller LOAD alignment fails to map there.
MIN_LOAD_ALIGN = 0x4000

LINUX_ROOT = "crossdraw-ink-preview"
share = f"{LINUX_ROOT}/share"
LINUX_BINARY = f"{LINUX_ROOT}/bin/crossdraw-linux"
# (name, mode, content): None is a directory, "elf" the binary, a Path must match byte for byte.
LINUX_MEMBERS = [
    (LINUX_ROOT, 0o755, None),
    (f"{LINUX_ROOT}/bin", 0o755, None),
    (LINUX_BINARY, 0o755, "elf"),
    (share, 0o755, None),
    (f"{share}/applications", 0o755, None),
    (f"{share}/applications/{APP_ID}.desktop", 0o644, desktop / f"{APP_ID}.desktop"),
    (f"{share}/icons", 0o755, None),
    (f"{share}/icons/hicolor", 0o755, None),
    (f"{share}/icons/hicolor/scalable", 0o755, None),
    (f"{share}/icons/hicolor/scalable/apps", 0o755, None),
    (f"{share}/icons/hicolor/scalable/apps/{APP_ID}.svg", 0o644, desktop / f"{APP_ID}.svg"),
    (f"{share}/mime", 0o755, None),
    (f"{share}/mime/packages", 0o755, None),
    (f"{share}/mime/packages/{APP_ID}.xml", 0o644, desktop / f"{APP_ID}.xml"),
]
WINDOWS_EXE = "crossdraw-windows.exe"

ANDROID_LIBS = {"libc.so", "libm.so", "libdl.so"}
LINUX_LIBS = {"libxkbcommon.so.0", "libgcc_s.so.1", "libm.so.6", "libc.so.6", "ld-linux-x86-64.so.2"}
WINDOWS_LIBS = {
    "kernel32.dll", "user32.dll", "gdi32.dll", "comdlg32.dll", "comctl32.dll", "ws2_32.dll", "ntdll.dll",
    "userenv.dll", "bcryptprimitives.dll", "api-ms-win-core-synch-l1-2-0.dll",
    *(f"api-ms-win-crt-{part}-l1-1-0.dll" for part in ("heap", "runtime", "stdio", "string", "math", "environment")),
}

# Tool output is parsed, so pin the locale.
env = {**os.environ, "LC_ALL": "C"}


def load(path, label):
    # Size and type come from the open descriptor, so the checked bytes are the hashed bytes.
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
    except OSError as error:
        raise SystemExit(f"{label}: cannot open {path} (symlinks are refused): {error}")
    with os.fdopen(fd, "rb") as file:
        info = os.fstat(file.fileno())
        if not stat.S_ISREG(info.st_mode):
            raise SystemExit(f"{label}: {path} is not a regular file")
        if info.st_size > MAX_ARTIFACT:
            raise SystemExit(f"{label}: {info.st_size} bytes exceeds the {MAX_ARTIFACT} byte limit")
        data = file.read(MAX_ARTIFACT + 1)
    if len(data) != info.st_size:
        raise SystemExit(f"{label}: {path} changed while reading")
    return data


def tool(*args, data):
    # Archive member names must never become filesystem paths.
    fd = os.memfd_create("crow-verify")
    try:
        with open(fd, "wb", closefd=False) as file:
            file.write(data)
        try:
            return subprocess.run(
                [*args, f"/proc/self/fd/{fd}"], pass_fds=(fd,), env=env, stdin=subprocess.DEVNULL,
                capture_output=True, text=True, errors="replace", timeout=600,
            )
        except (OSError, subprocess.TimeoutExpired) as error:
            raise SystemExit(f"{args[0]} failed: {error}")
    finally:
        os.close(fd)


def checked(*args, data, label):
    result = tool(*args, data=data)
    if result.returncode:
        raise SystemExit(f"{label}: {args[0]} exited {result.returncode}\n{result.stdout}{result.stderr}")
    return result.stdout


def safe_name(name):
    parts = name.split("/")
    return name.isascii() and name.isprintable() and "\\" not in name and all(
        part not in ("", ".", "..") for part in parts
    )


def check_imports(label, data, names, allowed):
    unknown = set(names) - allowed
    if not names or unknown:
        raise SystemExit(f"{label}: missing or unreviewed imports {sorted(unknown)}")
    for marker in (b"CreateCoreWebView2Environment", b"webkit_web_view_", b"electron.asar", b"libcef.so"):
        if marker in data:
            raise SystemExit(f"{label}: found web runtime marker {marker!r}")


def elf(data, label, allowed):
    out = checked(
        "readelf", "-W", "--file-header", "--program-headers", "--dynamic", "--dyn-syms",
        data=data, label=label,
    )

    def field(name):
        match = re.search(rf"^\s*{name}:\s+(.+)$", out, re.M)
        if not match:
            raise SystemExit(f"{label}: readelf did not report {name}")
        return match.group(1).strip()

    aligns = [int(line.split()[-1], 16) for line in out.splitlines() if line.split()[:1] == ["LOAD"]]
    if not aligns:
        raise SystemExit(f"{label}: no LOAD segments")
    exports = set()
    symbols = r"^\s*\d+:\s+\S+\s+\S+\s+(\w+)\s+(\w+)\s+(\w+)\s+(\w+)\s+(\S+)"
    for kind, bind, visibility, index, name in re.findall(symbols, out, re.M):
        if index != "UND" and bind in ("GLOBAL", "WEAK") and visibility in ("DEFAULT", "PROTECTED"):
            exports.add(name.split("@")[0])
    interpreter = re.search(r"\[Requesting program interpreter: (.+?)\]", out)
    needed = list(dict.fromkeys(re.findall(r"\(NEEDED\)\s+Shared library: \[(.+?)\]", out)))
    check_imports(label, data, needed, allowed)
    return {
        "class": field("Class"),
        "machine": field("Machine"),
        "type": field("Type").split()[0],
        "load_align": min(aligns),
        "interpreter": interpreter.group(1) if interpreter else None,
        "needed": needed,
        "exports": exports,
    }


def jni_names():
    # Let the JDK handle JNI escaping and overloaded methods.
    source = java_root / "app/crossdraw/inkpreview/InkEngine.java"
    with tempfile.TemporaryDirectory() as directory:
        result = subprocess.run(
            ["javac", "-proc:none", "-classpath", directory, "-sourcepath", directory,
             "-d", directory, "-h", directory, source], env=env, capture_output=True, text=True,
        )
        if result.returncode:
            raise SystemExit(f"APK: cannot generate JNI headers for {source}\n{result.stderr}")
        names = set()
        for header in Path(directory).glob("*.h"):
            names.update(re.findall(r"JNICALL (Java_\w+)", header.read_text()))
        if not names:
            raise SystemExit(f"No native methods in {source}")
        return names


def open_zip(data, label, expected):
    # Reject prepended data: zipfile silently tolerates it.
    if data[:4] != b"PK\x03\x04":
        raise SystemExit(f"{label}: not a plain ZIP archive")
    archive = zipfile.ZipFile(BytesIO(data))
    infos = archive.infolist()
    if len(infos) > MAX_MEMBERS:
        raise SystemExit(f"{label}: {len(infos)} entries exceeds {MAX_MEMBERS}")
    counts = Counter(info.filename for info in infos)
    duplicates = sorted(name for name, count in counts.items() if count > 1)
    if duplicates:
        raise SystemExit(f"{label}: duplicate entries {duplicates}")
    for info in infos:
        if info.orig_filename != info.filename or not safe_name(info.filename):
            raise SystemExit(f"{label}: unsafe entry name {info.filename!r}")
        if stat.S_IFMT(info.external_attr >> 16) not in (0, stat.S_IFREG):
            raise SystemExit(f"{label}: non-regular entry {info.filename}")
        if info.flag_bits & 0x1:
            raise SystemExit(f"{label}: encrypted entry {info.filename}")
        if info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
            raise SystemExit(f"{label}: unexpected compression for {info.filename}")
    if sum(info.file_size for info in infos) > MAX_UNPACKED:
        raise SystemExit(f"{label}: unpacked size exceeds {MAX_UNPACKED}")
    if set(counts) != expected:
        raise SystemExit(
            f"{label}: missing {sorted(expected - set(counts))}, unexpected {sorted(set(counts) - expected)}"
        )
    if bad := archive.testzip():
        raise SystemExit(f"{label}: corrupt ZIP entry {bad}")
    return archive


def read_member(archive, name, label):
    info = archive.getinfo(name)
    if info.file_size > MAX_ARTIFACT:
        raise SystemExit(f"{label}: {name} declares {info.file_size} bytes")
    with archive.open(info) as file:
        return file.read(MAX_ARTIFACT + 1)


def verify_android(path):
    data = load(path, "APK")
    archive = open_zip(data, "APK", APK_MEMBERS)
    libraries = [f"lib/{abi}/libcrossdraw_android.so" for abi in ABIS]
    for name in ("resources.arsc", *libraries):
        # Compressed entries are skipped by the alignment check and cannot be mapped in place.
        if archive.getinfo(name).compress_type != zipfile.ZIP_STORED:
            raise SystemExit(f"APK: {name} must be stored uncompressed")

    result = tool("apksigner", "verify", "--verbose", "--print-certs", data=data)
    text = result.stdout + result.stderr
    if result.returncode or not re.search(r"^Verifies$", text, re.M):
        raise SystemExit(f"APK: signature does not verify\n{text}")
    schemes = dict(re.findall(r"^Verified using (v[\d.]+) scheme \(.*?\): (true|false)$", text, re.M))
    signers = re.findall(r"^Number of signers: (\d+)$", text, re.M)
    certificate = re.findall(r"^Signer #1 certificate SHA-256 digest: ([0-9a-f]{64})$", text, re.M)
    warnings = [line for line in text.splitlines() if line.startswith("WARNING")]
    if schemes.get("v2") != "true" or signers != ["1"] or len(certificate) != 1 or warnings:
        raise SystemExit(f"APK: expected one v2 signer without warnings\n{text}")

    if certificate[0] != expected_signer:
        raise SystemExit("APK: certificate differs from the expected preview signer")
    for name in sorted(entry for entry in APK_MEMBERS if entry.endswith(".dex")):
        dex = read_member(archive, name, "APK")
        for marker in (b"Landroid/webkit/WebView;", b"Landroidx/webkit/", b"Lcom/getcapacitor/"):
            if marker in dex:
                raise SystemExit(f"APK: {name} contains {marker!r}")

    checked("zipalign", "-c", "-P", "16", "4", data=data, label="APK 16 KiB alignment")

    badging = checked("aapt2", "dump", "badging", data=data, label="APK manifest")

    def one(pattern):
        found = re.findall(pattern, badging, re.M)
        if len(found) != 1:
            raise SystemExit(f"APK: expected exactly one match for {pattern!r} in aapt2 badging")
        return found[0]

    identity = {
        "package": one(r"^package: name='([^']*)'"),
        "label": one(r"^application-label:'([^']*)'$"),
        "activity": one(r"^launchable-activity: name='([^']*)'"),
        "min_sdk": one(r"^minSdkVersion:'([^']*)'$"),
        "target_sdk": one(r"^targetSdkVersion:'([^']*)'$"),
    }
    wrong = {key: value for key, value in identity.items() if APK_IDENTITY[key] != value}
    if wrong:
        raise SystemExit(f"APK: wrong identity {wrong}, expected {APK_IDENTITY}")
    abis = re.findall(r"'([^']*)'", one(r"^native-code: (.*)$"))
    if sorted(abis) != sorted(ABIS) or re.search(r"^alt-native-code:", badging, re.M):
        raise SystemExit(f"APK: native-code {abis}, expected {sorted(ABIS)}")
    identity.update(
        version_code=one(r"^package: .*\bversionCode='([^']*)'"),
        version_name=one(r"^package: .*\bversionName='([^']*)'"),
        debuggable=bool(re.search(r"^application-debuggable$", badging, re.M)),
    )
    if not identity["debuggable"]:
        raise SystemExit("APK: expected the debuggable preview variant")
    permissions = sorted(
        set(re.findall(r"^uses-permission(?:-sdk-23)?: name='([^']+)'", badging, re.M))
        | set(re.findall(r"^permission: (\S+)", badging, re.M))
    )
    if set(permissions) - ALLOWED_PERMISSIONS:
        raise SystemExit(f"APK: unexpected permissions {sorted(set(permissions) - ALLOWED_PERMISSIONS)}")

    expected_jni = jni_names()
    native_receipts = {}
    for abi, machine in ABIS.items():
        name = f"lib/{abi}/libcrossdraw_android.so"
        blob = read_member(archive, name, "APK")
        info = elf(blob, f"APK {name}", ANDROID_LIBS)
        if (info["class"], info["machine"], info["type"]) != ("ELF64", machine, "DYN"):
            raise SystemExit(f"APK: {name} is {info['class']} {info['machine']} {info['type']}")
        if info["load_align"] < MIN_LOAD_ALIGN:
            raise SystemExit(f"APK: {name} LOAD alignment {info['load_align']:#x} below 16 KiB")
        exported = {symbol for symbol in info["exports"] if symbol.startswith("Java_")}
        if exported != expected_jni:
            raise SystemExit(
                f"APK: {name} JNI exports differ from current Java. "
                f"Missing {sorted(expected_jni - exported)}, extra {sorted(exported - expected_jni)}"
            )
        native_receipts[abi] = {
            "sha256": sha256(blob).hexdigest(),
            "size": len(blob),
            "machine": machine,
            "load_align": f"{info['load_align']:#x}",
            "dependencies": info["needed"],
            "jni_exports": len(exported),
            "jni_onload": "JNI_OnLoad" in info["exports"],
        }

    return {
        "file": Path(path).name,
        "sha256": sha256(data).hexdigest(),
        "size": len(data),
        "identity": identity,
        "architectures": {abi: ABIS[abi] for abi in ABIS},
        "signature": {
            "schemes": sorted(scheme for scheme, ok in schemes.items() if ok == "true"),
            "signers": 1,
            "certificate_sha256": certificate[0],
        },
        "alignment": "zipalign -c -P 16 4",
        "permissions": permissions,
        "native": native_receipts,
        "imports_and_runtime_markers_checked": True,
    }


def verify_linux(path):
    label = "Linux archive"
    data = load(path, label)
    if data[:2] != b"\x1f\x8b":
        raise SystemExit(f"{label}: not gzip")
    # Bounded decompression: tarfile's own streaming mode would trust the gzip stream size.
    with gzip.GzipFile(fileobj=BytesIO(data)) as stream:
        raw = stream.read(MAX_UNPACKED + 1)
    if len(raw) > MAX_UNPACKED:
        raise SystemExit(f"{label}: unpacked size exceeds {MAX_UNPACKED}")

    expected = {name: (mode, content) for name, mode, content in LINUX_MEMBERS}
    receipt = dependencies = None
    with tarfile.open(fileobj=BytesIO(raw), mode="r:") as archive:
        members = []
        for member in archive:
            members.append(member)
            if len(members) > MAX_MEMBERS:
                raise SystemExit(f"{label}: more than {MAX_MEMBERS} entries")
        if any(raw[archive.offset:]):
            raise SystemExit(f"{label}: trailing data after tar entries")
        names = [member.name for member in members]
        duplicates = sorted(name for name, count in Counter(names).items() if count > 1)
        if duplicates:
            raise SystemExit(f"{label}: duplicate entries {duplicates}")
        for member in members:
            if not safe_name(member.name):
                raise SystemExit(f"{label}: unsafe entry name {member.name!r}")
            if member.issym() or member.islnk():
                raise SystemExit(f"{label}: link entry {member.name} -> {member.linkname}")
        if set(names) != set(expected):
            raise SystemExit(
                f"{label}: missing {sorted(set(expected) - set(names))}, "
                f"unexpected {sorted(set(names) - set(expected))}"
            )
        if names != [name for name, _, _ in LINUX_MEMBERS]:
            raise SystemExit(f"{label}: entries are not in reproducible sorted order: {names}")

        for member in members:
            mode, content = expected[member.name]
            kind_ok = member.isdir() if content is None else member.type in (tarfile.REGTYPE, tarfile.AREGTYPE)
            if member.sparse is not None or member.size > MAX_ARTIFACT:
                raise SystemExit(f"{label}: sparse or oversized entry {member.name}")
            if not kind_ok:
                raise SystemExit(f"{label}: {member.name} has unexpected type {member.type!r}")
            if (member.mode, member.uid, member.gid, member.mtime) != (mode, 0, 0, 0):
                raise SystemExit(
                    f"{label}: {member.name} has mode {member.mode:o} owner {member.uid}/{member.gid} "
                    f"mtime {member.mtime}, expected {mode:o} 0/0 0"
                )
            if content is None:
                continue
            blob = archive.extractfile(member).read()
            if isinstance(content, Path):
                if blob != content.read_bytes():
                    raise SystemExit(f"{label}: {member.name} differs from {content}")
                continue
            info = elf(blob, f"{label} {member.name}", LINUX_LIBS)
            machine = (info["class"], info["machine"])
            if machine != ("ELF64", "Advanced Micro Devices X86-64") or info["type"] not in ("DYN", "EXEC"):
                raise SystemExit(f"{label}: {member.name} is {info['class']} {info['machine']} {info['type']}")
            receipt = {
                "name": member.name,
                "sha256": sha256(blob).hexdigest(),
                "size": len(blob),
                "type": info["type"],
                "interpreter": info["interpreter"],
            }
            dependencies = info["needed"]

    return {
        "file": Path(path).name,
        "sha256": sha256(data).hexdigest(),
        "size": len(data),
        "identity": {"app_id": APP_ID, "root": LINUX_ROOT, "desktop_files": "match desktop/"},
        "architecture": "x86-64",
        "binary": receipt,
        "dependencies": dependencies,
        "imports_and_runtime_markers_checked": True,
    }


def verify_windows(path):
    label = "Windows archive"
    data = load(path, label)
    archive = open_zip(data, label, {WINDOWS_EXE})
    exe = read_member(archive, WINDOWS_EXE, label)
    if exe[:2] != b"MZ":
        raise SystemExit(f"{label}: {WINDOWS_EXE} is not a PE file")
    out = checked("objdump", "-p", data=exe, label=f"{label} {WINDOWS_EXE}")
    file_format = re.search(r"file format (\S+)", out)
    magic = re.search(r"^Magic\s+(\w+)", out, re.M)
    subsystem = re.search(r"^Subsystem\s+\w+\s+\((.+)\)", out, re.M)
    found = tuple(match.group(1) if match else None for match in (file_format, magic, subsystem))
    if found != ("pei-x86-64", "020b", "Windows GUI"):
        raise SystemExit(f"{label}: {WINDOWS_EXE} is {found}, expected PE32+ x86-64 Windows GUI")
    dependencies = list(dict.fromkeys(name.strip() for name in re.findall(r"^\s*DLL Name: (.+)$", out, re.M)))
    if not dependencies:
        raise SystemExit(f"{label}: objdump reported no imports")
    check_imports(label, exe, [name.lower() for name in dependencies], WINDOWS_LIBS)
    # Only the mask dialog's keyboard handlers need common controls.
    for block in re.split(r"^\s*DLL Name: ", out, flags=re.M)[1:]:
        table = block.split("\n\n", 1)[0].splitlines()
        if table[0].strip().lower() == "comctl32.dll":
            symbols = [row.split()[-1] for row in table[2:] if row.strip()]
            if sorted(symbols) != ["DefSubclassProc", "RemoveWindowSubclass", "SetWindowSubclass"]:
                raise SystemExit(f"{label}: unexpected common control imports {symbols}")
    return {
        "file": Path(path).name,
        "sha256": sha256(data).hexdigest(),
        "size": len(data),
        "identity": {"executable": WINDOWS_EXE, "format": "PE32+", "subsystem": "Windows GUI"},
        "architecture": "x86-64",
        "binary": {"name": WINDOWS_EXE, "sha256": sha256(exe).hexdigest(), "size": len(exe)},
        "dependencies": dependencies,
        "imports_and_runtime_markers_checked": True,
    }


expected_signer = os.environ.get("CROSSDRAW_PREVIEW_CERT_SHA256", "").lower()
if not re.fullmatch("[0-9a-f]{64}", expected_signer):
    raise SystemExit("Set CROSSDRAW_PREVIEW_CERT_SHA256 to the trusted preview signer SHA-256 digest")
if len(sys.argv) != 4:
    raise SystemExit(f"usage: {sys.argv[0]} <apk> <linux.tar.gz> <windows.zip>")

receipts = {}
for key, verify, path in (
    ("android", verify_android, sys.argv[1]),
    ("linux", verify_linux, sys.argv[2]),
    ("windows", verify_windows, sys.argv[3]),
):
    try:
        receipts[key] = verify(path)
    except (OSError, EOFError, zlib.error, zipfile.BadZipFile, tarfile.TarError) as error:
        raise SystemExit(f"{key}: unreadable artifact {path}: {error}")

print(json.dumps(receipts, indent=2))
