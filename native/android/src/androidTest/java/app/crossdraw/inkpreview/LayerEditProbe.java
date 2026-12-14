package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

final class LayerEditProbe {
    static byte[] run(byte[] fixture) throws IOException {
        String[] fields = {"group", "top", "Cover", "Panel", "true", "layer", "nested", "Cover", "Ink 2", "true",
            "layer", "top", "Page", "Ink", "true"};
        check(Arrays.equals(fields, InkEngine.visibilityLayers(fixture)), "Wrong board or group listing");
        byte[] source;
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(fixture, 1)) {
            check(edit.enabled() && edit.opacity() == 1 && !edit.modified(), "Unexpected child state");
            edit.setEnabled(true);
            edit.setOpacity(1);
            check(!edit.canUndo() && Arrays.equals(fixture, edit.save()), "Unchanged settings entered history");
            edit.setOpacity(.375);
            source = edit.save();
            edit.select(2);
            edit.setEnabled(false);
            edit.select(0);
            edit.setOpacity(.5);
            for (int row : new int[]{0, 2, 1}) check(edit.step(false) == row, "Wrong Undo target");
            check(!edit.canUndo() && !edit.modified() && Arrays.equals(fixture, edit.save()), "Undo lost bytes");
            for (int row : new int[]{1, 2, 0}) check(edit.step(true) == row, "Wrong Redo target");
            edit.step(false);
            edit.setEnabled(false);
            check(!edit.canRedo(), "New visibility edit left stale Redo");
        }
        byte[] missing = fixture.clone();
        missing[field(missing, "opacity", 1)] = (byte) 0xc0;
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(missing, 0)) {
            check(edit.opacity() < 0, "Invalid opacity was editable");
            try {
                edit.setOpacity(.5);
                throw new AssertionError("Wrote an absent opacity");
            } catch (IOException refused) {
                check(!edit.modified(), "Failed opacity write changed the layer");
            }
            try {
                edit.select(3);
                throw new AssertionError("Out-of-range layer accepted");
            } catch (IOException refused) {
                check(edit.enabled() && !edit.canUndo(), "Bad selection changed the edit");
            }
        }
        return source;
    }

    private static int field(byte[] bytes, String name, int occurrence) {
        byte[] key = name.getBytes(StandardCharsets.US_ASCII);
        for (int i = 1; i < bytes.length - key.length; i++) {
            if ((bytes[i - 1] & 255) == (0xa0 | key.length)
                && Arrays.equals(key, Arrays.copyOfRange(bytes, i, i + key.length))
                && --occurrence == 0) return i + key.length;
        }
        throw new AssertionError("Missing field " + name);
    }

    static void checkCopy(byte[] source, byte[] edited) throws IOException {
        // In the browser fixture a group mask and child precede the second board.
        byte[] expected = source.clone();
        int group = field(source, "visible", 1);
        int page = field(source, "visible", 4);
        int child = field(source, "opacity", 3);
        int opacity = field(source, "opacity", 1);
        ByteBuffer fields = ByteBuffer.wrap(expected);
        check(source[group] == (byte) 0xc3 && source[page] == (byte) 0xc3 && source[opacity] == 1
            && source[child] == (byte) 0xcb && fields.getDouble(child + 1) == .375, "Unexpected fixture encoding");
        expected[group] = expected[page] = (byte) 0xc2;
        fields.putDouble(child + 1, .37);
        fields.order(ByteOrder.LITTLE_ENDIAN).putInt(12, source.length + 8 - 16);
        byte[] copy = ByteBuffer.allocate(source.length + 8)
            .put(expected, 0, opacity).put((byte) 0xcb).putDouble(.67)
            .put(expected, opacity + 1, source.length - opacity - 1).array();
        check(Arrays.equals(copy, edited), "Copy changed data outside the edited properties");
        check(Arrays.equals(InkEngine.maskLayers(source), InkEngine.maskLayers(edited)), "Mask changed");
        try (InkEngine.LayerEdit reopened = new InkEngine.LayerEdit(edited, 0)) {
            check(!reopened.enabled() && reopened.opacity() == .67 && !reopened.modified(), "Group lost edits");
            reopened.select(1);
            check(reopened.enabled() && reopened.opacity() == .37, "Child lost edits");
            reopened.select(2);
            check(!reopened.enabled() && reopened.opacity() == 1, "Other board lost edits");
        }
    }

    private static void check(boolean success, String message) {
        if (!success) throw new AssertionError(message);
    }
}
