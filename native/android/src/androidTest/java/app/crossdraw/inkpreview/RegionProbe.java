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

    private static void transforms() throws IOException {
        int ox = 5, oy = 7;
        // Distinct channels per pixel so swapped channels fail as well as misplaced pixels.
        int[] colors = {0xd01020, 0x30e040, 0x5060f0, 0xf0a070, 0x80b0c0, 0x2090a0};
        // Permuted by hand per Transform ordinal so the oracle cannot share a bug with the native mapping.
        int[][] tables = {{2, 1, 0, 5, 4, 3}, {3, 4, 5, 0, 1, 2}, {3, 0, 4, 1, 5, 2}, {2, 5, 1, 4, 0, 3}};
        byte[] psd = RasterProbe.flatPsd();
        for (int i = 0; i < 6; i++) for (int c = 0; c < 3; c++) {
            psd[40 + c * 64 * 48 + 64 * (oy + i / 3) + ox + i % 3] = (byte) (colors[i] >> (16 - 8 * c));
        }
        ByteBuffer rgba = ByteBuffer.allocateDirect(64 * 48 * 4);
        try (InkEngine editor = new InkEngine(); InkEngine reopened = new InkEngine()) {
            editor.decode(psd);
            byte[] original = editor.png();
            for (InkEngine.Transform t : InkEngine.Transform.values()) {
                int op = t.ordinal();
                boolean rotate = t == InkEngine.Transform.ROTATE_CLOCKWISE
                    || t == InkEngine.Transform.ROTATE_COUNTERCLOCKWISE;
                int ow = rotate ? 2 : 3, oh = rotate ? 3 : 2;
                long before = editor.revision();
                editor.transformRegion(0, ox, oy, 3, 2, op);
                check(editor.revision() == before + 1, t + " was not a single edit");
                editor.render(rgba);
                for (int y = 0; y < 48; y++) for (int x = 0; x < 64; x++) {
                    int dx = x - ox, dy = y - oy, expected = 0x25c45aff;
                    if (dx >= 0 && dy >= 0) {
                        if (dx < ow && dy < oh) expected = colors[tables[op][dy * ow + dx]] << 8 | 0xff;
                        else if (dx < 3 && dy < 2) expected = 0xffffffff;
                    }
                    check(rgba.getInt(4 * (64 * y + x)) == expected, t + " wrong at " + x + "," + y);
                }
                byte[] transformed = editor.png();
                editor.undo();
                check(Arrays.equals(original, editor.png()), t + " Undo failed");
                editor.redo();
                check(Arrays.equals(transformed, editor.png()), t + " Redo failed");
                reopened.decode(editor.encode());
                check(Arrays.equals(transformed, reopened.png()), t + " lost on reopen");
                editor.undo();
            }
            String sourceId = editor.layerId(0);
            int copy = editor.duplicateRegion(0, ox, oy, 3, 2);
            check(editor.layerCount() == 2 && editor.isRaster(copy) && !sourceId.equals(editor.layerId(copy))
                && Arrays.equals(original, editor.png()), "Region duplicate failed");
            String copyId = editor.layerId(copy);
            editor.undo();
            check(editor.layerCount() == 1 && sourceId.equals(editor.layerId(0))
                && Arrays.equals(original, editor.png()), "Region copy Undo lost source");
            editor.redo();
            check(editor.layerCount() == 2 && copyId.equals(editor.layerId(copy)), "Region copy Redo changed identity");
            editor.toggleLayer(editor.layerIndex(sourceId));
            editor.render(rgba);
            for (int y = 0; y < 48; y++) for (int x = 0; x < 64; x++) {
                int dx = x - ox, dy = y - oy, expected = dx >= 0 && dx < 3 && dy >= 0 && dy < 2
                    ? colors[3 * dy + dx] << 8 | 0xff : 0xffffffff;
                check(rgba.getInt(4 * (64 * y + x)) == expected, "Duplicated region wrong at " + x + "," + y);
            }
            byte[] isolated = editor.png();
            reopened.decode(editor.encode());
            check(copyId.equals(reopened.layerId(copy)) && Arrays.equals(isolated, reopened.png()),
                "Region copy lost isolation on reopen");
            editor.addShape(InkEngine.Shape.LINE.ordinal(), 1, 1, 30, 20);
            long revision = editor.revision();
            byte[] prior = editor.png();
            for (int layer : new int[]{0, 2}) {
                try {
                    editor.duplicateRegion(layer, ox, oy, 3, 2);
                    throw new AssertionError("Copied a hidden or vector region");
                } catch (IOException expected) {
                    check(editor.layerCount() == 3 && editor.revision() == revision, "Rejected copy changed layers");
                }
                try {
                    editor.transformRegion(layer, ox, oy, 3, 2, InkEngine.Transform.FLIP_HORIZONTAL.ordinal());
                    throw new AssertionError("Transformed a hidden or vector region");
                } catch (IOException expected) {
                    check(editor.revision() == revision, "Rejected transform changed history");
                }
            }
            try {
                editor.transformRegion(copy, 4, 46, 3, 2, InkEngine.Transform.ROTATE_CLOCKWISE.ordinal());
                throw new AssertionError("Off-page rotation accepted");
            } catch (IOException expected) {
                check(editor.revision() == revision && Arrays.equals(prior, editor.png()), "Rejected rotation changed pixels");
            }
            try {
                editor.transformRegion(copy, ox, oy, 3, 2, -1);
                throw new AssertionError("Unknown transform accepted");
            } catch (IOException expected) {
                check(editor.revision() == revision && Arrays.equals(prior, editor.png()), "Invalid op changed pixels");
            }
        }
    }

    static void run(Path scratch) throws IOException {
        transforms();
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
