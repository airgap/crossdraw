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

    static byte[] run(Path scratch) throws IOException {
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
