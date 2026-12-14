package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.content.Context;
import android.content.res.Configuration;
import java.util.Locale;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.GradientDrawable;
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
import android.widget.ListView;
import android.widget.SeekBar;
import android.widget.Spinner;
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
            Configuration config = new Configuration(getTargetContext().getResources().getConfiguration());
            config.setLocale(Locale.forLanguageTag("es"));
            Context es = getTargetContext().createConfigurationContext(config);
            check(MainActivity.documentIntent(es, MainActivity.PNG)
                .getStringExtra(Intent.EXTRA_TITLE).equals("Dibujo.png"), "Wrong Spanish filename");
            check(es.getString(R.string.undo).equals("Deshacer")
                && es.getString(R.string.layer_hidden, "Ink 1").equals("Oculta · Ink 1")
                && es.getString(R.string.percentage, es.getString(R.string.layer_opacity), 35)
                    .equals("Opacidad de la capa 35%"), "Spanish resource selection failed");
            report.putString("spanish", "PASS isolated Spanish labels and placeholders");
            byte[] prior = savedProject();
            scratch = Files.createTempDirectory(getTargetContext().getCacheDir().toPath(), "ink-").toFile();
            RecoveryProbe.run(scratch.toPath());
            LayerProbe.run(scratch.toPath());
            RasterProbe.run(scratch.toPath());
            AnimationProbe.run(scratch.toPath());
            report.putString("frames", "PASS five adjustments, stack order, PNG insertion, visibility, opacity, animated GIF, undo, redo, draft and reopen");
            report.putString("raster", "PASS independent PSD, alpha lock, soft brush, fill, pixel erase, blend, draft, layered PSD");
            try (InputStream input = getContext().getAssets().open("layers.crow")) {
                LayerProbe.fixture(ProjectFiles.read(input));
            }
            report.putString("layerDraft", "PASS crossing order, fixture, RGB, hidden ink, draft restore and history");
            File privateCopy = new File(scratch, "preview.crow");
            if (prior != null) Files.write(privateCopy.toPath(), prior);
            Intent intent = new Intent(getTargetContext(), MainActivity.class);
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            activity = startActivitySync(intent);
            waitForIdleSync();
            check(scratch.equals(activity.getFilesDir()) && scratch.equals(activity.getNoBackupFilesDir()),
                "Activity storage was not isolated");
            for (int i = 0; i < 60; i++) {
                runOnMainSync(() -> view = find(activity.findViewById(android.R.id.content), InkView.class));
                if (view != null && view.getWidth() > 0) break;
                SystemClock.sleep(50);
            }
            onUi(this::test);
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
                report.putString("exports", "PASS ten formats, PNG/WebP transparency, SVG geometry, PSD layers, MIME, names, provider readback");
            }
            layers();
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                rasterTools();
                animationTools();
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

    private static Button control(View root, int id) {
        Button button = root.findViewById(id);
        check(button != null, "Missing control " + root.getResources().getResourceName(id));
        return button;
    }

    private static <T extends View> T find(View node, Class<T> type) {
        if (type.isInstance(node)) return type.cast(node);
        if (node instanceof ViewGroup) {
            ViewGroup group = (ViewGroup) node;
            for (int i = 0; i < group.getChildCount(); i++) {
                T child = find(group.getChildAt(i), type);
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
            if (text != null && text.getText().toString().equals(activity.getString(R.string.ended))) {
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

    private void onUi(Runnable test) throws Throwable {
        runOnMainSync(() -> {
            try { test.run(); } catch (Throwable t) { failure = t; }
        });
        if (failure != null) throw failure;
        waitForIdleSync();
    }

    private void layoutLayers(View root) {
        // Android can defer the next traversal indefinitely while the screen is asleep.
        root.measure(View.MeasureSpec.makeMeasureSpec(root.getWidth(), View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(root.getHeight(), View.MeasureSpec.EXACTLY));
        root.layout(root.getLeft(), root.getTop(), root.getRight(), root.getBottom());
    }

    private void liveLayerAction(String action, View root, ListView list, Button up) {
        // The system can hide the entire window on the lock screen.
        String state = "ink=" + view.hasInput() + " shown=" + list.isShown() + " root=" + root.isShown()
            + " rows=" + list.getCount() + " selected=" + list.getCheckedItemPosition()
            + " up=" + up.isEnabled() + " surface=" + view.getWidth() + "x" + view.getHeight();
        report.putString("layer" + action, state);
        for (View v = list; v != root; v = (View) v.getParent()) {
            check(v.getVisibility() == View.VISIBLE, "Panel hidden on " + action + " " + state);
        }
        check(view.hasInput() && list.isAttachedToWindow() && list.isShown() == root.isShown()
            && list.getCount() == 2 && list.getCheckedItemPosition() == 1 && up.isEnabled(),
            "Panel action interrupted live ink on " + action + " " + state);
    }

    private void layers() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            Button layers = control(root, R.id.layers);
            send(pen(MotionEvent.ACTION_DOWN, -200, 90, .9f, 0));
            layers.performClick();
            check(view.hasInput() && ((View) find(root, ListView.class).getParent()).getVisibility() == View.GONE,
                "Layers cut off a live stroke");
            send(pen(MotionEvent.ACTION_UP, -200, 90, 0, 0));
            send(pen(MotionEvent.ACTION_DOWN, 200, -90, .9f, 0));
            send(pen(MotionEvent.ACTION_UP, 200, -90, 0, 0));
            layers.performClick();
        });
        ListView list = find(root, ListView.class);
        onUi(() -> {
            String before = list.getCount() + "/" + list.getChildCount();
            layoutLayers(root);
            String measured = list.getCount() + "/" + list.getChildCount()
                + " at " + list.getWidth() + "x" + list.getHeight();
            report.putString("layerLayout", before + " before traversal, " + measured + " after");
            check(list.getCount() == 2 && list.getChildCount() == 2, "Missing layer rows " + measured);
            check("Ink 2".equals(list.getItemAtPosition(0)) && "Ink 1".equals(list.getItemAtPosition(1)),
                "Wrong stacking order");
            check(!control(root, R.id.up).isEnabled() && control(root, R.id.down).isEnabled(), "Top boundary enabled");
            View row = list.getChildAt(1);
            long now = SystemClock.uptimeMillis();
            for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP}) {
                MotionEvent tap = MotionEvent.obtain(now, SystemClock.uptimeMillis(), action,
                    list.getWidth() / 2f, row.getTop() + row.getHeight() / 2f, 0);
                tap.setSource(InputDevice.SOURCE_TOUCHSCREEN);
                try { check(list.dispatchTouchEvent(tap), "List tap ignored"); }
                finally { tap.recycle(); }
            }
        });
        SystemClock.sleep(android.view.ViewConfiguration.getPressedStateDuration() + 100);
        onUi(() -> {
            measureCanvas();
            Button up = control(root, R.id.up), down = control(root, R.id.down);
            Button hide = control(root, R.id.visibility), delete = control(root, R.id.delete);
            Button toggleLayers = control(root, R.id.layers);
            check(list.getCheckedItemPosition() == 1 && up.isEnabled() && !down.isEnabled(), "Row selection failed");
            TextView row = (TextView) list.getChildAt(1);
            GradientDrawable swatch = (GradientDrawable) row.getCompoundDrawablesRelative()[0];
            check(swatch.getColor().getDefaultColor() == 0xff1b273d, "Wrong stroke swatch");
            for (int action : new int[]{MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_EXIT}) {
                MotionEvent hover = pen(action, 0, 0, 0, 0);
                hover.setLocation(up.getWidth()/2f, up.getHeight()/2f);
                try { up.dispatchGenericMotionEvent(hover); }
                finally { hover.recycle(); }
                check(up.isHovered() == (action == MotionEvent.ACTION_HOVER_ENTER), "Button hover stuck or absent");
            }
            int[] both = draw();
            send(pen(MotionEvent.ACTION_DOWN, 0, 140, .9f, 0));
            liveLayerAction("Pen", root, list, up);
            check(!Arrays.equals(draw(), both), "Pending stroke was never visible");
            for (Button action : new Button[]{up, hide, delete, toggleLayers}) {
                action.performClick();
                liveLayerAction(action.getText().toString(), root, list, up);
            }
            activity.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ESCAPE));
            liveLayerAction("Escape", root, list, up);
            ctrl(KeyEvent.KEYCODE_Z);
            check(Arrays.equals(draw(), both), "Layer action changed pending ink");
            hide.performClick();
            int[] one = draw();
            check(!Arrays.equals(one, both) && list.getItemAtPosition(1).equals(activity.getString(R.string.layer_hidden, "Ink 1")), "Hide failed");
            ctrl(KeyEvent.KEYCODE_Z);
            check(Arrays.equals(both, draw()), "Hide Undo failed");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(one, draw()), "Hide Redo failed");
            check(activity.getString(R.string.show).contentEquals(control(root, R.id.visibility).getText()),
                "Show label missing");
            control(root, R.id.visibility).performClick();
            check(Arrays.equals(both, draw()), "Show failed");
            up.performClick();
            check(list.getCheckedItemPosition() == 0 && list.getItemAtPosition(0).equals("Ink 1"), "Move up failed");
            ctrl(KeyEvent.KEYCODE_Z);
            check(list.getCheckedItemPosition() == 1 && list.getItemAtPosition(1).equals("Ink 1"), "Move Undo lost selection");
            ctrl(KeyEvent.KEYCODE_Y);
            check(list.getCheckedItemPosition() == 0 && list.getItemAtPosition(0).equals("Ink 1"), "Move Redo lost selection");
            down.performClick();
            check(list.getCheckedItemPosition() == 1 && !down.isEnabled(), "Move down failed");
            delete.performClick();
            check(list.getCount() == 1 && Arrays.equals(one, draw()), "Delete removed wrong stroke");
            control(root, R.id.undo).performClick();
            check(list.getCount() == 2 && Arrays.equals(both, draw()), "Delete Undo failed");
            control(root, R.id.redo).performClick();
            check(list.getCount() == 1 && Arrays.equals(one, draw()), "Delete Redo failed");
            control(root, R.id.undo).performClick();
            check(list.getItemAtPosition(0).equals("Ink 2"), "Lost top layer");
            hide.performClick();
            int[] hidden = draw();
            check(!Arrays.equals(hidden, both) && !Arrays.equals(hidden, one), "Wrong layer hidden");
            control(root, R.id.save).performClick();
            check(!control(root, R.id.save).isEnabled(), "Layer changes not saved");
            layoutLayers(root);
            list.performItemClick(list.getChildAt(1), 1, list.getItemIdAtPosition(1));
            check(list.getCheckedItemPosition() == 1, "Could not select bottom layer");
            control(root, R.id.reopen).performClick();
            check(list.getCheckedItemPosition() == 0 && list.getItemAtPosition(0).equals(activity.getString(R.string.layer_hidden, "Ink 2"))
                && Arrays.equals(hidden, draw()), "Private reopen lost layers or reused old selection");
            check(activity.getString(R.string.show).contentEquals(control(root, R.id.visibility).getText()),
                "Show label missing");
            control(root, R.id.visibility).performClick();
            check(Arrays.equals(both, draw()), "Reopen lost hidden ink");
            send(pen(MotionEvent.ACTION_DOWN, 0, 140, .9f, 0));
            send(pen(MotionEvent.ACTION_UP, 0, 140, 0, 0));
            check(list.getCount() == 3 && "Ink 3".equals(list.getItemAtPosition(0)), "New stroke was not visible on top");
            layoutLayers(root);
            list.performItemClick(list.getChildAt(1), 1, list.getItemIdAtPosition(1));
            delete.performClick();
            check(list.getCheckedItemPosition() == 1 && list.getItemAtPosition(1).equals("Ink 1"),
                "Delete failed to select adjacent lower layer");
            check(hide.requestFocusFromTouch(), "Layer control could not take keyboard focus");
            for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                activity.dispatchKeyEvent(new KeyEvent(action, KeyEvent.KEYCODE_ESCAPE));
            }
            check(((View) list.getParent()).getVisibility() == View.GONE && !list.isShown()
                && toggleLayers.hasFocus(), "Escape did not restore Layers focus");
            report.putString("layers", "PASS strokes, swatch, hover, tap selection, active pen protection, move, hide, delete, Undo/Redo, Save, Reopen and Escape");
        });
    }

    private void rasterTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            control(root, R.id.layers).performClick();
            layoutLayers(root);
            measureCanvas();
            ListView list = find(root, ListView.class);
            int before = list.getCount();
            control(root, R.id.add_paint).performClick();
            check(list.getCount() == before + 1 && list.getCheckedItemPosition() == 0
                && list.getItemAtPosition(0).toString().startsWith(activity.getString(R.string.paint_name, "")), "New raster not selected");
            check(activity.getString(R.string.paint).contentEquals(control(root, R.id.drawing_tool).getText()), "Paint tool did not activate");
            blank = draw();
            send(pen(MotionEvent.ACTION_HOVER_MOVE, 30, -170, 0, 0));
            check(changed() > 0, "Paint hover invisible");
            send(pen(MotionEvent.ACTION_HOVER_EXIT, 30, -170, 0, 0));
            send(pen(MotionEvent.ACTION_DOWN, -160, -170, .3f, 0));
            send(pen(MotionEvent.ACTION_MOVE, 160, -170, 1, 0));
            check(changed() > 0, "Live raster missing");
            send(pen(MotionEvent.ACTION_CANCEL, 0, 0, 0, 0));
            check(changed() == 0, "Cancelled raster left paint");
            send(pen(MotionEvent.ACTION_DOWN, -160, -170, .3f, 0));
            send(pen(MotionEvent.ACTION_MOVE, 160, -170, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 160, -170, 0, 0));
            int[] stroke = draw();
            check(changed() > 0, "No raster stroke");
            send(tool(MotionEvent.ACTION_DOWN, 140, -170, 1, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
            send(tool(MotionEvent.ACTION_UP, 140, -170, 0, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
            check(changed() > 0 && !Arrays.equals(stroke, draw()), "Pixel erase lost whole stroke or did nothing");
            ctrl(KeyEvent.KEYCODE_Z);
            check(Arrays.equals(stroke, draw()), "Pixel erase Undo lost raster");
            control(root, R.id.style).performClick();
        });
        onUi(() -> {
            for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                Spinner blend = find(window, Spinner.class);
                if (blend == null) continue;
                SeekBar opacity = find(window, SeekBar.class);
                opacity.setProgress(50);
                blend.setSelection(1);
                window.findViewById(android.R.id.button1).performClick();
                return;
            }
            throw new AssertionError("Layer style dialog missing");
        });
        onUi(() -> {
            int[] styled = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0 && !Arrays.equals(styled, draw()), "Style Undo lost stroke or left style");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(styled, draw()), "Style Redo mismatch");
            blank = styled;
            control(root, R.id.drawing_tool).performClick();
        });
        onUi(() -> {
            for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                ListView tools = find(window, ListView.class);
                if (tools == null) continue;
                for (int i = 0; i < tools.getCount(); i++) {
                    if (!activity.getString(R.string.fill_selected).equals(tools.getItemAtPosition(i))) continue;
                    tools.performItemClick(tools.getAdapter().getView(i, null, tools), i, tools.getItemIdAtPosition(i));
                    return;
                }
            }
            throw new AssertionError("Missing raster fill choice");
        });
        onUi(() -> {
            check(activity.getString(R.string.fill).contentEquals(control(root, R.id.drawing_tool).getText()), "Fill tool did not activate");
            send(pen(MotionEvent.ACTION_DOWN, 180, 120, 1, 0));
            send(pen(MotionEvent.ACTION_CANCEL, 180, 120, 0, 0));
            check(changed() == 0, "Palm cancellation applied a fill");
            send(pen(MotionEvent.ACTION_DOWN, 180, 120, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 180, 120, 0, 0));
            check(changed() > 1000, "Fill failed");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Fill Undo failed");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Raster reopen lost edits");
            report.putString("rasterTools", "PASS real layer tools, hover, pressured paint, pixel erase, style, fill, cancellation, Undo/Redo, Save and Reopen");
        });
    }

    private static View frameWindow() {
        for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
            if (window.findViewById(R.id.duration) != null) return window;
        }
        throw new AssertionError("Missing Frames dialog");
    }

    private void animationTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            blank = draw();
            control(root, R.id.effects).performClick();
        });
        onUi(() -> {
            for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                ListView effects = find(window, ListView.class);
                if (effects == null) continue;
                for (int i = 0; i < effects.getCount(); i++) {
                    if (!activity.getString(R.string.invert).equals(effects.getItemAtPosition(i))) continue;
                    effects.performItemClick(effects.getAdapter().getView(i, null, effects), i, effects.getItemIdAtPosition(i));
                    return;
                }
            }
            throw new AssertionError("Missing invert choice");
        });
        onUi(() -> {
            check(changed() > 0, "Adjustment did not change the selected layer");
            int[] adjusted = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Adjustment Undo changed artwork");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(draw(), adjusted), "Adjustment Redo changed artwork");
            blank = adjusted;
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View dialog = frameWindow();
            android.widget.EditText duration = dialog.findViewById(R.id.duration);
            duration.setText("19");
            control(dialog, android.R.id.button1).performClick();
            check(duration.getError() != null, "Accepted duration below GIF minimum");
            duration.setText("120");
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> {
            check(changed() == 0, "Capturing a frame changed the canvas");
            control(root, R.id.visibility).performClick();
            check(changed() > 0, "Hidden paint still visible");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View dialog = frameWindow();
            SeekBar scrub = dialog.findViewById(R.id.scrub);
            check(scrub != null && scrub.getMax() == 0, "First frame missing");
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0, "Undo frame changed visibility");
            ctrl(KeyEvent.KEYCODE_Y);
            control(root, R.id.visibility).performClick();
            check(changed() == 0, "Visibility restoration failed");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Effects lost when reopened");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View dialog = frameWindow();
            SeekBar scrub = dialog.findViewById(R.id.scrub);
            check(scrub.getMax() == 1 && scrub.getProgress() == 1, "Reopen lost frames");
            android.widget.ImageView preview = dialog.findViewById(R.id.frame_preview);
            Bitmap pixels = ((android.graphics.drawable.BitmapDrawable) preview.getDrawable()).getBitmap();
            Bitmap hidden = pixels.copy(Bitmap.Config.ARGB_8888, false);
            scrub.setProgress(0);
            check(!hidden.sameAs(pixels), "Frame preview did not update visibility");
            scrub.setProgress(1);
            check(hidden.sameAs(pixels), "Preview did not restore second frame");
            control(dialog, android.R.id.button2).performClick();
        });
        onUi(() -> {
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Preview mutated drawing");
            report.putString("frameTools", "PASS adjustment, capture, duration validation, Undo/Redo, save, reopen and frame preview");
        });
    }

    private void measureCanvas() {
        check(view != null && view.getWidth() > 0 && view.getHeight() > 0, "drawing view missing");
        cx = view.getWidth()/2f;
        cy = view.getHeight()/2f;
        scale = Math.min(cx/512f, cy/384f);
        bitmap = Bitmap.createBitmap(view.getWidth(), view.getHeight(), Bitmap.Config.ARGB_8888);
    }

    private void test() {
        measureCanvas();
        report.putString("view", bitmap.getWidth()+"x"+bitmap.getHeight());
        // An upgrade may reopen a previous drawing. Only the instrumented process changes.
        View root = activity.findViewById(android.R.id.content);
        Button undo = control(root, R.id.undo);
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
        ToggleButton toggle = (ToggleButton) control(root, R.id.eraser);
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
