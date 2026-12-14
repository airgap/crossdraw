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

    static void run(Path scratch) throws IOException {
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
