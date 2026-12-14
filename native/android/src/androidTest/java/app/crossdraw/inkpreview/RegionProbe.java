package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

final class RegionProbe {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    static void run(Path scratch) throws IOException {
        try (InkEngine shapes = new InkEngine(); InkEngine reopened = new InkEngine()) {
            shapes.setBrush(0xb051f2, 12);
            for (int kind = 0; kind < 3; kind++) shapes.addShape(kind, 400, 350, 190, 220);
            byte[] beforeCurve = shapes.png();
            shapes.addBezier(40, 100, 40, 300, 240, 300, 240, 100);
            ByteBuffer pixels = ByteBuffer.allocateDirect(1024 * 768 * 4);
            shapes.render(pixels);
            // At t=0.5 the symmetric cubic passes through (140,250).
            check(pixels.getInt(4 * (1024 * 250 + 140)) == 0xb051f2ff, "Wrong cubic controls");
            byte[] withCurve = shapes.png();
            shapes.undo();
            check(shapes.layerCount() == 3 && Arrays.equals(shapes.png(), beforeCurve), "Curve Undo failed");
            shapes.redo();
            reopened.decode(shapes.encode());
            check(reopened.layerCount() == 4 && Arrays.equals(reopened.png(), withCurve), "Shapes lost on reopen");
        }
        Path dir = Files.createTempDirectory(scratch, "region-");
        byte[] original, moved;
        try (InkEngine editor = new InkEngine()) {
            editor.decode(RasterProbe.flatPsd());
            check(!editor.openRecovery(dir.toString()), "Unexpected region draft");
            original = editor.png();
            String before = editor.layerName(0);
            editor.renameLayer(0, "Lápiz ✎");
            editor.undo();
            check(before.equals(editor.layerName(0)), "Rename Undo failed");
            editor.redo();
            int copy = editor.duplicateLayer(0);
            check(copy == 1 && !editor.layerId(0).equals(editor.layerId(copy))
                && Arrays.equals(original, editor.png()), "Duplicate failed");
            editor.undo();
            check(editor.layerCount() == 1, "Duplicate Undo failed");
            editor.redo();
            editor.toggleLayer(0);
            try {
                editor.clearRegion(copy, -1, 0, 8, 4);
                throw new AssertionError("Negative region origin accepted");
            } catch (IOException expected) {
                check(Arrays.equals(original, editor.png()), "Negative region changed drawing");
            }
            editor.clearRegion(copy, 0, 0, 8, 4);
            byte[] cleared = editor.png();
            check(!Arrays.equals(cleared, original), "Clear had no effect");
            editor.undo();
            check(Arrays.equals(editor.png(), original), "Clear Undo failed");
            editor.redo();
            try {
                editor.moveRegion(copy, 4, 0, 8, 4, -5, 0);
                throw new AssertionError("Move outside canvas accepted");
            } catch (IOException expected) {
                check(Arrays.equals(cleared, editor.png()), "Out-of-bounds move changed pixels");
            }
            editor.moveRegion(copy, 8, 0, 8, 4, -8, 0);
            ByteBuffer rgba = ByteBuffer.allocateDirect(64 * 48 * 4);
            editor.render(rgba);
            for (int y = 0; y < 48; y++) for (int x = 0; x < 64; x++) {
                int expected = x >= 8 && x < 16 && y < 4 ? 0xffffffff : 0x25c45aff;
                check(rgba.getInt(4 * (64 * y + x)) == expected, "Move changed unrelated pixels");
            }
            moved = editor.png();
            editor.checkpoint();
        }
        try (InkEngine recovered = new InkEngine(); InkEngine saved = new InkEngine()) {
            check(recovered.openRecovery(dir.toString()) && Arrays.equals(moved, recovered.png()),
                "Region lost on restore");
            recovered.undo();
            recovered.undo();
            check(Arrays.equals(original, recovered.png()), "Restored region Undo failed");
            recovered.redo();
            recovered.redo();
            saved.decode(recovered.encode());
            check(saved.layerCount() == 2 && saved.layerName(0).equals("Lápiz ✎")
                && Arrays.equals(moved, saved.png()), "Region or layer properties lost on reopen");
            recovered.clearRecovery();
        }
    }
}
