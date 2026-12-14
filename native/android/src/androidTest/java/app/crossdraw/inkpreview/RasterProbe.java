package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

final class RasterProbe {
    private static void check(boolean value, String message) {
        if (!value) throw new AssertionError(message);
    }

    static byte[] flatPsd() {
        int w = 64, h = 48;
        // Independent PSD, raw planar RGB. A native writer bug must not define the import oracle.
        ByteBuffer data = ByteBuffer.allocate(40 + w*h*3);
        data.putInt(0x38425053).putShort((short) 1).put(new byte[6]).putShort((short) 3);
        data.putInt(h).putInt(w).putShort((short) 8).putShort((short) 3);
        data.putInt(0).putInt(0).putInt(0).putShort((short) 0);
        for (int channel : new int[]{0x25, 0xc4, 0x5a}) {
            for (int i = 0; i < w*h; i++) data.put((byte) channel);
        }
        return data.array();
    }

    private static void smudge(Path scratch) throws IOException {
        Path draft = Files.createTempDirectory(scratch, "smudge-");
        byte[] painted, moved;
        try (InkEngine editor = new InkEngine()) {
            editor.decode(flatPsd());
            check(!editor.openRecovery(draft.toString()), "Unexpected smudge draft");
            editor.setBrush(0x0000ff, 12);
            editor.fillRaster(0, 5, 5, 1, false);
            editor.setBrush(0xff0000, 12);
            editor.beginRaster(0, 7, 15, 1, false, 0, 1, false);
            editor.push(56, 15, 1);
            check(editor.end(), "Cannot paint smudge source");
            painted = editor.png();
            editor.setBrush(0x00ff00, 12);
            editor.beginSmudge(0, 32, 15, 1, .2f, .9f, true);
            editor.push(32, 26, 1);
            editor.cancel();
            check(Arrays.equals(painted, editor.png()), "Smudge cancellation left pixels");
            long before = editor.revision();
            editor.beginSmudge(0, 32, 15, 1, .2f, .9f, true);
            for (int y = 16; y <= 31; y++) editor.push(32, y, .95f);
            check(editor.end() && editor.revision() == before + 1, "Smudge was not one edit");
            moved = editor.png();
            ByteBuffer rgba = ByteBuffer.allocateDirect(editor.width() * editor.height() * 4);
            editor.render(rgba);
            int transferred = 0;
            for (int y = 22; y < editor.height(); y++) {
                for (int x = 0; x < editor.width(); x++) {
                    int pixel = rgba.getInt(4 * (y * editor.width() + x));
                    check((pixel & 0x00ff00ff) == 0xff, "Smudge used brush color or lost opacity");
                    if ((pixel >>> 24) != 0) transferred++;
                }
            }
            check(transferred > 0 && !Arrays.equals(painted, moved), "Red pigment did not reach blue");
            editor.undo();
            check(Arrays.equals(painted, editor.png()), "Smudge Undo lost original pixels");
            editor.checkpoint();
        }
        try (InkEngine restored = new InkEngine(); InkEngine reopened = new InkEngine()) {
            check(restored.openRecovery(draft.toString()) && restored.canRedo()
                && Arrays.equals(painted, restored.png()), "Smudge checkpoint lost history");
            restored.redo();
            check(Arrays.equals(moved, restored.png()), "Smudge Redo changed transferred pigment");
            reopened.decode(restored.encode());
            check(Arrays.equals(moved, reopened.png()) && reopened.layerCount() == 1 && reopened.isRaster(0),
                "Smudged raster did not reopen");
            restored.clearRecovery();
        }
    }

