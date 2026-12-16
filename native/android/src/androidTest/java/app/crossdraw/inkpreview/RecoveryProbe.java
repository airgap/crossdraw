package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;

public final class RecoveryProbe {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    public static void run(Path scratch) throws IOException {
        Path dir = Files.createTempDirectory(scratch, "draft-");
        int size = InkEngine.WIDTH * InkEngine.HEIGHT * 4;
        ByteBuffer first = ByteBuffer.allocateDirect(size);
        ByteBuffer both = ByteBuffer.allocateDirect(size);
        ByteBuffer actual = ByteBuffer.allocateDirect(size);
        try (InkEngine editor = new InkEngine(); InkEngine other = new InkEngine()) {
            check(!editor.openRecovery(dir.toString()), "Unexpected draft in fresh directory");
            try {
                other.openRecovery(dir.toString());
                throw new AssertionError("Second writer acquired draft");
            } catch (IOException expected) {
                check(expected.getMessage().contains("lock"), "Unexpected second-writer error");
            }
            editor.setBrush(0xCB4253, 24);
            editor.begin(20, 20, 1, 0);
            editor.push(200, 20, 1);
            check(editor.end(), "First stroke failed");
            editor.render(first);
            editor.checkpoint();
            editor.setBrush(0x126EC8, 6);
            editor.begin(10, 120, 1, 0);
            editor.push(260, 120, 1);
            check(editor.end(), "Second stroke failed");
            editor.render(both);
            check(!first.equals(both), "Second stroke invisible");
            editor.checkpoint();
            editor.undo();
            editor.checkpoint();
            editor.redo();
            // A failed replacement must leave the last committed generations intact.
            Files.createDirectory(dir.resolve("writing"));
            try {
                editor.checkpoint();
                throw new AssertionError("Published through a blocked staging path");
            } catch (IOException expected) {
                Files.delete(dir.resolve("writing"));
            }
        }
        Files.write(dir.resolve("writing"), new byte[]{0x43, 0x52});
        try (InkEngine restored = new InkEngine()) {
            check(restored.openRecovery(dir.toString()), "Draft was lost");
            check(restored.brushColor() == 0x126EC8 && restored.brushSize() == 6, "Brush was lost");
            restored.render(actual);
            check(first.equals(actual), "Interrupted write replaced committed ink");
            check(restored.canUndo() && restored.canRedo(), "Draft history missing");
            restored.redo();
            restored.render(actual);
            check(both.equals(actual), "Redo lost ink");
            restored.undo();
            restored.render(actual);
            check(first.equals(actual), "Undo lost ink");
            restored.redo();
            restored.checkpoint();
        }
        // Simulate an interrupted write of the newest generation.
        Files.write(dir.resolve("draft-a"), new byte[]{0x43, 0x52});
        try (InkEngine previous = new InkEngine()) {
            check(previous.openRecovery(dir.toString()), "Prior generation not found");
            previous.render(actual);
            check(first.equals(actual) && previous.canRedo(), "Wrong fallback generation");
            previous.clearRecovery();
        }
        try (InkEngine clean = new InkEngine()) {
            check(!clean.openRecovery(dir.toString()), "Cleared draft resurrected");
        }
        Files.delete(dir.resolve("session.lock"));
        Files.delete(dir);
    }
}
