import tempfile
import unittest
from pathlib import Path

import package


class PreviewInstaller(unittest.TestCase):
    def test_identity_uses_the_effective_installer_version(self):
        self.assertEqual(package.normalize_version("001.002.00003"), "1.2.3")
        self.assertEqual(package.normalize_version("255.255.65535"), "255.255.65535")
        for value in ["256.1.1", "1.256.1", "1.1.65536", "1.2", "1.2.3.4", "1.2.3-rc", "1.2.٣"]:
            with self.subTest(value=value), self.assertRaises(package.PackageError):
                package.normalize_version(value)

    def test_upgrade_keeps_the_user_registration_and_replaces_the_binary(self):
        prior = package.tables("0.1.0", 100)
        update = package.tables("0.1.1", 200)
        old = dict(prior["Property"])
        new = dict(update["Property"])
        self.assertEqual(old["UpgradeCode"], new["UpgradeCode"])
        self.assertNotEqual(old["ProductCode"], new["ProductCode"])
        self.assertEqual(prior["Shortcut"], update["Shortcut"])
        self.assertNotIn("ALLUSERS", new)
        self.assertIn("NOT ALLUSERS", dict(update["LaunchCondition"]))
        self.assertEqual({row[1] for row in update["Registry"]}, {1})
        for _, _, key, name, *_ in update["Registry"]:
            if key.startswith(r"Software\Classes\.crow"):
                self.assertEqual((key, name), (r"Software\Classes\.crow\OpenWithProgids", package.PROG_ID))
        identities = [{row[0]: row[1] for row in t["Component"]} for t in (prior, update)]
        self.assertEqual(identities[0]["App"], identities[1]["App"])
        self.assertNotEqual(identities[0]["Binary"], identities[1]["Binary"])
        for table in [prior, update]:
            self.assertTrue(all(row[2] is None for row in table["RemoveFile"]))
            actions = {key: order for key, _, order in table["InstallExecuteSequence"]}
            self.assertLess(actions["InstallFiles"], actions["InstallExecute"])
            self.assertLess(actions["InstallExecute"], actions["RemoveExistingProducts"])
            self.assertLess(actions["RemoveExistingProducts"], actions["PublishProduct"])

    def test_delayed_removal_only_targets_an_upgraded_application(self):
        previous = "0.1.0"
        rows = package.tables("0.1.1", 200, previous)
        cleanup = [record for record in rows["RemoveFile"] if record[2] is not None]
        self.assertEqual(len(cleanup), 1)
        _, component, filename, folder, mode = cleanup[0]
        self.assertEqual(filename.split("|")[1], package.EXE_NAME)
        self.assertEqual(mode, 2)
        condition = next(row[4] for row in rows["Component"] if row[0] == component)
        prior = package.product_code(previous)
        self.assertEqual(condition, f'OLDERVERSIONBEINGUPGRADED = "{prior}" OR (Installed AND RETIREDPRODUCT = "{prior}")')
        action, kind, target, value, _ = next(row for row in rows["CustomAction"] if row[0] == "AllowRetiredRemoval")
        self.assertEqual((kind, target, value), (51, folder, "[PriorDir]"))
        guard = next(row[1] for row in rows["InstallExecuteSequence"] if row[0] == action)
        self.assertEqual(guard, f'Installed AND REMOVE="ALL" AND RETIREDPRODUCT="{prior}"')
        directories = {row[0]: row[2] for row in rows["Directory"]}
        self.assertEqual(directories["PriorDir"], package.version_folder(previous))
        for invalid in ["0.1.1", "0.2.0", "../0"]:
            with self.subTest(invalid=invalid), self.assertRaises(package.PackageError):
                package.tables("0.1.1", 200, invalid)

    def test_manual_removal_checks_only_current_and_owned_previous_images(self):
        prior = package.product_code("0.1.0")
        manual = 'Installed AND REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE'
        for previous in (None, "0.1.0"):
            with self.subTest(previous=previous):
                rows = package.tables("0.1.1", 200, previous)
                self.assertEqual(rows["Binary"], [("InkGuard", "InkGuard")])
                expected = {"CheckCurrent": manual}
                if previous:
                    expected["CheckRetired"] = manual + f' AND RETIREDPRODUCT="{prior}"'
                actions = {r[0]: r[1:] for r in rows["CustomAction"] if r[1] != 51}
                self.assertEqual(actions, {a: (1, "InkGuard", a, None) for a in expected})
                sequence = {a: (condition, order) for a, condition, order in rows["InstallExecuteSequence"]}
                for action, condition in expected.items():
                    self.assertEqual(sequence[action][0], condition)
                    self.assertLess(sequence["InstallValidate"][1], sequence[action][1])
                    self.assertLess(sequence[action][1], sequence["InstallInitialize"][1])

    def test_readback_requires_exact_table_schema_and_all_records(self):
        source = package.render_idt("Property", package.tables("0.1.2", 100)["Property"])
        lines = source.splitlines()
        reordered = "\n".join([*lines[:3], *reversed(lines[3:])])
        package.verify_table("Property", source, reordered)
        for changed in [lines[1:], lines[:-1], [*lines, lines[-1]], [*lines[:3], "ProductCode\tchanged", *lines[4:]]]:
            with self.subTest(changed=changed), self.assertRaises(package.PackageError):
                package.verify_table("Property", source, "\n".join(changed))

    def test_bad_input_never_publishes_or_overwrites_an_installer(self):
        with tempfile.TemporaryDirectory() as scratch:
            exe = Path(scratch) / package.EXE_NAME
            exe.write_bytes(b"MZ")
            output = exe.with_suffix(".msi")
            with self.assertRaisesRegex(package.PackageError, "x64"):
                package.build(exe, "0.1.1", exe, output)
            self.assertFalse(output.exists())
            original = b"retained preview"
            output.write_bytes(original)
            with self.assertRaisesRegex(package.PackageError, "already exists"):
                package.build(exe, "0.1.1", exe, output)
            self.assertEqual(output.read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