    private static void fillVisible() throws IOException {
        try (InkEngine editor = new InkEngine(); InkEngine reopened = new InkEngine()) {
            editor.decode(flatPsd());
            editor.setBrush(0x000000, 4);
            editor.addShape(InkEngine.Shape.LINE.ordinal(), 32, 0, 32, 48);
            int layer = editor.newRaster();
            editor.setBrush(0xff0000, 12);
            byte[] original = editor.png();
            editor.fillVisible(layer, 4, 10, 1, true);
            check(Arrays.equals(editor.png(), original), "Fill visible ignored alpha lock");
            editor.fillVisible(layer, 4, 10, 1, false);
            byte[] bounded = editor.png();
            ByteBuffer pixels = ByteBuffer.allocateDirect(64 * 48 * 4);
            editor.render(pixels);
            check(pixels.getInt(4 * (64 * 24 + 8)) == 0xff0000ff
                && pixels.getInt(4 * (64 * 24 + 32)) == 0x000000ff
                && pixels.getInt(4 * (64 * 24 + 56)) == 0x25c45aff,
                "Fill visible crossed vector boundary or missed seed region");
            editor.undo();
            check(Arrays.equals(editor.png(), original), "Fill visible Undo changed source");
            editor.redo();
            check(Arrays.equals(editor.png(), bounded), "Fill visible Redo changed result");
            reopened.decode(editor.encode());
            check(Arrays.equals(reopened.png(), bounded), "Fill visible lost on reopen");
            reopened.toggleLayer(layer);
            check(Arrays.equals(reopened.png(), original), "Fill visible altered the underlying layers");
            editor.undo();
            editor.fillRaster(layer, 4, 10, 1, false);
            editor.render(pixels);
            check(pixels.getInt(4 * (64 * 24 + 56)) == 0xff0000ff,
                "Selected-layer Fill used a boundary from another layer");
        }
    }

    private static final int[] DELTAS = {0, 24, 25, 64, 65, 64, 24, 0};

    static byte[] stripes() {
        // The matching stripes past 65 must stay separated, even if each neighbor is close in color.
        byte[] stripes = flatPsd();
        for (int i = 0; i < 64 * 48; i++) stripes[40 + i] += DELTAS[i % 64 / 8];
        return stripes;
    }

    static void checkTolerance(InkEngine editor, int tolerance) {
        ByteBuffer pixels = ByteBuffer.allocateDirect(64 * 48 * 4);
        editor.render(pixels);
        int edge = tolerance == 0 ? 8 : tolerance == 24 ? 16 : 32;
        for (int i = 0; i < 64 * 48; i++) {
            int x = i % 64;
            int expected = x < edge ? 0xff0000ff : 0x25c45aff + (DELTAS[x / 8] << 24);
            check(pixels.getInt(i * 4) == expected, "Wrong fill boundary at " + x);
        }
    }

    private static void tolerance() throws IOException {
        byte[] stripes = stripes();
        for (boolean visible : new boolean[]{false, true}) {
            try (InkEngine editor = new InkEngine(); InkEngine reopened = new InkEngine()) {
                editor.decode(stripes);
                int layer = visible ? editor.newRaster() : 0;
                editor.setBrush(0xff0000, 8);
                byte[] original = editor.png();
                for (int tolerance : new int[]{0, 24, 64}) {
                    if (tolerance > 0) editor.fillWithin(layer, 2, 3, tolerance, 0, 0, visible, 1, false);
                    else if (visible) editor.fillVisible(layer, 2, 3, 1, false);
                    else editor.fillRaster(layer, 2, 3, 1, false);
                    checkTolerance(editor, tolerance);
                    byte[] filled = editor.png();
                    editor.undo();
                    check(Arrays.equals(original, editor.png()), "Tolerance Undo lost source");
                    editor.redo();
                    check(Arrays.equals(filled, editor.png()), "Tolerance Redo drift");
                    reopened.decode(editor.encode());
                    check(Arrays.equals(filled, reopened.png()), "Tolerance fill lost on reopen");
                    if (visible) {
                        reopened.toggleLayer(layer);
                        check(Arrays.equals(original, reopened.png()), "Visible fill changed underlying stripes");
                    }
                    editor.undo();
                }
                if (visible) {
                    editor.fillWithin(layer, 2, 3, 24, 0, 0, true, 1, true);
                    check(Arrays.equals(original, editor.png()), "Visible tolerance ignored alpha lock");
                }
                for (int invalid : new int[]{-1, 256}) {
                    try {
                        editor.fillWithin(layer, 2, 3, invalid, 0, 0, visible, 1, false);
                        throw new AssertionError("Invalid tolerance accepted");
                    } catch (IOException rejected) {
                        check(Arrays.equals(original, editor.png()), "Rejected fill changed source");
                    }
                }
            }
        }
        // Exact visible fill samples the paper. Tolerant fill must distinguish white paint from empty space.
        try (InkEngine editor = new InkEngine()) {
            editor.decode(flatPsd());
            editor.toggleLayer(0);
            int layer = editor.newRaster();
            editor.setBrush(0xffffff, 10);
            editor.beginRaster(layer, 32, 24, 1, false, 0, 1, false);
            check(editor.end(), "Missing white paint");
            editor.setBrush(0xff0000, 8);
            ByteBuffer rgba = ByteBuffer.allocateDirect(64 * 48 * 4);
            int center = (24 * 64 + 32) * 4;
            editor.fillWithin(layer, 0, 0, 24, 0, 0, true, 1, false);
            editor.render(rgba);
            check(rgba.getInt(0) == 0xff0000ff && rgba.getInt(center) == 0xffffffff, "Tolerant fill covered white ink");
            editor.undo();
            editor.fillVisible(layer, 0, 0, 1, false);
            editor.render(rgba);
            check(rgba.getInt(center) == 0xff0000ff, "Legacy visible fill changed");
        }
    }

