package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

final class LayerProbe {
    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    static void fixture(byte[] bytes) throws IOException {
        try (InkEngine ink = new InkEngine()) {
            ink.decode(bytes);
            check(ink.layerCount() == 3 && ink.layerRgb(0) == 0xdc3855 && ink.layerRgb(1) == 0x2e5ed8
                && ink.layerRgb(2) == 0x218857 && !ink.layerVisible(2), "Layer fixture colors or visibility lost");
            ink.moveLayer(2, 1);
            check(ink.layerRgb(1) == 0x218857 && !ink.layerVisible(1), "Hidden swatch did not move");
        }
    }

    static void run(Path scratch) throws IOException {
        Path dir = Files.createTempDirectory(scratch, "layer-draft-");
        String red, blue, redName, blueName;
        byte[] both, raised, blueOnly;
        try (InkEngine ink = new InkEngine()) {
            check(!ink.openRecovery(dir.toString()), "Unexpected layer draft");
            check(ink.layerCount() == 0, "Unexpected initial layers");
            ink.setBrush(0xc83122, 30);
            ink.begin(200, 200, 1, 0);
            ink.push(600, 200, 1);
            check(ink.end(), "Red ink failed");
            ink.setBrush(0x314bcc, 32);
            ink.begin(400, 100, 1, 0);
            ink.push(400, 300, 1);
            check(ink.end(), "Blue ink failed");
            both = ink.png();
            red = ink.layerId(0);
            blue = ink.layerId(1);
            redName = ink.layerName(0);
            blueName = ink.layerName(1);
            check(!red.equals(blue) && !redName.equals(blueName), "Missing distinct ink identities");
            ink.toggleLayer(0);
            blueOnly = ink.png();
            check(!Arrays.equals(blueOnly, both) && !ink.layerVisible(0), "Hide failed");
            ink.undo();
            check(ink.layerVisible(0) && Arrays.equals(ink.png(), both), "Hide undo failed");
            ink.redo();
            check(!ink.layerVisible(0) && Arrays.equals(ink.png(), blueOnly), "Hide redo failed");
            ink.toggleLayer(0);
            ink.moveLayer(0, 1);
            raised = ink.png();
            check(ink.layerIndex(red) == 1 && !Arrays.equals(raised, both), "Order did not change crossing");
            ink.undo();
            check(ink.layerIndex(red) == 0 && Arrays.equals(ink.png(), both), "Move undo failed");
            ink.redo();
            check(ink.layerIndex(red) == 1 && Arrays.equals(ink.png(), raised), "Move redo failed");
            ink.toggleLayer(1);
            ink.deleteLayer(0);
            check(ink.layerIndex(blue) == -1 && ink.layerCount() == 1, "Deleted wrong layer");
            ink.undo();
            check(ink.layerIndex(blue) == 0 && Arrays.equals(ink.png(), blueOnly), "Delete undo failed");
            long rev = ink.revision();
            try {
                ink.moveLayer(0, 2);
                throw new AssertionError("Invalid move succeeded");
            } catch (IOException expected) {
                check(ink.revision() == rev && ink.canRedo(), "Rejected change altered history");
            }
            ink.checkpoint();
        }
        try (InkEngine restored = new InkEngine(); InkEngine reopened = new InkEngine()) {
            check(restored.openRecovery(dir.toString()), "No recovered layers");
            check(restored.layerCount() == 2 && restored.layerIndex(blue) == 0
                && restored.layerIndex(red) == 1 && !restored.layerVisible(1)
                && Arrays.equals(restored.png(), blueOnly), "Draft lost ordering or visibility");
            restored.redo();
            check(restored.layerCount() == 1 && !restored.layerVisible(0), "Missing delete redo");
            restored.undo();
            reopened.decode(restored.encode());
            check(reopened.layerCount() == 2 && reopened.layerId(0).equals(blue) && reopened.layerId(1).equals(red)
                && reopened.layerName(0).equals(blueName) && reopened.layerName(1).equals(redName)
                && !reopened.layerVisible(1) && Arrays.equals(reopened.png(), blueOnly), "Reopen lost layer data");
            reopened.toggleLayer(1);
            check(Arrays.equals(reopened.png(), raised), "Reopened hidden ink lost geometry");
            reopened.moveLayer(1, 0);
            check(Arrays.equals(reopened.png(), both), "Reopened order lost geometry");
            restored.clearRecovery();
        }
    }
}
