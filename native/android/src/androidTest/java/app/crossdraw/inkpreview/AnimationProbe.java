package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

final class AnimationProbe {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static int color(InkEngine editor, int frame) throws IOException {
        ByteBuffer pixels = ByteBuffer.allocateDirect(editor.width() * editor.height() * 4);
        if (frame < 0) editor.render(pixels);
        else editor.framePixels(frame, pixels);
        return pixels.getInt(0);
    }

    private static void lightAndColor(Path scratch) throws IOException {
        Path dir = Files.createTempDirectory(scratch, "light-");
        // At +50% the gain is 0.5 × 37/196. At −1 EV the red channel rounds from 18.5 to 19.
        int[][] cases = {{5, 50, 0x1ecc58ff}, {6, 1, 0x4affb4ff}, {6, -1, 0x13622dff}};
        byte[] original;
        try (InkEngine editor = new InkEngine()) {
            editor.decode(RasterProbe.flatPsd());
            check(!editor.openRecovery(dir.toString()), "Nonempty light draft");
            original = editor.png();
            check(color(editor, -1) == 0x25c45aff, "Unexpected source green");
            for (int[] c : cases) {
                editor.addAdjustment(0, c[0], c[1], 0);
                check(editor.adjustmentCount(0) == 1 && color(editor, -1) == c[2],
                    "Unexpected light pixels " + c[0] + " " + c[1]);
                editor.undo();
                check(editor.adjustmentCount(0) == 0 && Arrays.equals(original, editor.png()), "Light Undo failed");
                editor.redo();
                check(editor.adjustmentCount(0) == 1 && color(editor, -1) == c[2], "Light Redo failed");
                try (InkEngine reopened = new InkEngine()) {
                    reopened.decode(editor.encode());
                    check(reopened.adjustmentCount(0) == 1 && color(reopened, -1) == c[2], "Reopen lost light effect");
                }
                editor.clearAdjustments(0);
                check(editor.adjustmentCount(0) == 0 && Arrays.equals(original, editor.png()),
                    "Light clear changed original");
            }
            long revision = editor.revision();
            for (int[] bad : new int[][]{{5, 101}, {6, 6}}) {
                try {
                    editor.addAdjustment(0, bad[0], bad[1], 0);
                    throw new AssertionError("Out of range light accepted " + bad[0] + " " + bad[1]);
                } catch (IOException expected) {
                    check(editor.revision() == revision && editor.adjustmentCount(0) == 0
                        && Arrays.equals(original, editor.png()), "Rejected light mutated drawing");
                }
            }
            editor.addAdjustment(0, 5, 50, 0);
            editor.addAdjustment(0, 6, -1, 0);
            check(editor.adjustmentCount(0) == 2 && color(editor, -1) == 0x0f662cff, "Light stack order changed");
            editor.clearAdjustments(0);
            check(editor.adjustmentCount(0) == 0 && Arrays.equals(original, editor.png()),
                "Stacked clear changed original");
            editor.checkpoint();
        }
        try (InkEngine restored = new InkEngine()) {
            check(restored.openRecovery(dir.toString()) && restored.adjustmentCount(0) == 0
                && Arrays.equals(original, restored.png()) && restored.canUndo(), "Draft lost light clear");
            restored.undo();
            check(restored.adjustmentCount(0) == 2 && color(restored, -1) == 0x0f662cff && restored.canRedo(),
                "Draft Undo lost light stack");
            restored.redo();
            check(restored.adjustmentCount(0) == 0 && Arrays.equals(original, restored.png()), "Draft Redo failed");
            restored.clearRecovery();
        }
    }

