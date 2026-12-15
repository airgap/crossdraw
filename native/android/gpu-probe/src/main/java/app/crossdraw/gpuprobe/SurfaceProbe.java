package app.crossdraw.gpuprobe;

import android.app.Activity;
import android.app.Instrumentation;
import android.app.UiAutomation;
import android.content.Intent;
import android.graphics.Bitmap;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.util.Log;
import android.view.Gravity;
import android.view.PixelCopy;
import android.view.Surface;
import android.view.View;
import android.widget.FrameLayout;
import java.util.Arrays;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.TimeUnit;

public final class SurfaceProbe extends Instrumentation {
    private static final String[] SMALL = {"pressure", "layers", "reopen", "resume"};
    private static final String[] LARGE = {"black", "blue", "undo", "redo", "warm", "warm-again",
            "moved", "moved-warm", "original", "moved-again"};
    private final Handler main = new Handler(Looper.getMainLooper());
    private final byte[][] refs = new byte[3][];
    private Paper paper;
    private UiAutomation ui;
    private Surface surface;
    private boolean large;
    private int frames, width, height;

    // Native code posts each frame and releases the window lock before it calls capture,
    // so capture can block on the UI thread without deadlocking the compositor.
    private native void exercise(Surface surface, boolean large);

    @Override public void onCreate(Bundle arguments) {
        super.onCreate(arguments);
        start();
    }

    @Override public void onStart() {
        Bundle result = new Bundle();
        int code = Activity.RESULT_CANCELED;
        try {
            probe();
            code = Activity.RESULT_OK;
        } catch (Throwable e) {
            result.putString("failure", Log.getStackTraceString(e));
        } finally {
            try {
                if (paper != null) runOnMainSync(paper::finish);
            } catch (Throwable e) {
                code = Activity.RESULT_CANCELED;
                result.putString("finishFailure", Log.getStackTraceString(e));
            }
            if (code == Activity.RESULT_OK) result.putString("result", "PASS " + (SMALL.length + LARGE.length) + " frames");
            finish(code, result);
        }
    }

