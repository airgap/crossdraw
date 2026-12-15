package app.crossdraw.inkpreview;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

final class SettingsProbe {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    static void run(Path scratch) throws IOException {
        File dir = Files.createTempDirectory(scratch, "tools-").toFile();
        ToolSettings state = new ToolSettings(dir);
        check(state.size() == 0 && state.keys().equals("zZy"), "Incorrect initial shortcuts");
        for (String keys : new String[]{"", "sZy", "oZy", "ZZy", "xyz", "vVy", "cCy", "aZy", "KZy"}) {
            try {
                state.setKeys(keys);
                throw new AssertionError("Invalid mapping accepted " + keys);
            } catch (IOException expected) {
                check(state.keys().equals("zZy"), "Bad keys changed shortcuts");
            }
        }
        check(!ToolSettings.validName(" \u3000") && !ToolSettings.validName("name\nline")
            && !ToolSettings.validName("1234567890123456789012345678901234567890123456789"),
            "Invalid brush name accepted");
        check(state.setViewport(new ToolSettings.Viewport("drawing", true, 3, .25f, .75f)),
            "Initial viewport not persisted");
        state.setKeys("uUr");
        state.put(-1, new ToolSettings.Preset("  Tinta 🖌  ", InkEngine.Tool.INK, 0xf46300, 32, 0, 100, false, null, null));
        state.put(-1, new ToolSettings.Preset("塗料", InkEngine.Tool.PAINT, 0x461089, 22, 57, 42, true, null, null));
        ToolSettings restored = new ToolSettings(dir);
        check(restored.size() == 2 && restored.keys().equals("uUr") && restored.preset(0).name.equals("Tinta 🖌"),
            "Settings restart mismatch");
        ToolSettings.Viewport view = restored.viewport();
        check(view.document.equals("drawing") && view.layers && view.zoom == 3 && view.x == .25f && view.y == .75f,
            "Viewport not retained");
        ToolSettings.Preset paint = restored.preset(1);
        check(paint.tool == InkEngine.Tool.PAINT && paint.name.equals("塗料") && paint.rgb == 0x461089
            && paint.diameter == 22 && paint.softness == 57 && paint.opacity == 42 && paint.alphaLock,
            "Preset attributes changed");
        Path file = dir.toPath().resolve("tools.bin");
        byte[] baseline = Files.readAllBytes(file);
        try {
            restored.put(1, new ToolSettings.Preset("TINTA 🖌", InkEngine.Tool.FILL, 1, 1, 0, 0, false, null, null));
            throw new AssertionError("Reused name accepted");
        } catch (IOException expected) {
            check(Arrays.equals(baseline, Files.readAllBytes(file)), "Duplicate changed storage");
        }
        Path staging = Files.createDirectory(dir.toPath().resolve("tools.tmp"));
        try {
            restored.delete(0);
            throw new AssertionError("Write into directory succeeded");
        } catch (IOException expected) {
            check(Arrays.equals(baseline, Files.readAllBytes(file)) && restored.size() == 2,
                "Interrupted write changed file or visible settings");
        }
        Files.delete(staging);
        restored.put(1, new ToolSettings.Preset("Fill", InkEngine.Tool.FILL, 123, 64, 87, 77, false, null, null));
        restored.delete(0);
        restored.setKeys(ToolSettings.DEFAULT_KEYS);
        ToolSettings reopened = new ToolSettings(dir);
        check(reopened.size() == 1 && reopened.keys().equals("zZy")
            && reopened.preset(0).name.equals("Fill") && reopened.preset(0).tool == InkEngine.Tool.FILL,
            "Edit, delete or reset failed");
        reopened.put(-1, new ToolSettings.Preset("Mezclar", InkEngine.Tool.SMUDGE, 0x005c3a, 33, 30, 78, true, null, null));
        ToolSettings.Preset smudge = new ToolSettings(dir).preset(1);
        check(smudge.tool == InkEngine.Tool.SMUDGE && smudge.diameter == 33
            && smudge.softness == 30 && smudge.opacity == 78 && smudge.alphaLock,
            "Smudge preset lost strength, size or alpha lock");
        byte[] ordinary = Files.readAllBytes(file);
        InkEngine.Dynamics grain = new InkEngine.Dynamics(InkEngine.Texture.CROSSHATCH, InkEngine.Calibration.HEAVY,
            200, 90, 100, 1000, 0);
        reopened.put(-1, new ToolSettings.Preset("Grain", InkEngine.Tool.TEXTURE, 1, 64, 13, 71, true, grain, null));
        ToolSettings textured = new ToolSettings(dir);
        check(grain.equals(textured.preset(2).dynamics) && textured.preset(1).dynamics == null,
            "Texture settings changed or leaked to Smudge");
        InkEngine.Mixer mixer = new InkEngine.Mixer(0, 11, 24, 100, 83, 200);
        textured.put(-1, new ToolSettings.Preset("Wet paint", InkEngine.Tool.MIXER, 0xff0000, 24, 0, 100,
            true, null, mixer));
        ToolSettings wet = new ToolSettings(dir);
        check(mixer.equals(wet.preset(3).mixer) && wet.preset(3).alphaLock
            && grain.equals(wet.preset(2).dynamics), "Mixer settings lost or changed another preset");
        wet.delete(3);
        wet.delete(2);
        check(Arrays.equals(Files.readAllBytes(file), ordinary), "Texture deletion changed existing presets");
        byte[] corrupt = Files.readAllBytes(file);
        corrupt[corrupt.length - 1] ^= 1;
        Files.write(file, corrupt);
        try {
            new ToolSettings(dir);
            throw new AssertionError("Corrupt settings loaded");
        } catch (IOException expected) {
            check(Arrays.equals(corrupt, Files.readAllBytes(file)), "Corrupt storage overwritten");
        }
        ToolSettings reset = ToolSettings.reset(dir);
        File[] backups = dir.listFiles((parent, name) -> name.startsWith("tools-recovery-"));
        check(backups != null && backups.length == 1 && Arrays.equals(corrupt, Files.readAllBytes(backups[0].toPath()))
            && reset.size() == 0 && reset.keys().equals("zZy"), "Reset lost original or defaults");
        reset.setKeys("uUr");
        check(new ToolSettings(dir).keys().equals("uUr"), "Settings unavailable after reset");
    }
}