    static byte[] wall() {
        byte[] data = flatPsd();
        // The four-pixel wall has a two-pixel breach, so one-pixel closing must still leak.
        for (int y = 0; y < 48; y++) if (y != 11 && y != 12) {
            for (int x = 20; x < 24; x++) data[40 + y * 64 + x] = (byte) 0xd0;
        }
        return data;
    }

    static void checkWall(InkEngine editor, int gap, int expand) {
        ByteBuffer pixels = ByteBuffer.allocateDirect(64 * 48 * 4);
        editor.render(pixels);
        for (int y = 0; y < 48; y++) for (int x = 0; x < 64; x++) {
            boolean wall = x >= 20 && x < 24 && y != 11 && y != 12;
            boolean painted = gap < 2 ? !wall : x < 20 + expand;
            int color = painted ? 0xff0000ff : wall ? 0xd0c45aff : 0x25c45aff;
            check(pixels.getInt(4 * (64 * y + x)) == color, "Gap or growth mismatch at " + x + "," + y);
        }
    }

    private static void wallFill() throws IOException {
        for (boolean visible : new boolean[]{false, true}) {
            try (InkEngine editor = new InkEngine(); InkEngine reopened = new InkEngine()) {
                editor.decode(wall());
                int layer = visible ? editor.newRaster() : 0;
                editor.setBrush(0xff0000, 8);
                byte[] original = editor.png();
                for (int[] pair : new int[][]{{1, 0}, {2, 0}, {2, 1}, {2, 2}, {4, 4}}) {
                    long before = editor.revision();
                    editor.fillWithin(layer, 2, 3, 0, pair[0], pair[1], visible, 1, false);
                    check(editor.revision() == before + 1, "Gap fill not one edit");
                    checkWall(editor, pair[0], pair[1]);
                    editor.undo();
                    check(Arrays.equals(original, editor.png()), "Gap Undo");
                    editor.redo();
                    reopened.decode(editor.encode());
                    checkWall(reopened, pair[0], pair[1]);
                    if (visible) {
                        reopened.toggleLayer(layer);
                        check(Arrays.equals(original, reopened.png()), "Growth destroyed sampled layer");
                    }
                    editor.undo();
                }
                for (int[] invalid : new int[][]{{-1, 0}, {256, 0}, {1, -1}, {1, 256}}) {
                    long before = editor.revision();
                    try {
                        editor.fillWithin(layer, 2, 3, 24, invalid[0], invalid[1], visible, 1, false);
                        throw new AssertionError("Invalid fill option accepted");
                    } catch (IOException expected) {
                        check(editor.revision() == before, "Rejected fill changed history");
                    }
                }
            }
        }
    }

