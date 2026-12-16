package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;

final class LayerEditProbe {
    static byte[] blends(byte[] source) throws IOException {
        String[] fields = InkEngine.visibilityLayers(source);
        check(fields.length == 15, "Unexpected layer inventory");
        int row = -1;
        for (int i = 3; i < fields.length; i += 5) if (fields[i].equals("Ink 2")) row = i / 5;
        check(row >= 0, "Layer not found");
        byte[] copy;
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(source, row)) {
            check(edit.blendMode() == 0, "Unexpected original mode");
            edit.setBlendMode(0);
            check(!edit.canUndo() && !edit.modified(), "Unchanged blend created an edit");
            for (int mode = 1; mode <= 4; mode++) {
                edit.setBlendMode(mode);
                check(edit.blendMode() == mode && edit.modified(), "Blend edit missed");
                check(edit.step(false) == row && !edit.modified() && !edit.canUndo()
                    && Arrays.equals(edit.save(), source), "Undo lost exact project");
            }
            try {
                edit.setBlendMode(5);
                throw new AssertionError("Unknown blend accepted");
            } catch (IOException refused) {
                check(edit.canRedo() && !edit.modified(), "Bad mode consumed history");
            }
            edit.setBlendMode(1);
            copy = edit.save();
        }
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(copy, row)) {
            check(edit.blendMode() == 1 && !edit.modified(), "Multiply lost on reopen");
            edit.setBlendMode(0);
            check(Arrays.equals(source, edit.save()), "Blend changed unrelated bytes");
        }
        return copy;
    }

    static void checkSteps(byte[] source) throws IOException {
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(source, 0)) {
            check(edit.canTranslate() && Arrays.equals(edit.position(), new double[]{0, 0}), "Group position");
            check(!edit.translate(0, 0) && !edit.canUndo(), "Zero delta entered history");
            check(edit.translate(4, -3) && edit.step(false) == 0, "Position Undo lost group");
            try {
                edit.translate(65537, 0);
                throw new AssertionError("Out-of-range movement accepted");
            } catch (IOException refused) {
                check(edit.canRedo() && !edit.modified() && Arrays.equals(edit.save(), source),
                    "Invalid position changed source or history");
            }
            check(edit.step(true) == 0 && Arrays.equals(edit.position(), new double[]{4, -3}), "Lost move Redo");
            edit.select(1);
            check(edit.translate(-2, 5) && Arrays.equals(edit.position(), new double[]{-2, 5}), "Nested position");
            check(edit.step(false) == 1 && edit.step(false) == 0 && Arrays.equals(edit.save(), source),
                "Mixed move history changed the source");
        }
        byte[] missing = source.clone();
        int transform = field(missing, "transform", 1);
        int x = field(missing, "x", 1, transform);
        check(x < field(missing, "transform", 2), "Missing X in first transform");
        check(source[x] == 0, "Expected integer origin");
        byte[] fractional = ByteBuffer.allocate(source.length + 8)
            .put(source, 0, x).put((byte) 0xcb).putDouble(.1)
            .put(source, x + 1, source.length - x - 1).array();
        ByteBuffer.wrap(fractional).order(ByteOrder.LITTLE_ENDIAN).putInt(12, fractional.length - 16);
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(fractional, 0)) {
            check(edit.translate(1, 0) && edit.translate(-1, 0) && !edit.modified()
                && Arrays.equals(edit.save(), fractional), "Opposite steps changed a fractional position");
        }
        missing[x] = (byte) 0xc0;
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(missing, 0)) {
            check(!edit.canTranslate() && edit.position().length == 0, "Non-numeric position editable");
            try {
                edit.translate(1, 0);
                throw new AssertionError("Moved a layer without a position");
            } catch (IOException refused) {
                check(!edit.canUndo() && Arrays.equals(edit.save(), missing), "Unavailable move changed bytes");
            }
        }
    }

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
        byte[] unknown = fixture.clone();
        System.arraycopy("custom".getBytes(StandardCharsets.US_ASCII), 0, unknown, field(unknown, "blendMode", 3)+1, 6);
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(unknown, 1)) {
            check(edit.blendMode() == -1, "Unsupported mode offered for editing");
            try {
                edit.setBlendMode(0);
                throw new AssertionError("Unsupported mode replaced");
            } catch (IOException refused) {
                check(!edit.modified() && Arrays.equals(edit.save(), unknown), "Unsupported mode lost");
            }
        }
        return source;
    }

    private static int field(byte[] bytes, String name, int occurrence) {
        return field(bytes, name, occurrence, 1);
    }

    private static int field(byte[] bytes, String name, int occurrence, int start) {
        byte[] key = name.getBytes(StandardCharsets.US_ASCII);
        for (int i = start; i < bytes.length - key.length; i++) {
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
        int mode = field(source, "blendMode", 3);
        check(source[mode] == (byte) 0xa6
            && new String(source, mode + 1, 6, StandardCharsets.US_ASCII).equals("normal"), "Wrong source blend");
        System.arraycopy("screen".getBytes(StandardCharsets.US_ASCII), 0, expected, mode + 1, 6);
        fields.order(ByteOrder.LITTLE_ENDIAN).putInt(12, source.length + 8 - 16);
        byte[] copy = ByteBuffer.allocate(source.length + 8)
            .put(expected, 0, opacity).put((byte) 0xcb).putDouble(.67)
            .put(expected, opacity + 1, source.length - opacity - 1).array();
        check(Arrays.equals(copy, edited), "Copy changed data outside the edited properties");
        check(Arrays.equals(InkEngine.maskLayers(source), InkEngine.maskLayers(edited)), "Mask changed");
        try (InkEngine.LayerEdit reopened = new InkEngine.LayerEdit(edited, 0)) {
            check(!reopened.enabled() && reopened.opacity() == .67 && !reopened.modified(), "Group lost edits");
            reopened.select(1);
            check(reopened.enabled() && reopened.opacity() == .37 && reopened.blendMode() == 2, "Child lost edits");
            reopened.select(2);
            check(!reopened.enabled() && reopened.opacity() == 1, "Other board lost edits");
        }
    }

    private static void check(boolean success, String message) {
        if (!success) throw new AssertionError(message);
    }
}
