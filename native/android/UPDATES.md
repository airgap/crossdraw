# Android preview updates

The local preview uses `app.crossdraw.inkpreview` and a debug signing key. It supports Android 8.0 and later on arm64-v8a and x86_64. The Capacitor app uses `com.crossdraw.app`. Android keeps these profiles separate even when their test certificates match.

## Before changing the installed APK

1. Save each open drawing with **Save Copy** (Ctrl+Shift+S) to a new file outside the app. Keep the previous copy. Use an empty destination that allows seeking, file locking and readback. Verify each copy by reopening it. A project copy carries the artwork. Preserve presets and shortcut choices separately. History in the private recovery slots may be unavailable after a downgrade.
2. For Capacitor, use **Local recovery drafts** to export the copies you select. Keep the original app installed while validating the exports. Only open supported projects in the preview. Leave unsupported files in the original editor.
3. Keep the original signed APK and its trusted checksum. Never uninstall, clear storage or switch signing keys to work around an update error. The private save, recovery slots and preferences are excluded from backup and device transfer.

## Verify a candidate

The local build operator controls the test signing key on the build machine. Keep using the same debug key for this preview series. Gradle can generate a different key on a fresh machine. Obtain the expected SHA-256 certificate digest separately from the candidate. A matching certificate alone cannot establish who controls a production key. No production signer, store identity or update administrator is designated by this preview.

Use Python 3 and Android SDK Build Tools 36.0.0 on PATH. Export `CROSSDRAW_PREVIEW_CERT_SHA256` as the trusted 64-digit hexadecimal fingerprint. From the checkout root, run both checks with the actual previously installed APK and the proposed new build.

```sh
python3 native/android/verify-update.py previous.apk candidate.apk
python3 native/verify-artifacts.py candidate.apk linux.tar.gz windows.zip
```

The first command requires two debuggable native previews signed by the trusted key and a strictly higher version code. The second checks the candidate package, ABI, permissions and JNI exports against its source tree alongside the two desktop packages. Record the APK hashes and versions. Match the previous hash to the APK installed on the test profile. Check the candidate hash again before installing. Increase the version code in build.gradle before each new update. Reject same-version replacements even if Android permits them.

## Pilot and rollback

Use a disposable test profile. Start offline with synthetic projects, saved settings and recovery history. Upgrade in place. Confirm the application UID, installed hash, cold recovery, Undo and Redo, and reopening of a fresh Save Copy. Compare artwork and both private draft generations before and after replacement. Confirm an ordinary version downgrade is rejected. A higher version code does not ensure data compatibility. Stop if any mismatch occurs.

When a draft requires a newer reader, retain the newer installation. CROWDR08 stores raster cels, including those in history. Older readers can also reject new preset names or settings layouts. If recovery is unavailable, stop editing, leave private data intact and restore a compatible build. To use an earlier preview, use a separate test profile with a pre-upgrade project copy. An authorized adb session can read private data from a debuggable app. Rehearse an explicit debug downgrade only on a disposable emulator with verified backups. For deployed builds, prepare a higher-version corrective update that can read the newer data.

Before distribution the release owner must confirm control of the app signing key and upload credentials, record the authorized updater and previous distributed version, test the real signed upgrade and corrective update on supported hardware, and approve the staged rollout and stop criteria. Local preview checks do not authorize distribution.
