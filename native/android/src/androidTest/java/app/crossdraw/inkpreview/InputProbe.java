package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.MotionEvent.PointerCoords;
import android.view.MotionEvent.PointerProperties;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.ToggleButton;
import android.widget.TextView;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.util.Arrays;

public final class InputProbe extends Instrumentation {
    private final Bundle report = new Bundle();
    private Activity activity;
    private InkView view;
    private long down;
    private float cx, cy, scale;
    private Bitmap bitmap;
    private int[] blank;
    private Throwable failure;
    private File scratch;

    @Override public Activity newActivity(ClassLoader loader, String name, Intent intent)
            throws ClassNotFoundException, IllegalAccessException, InstantiationException {
        if (!MainActivity.class.getName().equals(name)) return super.newActivity(loader, name, intent);
        // Isolate both persistence locations before the Activity loads a file or opens a lock.
        return new MainActivity() {
            @Override public File getFilesDir() { return scratch; }
            @Override public File getNoBackupFilesDir() { return scratch; }
        };
    }

    @Override public void onCreate(Bundle options) { start(); }

    @Override public void onStart() {
        try {
            byte[] prior = savedProject();
            scratch = Files.createTempDirectory(getTargetContext().getCacheDir().toPath(), "ink-").toFile();
            RecoveryProbe.run(scratch.toPath());
            File privateCopy = new File(scratch, "preview.crow");
            if (prior != null) Files.write(privateCopy.toPath(), prior);
            Intent intent = new Intent(getTargetContext(), MainActivity.class);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            activity = startActivitySync(intent);
            waitForIdleSync();
            check(scratch.equals(activity.getFilesDir()) && scratch.equals(activity.getNoBackupFilesDir()),
                "Activity storage was not isolated");
            for (int i = 0; i < 60; i++) {
                runOnMainSync(() -> view = find(activity.findViewById(android.R.id.content)));
                if (view != null && view.getWidth() > 0) break;
                SystemClock.sleep(50);
            }
            runOnMainSync(() -> {
                try { test(); } catch (Throwable t) { failure = t; }
            });
            if (failure != null) throw failure;
            check(new File(scratch, "ink-drafts/draft-b").isFile(), "No checkpoint from UI edit");
            check(prior == null ? !privateCopy.exists() : Arrays.equals(prior, Files.readAllBytes(privateCopy.toPath())),
                "Checkpoint replaced the isolated private file");
            report.putString("draft", "PASS isolated checkpoint, lock, interruption, restore, brush, Undo/Redo and clear");
            try (InputStream input = getContext().getAssets().open("pressure.crow")) {
                FixtureProbe.run(ProjectFiles.read(input));
                report.putString("fixture", "PASS exact pressure pixels, erase tap, Undo, Redo and reopen");
            }
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                ProviderProbe.run(getTargetContext());
                report.putString("provider", "PASS copy, byte verification, reopen, original and alias protection");
                report.putString("exports", "PASS PNG pixels, SVG geometry, MIME, names and provider readback");
            }
            check(Arrays.equals(prior, savedProject()), "Private file changed during input or provider probe");
            report.putString("private", prior == null ? "PASS no file created" : "PASS unchanged saved drawing");
            report.putString("result", "PASS native Android MotionEvent injection");
            finish(Activity.RESULT_OK, report);
        } catch (Throwable t) {
            report.putString("failure", android.util.Log.getStackTraceString(t));
            finish(Activity.RESULT_CANCELED, report);
        }
    }

    private byte[] savedProject() throws IOException {
        File saved = new File(getTargetContext().getFilesDir(), "preview.crow");
        if (!saved.exists()) return null;
        try (InputStream input = Files.newInputStream(saved.toPath())) {
            return ProjectFiles.read(input);
        }
    }

    private static Button control(View node, String name) {
        if (node instanceof Button && (name.contentEquals(((Button) node).getText())
            || name.equals(node.getContentDescription()))) return (Button) node;
        if (node instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) node;
            for (int i = 0; i < group.getChildCount(); i++) {
                Button child = control(group.getChildAt(i), name);
                if (child != null) return child;
            }
        }
        return null;
    }

    private static InkView find(View node) {
        if (node instanceof InkView) return (InkView) node;
        if (node instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) node;
            for (int i = 0; i < group.getChildCount(); i++) {
                InkView child = find(group.getChildAt(i));
                if (child != null) return child;
            }
        }
        return null;
    }

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    private PointerCoords point(float x, float y, float pressure) {
        PointerCoords coords = new PointerCoords();
        coords.x = cx + x * scale;
        coords.y = cy + y * scale;
        coords.pressure = pressure;
        return coords;
    }

    private MotionEvent pen(int action, float x, float y, float pressure, int flags) {
        return tool(action, x, y, pressure, flags, MotionEvent.TOOL_TYPE_STYLUS, 0);
    }

    private MotionEvent tool(int action, float x, float y, float pressure, int flags, int type, int buttons) {
        PointerProperties prop = new PointerProperties();
        prop.id = 3;
        prop.toolType = type;
        if (action == MotionEvent.ACTION_DOWN) down = SystemClock.uptimeMillis();
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 1,
            new PointerProperties[]{prop}, new PointerCoords[]{point(x,y,pressure)},
            0, buttons, 1, 1, 0, 0, type == MotionEvent.TOOL_TYPE_MOUSE
                ? InputDevice.SOURCE_MOUSE : InputDevice.SOURCE_STYLUS, flags);
    }

    private MotionEvent pair(int action, int firstTool, int secondTool) {
        PointerProperties a = new PointerProperties();
        a.id = 3;
        a.toolType = firstTool;
        PointerProperties b = new PointerProperties();
        b.id = 7;
        b.toolType = secondTool;
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 2,
            new PointerProperties[]{a, b},
            new PointerCoords[]{point(-160, 40, .9f), point(180, 110, .9f)},
            0, 0, 1, 1, 0, 0, InputDevice.SOURCE_STYLUS, 0);
    }

    private void interruptedCommands() {
        for (int button : new int[]{MotionEvent.BUTTON_SECONDARY, MotionEvent.BUTTON_TERTIARY}) {
            send(tool(MotionEvent.ACTION_DOWN, 120, 110, 1, 0, MotionEvent.TOOL_TYPE_MOUSE, button));
            send(tool(MotionEvent.ACTION_MOVE, 130, 120, 1, 0, MotionEvent.TOOL_TYPE_MOUSE, button));
            send(tool(MotionEvent.ACTION_UP, 130, 120, 0, 0, MotionEvent.TOOL_TYPE_MOUSE, 0));
            check(!view.hasInput() && changed() == 0, "secondary button drew ink");
        }
        send(tool(MotionEvent.ACTION_DOWN, 120, 110, 1, 0, MotionEvent.TOOL_TYPE_MOUSE, MotionEvent.BUTTON_PRIMARY));
        send(tool(MotionEvent.ACTION_UP, 120, 110, 0, 0, MotionEvent.TOOL_TYPE_MOUSE, 0));
        check(changed() > 0, "primary mouse button ignored");
        ctrl(KeyEvent.KEYCODE_Z);
        int[] fresh = draw();
        send(pen(MotionEvent.ACTION_DOWN, -170, 25, .8f, 0));
        ctrl(KeyEvent.KEYCODE_S);
        check(view.hasInput(), "Save cut off the pen");
        ctrl(KeyEvent.KEYCODE_O);
        check(view.hasInput(), "Open cut off the pen");
        send(pen(MotionEvent.ACTION_MOVE, 250, 25, .8f, 0));
        send(pen(MotionEvent.ACTION_UP, 250, 25, 0, 0));
        int end = Math.round(cy + 25*scale)*bitmap.getWidth() + Math.round(cx + 240*scale);
        check(fresh[end] != draw()[end], "missing last stroke segment");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed()==0, "shortcut split one stroke into multiple edits");
        report.putString("shortcuts", "PASS live pen survives Ctrl+S/O and only primary mouse draws");
    }

    private void staleResult() {
        File target = new File(scratch, "stale.png");
        Intent result = new Intent().setData(android.net.Uri.fromFile(target));
        ((MainActivity) activity).onActivityResult(MainActivity.PNG, Activity.RESULT_OK, result);
        boolean retry = false;
        for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
            TextView text = window.findViewById(android.R.id.message);
            if (text != null && text.getText().toString().contains("Please choose the file again")) {
                retry = true;
                window.findViewById(android.R.id.button1).performClick();
            }
        }
        check(retry && !target.exists(), "lost-session callback did not fail closed");
        report.putString("lifecycle", "PASS lost picker session requests retry without writing");
    }

    private void multiPointer() {
        int next = 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT;
        int finger = MotionEvent.TOOL_TYPE_FINGER, stylus = MotionEvent.TOOL_TYPE_STYLUS;
        send(pen(MotionEvent.ACTION_DOWN, -160, 40, .9f, 0));
        int[] penOnly = draw();
        send(pair(MotionEvent.ACTION_POINTER_DOWN | next, stylus, finger));
        send(pair(MotionEvent.ACTION_MOVE, stylus, finger));
        send(pair(MotionEvent.ACTION_POINTER_UP | next, stylus, finger));
        send(pen(MotionEvent.ACTION_UP, -160, 40, 0, 0));
        check(Arrays.equals(penOnly, draw()), "second finger changed pen stroke");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed() == 0, "extra palm stroke committed");

        send(tool(MotionEvent.ACTION_DOWN, -160, 40, .9f, 0, finger, 0));
        send(pair(MotionEvent.ACTION_POINTER_DOWN | next, finger, stylus));
        send(pair(MotionEvent.ACTION_MOVE, finger, stylus));
        send(pair(MotionEvent.ACTION_POINTER_UP | next, finger, stylus));
        send(tool(MotionEvent.ACTION_UP, -160, 40, 0, 0, finger, 0));
        int[] switched = draw();
        int palm = Math.round(cy + 40*scale)*bitmap.getWidth() + Math.round(cx - 160*scale);
        int ink = Math.round(cy + 110*scale)*bitmap.getWidth() + Math.round(cx + 180*scale);
        check(switched[palm]==blank[palm] && switched[ink]!=blank[ink], "pen failed to replace palm");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed()==0, "pen takeover created extra history");

        send(pen(MotionEvent.ACTION_DOWN, -160, 40, .9f, 0));
        view.onWindowFocusChanged(false);
        send(pen(MotionEvent.ACTION_MOVE, 230, 70, .9f, 0));
        send(pen(MotionEvent.ACTION_UP, 230, 70, 0, 0));
        view.onWindowFocusChanged(true);
        check(changed()==0, "focus loss left live ink");
        report.putString("pointers", "PASS palm after pen, pen after palm and focus loss");
    }

    private void send(MotionEvent event) {
        try {
            boolean ok = event.getActionMasked() == MotionEvent.ACTION_HOVER_MOVE
                || event.getActionMasked() == MotionEvent.ACTION_HOVER_EXIT
                ? view.dispatchGenericMotionEvent(event) : view.dispatchTouchEvent(event);
            check(ok, "unhandled stylus event " + event.getActionMasked());
        } finally { event.recycle(); }
    }

    private void ctrl(int key) {
        long now = SystemClock.uptimeMillis();
        for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
            check(activity.dispatchKeyEvent(new KeyEvent(now, now, action, key, 0,
                KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON)), "unhandled key " + key);
        }
    }

    private int[] draw() {
        Canvas canvas = new Canvas(bitmap);
        view.draw(canvas);
        int[] data = new int[bitmap.getWidth()*bitmap.getHeight()];
        bitmap.getPixels(data,0,bitmap.getWidth(),0,0,bitmap.getWidth(),bitmap.getHeight());
        return data;
    }

    private int changed() {
        int count = 0;
        int[] frame = draw();
        for (int i = 0; i < frame.length; i++) if (frame[i] != blank[i]) count++;
        return count;
    }

    private void stroke(float pressure) {
        send(pen(MotionEvent.ACTION_DOWN, -325, 26, pressure, 0));
        MotionEvent move = pen(MotionEvent.ACTION_MOVE, 0, -210, pressure, 0);
        move.addBatch(SystemClock.uptimeMillis() + 1, new PointerCoords[]{point(325,26,pressure)}, 0);
        check(move.getHistorySize() == 1, "coalescing failed");
        send(move);
        send(pen(MotionEvent.ACTION_UP, 390, 320, 0, 0));
    }

    private void test() {
        check(view != null && view.getWidth() > 0 && view.getHeight() > 0, "drawing view missing");
        cx = view.getWidth()/2f;
        cy = view.getHeight()/2f;
        scale = Math.min(cx/512f, cy/384f);
        bitmap = Bitmap.createBitmap(view.getWidth(), view.getHeight(), Bitmap.Config.ARGB_8888);
        report.putString("view", bitmap.getWidth()+"x"+bitmap.getHeight());
        // An upgrade may reopen a previous drawing. Only the instrumented process changes.
        View root = activity.findViewById(android.R.id.content);
        Button undo = control(root, "Undo");
        int prior = 0;
        while (undo.isEnabled()) {
            check(++prior <= 1024, "Cannot clear in-memory drawing");
            ctrl(KeyEvent.KEYCODE_Z);
        }
        report.putInt("initialLayers", prior);
        blank = draw();
        multiPointer();
        interruptedCommands();
        send(pen(MotionEvent.ACTION_HOVER_MOVE, 0, 0, 0, 0));
        check(changed() > 0, "no hover ring");
        send(pen(MotionEvent.ACTION_HOVER_EXIT, 0, 0, 0, 0));
        check(changed() == 0, "hover persisted");
        report.putString("hover","PASS visible ring and clean exit");
        send(pen(MotionEvent.ACTION_DOWN, -250, -25, .7f, 0));
        send(pen(MotionEvent.ACTION_MOVE, 250, 25, .7f, 0));
        check(changed() > 0, "live stroke missing");
        send(pen(MotionEvent.ACTION_CANCEL, 0, 0, 0, 0));
        check(changed() == 0, "ACTION_CANCEL retained pixels");
        send(pen(MotionEvent.ACTION_DOWN, -250, -25, .7f, 0));
        send(pen(MotionEvent.ACTION_UP, 250, 25, .7f, MotionEvent.FLAG_CANCELED));
        check(changed() == 0, "FLAG_CANCELED retained pixels");
        report.putString("cancel","PASS live ink and both cancellation paths");
        stroke(.15f);
        int light = changed();
        check(light > 0, "light stroke missing");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed()==0, "Ctrl+Z did not restore initial drawing");
        ctrl(KeyEvent.KEYCODE_Y);
        check(changed()==light, "Ctrl+Y did not restore light stroke");
        ctrl(KeyEvent.KEYCODE_Z);
        stroke(.95f);
        int heavy = changed();
        check(heavy > light*1.6,"pressure footprint " + light + " vs " + heavy);
        int apex = Math.round(cy-210*scale)*bitmap.getWidth()+Math.round(cx);
        int tail = Math.round(cy+240*scale)*bitmap.getWidth()+Math.round(cx+372*scale);
        int[] result = draw();
        check(result[apex]!=blank[apex],"historical apex missing");
        check(result[tail]==blank[tail],"zero pressure release drew tail");
        ToggleButton toggle = (ToggleButton) control(root, "Whole-stroke eraser");
        send(tool(MotionEvent.ACTION_DOWN, 0, 210, .7f, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
        send(tool(MotionEvent.ACTION_UP, 0, 210, 0, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
        check(changed()==heavy, "eraser miss changed ink");
        for (int mode = 0; mode < 3; mode++) {
            if (mode == 0) toggle.performClick();
            int type = mode == 1 ? MotionEvent.TOOL_TYPE_ERASER : MotionEvent.TOOL_TYPE_STYLUS;
            int buttons = mode == 2 ? MotionEvent.BUTTON_STYLUS_PRIMARY : 0;
            send(tool(MotionEvent.ACTION_DOWN, 0, -210, .7f, 0, type, buttons));
            send(tool(MotionEvent.ACTION_CANCEL, 0, -210, 0, 0, type, 0));
            check(changed()==heavy, "cancelled erasure changed ink");
            send(tool(MotionEvent.ACTION_DOWN, 0, -210, .7f, 0, type, buttons));
            send(tool(MotionEvent.ACTION_UP, 0, -210, 0, 0, type, 0));
            check(changed()==0, "whole-stroke eraser " + mode);
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed()==heavy, "eraser Undo");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed()==0, "eraser Redo");
            ctrl(KeyEvent.KEYCODE_Z);
            if (mode == 0) toggle.performClick();
        }
        report.putString("eraser", "PASS toggle, eraser tip, stylus barrel, cancellation, Undo and Redo");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed()==0,"final Undo did not restore drawing");
        send(pen(MotionEvent.ACTION_DOWN, 0, -381, .85f, 0));
        send(pen(MotionEvent.ACTION_UP, 0, -381, 0, 0));
        int[] edge = draw();
        check(!Arrays.equals(edge, blank), "missing mark at edge");
        toggle.performClick();
        send(pen(MotionEvent.ACTION_DOWN, -140, -330, .8f, 0));
        send(pen(MotionEvent.ACTION_MOVE, -140, -410, .8f, 0));
        send(pen(MotionEvent.ACTION_MOVE, 140, -410, .8f, 0));
        send(pen(MotionEvent.ACTION_UP, 140, -410, 0, 0));
        toggle.performClick();
        check(Arrays.equals(edge, draw()), "margin eraser removed edge ink");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed() == 0, "margin eraser miss created an undo entry");
        report.putString("edge", "PASS ink preserved across off-page eraser motion");
        report.putString("pressure", "PASS light=" + light + " heavy=" + heavy);
        report.putString("history", "PASS batched apex, zero-pressure release, Ctrl+Z/Y");
        if (android.os.Build.VERSION.SDK_INT >= 29) staleResult();
    }
}