    private void probe() {
        System.loadLibrary("gpu_probe");
        ui = getUiAutomation();
        paper = (Paper) startActivitySync(new Intent(getTargetContext(), Paper.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        surface = waitFor(1024, 768, 1, 0);
        boolean[] roomy = new boolean[1];
        runOnMainSync(() -> {
            View mount = (View) paper.view.getParent();
            roomy[0] = mount.getWidth() >= 1301 && mount.getHeight() >= 1031 && mount.getWidth() > mount.getHeight();
        });
        require(roomy[0], "needs a landscape tablet with at least 1301x1031 px of content area");
        pass(false);
        cycleSurface();
        runOnMainSync(() -> paper.view.setLayoutParams(new FrameLayout.LayoutParams(1301, 1031, Gravity.CENTER)));
        surface = waitFor(1301, 1031, 2, 1);
        pass(true);
        waitFor(1301, 1031, 2, 1);
    }

    private void pass(boolean large) {
        this.large = large;
        frames = 0;
        Arrays.fill(refs, null);
        exercise(surface, large);
        int expected = (large ? LARGE : SMALL).length;
        require(frames == expected, "expected " + expected + " frames, got " + frames);
    }

    private void capture(String stage, String source, byte[] ref) throws Exception {
        String[] stages = large ? LARGE : SMALL;
        require(frames < stages.length && stages[frames].equals(stage), "unexpected stage " + stage);
        require(ref.length == width * height * 4, "bad reference size");
        status(stage, source);
        int[] origin = new int[2];
        boolean[] intact = new boolean[1];
        runOnMainSync(() -> {
            paper.view.getLocationOnScreen(origin);
            intact[0] = paper.w == width && paper.h == height && surface.isValid();
        });
        require(intact[0], "Surface changed or died before capturing " + stage);
        Bitmap copy = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888);
        String copyError = "no PixelCopy data";
        // Presentation is asynchronous. A posted buffer can reach the compositor a few vsyncs later, so retry a bounded number of times.
        for (int i = 0; i < 20 && copyError != null; i++) {
            ArrayBlockingQueue<Integer> done = new ArrayBlockingQueue<>(1);
            runOnMainSync(() -> PixelCopy.request(paper.view, copy, done::add, main));
            Integer code = done.poll(5, TimeUnit.SECONDS);
            require(code != null, "PixelCopy timed out");
            if (code == PixelCopy.SUCCESS) copyError = mismatch(copy, ref);
            else require(code == PixelCopy.ERROR_SOURCE_NO_DATA, "PixelCopy error " + code);
            if (copyError != null) SystemClock.sleep(50);
        }
        copy.recycle();
        String screenError = "no screenshot";
        for (int i = 0; i < 20 && screenError != null; i++) {
            Bitmap screen = ui.takeScreenshot();
            require(screen != null, "UiAutomation screenshot failed");
            require(origin[0] >= 0 && origin[1] >= 0 && origin[0] + width <= screen.getWidth()
                    && origin[1] + height <= screen.getHeight(), "Surface extends past the display");
            Bitmap crop = Bitmap.createBitmap(screen, origin[0], origin[1], width, height);
            screenError = mismatch(crop, ref);
            crop.recycle();
            screen.recycle();
            if (screenError != null) SystemClock.sleep(100);
        }
        require(copyError == null && screenError == null, stage + " PixelCopy=" + copyError + " screen=" + screenError);
        if (!large && frames == 0) checkPressure(ref);
        if (!large && frames == 1) {
            require((argb(ref, 384 * width + 510) & 0xffffff) == 0x2e5ed8, "(510,384) is not 46/94/216");
            require(argb(ref, 620 * width + 215) == 0xffffffff, "(215,620) is not white");
        }
        switch (stage) {
            case "pressure":
            case "black":
                refs[0] = ref;
                break;
            case "layers":
            case "blue":
                require(!Arrays.equals(refs[0], ref), "A and B are identical");
                refs[1] = ref;
                break;
            case "undo":
            case "reopen":
                require(Arrays.equals(refs[0], ref), stage + " differs from A");
                break;
            case "resume":
            case "redo":
            case "warm":
            case "warm-again":
            case "original":
                require(Arrays.equals(refs[1], ref), stage + " differs from B");
                break;
            case "moved":
                require(!Arrays.equals(refs[0], ref) && !Arrays.equals(refs[1], ref), "cel edit did not change geometry");
                refs[2] = ref;
                break;
            case "moved-warm":
            case "moved-again":
                require(Arrays.equals(refs[2], ref), stage + " differs from the moved cel");
                break;
            default:
                throw new AssertionError("No reference check for " + stage);
        }
        frames++;

        status(stage, "PASS " + width + "x" + height);
    }

    private void checkPressure(byte[] ref) {
        require(dark(ref, 256, 400), "tap at (256,400) is not dark");
        require(argb(ref, 410 * width + 256) == 0xffffffff, "(256,410) is not white");
        int previous = 0;
        for (int x : new int[] {144, 384, 860}) {
            int run = 0;
            for (int y = 185; y <= 214; y++) if (dark(ref, x, y)) run++;
            require(run > previous, "stroke width " + run + " at x=" + x + " does not exceed " + previous);
            previous = run;
        }
    }

    private void cycleSurface() {
        runOnMainSync(() -> paper.view.setVisibility(View.GONE));
        boolean[] gone = new boolean[1];
        for (int i = 0; i < 50 && !gone[0]; i++) {
            SystemClock.sleep(100);
            runOnMainSync(() -> gone[0] = paper.created == 1 && paper.destroyed == 1 && !surface.isValid());
        }
        require(gone[0], "suspend did not destroy the Surface");
        status("suspend", "Surface destroyed");
        runOnMainSync(() -> paper.view.setVisibility(View.VISIBLE));
        waitFor(1024, 768, 2, 1);
    }

    private Surface waitFor(int w, int h, int created, int destroyed) {
        Surface[] ready = new Surface[1];
        String[] state = new String[1];
        for (int i = 0; i < 100 && ready[0] == null; i++) {
            if (i > 0) SystemClock.sleep(100);
            runOnMainSync(() -> {
                Surface s = paper.view.getHolder().getSurface();
                state[0] = paper.w + "x" + paper.h + " callbacks=" + paper.created + "/" + paper.destroyed;
                if (paper.hasWindowFocus() && paper.w == w && paper.h == h && paper.created == created
                        && paper.destroyed == destroyed && s.isValid()) ready[0] = s;
            });
        }
        require(ready[0] != null, "Surface not ready: " + state[0]);
        width = w;
        height = h;
        waitForIdleSync();
        status("surface", state[0]);
        return ready[0];
    }

    private boolean dark(byte[] rgba, int x, int y) {
        int j = 4 * (y * width + x);
        return (rgba[j] & 255) < 128;
    }

    private static int argb(byte[] rgba, int i) {
        int j = 4 * i;
        return (rgba[j + 3] & 255) << 24 | (rgba[j] & 255) << 16 | (rgba[j + 1] & 255) << 8 | (rgba[j + 2] & 255);
    }

    private static String mismatch(Bitmap bitmap, byte[] rgba) {
        int w = bitmap.getWidth(), h = bitmap.getHeight();
        int[] pixels = new int[w * h];
        bitmap.getPixels(pixels, 0, w, 0, 0, w, h);
        for (int i = 0; i < pixels.length; i++) {
            int want = argb(rgba, i);
            if (pixels[i] != want) return String.format(java.util.Locale.ROOT, "(%d,%d) %08x instead of %08x", i % w, i / w, pixels[i], want);
        }
        return null;
    }

    private void status(String label, String source) {
        Bundle b = new Bundle();
        b.putString("label", label);
        b.putString("source", source);
        b.putString(REPORT_KEY_STREAMRESULT, label + " " + source + "\n");
        sendStatus(2, b);
    }

    private static void require(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }
}
