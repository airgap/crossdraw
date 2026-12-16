package app.crossdraw.inkpreview;

import java.io.IOException;
import java.util.Arrays;

final class MaskProbe {
    static void run(byte[] original) throws IOException {
        String[] fields = {"cover", "panel", "Cover", "Panel", "true", "page", "ink", "Page", "Ink", "false"};
        check(Arrays.equals(fields, InkEngine.maskLayers(original)), "Wrong mask listing");
        try (InkEngine.LayerEdit group = new InkEngine.LayerEdit(original, "cover", "panel")) {
            check(group.enabled() && !group.modified() && !group.canUndo() && !group.canRedo(), "Wrong group state");
            group.setEnabled(true);
            check(!group.canUndo() && Arrays.equals(group.save(), original), "No-op created history");
            group.setEnabled(false);
            check(group.canUndo() && !group.enabled() && group.modified(), "Group edit missing");
            byte[] edited = group.save();
            group.step(false);
            check(group.enabled() && group.canRedo() && !group.canUndo() && !group.modified(), "Group Undo failed");
            group.step(true);
            check(!group.enabled() && Arrays.equals(group.save(), edited), "Group Redo failed");
            group.step(false);
            group.setEnabled(false);
            check(!group.canRedo(), "New edit retained stale Redo");
            try (InkEngine.LayerEdit copy = new InkEngine.LayerEdit(edited, "cover", "panel")) {
                check(!copy.enabled(), "Group did not reopen disabled");
                copy.setEnabled(true);
                check(Arrays.equals(copy.save(), original), "Group reverse changed bytes");
            }
        }
        try (InkEngine.LayerEdit ignored = new InkEngine.LayerEdit(original, "cover", "ink")) {
            throw new AssertionError("Cross-board selection accepted");
        } catch (IOException rejected) {
            check(Arrays.equals(fields, InkEngine.maskLayers(original)), "Bad selection mutated original");
        }
        try (InkEngine.LayerEdit vector = new InkEngine.LayerEdit(original, "page", "ink")) {
            check(!vector.enabled(), "Disabled mask opened enabled");
            vector.setEnabled(true);
            checkCopy(original, vector.save());
        }
    }

    static void checkCopy(byte[] original, byte[] edited) throws IOException {
        check(original.length == edited.length, "File size changed");
        int changes = 0;
        for (int i = 0; i < original.length; i++) {
            if (original[i] == edited[i]) continue;
            check(original[i] == (byte) 0xc2 && edited[i] == (byte) 0xc3, "Unexpected marker changed");
            changes++;
        }
        check(changes == 1, "Expected exactly one changed mask marker");
        try (InkEngine.LayerEdit vector = new InkEngine.LayerEdit(edited, "page", "ink")) {
            check(vector.enabled() && !vector.modified(), "Vector mask state lost");
            vector.setEnabled(false);
            check(Arrays.equals(original, vector.save()), "Reverse changed other data");
        }
    }

    private static void check(boolean success, String message) {
        if (!success) throw new AssertionError(message);
    }
}