    static void run(Path scratch) throws IOException {
        wallFill();
        tolerance();
        fillVisible();
        smudge(scratch);
        Path dir = Files.createTempDirectory(scratch, "raster-");
        byte[] styled, original, painted;
        try (InkEngine editor = new InkEngine()) {
            check(!editor.openRecovery(dir.toString()), "Nonempty raster draft");
            byte[] psd = flatPsd();
            editor.decode(psd);
            check(editor.width() == 64 && editor.height() == 48 && editor.isRaster(0), "PSD dimensions or type");
            ByteBuffer pixels = ByteBuffer.allocateDirect(64*48*4);
            editor.render(pixels);
            for (int i = 0; i < pixels.capacity(); i += 4) check(pixels.getInt(i) == 0x25c45aff, "Planar RGB import");
            original = editor.png();
            try {
                editor.decode(Arrays.copyOf(psd, psd.length - 1));
                throw new AssertionError("Truncated PSD accepted");
            } catch (IOException expected) {
                check(Arrays.equals(editor.png(), original), "Bad import replaced drawing");
            }
            int index = editor.newRaster();
            check(index == 1 && editor.isRaster(index), "Missing paint layer");
            editor.setBrush(0xda339a, 8);
            editor.beginRaster(index, 4, 8, .2f, false, .65f, .8f, true);
            editor.push(30, 8, 1);
            check(editor.end() && Arrays.equals(editor.png(), original), "Alpha lock changed transparent layer");
            editor.beginRaster(index, 4, 8, .2f, false, .65f, .8f, false);
            editor.push(30, 8, 1);
            editor.cancel();
            check(Arrays.equals(editor.png(), original), "Raster cancel failed");
            editor.beginRaster(index, 4, 8, .2f, false, .65f, .8f, false);
            editor.push(30, 8, 1);
            check(editor.end(), "Raster paint failed");
            painted = editor.png();
            check(!Arrays.equals(painted, original), "Raster invisible");
            editor.beginRaster(index, 28, 8, 1, true, 0, 1, false);
            check(editor.end() && !Arrays.equals(painted, editor.png()), "Pixel eraser failed");
            editor.undo();
            check(Arrays.equals(editor.png(), painted), "Erase Undo lost paint");
            editor.fillRaster(index, 50, 45, 1, false);
            check(!Arrays.equals(editor.png(), painted), "Fill failed");
            editor.undo();
            check(Arrays.equals(editor.png(), painted), "Fill Undo failed");
            editor.setLayerStyle(index, .6f, 1);
            styled = editor.png();
            check(!Arrays.equals(styled, painted), "Style invisible");
            editor.undo();
            check(Arrays.equals(editor.png(), painted), "Style Undo failed");
            editor.checkpoint();
        }
        try (InkEngine restored = new InkEngine(); InkEngine reopened = new InkEngine()) {
            check(restored.openRecovery(dir.toString()), "Raster draft missing");
            check(Arrays.equals(restored.png(), painted) && restored.canRedo(), "Raster history missing");
            restored.redo();
            check(Arrays.equals(restored.png(), styled), "Style Redo failed");
            reopened.decode(restored.encode());
            check(Arrays.equals(reopened.png(), styled) && reopened.layerBlend(1) == 1
                && reopened.layerOpacity(1) == .6f, "Project lost layer style");
            reopened.decode(restored.exportImage("psd"));
            check(reopened.layerCount() == 2 && reopened.isRaster(0) && reopened.isRaster(1)
                && reopened.layerBlend(1) == 1 && Arrays.equals(reopened.png(), styled),
                "Layered PSD lost pixels or style");
            restored.toggleLayer(1);
            check(Arrays.equals(restored.png(), original), "PSD source pixels changed");
            restored.closeRecovery();
            check(reopened.openRecovery(dir.toString()), "Early relaunch did not restore draft");
            check(Arrays.equals(reopened.png(), painted), "Release discarded checkpoint");
            reopened.clearRecovery();
        }
    }
}
