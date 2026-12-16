package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

final class CelProbe {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static int sample(InkEngine engine, int frame, int x, int y) throws IOException {
        ByteBuffer pixels = ByteBuffer.allocateDirect(engine.width() * engine.height() * 4);
        engine.framePixels(frame, pixels);
        return pixels.getInt(4 * (y * engine.width() + x));
    }

    private static void line(InkEngine engine, int color, int y) throws IOException {
        engine.setBrush(color, 24);
        engine.begin(60, y, 1, 0);
        engine.push(220, y, 1);
        check(engine.end(), "Cel stroke rejected");
    }

    static void rasterCels(Path scratch, byte[] browser) throws IOException {
        Path draft = Files.createTempDirectory(scratch, "paint-cels-");
        byte[] first, second;
        try (InkEngine editor = new InkEngine()) {
            check(!editor.openRecovery(draft.toString()), "Unexpected raster cel draft");
            int index = editor.newRaster();
            editor.setBrush(0x18344a, 8);
            editor.fillRaster(index, 0, 0, 1, false);
            first = editor.png();
            String id = editor.layerId(index);
            editor.captureFrame(120);
            check(editor.copyFrame(0) == 1 && editor.layerId(index).equals(id), "Copied paint lost layer identity");
            editor.setBrush(0xf39232, 16);
            editor.beginRaster(index, 32, 32, 1, false, 0, 1, false);
            editor.push(180, 32, 1);
            check(editor.end(), "Copied cel rejected paint");
            second = editor.png();
            check(!Arrays.equals(first, second) && sample(editor, 0, 96, 32) == 0x18344aff
                && sample(editor, 1, 96, 32) == 0xf39232ff, "Copied paint changed its source");
            long revision = editor.revision();
            // Each default 1024 × 768 canvas consumes 3 MiB, including inactive drawings.
            for (int attempt = 0; attempt < 3; attempt++) {
                try {
                    if (attempt == 0) editor.copyFrame(0);
                    else if (attempt == 1) editor.newRaster();
                    else editor.duplicateLayer(index);
                    throw new AssertionError("Exceeded 8 MiB document budget");
                } catch (IOException expected) {
                    check(editor.revision() == revision && editor.frameCount() == 2 && editor.currentFrame() == 1
                        && editor.layerCount() == 1 && Arrays.equals(second, editor.png()), "Budget refusal changed cel");
                }
            }
            editor.checkpoint();
        }
        try (java.io.DataInputStream input = new java.io.DataInputStream(Files.newInputStream(draft.resolve("draft-b")))) {
            byte[] version = new byte[8];
            input.readFully(version);
            check(Arrays.equals(version, "CROWDR08".getBytes(java.nio.charset.StandardCharsets.US_ASCII)),
                "Raster cel draft would be read by incompatible previews");
        }
        try (InkEngine restored = new InkEngine(); InkEngine copy = new InkEngine()) {
            check(restored.openRecovery(draft.toString()) && Arrays.equals(second, restored.png()), "Lost raster cel draft");
            restored.undo();
            check(Arrays.equals(first, restored.png()) && restored.frameCount() == 2, "Recovered paint Undo failed");
            restored.undo();
            check(restored.frameCount() == 1 && Arrays.equals(first, restored.png()), "Recovered copy Undo failed");
            restored.redo();
            restored.redo();
            copy.decode(restored.encode());
            check(copy.currentFrame() == 1 && Arrays.equals(second, copy.png()), "Copied paint lost after reopen");
            copy.selectFrame(0);
            check(Arrays.equals(first, copy.png()), "Original paint lost after reopen");
            restored.clearRecovery();
        }
        try (InkEngine editor = new InkEngine(); InkEngine copy = new InkEngine()) {
            editor.decode(browser);
            check(editor.currentFrame() == 1 && editor.frameDuration(0) == 120 && editor.frameDuration(1) == 240
                && sample(editor, 0, 0, 0) == 0x18344aff && sample(editor, 1, 0, 0) == 0xf39232ff,
                "Raster fixture lost timing or pixels");
            editor.selectFrame(0);
            editor.setBrush(0x2948b9, 2);
            editor.fillRaster(0, 0, 0, 1, false);
            byte[] edited = editor.encode();
            copy.decode(edited);
            check(sample(copy, 0, 0, 0) == 0x2948b9ff && sample(copy, 1, 0, 0) == 0xf39232ff,
                "Fixture round trip mixed the paintings");
            Files.write(scratch.resolve("edited-raster-cels.crow"), edited);
        }
    }

