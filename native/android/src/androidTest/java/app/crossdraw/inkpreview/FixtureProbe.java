package app.crossdraw.inkpreview;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;

final class FixtureProbe {
    private static void replay(InkEngine engine, boolean dot) {
        engine.begin(128, 200, .1f, 0);
        engine.push(384.5f, 200, .5f);
        engine.push(900, 200, 1);
        if (!engine.end()) throw new AssertionError("Pressure line rejected");
        if (dot) {
            engine.begin(256, 400, 1, 0);
            if (!engine.end()) throw new AssertionError("Tap rejected");
        }
        engine.begin(80.25f, 700, .15f, 0);
        engine.push(384, 480, 1);
        engine.push(924, 655, .45f);
        if (!engine.end()) throw new AssertionError("Angled line rejected");
    }

    static void run(byte[] fixture) throws IOException {
        int size = InkEngine.WIDTH * InkEngine.HEIGHT * 4;
        ByteBuffer whole = ByteBuffer.allocateDirect(size);
        ByteBuffer erased = ByteBuffer.allocateDirect(size);
        byte[] fresh;
        byte[] geometry;
        byte[] remaining;
        try (InkEngine reference = new InkEngine(); InkEngine lines = new InkEngine()) {
            replay(reference, true);
            replay(lines, false);
            fresh = reference.encode();
            geometry = reference.svg();
            remaining = lines.svg();
            reference.render(whole);
            lines.render(erased);
            if (whole.equals(erased)) throw new AssertionError("Missing reference tap");
        }
        checkHistory(fresh, whole, erased);

        // The original file accumulates alpha at overlapping samples. Its SVG
        // geometry still matches new ink, while the edge pixels must differ.
        try (InkEngine legacy = new InkEngine()) {
            legacy.decode(fixture);
            if (!Arrays.equals(geometry, legacy.svg())) throw new AssertionError("Legacy pressure geometry changed");
            ByteBuffer original = ByteBuffer.allocateDirect(size);
            legacy.render(original);
            if (whole.equals(original)) throw new AssertionError("Legacy pressure coverage lost");
            legacy.deleteLayer(1);
            if (!Arrays.equals(remaining, legacy.svg())) throw new AssertionError("Missing pressure lines");
            legacy.render(erased);
            if (original.equals(erased)) throw new AssertionError("Missing legacy tap");
            checkHistory(fixture, original, erased);
        }
    }

    private static void checkHistory(byte[] fixture, ByteBuffer whole, ByteBuffer erased) throws IOException {
        ByteBuffer actual = ByteBuffer.allocateDirect(whole.capacity());
        try (InkEngine loaded = new InkEngine(); InkEngine copy = new InkEngine()) {
            loaded.decode(fixture);
            loaded.render(actual);
            if (!whole.equals(actual)) throw new AssertionError("Reopened fixture differs from reference");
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
