"""Build the unsigned per-user Crossdraw Ink Preview MSI.

From an x64 Visual Studio developer prompt, build the database helper once
with cl /W4 /O2 mkdb.c msi.lib and cl /W4 /O2 /LD guard.c msi.lib.
Keep guard.dll beside mkdb.exe. Package an already verified preview binary
with Python 3.11 or later.

    python package.py --exe path/to/crossdraw-windows.exe --version 0.1.1 --previous-version 0.1.0 --builder mkdb.exe --output preview.msi

Each new executable needs a higher three-part version. Omit --previous-version
for the first package. Save open drawings and close the app before upgrading
or uninstalling. Run the newer MSI as the same user to upgrade.
To roll back, uninstall the preview and run the previous MSI. Windows
Installer owns installation and removal. Updates are manual.
This script does not sign, install or publish the result.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import tempfile
import uuid
from pathlib import Path

from cabinet import write_cab

PRODUCT_NAME = "Crossdraw Ink Preview"
MANUFACTURER = "Crossdraw"
UPGRADE_CODE = "{4F6C2B1E-9A3D-4E87-B5C2-71D0E8A94F36}"
COMPONENT_GUID = "{A82E5D17-3C64-4B9F-8E21-D59F0B7C4A63}"
PROG_ID = "Crossdraw.InkPreview.1"
EXE_NAME = "crossdraw-windows.exe"
FILE_ID = "AppExe"
CABINET = "app.cab"
PACKAGE = "package.msi"

SCHEMA = {
    "Binary": "*Name:s72 Data:v0",
    "Property": "*Property:s72 Value:l0",
    "Directory": "*Directory:s72 Directory_Parent:S72 DefaultDir:l255",
    "Feature": "*Feature:s38 Feature_Parent:S38 Title:L64 Description:L255 Display:I2 Level:i2 Directory_:S72 Attributes:i2",
    "Component": "*Component:s72 ComponentId:S38 Directory_:s72 Attributes:i2 Condition:S255 KeyPath:S72",
    "FeatureComponents": "*Feature_:s38 *Component_:s72",
    "File": "*File:s72 Component_:s72 FileName:l255 FileSize:i4 Version:S72 Language:S20 Attributes:I2 Sequence:i2",
    "Media": "*DiskId:i2 LastSequence:i2 DiskPrompt:L64 Cabinet:S255 VolumeLabel:S32 Source:S72",
    "Registry": "*Registry:s72 Root:i2 Key:l255 Name:L255 Value:L0 Component_:s72",
    "Shortcut": "*Shortcut:s72 Directory_:s72 Name:l128 Component_:s72 Target:s72 Arguments:S255 Description:L255 Hotkey:I2 Icon_:S72 IconIndex:I2 ShowCmd:I2 WkDir:S72 DisplayResourceDLL:S255 DisplayResourceId:I2 DescriptionResourceDLL:S255 DescriptionResourceId:I2",
    "RemoveFile": "*FileKey:s72 Component_:s72 FileName:L255 DirProperty:s72 InstallMode:i2",
    "Upgrade": "*UpgradeCode:s38 *VersionMin:S20 *VersionMax:S20 *Language:S255 *Attributes:i4 Remove:S255 ActionProperty:s72",
    "CustomAction": "*Action:s72 Type:i2 Source:S72 Target:S255 ExtendedType:I4",
    "AppSearch": "*Property:s72 *Signature_:s72",
    "RegLocator": "*Signature_:s72 Root:i2 Key:s255 Name:S255 Type:I2",
    "LaunchCondition": "*Condition:s255 Description:l255",
    "InstallUISequence": "*Action:s72 Condition:S255 Sequence:I2",
    "InstallExecuteSequence": "*Action:s72 Condition:S255 Sequence:I2",
}

HKCU = 1
COMPONENT_ATTRIBUTES = 0x4 | 0x100
FEATURE_ATTRIBUTES = 0x8 | 0x10
FILE_VITAL = 0x200
UPGRADE_MIGRATE_FEATURES = 0x1
UPGRADE_ONLY_DETECT = 0x2
REMOVE_ON_UNINSTALL = 2

COMMON_SEQUENCE = [
    ("FindRelatedProducts", None, 25),
    ("LaunchConditions", None, 100),
    ("ValidateProductID", None, 700),
    ("CostInitialize", None, 800),
    ("FileCost", None, 900),
    ("CostFinalize", None, 1000),
    ("MigrateFeatureStates", None, 1200),
]

EXECUTE_SEQUENCE = COMMON_SEQUENCE + [
    ("InstallValidate", None, 1400),
    # InstallValidate resolves full removal. Refuse before the transaction
    # starts and leave retirement during a major upgrade to the new version.
    ("CheckCurrent", 'Installed AND REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE', 1450),
    ("InstallInitialize", None, 1500),
    ("ProcessComponents", None, 1600),
    ("UnpublishFeatures", None, 1800),
    ("RemoveRegistryValues", None, 2600),
    ("RemoveShortcuts", None, 3200),
    ("RemoveFiles", None, 3500),
    ("InstallFiles", None, 4000),
    # Check the new media before removing the old product. Publish the
    # replacement after removal so the upgrade registration remains valid.
    ("InstallExecute", "OLDERVERSIONBEINGUPGRADED", 4200),
    ("RemoveExistingProducts", "OLDERVERSIONBEINGUPGRADED", 4300),
    ("CreateShortcuts", None, 4500),
    ("WriteRegistryValues", None, 5000),
    ("RegisterUser", None, 6000),
    ("RegisterProduct", None, 6100),
    ("PublishFeatures", None, 6300),
    ("PublishProduct", None, 6400),
    ("InstallFinalize", None, 6600),
]

UI_SEQUENCE = COMMON_SEQUENCE + [("ExecuteAction", None, 1300)]


class PackageError(Exception):
    pass


def normalize_version(text: str) -> str:
    match = re.fullmatch(r"(\d{1,3})\.(\d{1,3})\.(\d{1,5})", text, re.ASCII)
    if not match:
        raise PackageError("--version must be MAJOR.MINOR.BUILD")
    major, minor, build = map(int, match.groups())
    if major > 255 or minor > 255 or build > 65535:
        raise PackageError("--version exceeds Windows Installer limits 255.255.65535")
    return f"{major}.{minor}.{build}"


def guid(value: uuid.UUID) -> str:
    return "{" + str(value).upper() + "}"


def product_code(version: str) -> str:
    return guid(uuid.uuid5(uuid.UUID(UPGRADE_CODE), f"ProductCode:{version}"))


def require_x64_pe(data: bytes, *, dll: bool = False) -> None:
    offset = int.from_bytes(data[0x3C:0x40], "little")
    header = data[offset:offset + 94]
    if (
        data[:2] != b"MZ"
        or offset < 64
        or len(header) < 94
        or header[:6] != b"PE\0\0\x64\x86"
        or header[24:26] != b"\x0b\x02"
        or (not dll and header[92:94] != b"\x02\0")
        or int.from_bytes(header[22:24], "little") & 0x2002 != (0x2002 if dll else 2)
    ):
        if dll:
            raise PackageError("guard.dll must be an x64 (PE32+) Windows DLL")
        raise PackageError("--exe must be an x64 (PE32+) Windows GUI executable")


def version_folder(version: str) -> str:
    major, minor, build = map(int, version.split("."))
    return f"{major:02X}{minor:02X}{build:04X}|{version}"


def tables(version: str, exe_size: int, previous: str | None = None) -> dict[str, list[tuple]]:
    # A running previous executable may stay locked until reboot. Keep the
    # new binary independently addressable by its shortcut and shell command.
    binary_guid = guid(uuid.uuid5(uuid.UUID(UPGRADE_CODE), f"Binary:{version}"))
    rows = {
        "Binary": [("InkGuard", "InkGuard")],
        "CustomAction": [("CheckCurrent", 1, "InkGuard", "CheckCurrent", None)],
        "Property": [
            ("ProductCode", product_code(version)),
            ("ProductName", PRODUCT_NAME),
            ("ProductVersion", version),
            ("ProductLanguage", "1033"),
            ("Manufacturer", MANUFACTURER),
            ("UpgradeCode", UPGRADE_CODE),
            ("SecureCustomProperties", "NEWERVERSIONDETECTED;OLDERVERSIONBEINGUPGRADED"),
            ("MSIRESTARTMANAGERCONTROL", "DisableShutdown"),
            ("REBOOT", "ReallySuppress"),
            ("ARPNOMODIFY", "1"),
            ("ARPCOMMENTS", "Unsigned internal preview build"),
        ],
        "Directory": [
            ("TARGETDIR", None, "SourceDir"),
            ("ProgramMenuFolder", "TARGETDIR", "."),
            ("LocalAppDataFolder", "TARGETDIR", "."),
            ("ProgramsDir", "LocalAppDataFolder", "Programs"),
            ("AppDir", "ProgramsDir", f"CRSDINKP|{PRODUCT_NAME}"),
            ("BinaryDir", "AppDir", version_folder(version)),
        ],
        "Feature": [("Main", None, PRODUCT_NAME, None, 0, 1, None, FEATURE_ATTRIBUTES)],
        "Component": [
            ("App", COMPONENT_GUID, "AppDir", COMPONENT_ATTRIBUTES, None, "AppKeyPath"),
            ("Binary", binary_guid, "BinaryDir", COMPONENT_ATTRIBUTES, None, "BinaryKeyPath"),
        ],
        "FeatureComponents": [("Main", "App"), ("Main", "Binary")],
        "File": [(FILE_ID, "Binary", f"CROSSDRW.EXE|{EXE_NAME}", exe_size, None, None, FILE_VITAL, 1)],
        "Media": [(1, 1, None, f"#{CABINET}", None, None)],
        "Registry": [
            ("AppKeyPath", HKCU, r"Software\Crossdraw\Ink Preview", "InstallDir", "[AppDir]", "App"),
            ("BinaryKeyPath", HKCU, r"Software\Crossdraw\Ink Preview", f"Binary-{version}", "[BinaryDir]", "Binary"),
            ("ProgId", HKCU, rf"Software\Classes\{PROG_ID}", None, PRODUCT_NAME, "App"),
            ("ProgIdOpen", HKCU, rf"Software\Classes\{PROG_ID}\shell\open\command", None, f'"[#{FILE_ID}]" "%1"', "App"),
            ("CrowOpenWith", HKCU, r"Software\Classes\.crow\OpenWithProgids", PROG_ID, None, "App"),
        ],
        "Shortcut": [
            ("StartMenu", "ProgramMenuFolder", f"CRSDINKP|{PRODUCT_NAME}", "App", f"[#{FILE_ID}]",
             None, PRODUCT_NAME, None, None, None, 1, "BinaryDir", None, None, None, None),
        ],
        "RemoveFile": [
            ("BinaryDirIfEmpty", "Binary", None, "BinaryDir", REMOVE_ON_UNINSTALL),
            ("AppDirIfEmpty", "App", None, "AppDir", REMOVE_ON_UNINSTALL),
        ],
        "Upgrade": [
            (UPGRADE_CODE, None, version, None, UPGRADE_MIGRATE_FEATURES, None, "OLDERVERSIONBEINGUPGRADED"),
            (UPGRADE_CODE, version, None, None, UPGRADE_ONLY_DETECT, None, "NEWERVERSIONDETECTED"),
        ],
        "LaunchCondition": [
            ("Installed OR NOT NEWERVERSIONDETECTED",
             f"A newer {PRODUCT_NAME} is already installed. Uninstall it first to return to this version."),
            ("NOT ALLUSERS", f"{PRODUCT_NAME} installs for the current user only."),
        ],
        "InstallUISequence": UI_SEQUENCE,
        "InstallExecuteSequence": EXECUTE_SEQUENCE,
    }
    if previous is not None:
        previous = normalize_version(previous)
        if tuple(map(int, previous.split("."))) >= tuple(map(int, version.split("."))):
            raise PackageError("--previous-version must precede --version")
        # Retry removal on uninstall when a running copy kept the prior EXE
        # locked. A clean install must never claim a matching path it found.
        prior = product_code(previous)
        condition = f'OLDERVERSIONBEINGUPGRADED = "{prior}"'
        condition += f' OR (Installed AND RETIREDPRODUCT = "{prior}")'
        rows["AppSearch"] = [("RETIREDPRODUCT", "PriorMarker")]
        rows["RegLocator"] = [("PriorMarker", HKCU, r"Software\Crossdraw\Ink Preview", f"Retired-{previous}", 0x12)]
        for sequence in ("InstallExecuteSequence", "InstallUISequence"):
            rows[sequence] = [*rows[sequence], ("AppSearch", None, 50)]
        # Failed install rollback can also invoke RemoveFiles. Only resolve
        # the prior directory on an actual uninstall of this product.
        rows["CustomAction"].append(("AllowRetiredRemoval", 51, "RetiredFolder", "[PriorDir]", None))
        rows["CustomAction"].append(("CheckRetired", 1, "InkGuard", "CheckRetired", None))
        rows["InstallExecuteSequence"].append((
            "CheckRetired", f'Installed AND REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE AND RETIREDPRODUCT="{prior}"', 1460
        ))
        rows["InstallExecuteSequence"].append(
            ("AllowRetiredRemoval", f'Installed AND REMOVE="ALL" AND RETIREDPRODUCT="{prior}"', 3400)
        )
        marker = guid(uuid.uuid5(uuid.UUID(UPGRADE_CODE), f"Retired:{previous}"))
        rows["Directory"].append(("PriorDir", "AppDir", version_folder(previous)))
        rows["Component"].append(("Retired", marker, "PriorDir", COMPONENT_ATTRIBUTES, condition, "RetiredKeyPath"))
        rows["FeatureComponents"].append(("Main", "Retired"))
        rows["Registry"].append(("RetiredKeyPath", HKCU, r"Software\Crossdraw\Ink Preview", f"Retired-{previous}", prior, "Retired"))
        rows["RemoveFile"].extend([
            ("PriorExe", "Retired", f"CROSSDRW.EXE|{EXE_NAME}", "RetiredFolder", REMOVE_ON_UNINSTALL),
            ("PriorDirIfEmpty", "Retired", None, "RetiredFolder", REMOVE_ON_UNINSTALL),
        ])
    return rows


def render_idt(table: str, rows: list[tuple]) -> str:
    fields = SCHEMA[table].split()
    columns = [field.lstrip("*").split(":") for field in fields]
    keys = [name for (name, _), field in zip(columns, fields) if field.startswith("*")]
    lines = ["\t".join(name for name, _ in columns), "\t".join(kind for _, kind in columns), "\t".join([table, *keys])]
    for row in rows:
        if len(row) != len(columns):
            raise PackageError(f"{table}: expected {len(columns)} fields, got {len(row)}")
        cells = []
        for (name, kind), value in zip(columns, row):
            text = "" if value is None else str(value)
            width = int(kind[1:])
            if not text and kind[0].islower():
                raise PackageError(f"{table}.{name} must not be null")
            if kind[0] in "iI" and text and not re.fullmatch(r"-?\d+", text):
                raise PackageError(f"{table}.{name} must be an integer")
            if kind[0] in "sSlL" and width and len(text) > width:
                raise PackageError(f"{table}.{name} exceeds {width} characters")
            if not text.isascii() or any(c in text for c in "\t\r\n"):
                raise PackageError(f"{table}.{name} contains unsupported characters")
            cells.append(text)
        lines.append("\t".join(cells))
    return "\r\n".join(lines) + "\r\n"


def builder_command(builder: Path, wine: str | None) -> list[str]:
    builder = Path(builder).resolve()
    if not builder.is_file():
        raise PackageError(f"builder not found: {builder}")
    if wine is None:
        if os.name != "nt":
            raise PackageError("--wine is required on non-Windows hosts")
        return [str(builder)]
    if os.name == "nt":
        raise PackageError("--wine is only for non-Windows hosts")
    wine_path = shutil.which(wine)
    if not wine_path:
        raise PackageError(f"wine not found: {wine}")
    return [wine_path, str(builder)]


def verify_table(table: str, expected: str, exported: str) -> None:
    # Windows Installer returns records in database order, independent of import order.
    source, stored = expected.splitlines(), exported.splitlines()
    if source[:3] != stored[:3] or sorted(source[3:]) != sorted(stored[3:]):
        raise PackageError(f"Installer table {table} changed during readback")


def build(exe: Path, version: str, builder: Path, output: Path,
          wine: str | None = None, previous: str | None = None) -> tuple[str, str]:
    version = normalize_version(version)
    exe, output = Path(exe), Path(output).absolute()
    if output.suffix.lower() != ".msi":
        raise PackageError("--output must end in .msi")
    if output.exists() or output.is_symlink():
        raise PackageError(f"{output} already exists — choose a fresh .msi target")
    if not output.parent.is_dir():
        raise PackageError(f"output directory does not exist: {output.parent}")
    if exe.name.lower() != EXE_NAME or not exe.is_file():
        raise PackageError(f"--exe must be an existing {EXE_NAME}")
    payload = exe.read_bytes()
    require_x64_pe(payload)
    command = builder_command(builder, wine)
    package_code = guid(uuid.uuid4())

    with tempfile.TemporaryDirectory(dir=output.parent, prefix="crossdraw-msi-") as scratch:
        work = Path(scratch)
        write_cab(work / CABINET, FILE_ID, payload)
        check = work / "check"
        check.mkdir()
        guard = Path(builder).resolve().with_name("guard.dll").read_bytes()
        require_x64_pe(guard, dll=True)
        (work / "Binary").mkdir()
        (work / "Binary" / "InkGuard").write_bytes(guard)
        contents = tables(version, len(payload), previous)
        for table, rows in contents.items():
            (work / f"{table}.idt").write_text(render_idt(table, rows), encoding="ascii", newline="")
        names = [f"{table}.idt" for table in contents]
        subprocess.run([*command, PACKAGE, package_code, *names], check=True, cwd=work)
        for table, rows in contents.items():
            exported = (check / f"{table}.idt").read_text(encoding="ascii")
            verify_table(table, render_idt(table, rows), exported)
        if (check / "Binary" / "InkGuard").read_bytes() != guard:
            raise PackageError("Uninstall check changed during readback")
        # Publish the completed file in one step. Only Windows rename refuses
        # an existing destination if another build won the race.
        if os.name == "nt":
            os.rename(work / PACKAGE, output)
        else:
            os.link(work / PACKAGE, output)

    return product_code(version), package_code


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--exe", required=True, type=Path)
    parser.add_argument("--version", required=True)
    parser.add_argument("--previous-version", help="prior preview release to retire during upgrade")
    parser.add_argument("--builder", required=True, type=Path)
    parser.add_argument("--wine")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args(argv)
    try:
        codes = build(args.exe, args.version, args.builder, args.output, args.wine, args.previous_version)
    except (PackageError, OSError, subprocess.CalledProcessError) as exc:
        parser.exit(1, f"error: {exc}\n")
    print(f"{args.output.absolute()} ProductCode={codes[0]} PackageCode={codes[1]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
