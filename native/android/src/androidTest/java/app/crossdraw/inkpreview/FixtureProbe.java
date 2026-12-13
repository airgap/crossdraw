package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;

final class FixtureProbe {
    private static void replay(InkEngine engine, boolean dot) {
        engine.begin(128, 200, .1f);
        engine.push(384.5f, 200, .5f);
        engine.push(900, 200, 1);
        if (!engine.end()) throw new AssertionError("Pressure line rejected");
        if (dot) {
            engine.begin(256, 400, 1);
            if (!engine.end()) throw new AssertionError("Tap rejected");
        }
        engine.begin(80.25f, 700, .15f);
        engine.push(384, 480, 1);
        engine.push(924, 655, .45f);
        if (!engine.end()) throw new AssertionError("Angled line rejected");
    }

    static void run(byte[] fixture) throws IOException {
        int size = InkEngine.WIDTH * InkEngine.HEIGHT * 4;
        ByteBuffer whole = ByteBuffer.allocateDirect(size);
        ByteBuffer erased = ByteBuffer.allocateDirect(size);
        ByteBuffer actual = ByteBuffer.allocateDirect(size);
        try (InkEngine reference = new InkEngine(); InkEngine lines = new InkEngine()) {
            replay(reference, true);
            replay(lines, false);
            reference.render(whole);
            lines.render(erased);
            if (whole.equals(erased)) throw new AssertionError("Missing reference tap");
        }
        try (InkEngine loaded = new InkEngine(); InkEngine copy = new InkEngine()) {
            loaded.decode(fixture);
            loaded.render(actual);
            if (!whole.equals(actual)) throw new AssertionError("Fixture differs from gesture replay");
            loaded.beginErase(256, 400);
            if (!loaded.end()) throw new AssertionError("Eraser rejected");
            loaded.render(actual);
            if (!erased.equals(actual)) throw new AssertionError("Eraser should delete only the tap");
            loaded.undo();
            loaded.render(actual);
            if (!whole.equals(actual)) throw new AssertionError("Undo lost fixture pixels");
            loaded.redo();
            loaded.render(actual);
            if (!erased.equals(actual)) throw new AssertionError("Redo lost fixture pixels");
            copy.decode(loaded.encode());
            copy.render(actual);
            if (!erased.equals(actual)) throw new AssertionError("Reopened fixture differs after erasing");
        }
    }
}