    static byte[] run(Path scratch) throws IOException {
        lightAndColor(scratch);
        Path dir = Files.createTempDirectory(scratch, "frames-");
        byte[] baseline;
        byte[] animated;
        try (InkEngine editor = new InkEngine()) {
            editor.decode(RasterProbe.flatPsd());
            check(!editor.openRecovery(dir.toString()), "Nonempty animation draft");
            baseline = editor.png();
            long initial = editor.revision();
            try {
                editor.pastePng(Arrays.copyOf(baseline, 17));
                throw new AssertionError("Broken PNG accepted");
            } catch (IOException expected) {
                check(editor.revision() == initial && editor.layerCount() == 1, "PNG failure changed drawing");
            }
            int layer = editor.pastePng(baseline);
            check(layer == 1 && editor.isRaster(layer), "PNG insertion failed");
            editor.undo();
            check(editor.layerCount() == 1, "PNG Undo failed");
            editor.redo();
            editor.toggleLayer(0);
            check(Arrays.equals(baseline, editor.png()), "PNG did not retain source pixels");

            int[] values = {0, 0, 128, 2, -100};
            int[] expected = {0xda3ba5ff, 0x9b9b9bff, 0xffffffff, 0x00ff00ff, 0x000000ff};
            for (int kind = 0; kind < values.length; kind++) {
                editor.addAdjustment(layer, kind, values[kind], 0);
                check(editor.adjustmentCount(layer) == 1 && color(editor, -1) == expected[kind],
                    "Unexpected adjustment pixels " + kind);
                editor.undo();
                check(editor.adjustmentCount(layer) == 0 && Arrays.equals(baseline, editor.png()),
                    "Undo did not restore pixels");
            }
            editor.addAdjustment(layer, 4, 0, -100);
            check(color(editor, -1) == 0x808080ff, "Negative contrast not applied");
            editor.addAdjustment(layer, 0, 0, 0);
            check(editor.adjustmentCount(layer) == 2 && color(editor, -1) == 0x7f7f7fff,
                "Adjustment stack order changed");
            editor.clearAdjustments(layer);
            check(Arrays.equals(baseline, editor.png()), "Adjustment clear changed original");
            editor.undo();
            check(editor.adjustmentCount(layer) == 2, "Undo lost effect stack");
            editor.redo();
            editor.addAdjustment(layer, 0, 0, 0);
            try {
                editor.captureFrame(19);
                throw new AssertionError("Bad duration accepted");
            } catch (IOException expectedFailure) {
                check(editor.frameCount() == 0, "Invalid frame mutated timeline");
            }
            check(editor.captureFrame(100) == 0, "First frame index");
            editor.toggleLayer(layer);
            check(editor.captureFrame(220) == 1, "Second frame index");
            editor.toggleLayer(layer);
            editor.setLayerStyle(layer, .5f, 0);
            check(editor.captureFrame(340) == 2, "Third frame index");
            int translucent = color(editor, -1);
            editor.setLayerStyle(layer, 1, 0);
            check(color(editor, 0) == 0xda3ba5ff && color(editor, 1) == 0xffffffff
                && color(editor, 2) == translucent && translucent != color(editor, 0),
                "Frame state failed to preserve visibility or opacity");
            check(color(editor, -1) == 0xda3ba5ff, "Preview changed the page");
            animated = editor.exportImage("animation");
            check(!Arrays.equals(animated, editor.exportImage("gif")), "Still and animation conflated");
            editor.clearFrames();
            check(editor.frameCount() == 0, "Clear frames failed");
            editor.undo();
            check(editor.frameCount() == 3 && editor.canRedo(), "Frame Undo failed");
            editor.checkpoint();
        }
        try (InkEngine restored = new InkEngine(); InkEngine copy = new InkEngine()) {
            check(restored.openRecovery(dir.toString()) && restored.frameCount() == 3
                && restored.adjustmentCount(1) == 1 && restored.canRedo(), "Draft lost timeline or effects");
            restored.redo();
            check(restored.frameCount() == 0, "Draft Redo failed");
            restored.undo();
            copy.decode(restored.encode());
            check(copy.adjustmentCount(1) == 1 && copy.frameCount() == 3
                && Arrays.equals(animated, copy.exportImage("animation")), "Project changed GIF");
            copy.clearAdjustments(1);
            check(Arrays.equals(baseline, copy.png()) && color(copy, 0) == 0x25c45aff
                && color(copy, 1) == 0xffffffff, "Frame stopped sharing layer content");
            restored.clearRecovery();
        }
        return animated;
    }
}