    static byte[] run(Path scratch, byte[] browser) throws IOException {
        Path draft = Files.createTempDirectory(scratch, "cels-");
        byte[] first, second;
        try (InkEngine editor = new InkEngine()) {
            check(!editor.openRecovery(draft.toString()), "Unexpected cel draft");
            check(editor.currentFrame() == -1 && editor.activeCel().isEmpty(), "Fresh project has frames");
            line(editor, 0x2144cc, 90);
            String firstName = editor.layerName(0);
            String id = editor.layerId(0);
            first = editor.png();
            editor.captureFrame(100);
            editor.toggleLayer(0);
            editor.captureFrame(220);
            editor.toggleLayer(0);
            check(editor.copyFrame(0) == 1 && editor.frameCount() == 3
                && editor.currentFrame() == 1, "Independent frame order or selection");
            String copiedCel = editor.activeCel();
            check(!copiedCel.isEmpty() && editor.frameSource(0) == 0 && editor.frameSource(1) == 1
                && editor.frameSource(2) == 0, "Copy split linked frames");
            editor.undo();
            check(editor.activeCel().isEmpty() && editor.frameCount() == 2 && editor.currentFrame() == 1,
                "Copy required more than one Undo");
            editor.redo();
            check(copiedCel.equals(editor.activeCel()) && editor.layerId(0).equals(id)
                && Arrays.equals(first, editor.png()), "Copy Redo lost source layers");
            int paint = editor.newRaster();
            check(paint == 1 && editor.hasRaster() && editor.layerCount() == 2, "Cannot add paint to an ink cel");
            editor.undo();
            check(!editor.hasRaster() && editor.layerCount() == 1 && Arrays.equals(editor.png(), first),
                "Undo left a paint layer on the ink cel");

            editor.toggleLayer(0);
            check(sample(editor, 1, 120, 90) == 0x2144ccff, "Lost captured visibility before refresh");
            editor.recaptureFrame(1);
            check(sample(editor, 1, 120, 90) == 0xffffffff && sample(editor, 0, 120, 90) == 0x2144ccff,
                "Refresh changed a different frame");
            editor.undo();
            check(!editor.layerVisible(0) && sample(editor, 1, 120, 90) == 0x2144ccff, "Refresh Undo changed source ink");
            editor.redo();
            check(sample(editor, 1, 120, 90) == 0xffffffff, "Refresh Redo lost hidden state");
            editor.undo();
            editor.undo();
            editor.setLayerStyle(0, .5f, editor.layerBlend(0));
            editor.recaptureFrame(1);
            int translucent = sample(editor, 1, 120, 90);
            check(translucent == 0x90a2e6ff && sample(editor, 0, 120, 90) == 0x2144ccff,
                "Refresh lost opacity or changed first frame");
            editor.undo();
            check(editor.layerOpacity(0) == .5f && sample(editor, 1, 120, 90) == 0x2144ccff, "Refresh Undo lost opacity");
            editor.undo();

            editor.renameLayer(0, "Base ✎");
            line(editor, 0xec6044, 180);
            second = editor.png();
            check(!Arrays.equals(first, second) && editor.layerCount() == 2, "Second drawing unchanged");
            check(sample(editor, 0, 120, 90) == 0x2144ccff && sample(editor, 0, 120, 180) == 0xffffffff
                && sample(editor, 1, 120, 180) == 0xec6044ff && sample(editor, 2, 120, 90) == 0xffffffff,
                "Inking on a copy changed other frame pixels");
            editor.deleteFrame(0);
            check(editor.currentFrame() == 0 && copiedCel.equals(editor.activeCel()) && Arrays.equals(editor.png(), second),
                "Deleting an earlier preview switched the drawing being edited");
            editor.undo();
            check(editor.frameCount() == 3 && editor.currentFrame() == 1 && copiedCel.equals(editor.activeCel()),
                "Undo did not restore earlier preview and selection together");
            editor.setFrameDuration(1, 370);
            editor.moveFrame(1, 0);
            check(editor.currentFrame() == 0 && editor.frameDuration(0) == 370 && editor.frameDuration(1) == 100
                && editor.frameSource(2) == 1 && copiedCel.equals(editor.activeCel()), "Move lost selection or timing");
            editor.deleteFrame(0);
            check(editor.frameCount() == 2 && editor.frameSource(1) == 0 && Arrays.equals(editor.png(), first),
                "Deletion retained orphan cel");
            editor.undo();
            check(editor.frameDuration(0) == 370 && Arrays.equals(editor.png(), second), "Deletion Undo lost cel");
            editor.redo();
            check(editor.frameCount() == 2 && Arrays.equals(editor.png(), first), "Deletion Redo failed");
            editor.undo();
            try (InkEngine saved = new InkEngine()) {
                saved.decode(editor.encode());
                check(saved.frameDuration(0) == 370 && Arrays.equals(saved.png(), second)
                    && saved.frameSource(2) == 1, "Reopen lost reordered drawings or timing");
            }
            editor.undo();
            check(editor.currentFrame() == 1 && editor.frameDuration(1) == 370, "Move Undo lost timing");
            editor.undo();
            check(editor.frameDuration(1) == 100, "Duration Undo failed");
            editor.checkAnimatedGif();
            editor.selectFrame(0);
            check(!editor.activeCel().equals(copiedCel) && editor.layerCount() == 1
                && editor.layerName(0).equals(firstName) && Arrays.equals(editor.png(), first),
                "Source cel changed");
            editor.undo();
            check(copiedCel.equals(editor.activeCel()) && Arrays.equals(editor.png(), second),
                "Frame selection Undo lost drawing");
            editor.redo();
            editor.selectFrame(2);
            check(Arrays.equals(editor.png(), first) && sample(editor, 2, 120, 90) == 0xffffffff,
                "Frame selection baked the captured visibility into source ink");
            editor.clearFrames();
            check(editor.currentFrame() == -1 && Arrays.equals(editor.png(), first), "Clear lost active drawing");
            editor.undo();
            check(editor.currentFrame() == 2, "Undo lost inactive drawings");
            editor.checkpoint();
        }
        byte[] gif;
        try (InkEngine restored = new InkEngine(); InkEngine copy = new InkEngine()) {
            check(restored.openRecovery(draft.toString()) && restored.currentFrame() == 2 && restored.canRedo(),
                "Recovery lost selected frame or history");
            restored.redo();
            check(restored.frameCount() == 0, "Recovered Redo failed");
            restored.undo();
            gif = restored.exportImage("animation");
            restored.checkAnimatedPng();
            byte[] apng = restored.exportImage("apng");
            copy.decode(restored.encode());
            check(copy.currentFrame() == 2 && copy.frameCount() == 3
                && Arrays.equals(gif, copy.exportImage("animation"))
                && Arrays.equals(apng, copy.exportImage("apng")), "Reopen changed frame selection or export");
            check(copy.copyFrame(1) == 2 && copy.currentFrame() == 2
                && Arrays.equals(copy.png(), second), "Copy used active page instead of selected frame");
            copy.deleteLayer(1);
            copy.selectFrame(1);
            check(copy.layerCount() == 2 && copy.layerName(0).equals("Base ✎")
                && Arrays.equals(copy.png(), second), "Editing a second copy changed its source");
            copy.selectFrame(0);
            check(Arrays.equals(copy.png(), first), "Reopen changed first drawing");
            restored.clearRecovery();
        }
        try (InkEngine editor = new InkEngine()) {
            try {
                editor.exportImage("pages");
                throw new AssertionError("Timeline PDF exported without frames");
            } catch (IOException expected) {
                check(editor.frameCount() == 0, "Rejected PDF changed the timeline");
            }
            try {
                editor.checkAnimatedGif();
                throw new AssertionError("Missing timeline passed GIF preflight");
            } catch (IOException expected) {
                check(editor.frameCount() == 0, "Preflight changed empty drawing");
            }
            try {
                editor.checkAnimatedPng();
                throw new AssertionError("Missing timeline passed APNG preflight");
            } catch (IOException expected) {
                check(editor.frameCount() == 0, "APNG preflight changed empty drawing");
            }
            try {
                editor.exportImage("apng");
                throw new AssertionError("APNG exported without frames");
            } catch (IOException expected) {
                check(editor.frameCount() == 0, "Rejected APNG changed the timeline");
            }
            editor.newRaster();
            editor.captureFrame(120);
            long before = editor.revision();
            try {
                editor.setFrameDuration(0, 19);
                throw new AssertionError("Accepted unsafe GIF duration");
            } catch (IOException expected) {
                check(editor.frameDuration(0) == 120 && editor.revision() == before, "Rejected timing changed frame");
            }
            try {
                editor.deleteFrame(0);
                throw new AssertionError("Deleted last frame");
            } catch (IOException expected) {
                check(editor.frameCount() == 1 && editor.revision() == before, "Rejected deletion changed frame");
            }
            check(editor.copyFrame(0) == 1 && editor.isRaster(0), "Raster cel was not copied");
            editor.undo();
            check(editor.hasRaster() && editor.frameCount() == 1 && editor.activeCel().isEmpty(),
                "Undo of independent copy changed raster animation");
        }
        try (InkEngine editor = new InkEngine(); InkEngine reopened = new InkEngine()) {
            editor.decode(browser);
            check(editor.frameCount() == 2 && editor.frameSource(0) != editor.frameSource(1), "Web cels linked");
            int original = editor.currentFrame();
            byte[] source = editor.png();
            editor.selectFrame(1 - original);
            // The browser fixture starts with identical drawings and matching layer IDs.
            check(Arrays.equals(source, editor.png()), "Browser copy differs before editing");
            editor.toggleLayer(0);
            byte[] other = editor.png();
            check(!Arrays.equals(source, other), "Hiding copied web ink did not change its pixels");
            reopened.decode(editor.encode());
            check(Arrays.equals(other, reopened.png()), "Web cel selection lost");
            reopened.selectFrame(original);
            check(Arrays.equals(source, reopened.png()), "Web cel source lost");
        }
        return gif;
    }
}
