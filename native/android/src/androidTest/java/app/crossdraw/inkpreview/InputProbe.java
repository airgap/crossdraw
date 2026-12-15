package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.Instrumentation;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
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
import android.view.accessibility.AccessibilityNodeInfo;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.ListView;
import android.widget.LinearLayout;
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
    private volatile Activity latest;
    private volatile boolean compact, shortWindow;
    private InkView view;
    private long down;
    private float cx, cy, scale;
    private Bitmap bitmap;
    private int[] blank;
    private Throwable failure;
    private File scratch;
    private File pointTarget;
    private final LetteringProbe letters = new LetteringProbe();

    @Override public Activity newActivity(ClassLoader loader, String name, Intent intent)
            throws ClassNotFoundException, IllegalAccessException, InstantiationException {
        if (LetteringActivity.class.getName().equals(name)) return letters.create();
        if (!MainActivity.class.getName().equals(name)) return super.newActivity(loader, name, intent);
        // Isolate both persistence locations before the Activity loads a file or opens a lock.
        return new MainActivity() {
            @Override protected void attachBaseContext(Context context) {
                if (compact) {
                    Configuration configuration = new Configuration();
                    configuration.screenWidthDp = shortWindow ? 640 : 360;
                    configuration.screenHeightDp = shortWindow ? 400 : 640;
                    configuration.fontScale = shortWindow ? 1.5f : 1.25f;
                    context = context.createConfigurationContext(configuration);
                }
                super.attachBaseContext(context);
            }
            @Override protected void onCreate(Bundle state) {
                super.onCreate(state);
                latest = this;
            }
            private Context pointDocuments;

            @Override public Context getApplicationContext() {
                return pointDocuments == null ? super.getApplicationContext() : pointDocuments;
            }

            @Override public void startActivityForResult(Intent intent, int request) {
                if (pointTarget == null) {
                    super.startActivityForResult(intent, request);
                    return;
                }
                check(Intent.ACTION_CREATE_DOCUMENT.equals(intent.getAction())
                    && "application/octet-stream".equals(intent.getType())
                    && getString(R.string.project_copy).equals(intent.getStringExtra(Intent.EXTRA_TITLE)),
                    "Invalid point copy picker");
                ProviderProbe provider = new ProviderProbe(pointTarget);
                android.content.pm.ProviderInfo info = new android.content.pm.ProviderInfo();
                info.authority = "app.crossdraw.inkpreview.probe";
                provider.attachInfo(getApplicationContext(), info);
                android.content.ContentResolver resolver = android.content.ContentResolver.wrap(provider);
                pointDocuments = new android.content.ContextWrapper(super.getApplicationContext()) {
                    @Override public android.content.ContentResolver getContentResolver() { return resolver; }
                };
                android.net.Uri uri = android.net.Uri.parse("content://" + info.authority + "/point-copy");
                onActivityResult(request, RESULT_OK, new Intent().setData(uri));
                pointDocuments = null;
                pointTarget = null;
            }

            @Override public File getFilesDir() { return scratch; }
            @Override public File getNoBackupFilesDir() { return scratch; }
        };
    }

    @Override public void onCreate(Bundle options) { start(); }

    @Override public void onStart() {
        try {
            check((getTargetContext().getApplicationInfo().flags & ApplicationInfo.FLAG_ALLOW_BACKUP) == 0,
                "The preview must keep private artwork out of backups");
            Configuration config = new Configuration(getTargetContext().getResources().getConfiguration());
            config.setLocale(Locale.forLanguageTag("es"));
            Context es = getTargetContext().createConfigurationContext(config);
            check(MainActivity.documentIntent(es, MainActivity.PNG)
                .getStringExtra(Intent.EXTRA_TITLE).equals("Dibujo.png"), "Wrong Spanish filename");
            check(es.getString(R.string.undo).equals("Deshacer")
                && es.getString(R.string.layer_hidden, "Ink 1").equals("Oculta · Ink 1")
                && es.getString(R.string.percentage, es.getString(R.string.layer_opacity), 35)
                    .equals("Opacidad de la capa 35%"), "Spanish resource selection failed");
            check(MainActivity.documentIntent(es, MainActivity.PNG + MainActivity.Output.PAGES.ordinal())
                .getStringExtra(Intent.EXTRA_TITLE).equals("Cuadros.pdf"), "Wrong Spanish timeline PDF filename");
            check(MainActivity.documentIntent(es, MainActivity.PNG + MainActivity.Output.APNG.ordinal())
                .getStringExtra(Intent.EXTRA_TITLE).equals("Animación.apng"), "Wrong Spanish APNG filename");
            check(es.getString(R.string.fill_tolerance).equals("Tolerancia de relleno")
                && es.getString(R.string.fill_exact).equals("0 · Coincidencia exacta"), "Missing Spanish fill labels");
            check(es.getString(R.string.lasso).equals("Lazo poligonal")
                && es.getString(R.string.fill_gap).equals("Cerrar huecos (px)")
                && es.getString(R.string.fill_expand).equals("Expandir relleno (px)"), "Missing Spanish selection or fill labels");
            check(es.getString(R.string.fill_preset_summary, es.getString(R.string.fill_visible), "#112233", 64, 1, 4)
                .equals("Rellenar visible · #112233\nTolerancia 64 · Cerrar huecos 1 px · Expandir 4 px"),
                "Missing Spanish fill preset details");
            check(es.getString(R.string.texture_brush).equals("Textura"), "Missing Spanish texture");
            check(es.getString(R.string.ink_smoothing).equals("Suavizado de tinta")
                && es.getString(R.string.ink_smoothing_description).contains("0 %"), "Missing Spanish ink smoothing");
            check(es.getString(R.string.mixer_brush).equals("Pincel mezclador"), "Missing Spanish mixer label");
            check(es.getString(R.string.web_smudge).equals("Difuminado web"), "Missing Spanish Web smudge label");
            check(es.getString(R.string.smudge).equals("Difuminar"), "Missing Spanish smudge label");
            check(es.getString(R.string.rotate_counterclockwise).equals("Girar región 90° a la izquierda")
                && es.getString(R.string.copy_region).equals("Copiar región a una capa nueva"), "Missing Spanish region labels");
            check(es.getString(R.string.vibrance_50).equals("Intensidad +50 %")
                && es.getString(R.string.exposure_up).equals("Exposición +1 EV")
                && es.getString(R.string.exposure_down).equals("Exposición −1 EV")
                && es.getString(R.string.shadows_highlights).equals("Sombras +35 %, iluminaciones +20 %")
                && es.getString(R.string.warming_filter).equals("Filtro fotográfico cálido 25 %"),
                "Missing Spanish light controls");
            check(es.getString(R.string.edit_points).equals("Editar puntos de tinta")
                && es.getString(R.string.point_number, 2, 3).equals("Punto 2 de 3"), "Missing Spanish point labels");
            check(es.getString(R.string.drag_points).equals("Arrastrar puntos de tinta")
                && es.getString(R.string.drag_points_done).equals("Listo"), "Missing Spanish drag labels");
            check(es.getString(R.string.replace_png).equals("Reemplazar con PNG…")
                && es.getString(R.string.change_image).equals("Cambiar de imagen…"), "Missing Spanish image labels");
            check(es.getString(R.string.frame_help).contains("8 MiB")
                && es.getString(R.string.frame_help).contains(es.getString(R.string.edit_frame)),
                "Missing Spanish frame budget or source guidance");
            check(es.getString(R.string.curve_anchor).equals("Ancla final")
                && es.getString(R.string.curve_guides).equals("Guías"), "Missing Spanish curve tools");
            check(es.getString(R.string.link_pick, "harbor.png").equals("Elegir harbor.png…")
                && es.getString(R.string.blend_screen).equals("Trama"), "Missing Spanish link or blend controls");
            check(es.getString(R.string.save_panel).equals("Guardar copia con viñeta…")
                && es.getString(R.string.panel_note).contains("Editar texto"), "Missing Spanish panel action");
            check(es.getString(R.string.move_left_pixel).equals("Reducir X en 1 px del contenedor")
                && es.getString(R.string.layer_move_help).contains("Mayús"), "Missing Spanish move controls");
            report.putString("spanish", "PASS isolated Spanish labels and placeholders");
            byte[] prior = savedProject();
            scratch = Files.createTempDirectory(getTargetContext().getCacheDir().toPath(), "ink-").toFile();
            RecoveryProbe.run(scratch.toPath());
            LayerProbe.run(scratch.toPath());
            RasterProbe.run(scratch.toPath());
            AnimationProbe.run(scratch.toPath());
            SettingsProbe.run(scratch.toPath());
            RegionProbe.run(scratch.toPath());
            try (InputStream input = getContext().getAssets().open("web-cels.crow")) {
                CelProbe.run(scratch.toPath(), ProjectFiles.read(input));
            }
            try (InputStream input = getContext().getAssets().open("raster-cels.crow")) {
                CelProbe.rasterCels(scratch.toPath(), ProjectFiles.read(input));
            }
            report.putString("cels", "PASS browser and native cels, shared overrides, independent ink and paint, 8 MiB rejection, versioned draft history and reopen");
            report.putString("frames", "PASS nine adjustments, mid-gray shadow/highlight, stack order, PNG insertion, visibility, opacity, animated GIF, undo, redo, draft and reopen");
            report.putString("raster", "PASS independent PSD, alpha lock, soft brush, fill, pixel erase, blend, draft, layered PSD");
            try (InputStream input = getContext().getAssets().open("layers.crow")) {
                byte[] layers = ProjectFiles.read(input);
                LayerProbe.fixture(layers);
                Files.write(new File(scratch, "multiply.crow").toPath(), LayerEditProbe.blends(layers));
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
                report.putString("provider", "PASS copy, reopen, alias and redirected source protection, denial, revoked grants, pipe, ENOSPC and readback");
                report.putString("exports", "PASS twelve exports, APNG frames, PNG/WebP transparency, SVG geometry, PSD layers, timeline PDF pages, MIME, names, provider readback");
            }
            layers();
            if (android.os.Build.VERSION.SDK_INT >= 29) {
                inkSmoothing();
                celTools();
                rasterTools();
                paintCels();
                fillTolerance();
                lassoTools();
                smudgeTools();
                canvasBrush();
                mixerBrush();
                webSmudge();
                lightAndColor();
                animationTools();
                brushPresets();
                keyBindings();
                layerActions();
                transformTools();
                shapeRecreate();
                shapeTools();
                offPageShape();
                pointTools();
                pointDrags();
                navigation();
                viewportRestart();
                shortWindowLayers();
                editLettering();
                editMask();
                editLayers();
                editPanel();
                moveLayers();
                editImages();
                editCurves();
                editLink();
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
                ? InputDevice.SOURCE_MOUSE : type == MotionEvent.TOOL_TYPE_FINGER
                ? InputDevice.SOURCE_TOUCHSCREEN : InputDevice.SOURCE_STYLUS, flags);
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

    private void wheel(int modifiers, float steps) {
        long now = SystemClock.uptimeMillis();
        PointerProperties mouse = new PointerProperties();
        mouse.id = 3;
        mouse.toolType = MotionEvent.TOOL_TYPE_MOUSE;
        PointerCoords coords = point(0, 100, 0);
        coords.setAxisValue(MotionEvent.AXIS_VSCROLL, steps);
        MotionEvent event = MotionEvent.obtain(now, now, MotionEvent.ACTION_SCROLL, 1,
            new PointerProperties[]{mouse}, new PointerCoords[]{coords}, modifiers, 0,
            1, 1, 0, 0, InputDevice.SOURCE_MOUSE, 0);
        try {
            boolean handled = view.dispatchGenericMotionEvent(event);
            if (modifiers == KeyEvent.META_CTRL_ON) check(handled, "Ctrl+wheel ignored");
        } finally { event.recycle(); }
    }

    private void middle(int action, float y) {
        boolean down = action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_MOVE;
        send(tool(action, 0, y, down ? 1 : 0, 0, MotionEvent.TOOL_TYPE_MOUSE,
            down ? MotionEvent.BUTTON_TERTIARY : 0));
    }

    private void accessoryNavigation() {
        wheel(0, 1);
        wheel(KeyEvent.META_CTRL_ON | KeyEvent.META_SHIFT_ON, 1);
        check(view.zoom == 1, "Unbound wheel zoomed");
        wheel(KeyEvent.META_CTRL_ON, 1);
        check(view.zoom == 1.25f && Math.abs((view.centerY - .5f) * 768 - 20) < .01f,
            "Wheel lost the document point under the cursor");
        wheel(KeyEvent.META_CTRL_ON, -1);
        check(view.zoom == 1 && view.centerY == .5f, "Reverse wheel missed fit");
        wheel(KeyEvent.META_CTRL_ON, 4);
        float y = view.centerY, x = view.centerX, zoom = view.zoom;
        ctrl(KeyEvent.KEYCODE_DPAD_DOWN);
        check(view.centerY > y && view.centerX == x, "Ctrl+Down failed");
        ctrl(KeyEvent.KEYCODE_DPAD_UP);
        ctrl(KeyEvent.KEYCODE_DPAD_LEFT);
        check(view.centerX < x && Math.abs(view.centerY - y) < .001f, "Ctrl+Up/Left failed");
        ctrl(KeyEvent.KEYCODE_DPAD_RIGHT);
        check(Math.abs(view.centerX - x) < .001f, "Ctrl+Right failed");
        y = view.centerY;
        for (int stop = 0; stop < 4; stop++) {
            middle(MotionEvent.ACTION_DOWN, 0);
            middle(MotionEvent.ACTION_MOVE, 60);
            check(view.hasInput() && Math.abs((y - view.centerY) * zoom * 768 - 60) < .01f,
                "Middle drag missed document anchor");
            wheel(KeyEvent.META_CTRL_ON, 1);
            ctrl(KeyEvent.KEYCODE_DPAD_UP);
            check(view.zoom == zoom && Math.abs((y - view.centerY) * zoom * 768 - 60) < .01f,
                "Shortcut displaced drag");
            if (stop == 0) middle(MotionEvent.ACTION_CANCEL, 60);
            if (stop == 1) {
                view.onWindowFocusChanged(false);
                view.onWindowFocusChanged(true);
            }
            if (stop == 2) {
                for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                    check(activity.dispatchKeyEvent(new KeyEvent(action, KeyEvent.KEYCODE_ESCAPE)), "Unhandled Esc");
                }
            }
            if (stop == 3) middle(MotionEvent.ACTION_UP, 60);
            check(!view.hasInput() && (stop == 3 ? view.centerY < y : view.centerY == y),
                "Middle drag completion " + stop);
        }
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            float saved = view.centerY;
            middle(MotionEvent.ACTION_DOWN, 0);
            middle(MotionEvent.ACTION_MOVE, 80);
            send(tool(MotionEvent.ACTION_UP, 0, 80, 0, MotionEvent.FLAG_CANCELED, MotionEvent.TOOL_TYPE_MOUSE, 0));
            check(!view.hasInput() && view.centerY == saved, "Canceled mouse release kept a drag");
        }
        ctrl(KeyEvent.KEYCODE_0);
        check(changed() == 0, "Panning changed pixels");
        send(tool(MotionEvent.ACTION_DOWN, -70, 0, 1, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
        middle(MotionEvent.ACTION_DOWN, 0);
        middle(MotionEvent.ACTION_UP, 80);
        check(view.hasInput(), "Mouse interrupted finger ink");
        send(tool(MotionEvent.ACTION_UP, 70, 0, 0, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
        check(changed() > 0, "Finger ink lost");
        ctrl(KeyEvent.KEYCODE_Z);
        send(pen(MotionEvent.ACTION_DOWN, -70, 0, 1, 0));
        wheel(KeyEvent.META_CTRL_ON, 2);
        ctrl(KeyEvent.KEYCODE_DPAD_LEFT);
        middle(MotionEvent.ACTION_DOWN, 0);
        middle(MotionEvent.ACTION_MOVE, 80);
        middle(MotionEvent.ACTION_UP, 80);
        send(pen(MotionEvent.ACTION_UP, 70, 0, 0, 0));
        check(view.zoom == 1 && changed() > 0, "Mouse interrupted pen");
        ctrl(KeyEvent.KEYCODE_Z);
        check(changed() == 0, "Undo after accessory input");
        report.putString("accessories", "PASS cursor zoom, keyboard and middle pan, interruption and pen ownership");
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

    private MotionEvent fingers(int action, int[] ids, float... xs) {
        PointerProperties[] props = new PointerProperties[ids.length];
        PointerCoords[] coords = new PointerCoords[ids.length];
        for (int i = 0; i < ids.length; i++) {
            props[i] = new PointerProperties();
            props[i].id = ids[i];
            props[i].toolType = MotionEvent.TOOL_TYPE_FINGER;
            coords[i] = point(xs[i], 0, 1);
        }
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, ids.length, props, coords,
            0, 0, 1, 1, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0);
    }

    private void thirdFinger() {
        int second = 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT;
        int third = 2 << MotionEvent.ACTION_POINTER_INDEX_SHIFT;
        send(tool(MotionEvent.ACTION_DOWN, -100, 0, 1, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
        send(pinch(MotionEvent.ACTION_POINTER_DOWN | second, -100, 100));
        send(pinch(MotionEvent.ACTION_MOVE, -200, 200));
        check(Math.abs(view.zoom - 2) < .001f, "First pinch failed");
        send(fingers(MotionEvent.ACTION_POINTER_DOWN | third, new int[]{3,7,11}, -200,200,100));
        send(fingers(MotionEvent.ACTION_POINTER_UP | second, new int[]{3,7,11}, -200,200,100));
        check(view.pinching() && Math.abs(view.zoom - 2) < .001f, "Replacing a pinch finger stopped or jumped");
        send(fingers(MotionEvent.ACTION_MOVE, new int[]{11,3}, 100,-200));
        check(Math.abs(view.zoom - 2) < .001f && Math.abs(view.centerX - .5f) < .001f, "Pointer order moved the page");
        send(fingers(MotionEvent.ACTION_MOVE, new int[]{11,3}, 175,-275));
        check(Math.abs(view.zoom-3)<.001f, "Remaining two fingers cannot continue zooming");
        send(fingers(MotionEvent.ACTION_POINTER_UP, new int[]{11,3}, 175,-275));
        send(tool(MotionEvent.ACTION_UP, -275, 0, 0, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
        check(!view.hasInput(), "Pinch remained active");
        ctrl(KeyEvent.KEYCODE_0);
        check(changed()==0, "Three-finger navigation left stray ink");
        report.putString("thirdFinger", "PASS replacement, index reordering, continued zoom and clean release");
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

        for (int tip : new int[]{stylus, MotionEvent.TOOL_TYPE_ERASER}) {
            send(tool(MotionEvent.ACTION_DOWN, -160, 40, .9f, 0, finger, 0));
            for (int event : new int[]{MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_POINTER_UP}) {
                MotionEvent outside = pair(event | next, finger, tip);
                outside.offsetLocation(360 * scale, 0);
                send(outside);
            }
            send(tool(MotionEvent.ACTION_UP, -160, 40, 0, 0, finger, 0));
            check(changed()==0 && !view.hasInput(), "Off-page pen left a palm stroke");
        }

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

    private void ctrl(int key) { ctrl(key, 0); }

    private void ctrl(int key, int extra) { ctrl(activity, key, extra); }

    private void ctrl(Activity target, int key, int extra) {
        long now = SystemClock.uptimeMillis();
        for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
            check(target.dispatchKeyEvent(new KeyEvent(now, now, action, key, 0,
                KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON | extra)), "unhandled key " + key);
        }
    }

    private int[] draw() {
        bitmap.eraseColor(android.graphics.Color.TRANSPARENT);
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

    private void burst() {
        try (InkEngine actual = new InkEngine(); InkEngine expected = new InkEngine()) {
            InkView surface = new InkView(activity, actual, changed -> {}, () -> {});
            surface.layout(0, 0, actual.width(), actual.height());
            PointerProperties stylus = new PointerProperties();
            stylus.id = 7;
            stylus.toolType = MotionEvent.TOOL_TYPE_STYLUS;
            PointerCoords p = new PointerCoords();
            PointerCoords[] packet = {p};
            long start = SystemClock.uptimeMillis();
            for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE, MotionEvent.ACTION_UP}) {
                int first = action == MotionEvent.ACTION_DOWN ? 0 : action == MotionEvent.ACTION_MOVE ? 1 : 97;
                MotionEvent event = null;
                for (int i = first; i <= (action == MotionEvent.ACTION_MOVE ? 96 : first); i++) {
                    p.x = 100 + i * 8;
                    p.y = 200 + i % 5 * 8;
                    p.pressure = i == 97 ? 0 : (1 + i % 8) / 8f;
                    if (i == 0) expected.begin(p.x, p.y, p.pressure, 0);
                    else if (p.pressure > 0) expected.push(p.x, p.y, p.pressure);
                    if (i == first) event = MotionEvent.obtain(start, start + i, action, 1,
                        new PointerProperties[]{stylus}, packet, 0, 0, 1, 1, 0, 0, InputDevice.SOURCE_STYLUS, 0);
                    else event.addBatch(start + i, packet, 0);
                }
                try {
                    if (action == MotionEvent.ACTION_MOVE) check(event.getHistorySize() == 95, "Burst was split");
                    check(surface.dispatchTouchEvent(event), "Burst event rejected");
                } finally { event.recycle(); }
            }
            check(expected.end() && actual.layerCount() == 1, "Burst did not produce one path");
            byte[] svg = expected.svg(), png = expected.png();
            actual.decode(actual.encode());
            check(Arrays.equals(actual.svg(), svg) && Arrays.equals(actual.png(), png), "Saved burst lost geometry");
            actual.undo();
            check(actual.layerCount() == 0, "Burst Undo left ink");
            actual.redo();
            check(Arrays.equals(actual.svg(), svg) && Arrays.equals(actual.png(), png), "Burst Redo changed geometry");
            report.putString("burst", "PASS 95 historical samples, pressure and endpoint, exact reopened SVG/PNG and Undo/Redo");
        } catch (IOException failed) {
            throw new AssertionError(failed);
        }
    }

    private void smoothedBurst() {
        try (InkEngine actual = new InkEngine(); InkEngine expected = new InkEngine(); InkEngine plain = new InkEngine()) {
            actual.inkSmoothing = 60;
            InkView surface = new InkView(activity, actual, changed -> {}, () -> {});
            surface.layout(0, 0, actual.width(), actual.height());
            PointerProperties stylus = new PointerProperties();
            stylus.id = 9;
            stylus.toolType = MotionEvent.TOOL_TYPE_STYLUS;
            PointerCoords p = new PointerCoords();
            PointerCoords[] packet = {p};
            long start = SystemClock.uptimeMillis();
            for (int i = 0; i <= 25; i++) {
                int action = i == 0 ? MotionEvent.ACTION_DOWN : i == 25 ? MotionEvent.ACTION_UP : MotionEvent.ACTION_MOVE;
                p.x = 120 + Math.min(i, 24) * 30;
                p.y = 380 + (Math.min(i, 24) % 2 == 0 ? -36 : 36);
                p.pressure = i == 25 ? 0 : .8f;
                if (i == 0) {
                    expected.begin(p.x, p.y, p.pressure, 60);
                    plain.begin(p.x, p.y, p.pressure, 0);
                } else if (p.pressure > 0) {
                    expected.push(p.x, p.y, p.pressure);
                    plain.push(p.x, p.y, p.pressure);
                }
                MotionEvent event = MotionEvent.obtain(start, start + i, action, 1,
                    new PointerProperties[]{stylus}, packet, 0, 0, 1, 1, 0, 0, InputDevice.SOURCE_STYLUS, 0);
                try {
                    check(surface.dispatchTouchEvent(event), "Smoothed ink event rejected");
                } finally { event.recycle(); }
            }
            check(expected.end() && plain.end() && actual.layerCount() == 1, "Smoothed ink did not produce one path");
            byte[] svg = expected.svg(), png = expected.png();
            check(Arrays.equals(actual.svg(), svg) && Arrays.equals(actual.png(), png),
                "Live vector ink did not use the session smoothing");
            check(!Arrays.equals(plain.svg(), svg), "60% smoothing left the zigzag unchanged");
            actual.undo();
            check(actual.layerCount() == 0, "Smoothed ink Undo left a path");
            actual.redo();
            check(Arrays.equals(actual.svg(), svg), "Smoothed ink Redo changed geometry");
            actual.decode(actual.encode());
            check(Arrays.equals(actual.svg(), svg) && Arrays.equals(actual.png(), png), "Reopened smoothed ink changed");
            for (int invalid : new int[]{-1, 91}) {
                try {
                    plain.begin(10, 10, 1, invalid);
                    throw new AssertionError("Accepted ink smoothing " + invalid);
                } catch (IllegalArgumentException expectedRejection) {
                    check(!plain.end(), "Rejected smoothing started a stroke");
                }
            }
            report.putString("smoothedBurst", "PASS live vector smoothing, unsmoothed difference, range guard, Undo/Redo and reopen");
        } catch (IOException failed) {
            throw new AssertionError(failed);
        }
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
            check(up.requestFocusFromTouch(), "Cannot focus layer control");
            Bitmap focused = Bitmap.createBitmap(up.getWidth(), up.getHeight(), Bitmap.Config.ARGB_8888);
            up.draw(new Canvas(focused));
            for (int action : new int[]{MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_EXIT}) {
                MotionEvent hover = pen(action, 0, 0, 0, 0);
                hover.setLocation(up.getWidth()/2f, up.getHeight()/2f);
                try { up.dispatchGenericMotionEvent(hover); }
                finally { hover.recycle(); }
                check(up.isHovered() == (action == MotionEvent.ACTION_HOVER_ENTER), "Button hover stuck or absent");
                Bitmap frame = Bitmap.createBitmap(up.getWidth(), up.getHeight(), Bitmap.Config.ARGB_8888);
                up.draw(new Canvas(frame));
                check(up.hasFocus() && focused.sameAs(frame) == (action == MotionEvent.ACTION_HOVER_EXIT),
                    "Hover did not change and restore the focused button");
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

    private void inkSmoothing() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        File file = new File(scratch, "preview.crow");
        int[] chosen = new int[3];
        onUi(() -> {
            measureCanvas();
            Button save = control(root, R.id.save);
            if (save.isEnabled()) save.performClick();
            control(root, R.id.brush).performClick();
        });
        byte[] before = Files.readAllBytes(file.toPath());
        onUi(() -> {
            View dialog = dialogWith(R.id.ink_smoothing);
            check(((Spinner) dialog.findViewById(R.id.preset_tool)).getSelectedItemPosition() == InkEngine.Tool.INK.ordinal(),
                "Ink smoothing probe expected the Ink tool");
            SeekBar slider = dialog.findViewById(R.id.ink_smoothing);
            check(slider.isShown() && slider.getProgress() == 0 && slider.getMin() == 0 && slider.getMax() == 90,
                "Ink smoothing must be shown for Ink and default to off");
            check(activity.getString(R.string.ink_smoothing_description).contentEquals(slider.getContentDescription()),
                "Ink smoothing lacks its explanatory name");
            boolean scrolls = false;
            for (View v = slider; v.getParent() instanceof View; v = (View) v.getParent()) {
                scrolls |= v instanceof android.widget.ScrollView;
            }
            check(scrolls, "Ink smoothing is not reachable by scrolling in small windows");
            check(slider.isFocusable() && slider.requestFocusFromTouch(), "Ink smoothing cannot take keyboard focus");
            long now = SystemClock.uptimeMillis();
            for (int i = 0; i < 12; i++) {
                for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                    dialog.dispatchKeyEvent(new KeyEvent(now, now, action, KeyEvent.KEYCODE_DPAD_RIGHT, 0));
                }
            }
            chosen[0] = slider.getProgress();
            check(slider.hasFocus() && chosen[0] > 0 && chosen[0] <= 90, "Keyboard did not raise ink smoothing");
            AccessibilityNodeInfo info = slider.createAccessibilityNodeInfo();
            check(info.isFocusable() && info.getRangeInfo() != null && info.getRangeInfo().getMax() == 90
                && info.getRangeInfo().getCurrent() == chosen[0], "Ink smoothing range missing from accessibility");
            ((Spinner) dialog.findViewById(R.id.preset_tool)).setSelection(InkEngine.Tool.PAINT.ordinal());
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.ink_smoothing);
            check(!dialog.findViewById(R.id.ink_smoothing).isShown(), "Ink smoothing shown for paint");
            ((Spinner) dialog.findViewById(R.id.preset_tool)).setSelection(InkEngine.Tool.INK.ordinal());
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.ink_smoothing);
            SeekBar slider = dialog.findViewById(R.id.ink_smoothing);
            check(slider.isShown() && slider.getProgress() == chosen[0], "Ink smoothing lost its value");
            chosen[1] = Integer.parseInt(((EditText) dialog.findViewById(R.id.preset_color)).getText().toString()
                .trim().replace("#", ""), 16);
            chosen[2] = ((SeekBar) dialog.findViewById(R.id.preset_size)).getProgress();
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> {
            blank = draw();
            send(pen(MotionEvent.ACTION_DOWN, -300, 24, .8f, 0));
            MotionEvent move = pen(MotionEvent.ACTION_MOVE, -270, -24, .8f, 0);
            for (int i = 2; i <= 16; i++) {
                move.addBatch(down + i, new PointerCoords[]{point(-300 + 30 * i, i % 2 == 0 ? 24 : -24, .8f)}, 0);
            }
            send(move);
            send(pen(MotionEvent.ACTION_UP, 180, 24, 0, 0));
            check(changed() > 0, "Smoothed ink made no marks");
            control(root, R.id.save).performClick();
        });
        try (InkEngine saved = new InkEngine(); InkEngine expected = new InkEngine(); InkEngine plain = new InkEngine()) {
            saved.decode(Files.readAllBytes(file.toPath()));
            for (InkEngine replay : new InkEngine[]{expected, plain}) {
                replay.decode(before);
                replay.setBrush(chosen[1], chosen[2]);
                replay.begin(212, 408, .8f, replay == expected ? chosen[0] : 0);
                for (int i = 1; i <= 16; i++) replay.push(212 + 30 * i, i % 2 == 0 ? 408 : 360, .8f);
                check(replay.end(), "Expected ink rejected");
            }
            check(Arrays.equals(expected.png(), saved.png()), "Applied ink smoothing did not reach the live stroke");
            check(!Arrays.equals(plain.png(), saved.png()), "Applied ink smoothing drew unsmoothed ink");
        }
        onUi(() -> {
            int[] drawn = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Smoothed ink Undo left pixels");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(drawn, draw()), "Smoothed ink Redo changed pixels");
            ctrl(KeyEvent.KEYCODE_Z);
            control(root, R.id.save).performClick();
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.ink_smoothing);
            SeekBar slider = dialog.findViewById(R.id.ink_smoothing);
            check(slider.getProgress() == chosen[0], "Ink smoothing did not last for the session");
            slider.setProgress(0);
            control(dialog, android.R.id.button1).performClick();
        });
        try (InkEngine prior = new InkEngine(); InkEngine restored = new InkEngine()) {
            prior.decode(before);
            restored.decode(Files.readAllBytes(file.toPath()));
            check(prior.layerCount() == restored.layerCount() && Arrays.equals(prior.png(), restored.png()),
                "Ink smoothing probe left its stroke in the saved drawing");
        }
        report.putString("inkSmoothing", "PASS default off, keyboard, accessibility, Ink-only, scrolling, live stroke, Undo/Redo and session reset");
    }

    private void celTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            control(root, R.id.layers).performClick();
            layoutLayers(root);
            measureCanvas();
            ListView layers = find(root, ListView.class);
            check(layers.getCount() == 2, "Expected existing ink layers for cel test");
            layers.performItemClick(layers.getAdapter().getView(1, null, layers), 1, layers.getItemIdAtPosition(1));
            check(layers.getCheckedItemPosition() == 1, "Existing ink selection missing");
            blank = draw();
            control(root, R.id.frames).performClick();
        });
        onUi(() -> control(frameWindow(), android.R.id.button1).performClick());
        onUi(() -> control(root, R.id.frames).performClick());
        onUi(() -> {
            View window = frameWindow();
            check(!control(window, R.id.edit_frame).isEnabled() && control(window, R.id.copy_frame).isEnabled(),
                "Wrong ink frame actions");
            control(window, R.id.copy_frame).performClick();
        });
        onUi(() -> {
            ListView layers = find(root, ListView.class);
            check(layers.getCount() == 2 && layers.getCheckedItemPosition() == 0
                && control(root, R.id.add_paint).isEnabled() && changed() == 0,
                "Cel copy leaked a layer selection or changed ink");
            ctrl(KeyEvent.KEYCODE_Z);
            check(control(root, R.id.add_paint).isEnabled()
                && activity.getString(R.string.frame_label, 1).contentEquals(control(root, R.id.frames).getText()),
                "Cel copy was not a single Undo");
            ctrl(KeyEvent.KEYCODE_Y);
            check(control(root, R.id.add_paint).isEnabled()
                && activity.getString(R.string.frame_label, 2).contentEquals(control(root, R.id.frames).getText()),
                "Cel copy Redo did not select its drawing");
            control(root, R.id.add_paint).performClick();
            check(layers.getCount() == 3 && activity.getString(R.string.paint)
                .contentEquals(control(root, R.id.drawing_tool).getText()), "No paint on the second frame");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View window = frameWindow();
            ((SeekBar) window.findViewById(R.id.scrub)).setProgress(0);
            control(window, R.id.edit_frame).performClick();
        });
        onUi(() -> {
            check(find(root, ListView.class).getCount() == 2, "Expected original ink layers");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View window = frameWindow();
            SeekBar scrub = window.findViewById(R.id.scrub);
            check(scrub.getProgress() == 0, "Expected the ink frame to be active");
            scrub.setProgress(1);
            java.util.ArrayList<View> hints = new java.util.ArrayList<>();
            window.findViewsWithText(hints, "8 MiB", View.FIND_VIEWS_WITH_TEXT);
            check(hints.size() == 1 && hints.get(0).isShown() && control(window, R.id.copy_frame).isEnabled(),
                "Scrubbing from ink to paint hid the shared budget");
            control(window, android.R.id.button2).performClick();
        });
        onUi(() -> {
            ListView layers = find(root, ListView.class);
            ctrl(KeyEvent.KEYCODE_Z);
            check(layers.getCount() == 3, "Undo of selection lost the paint layer");
            ctrl(KeyEvent.KEYCODE_Z);
            check(layers.getCount() == 2 && changed() == 0, "Paint layer Undo changed the ink");
            report.putString("frameHelp", "PASS ink frame active, scrubbed to paint, shared 8 MiB guidance visible");
            send(pen(MotionEvent.ACTION_DOWN, -200, 240, .65f, 0));
            send(pen(MotionEvent.ACTION_MOVE, 200, 240, .95f, 0));
            send(pen(MotionEvent.ACTION_UP, 200, 240, 0, 0));
            check(changed() > 0 && layers.getCount() == 3, "New ink was not added to copied drawing");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View window = frameWindow();
            SeekBar scrub = window.findViewById(R.id.scrub);
            check(scrub.getProgress() == 1 && scrub.getMax() == 1, "Wrong current frame");
            scrub.setProgress(0);
            check(changed() > 0 && control(window, R.id.edit_frame).isEnabled(), "Preview changed current drawing");
            control(window, R.id.edit_frame).performClick();
        });
        onUi(() -> {
            ListView layers = find(root, ListView.class);
            check(changed() == 0 && layers.getCount() == 2, "Editing the copy changed original layers");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0 && layers.getCount() == 3, "Selection Undo failed");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed() == 0 && layers.getCount() == 2, "Selection Redo failed");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(!control(root, R.id.save).isEnabled() && changed() == 0, "Cel project did not reopen");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View window = frameWindow();
            SeekBar scrub = window.findViewById(R.id.scrub);
            check(scrub.getProgress() == 0 && scrub.getMax() == 1, "Reopen changed current frame");
            control(window, R.id.set_duration).performClick();
        });
        onUi(() -> {
            check(!control(root, R.id.save).isEnabled(), "Accepting displayed duration modified the drawing");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View window = frameWindow();
            SeekBar scrub = window.findViewById(R.id.scrub);
            scrub.setProgress(1);
            control(window, R.id.edit_frame).performClick();
        });
        onUi(() -> {
            check(changed() > 0 && find(root, ListView.class).getCount() == 3, "Inactive drawing was not saved");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Original drawing did not return");
            control(root, R.id.frames).performClick();
        });
        frameEdits(root);
        onUi(() -> control(frameWindow(), android.R.id.button3).performClick());
        onUi(() -> {
            check(activity.getString(R.string.frame_label, 1).contentEquals(control(root, R.id.frames).getText()),
                "Clear removed cels before confirmation");
            control(dialogWith(android.R.id.button1), android.R.id.button1).performClick();
        });
        onUi(() -> {
            check(changed() == 0 && control(root, R.id.add_paint).isEnabled()
                && activity.getString(R.string.frames).contentEquals(control(root, R.id.frames).getText()),
                "Clear removed active drawing or left frames");
            ctrl(KeyEvent.KEYCODE_Z);
            check(activity.getString(R.string.frame_label, 1).contentEquals(control(root, R.id.frames).getText()),
                "Undo lost independent drawing");
            ctrl(KeyEvent.KEYCODE_Y);
            control(root, R.id.layers).performClick();
        });
        report.putString("celTools", "PASS copy existing layers, independent pen, preview and edit, layer selection, Undo/Redo, Save, Reopen and clear confirmation");
    }

    private static Bitmap previewBitmap(View window) {
        android.widget.ImageView preview = window.findViewById(R.id.frame_preview);
        return ((android.graphics.drawable.BitmapDrawable) preview.getDrawable()).getBitmap();
    }

    private void frameEdits(View root) throws Throwable {
        onUi(() -> {
            View window = frameWindow();
            check(!control(window, R.id.frame_earlier).isEnabled() && control(window, R.id.frame_later).isEnabled(),
                "Invalid first-frame movement");
            android.widget.EditText duration = window.findViewById(R.id.preview_duration);
            duration.setText("19");
            control(window, R.id.set_duration).performClick();
            check(duration.getError() != null, "Accepted short duration on existing frame");
            duration.setText("370");
            control(window, R.id.set_duration).performClick();
        });
        onUi(() -> control(root, R.id.frames).performClick());
        onUi(() -> {
            check("370".contentEquals(((android.widget.EditText) frameWindow().findViewById(R.id.preview_duration)).getText()),
                "Duration edit lost");
            check("100".contentEquals(((android.widget.EditText) frameWindow().findViewById(R.id.duration)).getText()),
                "Previewed timing changed new capture duration");
            control(frameWindow(), R.id.frame_later).performClick();
        });
        onUi(() -> {
            check(changed() == 0 && activity.getString(R.string.frame_label, 2)
                .contentEquals(control(root, R.id.frames).getText()), "Moving frame lost active drawing");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View window = frameWindow();
            check(!control(window, R.id.frame_later).isEnabled() && control(window, R.id.frame_earlier).isEnabled(),
                "Invalid last-frame movement");
            check("370".contentEquals(((android.widget.EditText) window.findViewById(R.id.preview_duration)).getText()),
                "Move lost duration");
            control(window, R.id.delete_frame).performClick();
        });
        onUi(() -> {
            check(changed() == 0, "Deletion happened before confirmation");
            control(dialogWith(android.R.id.button2), android.R.id.button2).performClick();
        });
        onUi(() -> {
            check(changed() == 0, "Cancelled deletion removed artwork");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> control(frameWindow(), R.id.delete_frame).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            check(changed() > 0 && find(root, ListView.class).getCount() == 3, "Confirmed deletion left stale drawing");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0 && find(root, ListView.class).getCount() == 2, "Deletion Undo lost active drawing");
            ctrl(KeyEvent.KEYCODE_Z);
            ctrl(KeyEvent.KEYCODE_Z);
            control(root, R.id.visibility).performClick();
            check(changed() > 0, "Could not hide layer on original drawing");
            control(root, R.id.frames).performClick();
        });
        Bitmap[] before = new Bitmap[1];
        onUi(() -> {
            View window = frameWindow();
            check(((SeekBar) window.findViewById(R.id.scrub)).getProgress() == 0
                && "100".contentEquals(((android.widget.EditText) window.findViewById(R.id.preview_duration)).getText()),
                "Move and duration Undo failed");
            before[0] = previewBitmap(window).copy(Bitmap.Config.ARGB_8888, false);
            control(window, R.id.recapture_frame).performClick();
        });
        onUi(() -> control(root, R.id.frames).performClick());
        onUi(() -> {
            check(!before[0].sameAs(previewBitmap(frameWindow())), "Refresh did not capture hidden layer");
            control(frameWindow(), android.R.id.button2).performClick();
        });
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0, "Refresh Undo changed source layers");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            check(before[0].sameAs(previewBitmap(frameWindow())), "Refresh Undo lost captured visibility");
            control(frameWindow(), android.R.id.button2).performClick();
        });
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Source visibility did not restore");
            control(root, R.id.frames).performClick();
        });
        report.putString("frameEdits", "PASS existing duration, reorder, guarded delete, refresh, source layers and Undo");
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

    private void paintCels() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            blank = draw();
            control(root, R.id.frames).performClick();
        });
        onUi(() -> control(frameWindow(), android.R.id.button1).performClick());
        onUi(() -> control(root, R.id.frames).performClick());
        onUi(() -> control(frameWindow(), R.id.copy_frame).performClick());
        int[][] edited = new int[1][];
        onUi(() -> {
            check(activity.getString(R.string.frame_label, 2).contentEquals(control(root, R.id.frames).getText())
                && activity.getString(R.string.paint).contentEquals(control(root, R.id.drawing_tool).getText())
                && changed() == 0, "Copied painting missing or not selected");
            send(pen(MotionEvent.ACTION_DOWN, -120, -120, .7f, 0));
            send(pen(MotionEvent.ACTION_MOVE, 120, -120, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 120, -120, 0, 0));
            check(changed() > 0, "Pen did not paint copied cel");
            edited[0] = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Paint Undo did not restore copy");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(draw(), edited[0]), "Paint Redo changed copied cel");
            control(root, R.id.frames).performClick();
        });
        onUi(() -> {
            View dialog = frameWindow();
            ((SeekBar) dialog.findViewById(R.id.scrub)).setProgress(0);
            control(dialog, R.id.edit_frame).performClick();
        });
        onUi(() -> {
            check(changed() == 0, "Painting on copy leaked onto source");
            ctrl(KeyEvent.KEYCODE_Z);
            check(Arrays.equals(draw(), edited[0]), "Selection Undo lost paint");
            ctrl(KeyEvent.KEYCODE_Z);
            ctrl(KeyEvent.KEYCODE_Z);
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0 && activity.getString(R.string.frames).contentEquals(control(root, R.id.frames).getText()),
                "Painting, copy and capture did not undo individually");
        });
        report.putString("paintCels", "PASS raster capture, independent copy, pen edit, Undo, Redo, frame selection and unchanged original");
    }

    private void fillTolerance() throws Throwable {
        for (boolean visible : new boolean[]{false, true}) {
            try (InkEngine editor = new InkEngine()) {
                editor.decode(RasterProbe.stripes());
                editor.paintLayer = visible ? editor.newRaster() : 0;
                editor.tool = visible ? InkEngine.Tool.FILL_VISIBLE : InkEngine.Tool.FILL;
                editor.setBrush(0xff0000, 8);
                onUi(() -> {
                    int[] changes = {0};
                    InkView canvas = new InkView(activity, editor, ink -> changes[0]++, () -> {});
                    canvas.layout(0, 0, 64, 48);
                    for (int tolerance : new int[]{0, 24, 64}) {
                        editor.fill = new InkEngine.Fill(tolerance, 0, 0);
                        long time = SystemClock.uptimeMillis();
                        for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP}) {
                            MotionEvent tap = MotionEvent.obtain(time, time, action, 2, 3, 0);
                            try { check(canvas.dispatchTouchEvent(tap), "Fill tap ignored"); }
                            finally { tap.recycle(); }
                        }
                        RasterProbe.checkTolerance(editor, tolerance);
                        editor.undo();
                    }
                    check(changes[0] == 3, "Expected one edit per fill");
                });
            }
        }
        View root = activity.findViewById(android.R.id.content);
        Button mode = control(root, R.id.drawing_tool);
        Button brush = control(root, R.id.brush);
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.fill_selected)));
        onUi(() -> brush.performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.fill_tolerance);
            Spinner tolerance = dialog.findViewById(R.id.fill_tolerance);
            check(tolerance.isShown() && tolerance.isFocusable() && tolerance.getSelectedItemPosition() == 0
                && activity.getString(R.string.fill_exact).equals(tolerance.getSelectedItem()), "Missing default exact fill");
            tolerance.setSelection(2);
            for (int id : new int[]{R.id.fill_gap, R.id.fill_expand}) {
                Spinner spinner = dialog.findViewById(id);
                check(spinner.isShown() && spinner.isFocusable() && spinner.getSelectedItemPosition() == 0,
                    "Missing default gap or growth control");
                spinner.setSelection(3);
            }
            control(dialog, android.R.id.button2).performClick();
        });
        for (int i = 1; i <= 2; i++) {
            int choice = i;
            if (choice == 2) {
                onUi(() -> mode.performClick());
                onUi(() -> choose(activity.getString(R.string.fill_visible_selected)));
            }
            onUi(() -> brush.performClick());
            onUi(() -> {
                View dialog = dialogWith(R.id.fill_tolerance);
                Spinner tolerance = dialog.findViewById(R.id.fill_tolerance);
                check(tolerance.isShown() && tolerance.getSelectedItemPosition() == choice - 1, "Lost tolerance or applied cancel");
                for (int id : new int[]{R.id.fill_gap, R.id.fill_expand}) {
                    Spinner spinner = dialog.findViewById(id);
                    check(spinner.getSelectedItemPosition() == choice - 1, "Applied cancel or lost fill settings");
                    spinner.setSelection(choice);
                }
                tolerance.setSelection(choice);
                check((choice == 1 ? "24" : "64").equals(tolerance.getSelectedItem()), "Wrong tolerance choice");
                control(dialog, android.R.id.button1).performClick();
            });
            onUi(() -> {
                blank = draw();
                send(pen(MotionEvent.ACTION_DOWN, 180, 120, 1, 0));
                send(pen(MotionEvent.ACTION_UP, 180, 120, 0, 0));
                check(changed() > 1000, "Tolerant tap did not fill");
                int[] filled = draw();
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() == 0, "Tolerant tap Undo changed source");
                ctrl(KeyEvent.KEYCODE_Y);
                check(Arrays.equals(draw(), filled), "Tolerant tap Redo drift");
                ctrl(KeyEvent.KEYCODE_Z);
            });
        }
        onUi(() -> brush.performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.fill_tolerance);
            Spinner tolerance = dialog.findViewById(R.id.fill_tolerance);
            check(tolerance.getSelectedItemPosition() == 2, "Visible fill tolerance lost");
            for (int id : new int[]{R.id.fill_gap, R.id.fill_expand}) {
                Spinner spinner = dialog.findViewById(id);
                check(spinner.getSelectedItemPosition() == 2, "Visible fill options lost");
                spinner.setSelection(0);
            }
            tolerance.setSelection(0);
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> control(root, R.id.save).performClick());
        for (boolean visible : new boolean[]{false, true}) {
            try (InkEngine editor = new InkEngine()) {
                editor.decode(RasterProbe.wall());
                editor.paintLayer = visible ? editor.newRaster() : 0;
                editor.tool = visible ? InkEngine.Tool.FILL_VISIBLE : InkEngine.Tool.FILL;
                editor.setBrush(0xff0000, 8);
                editor.fill = new InkEngine.Fill(0, 2, 1);
                onUi(() -> {
                    InkView canvas = new InkView(activity, editor, ink -> {}, () -> {});
                    canvas.layout(0, 0, 64, 48);
                    long time = SystemClock.uptimeMillis();
                    for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP}) {
                        MotionEvent tap = MotionEvent.obtain(time, time, action, 2, 3, 0);
                        try { check(canvas.dispatchTouchEvent(tap), "Advanced fill tap ignored"); }
                        finally { tap.recycle(); }
                    }
                    RasterProbe.checkWall(editor, 2, 1);
                });
            }
        }
        fillPresets(root);
        report.putString("gap", "PASS default, cancel, gap closing, growth, both tools, tap pixels and reset");
        report.putString("tolerance", "PASS default, cancel, fill and visible tap, shared 24/64, Undo/Redo and reset");
    }

    private void fillPresets(View root) throws Throwable {
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.fill_tolerance);
            ((EditText) dialog.findViewById(R.id.preset_name)).setText("Bucket");
            ((Spinner) dialog.findViewById(R.id.fill_tolerance)).setSelection(1);
            ((Spinner) dialog.findViewById(R.id.fill_gap)).setSelection(3);
            ((Spinner) dialog.findViewById(R.id.fill_expand)).setSelection(2);
            control(dialog, android.R.id.button3).performClick();
        });
        ToolSettings.Preset visible = new ToolSettings(scratch).preset(0);
        check(visible.tool == InkEngine.Tool.FILL_VISIBLE && visible.fill.equals(new InkEngine.Fill(24, 4, 2)),
            "Fill Visible settings missing on disk");
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.fill_tolerance);
            check(((Spinner) dialog.findViewById(R.id.fill_tolerance)).getSelectedItemPosition() == 0
                && ((Spinner) dialog.findViewById(R.id.fill_gap)).getSelectedItemPosition() == 0
                && ((Spinner) dialog.findViewById(R.id.fill_expand)).getSelectedItemPosition() == 0,
                "Saving a fill changed the active tool");
            control(dialog, android.R.id.button2).performClick();
        });
        selectBrush(root, "Bucket");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button3).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.fill_tolerance);
            Spinner tolerance = dialog.findViewById(R.id.fill_tolerance);
            Spinner gap = dialog.findViewById(R.id.fill_gap);
            Spinner expand = dialog.findViewById(R.id.fill_expand);
            check(tolerance.isShown() && gap.isShown() && expand.isShown()
                && tolerance.getSelectedItemPosition() == 1 && gap.getSelectedItemPosition() == 3
                && expand.getSelectedItemPosition() == 2, "Preset editor used active fill values");
            ((Spinner) dialog.findViewById(R.id.preset_tool)).setSelection(InkEngine.Tool.FILL.ordinal());
            tolerance.setSelection(2);
            gap.setSelection(2);
            expand.setSelection(1);
            control(dialog, android.R.id.button1).performClick();
        });
        ToolSettings.Preset layer = new ToolSettings(scratch).preset(0);
        check(layer.tool == InkEngine.Tool.FILL && layer.fill.equals(new InkEngine.Fill(64, 2, 1)),
            "Edited layer Fill settings lost");
        selectBrush(root, "Bucket");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.fill_tolerance);
            check(((Spinner) dialog.findViewById(R.id.preset_tool)).getSelectedItemPosition() == InkEngine.Tool.FILL.ordinal()
                && ((Spinner) dialog.findViewById(R.id.fill_tolerance)).getSelectedItemPosition() == 2
                && ((Spinner) dialog.findViewById(R.id.fill_gap)).getSelectedItemPosition() == 2
                && ((Spinner) dialog.findViewById(R.id.fill_expand)).getSelectedItemPosition() == 1,
                "Apply did not restore layer fill settings");
            for (int id : new int[]{R.id.fill_tolerance, R.id.fill_gap, R.id.fill_expand}) {
                ((Spinner) dialog.findViewById(id)).setSelection(0);
            }
            control(dialog, android.R.id.button1).performClick();
        });
        selectBrush(root, "Bucket");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button2).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        check(new ToolSettings(scratch).size() == 0, "Fill preset deletion failed");
        report.putString("fillPresets", "PASS Fill Visible saved, edited as Fill, settings restored and deleted");
    }

    private void lassoTools() throws Throwable {
        File saved = new File(scratch, "preview.crow");
        byte[] before = Files.readAllBytes(saved.toPath());
        for (int action : new int[]{R.id.lasso_cancel, R.id.lasso_copy, R.id.lasso_cut, R.id.lasso_move}) {
            onUi(() -> control(activity.findViewById(android.R.id.content), R.id.drawing_tool).performClick());
            onUi(() -> choose(activity.getString(R.string.lasso)));
            onUi(() -> {
                View root = activity.findViewById(android.R.id.content);
                layoutLayers(root);
                measureCanvas();
                blank = draw();
                check(!control(root, R.id.lasso_move).isEnabled(), "Empty move enabled");
                send(pen(MotionEvent.ACTION_DOWN, 35, -140, 1, 0));
                send(pen(MotionEvent.ACTION_CANCEL, 35, -140, 1, 0));
                check(!control(root, R.id.lasso_remove).isEnabled(), "Cancelled tap committed");
                for (int[] point : new int[][]{{-90, -235}, {160, -235}, {-90, -65}}) {
                    send(pen(MotionEvent.ACTION_DOWN, point[0], point[1], 1, 0));
                    send(pen(MotionEvent.ACTION_UP, point[0], point[1], 0, 0));
                }
                check(changed() > 0 && control(root, R.id.lasso_copy).isEnabled(), "Missing outline or actions");
                ctrl(KeyEvent.KEYCODE_Z);
                check(!control(root, R.id.lasso_copy).isEnabled(), "Undo failed to remove vertex");
                control(root, R.id.lasso_add).performClick();
            });
            onUi(() -> {
                View dialog = dialogWith(R.id.region_x);
                EditText x = dialog.findViewById(R.id.region_x);
                x.setText("1025");
                control(dialog, android.R.id.button1).performClick();
                check(x.getError() != null, "Off-page point accepted");
                x.setText("422");
                ((EditText) dialog.findViewById(R.id.region_y)).setText("319");
                control(dialog, android.R.id.button1).performClick();
            });
            if (action == R.id.lasso_copy) {
                Activity previous = activity;
                onUi(previous::recreate);
                for (int i = 0; i < 80 && latest == previous; i++) SystemClock.sleep(50);
                check(latest != previous, "Lasso recreation failed");
                activity = latest;
                waitForIdleSync();
                onUi(() -> view = find(activity.findViewById(android.R.id.content), InkView.class));
            }
            View root = activity.findViewById(android.R.id.content);
            onUi(() -> {
                Button button = control(root, action);
                check(button.isEnabled() && button.requestFocusFromTouch(), "Lost polygon or action focus");
                button.performClick();
            });
            if (action == R.id.lasso_move) {
                onUi(() -> {
                    View dialog = dialogWith(R.id.region_dx);
                    EditText dx = dialog.findViewById(R.id.region_dx);
                    dx.setText("2048");
                    control(dialog, android.R.id.button1).performClick();
                    check(view.lasso != null && !control(root, R.id.save).isEnabled(), "Off-page move committed");
                    dx.setText("130");
                    ((EditText) dialog.findViewById(R.id.region_dy)).setText("120");
                    control(dialog, android.R.id.button1).performClick();
                });
            }
            boolean paste = action == R.id.lasso_copy;
            if (paste) {
                onUi(() -> {
                    check(!control(root, R.id.save).isEnabled(), "Copy marked drawing dirty");
                    control(root, R.id.drawing_tool).performClick();
                });
                onUi(() -> choose(activity.getString(R.string.paste_lasso)));
            }
            onUi(() -> {
                layoutLayers(root);
                measureCanvas();
                check(view.lasso == null && find(root, ListView.class).isShown(), "Lasso left the panel hidden");
                if (action == R.id.lasso_cancel) {
                    check(!control(root, R.id.save).isEnabled(), "Cancel changed drawing");
                    return;
                }
                check(control(root, R.id.save).isEnabled(), "No lasso edit");
                blank = draw();
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() > 0, "Lasso Undo left drawing unchanged");
                ctrl(KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON | KeyEvent.META_SHIFT_LEFT_ON);
                check(changed() == 0, "Lasso Redo changed pixels");
                control(root, R.id.save).performClick();
            });
            if (action == R.id.lasso_cancel) continue;
            try (InkEngine reference = new InkEngine(); InkEngine reopened = new InkEngine()) {
                reference.decode(before);
                int layer = reference.layerCount() - 1;
                float[] xy = {422, 149, 672, 149, 422, 319};
                if (action == R.id.lasso_move) reference.moveLasso(layer, xy, 130, 120, false);
                else {
                    reference.copyLasso(layer, xy, !paste, false);
                    if (paste) reference.pasteLasso(activity.getString(R.string.lasso_layer));
                }
                reopened.decode(Files.readAllBytes(saved.toPath()));
                check(reference.layerCount() == reopened.layerCount() && Arrays.equals(reference.png(), reopened.png()),
                    "Lasso action saved the wrong pixels");
            }
            onUi(() -> {
                ctrl(KeyEvent.KEYCODE_Z);
                control(root, R.id.save).performClick();
            });
        }
        report.putString("lasso", "PASS pen, coordinates, cancellation, focus, recreation, copy/paste, cut, move, bounds, Undo/Redo and reopen");
    }

    private void smudgeTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button mode = control(root, R.id.drawing_tool);
        onUi(() -> {
            check(mode.requestFocusFromTouch(), "Cannot focus tool menu");
            mode.performClick();
        });
        onUi(() -> choose(activity.getString(R.string.smudge_selected)));
        onUi(() -> {
            check(mode.hasFocus() && activity.getString(R.string.smudge).contentEquals(mode.getText()),
                "Smudge activation lost focus or label");
            blank = draw();
            send(pen(MotionEvent.ACTION_HOVER_MOVE, 140, -170, 0, 0));
            check(changed() > 0, "Smudge hover invisible");
            send(pen(MotionEvent.ACTION_HOVER_EXIT, 140, -170, 0, 0));
            check(changed() == 0, "Smudge hover left marks");
            send(tool(MotionEvent.ACTION_DOWN, 140, -170, 1, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
            send(tool(MotionEvent.ACTION_UP, 140, -170, 0, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
            check(changed() > 0, "Eraser tip ignored by Smudge");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Smudge eraser Undo lost paint");
            send(pen(MotionEvent.ACTION_DOWN, 140, -170, 1, 0));
            for (int y = -169; y <= -146; y++) send(pen(MotionEvent.ACTION_MOVE, 140, y, 1, 0));
            check(changed() > 0, "No live smudge");
            send(pen(MotionEvent.ACTION_CANCEL, 0, 0, 0, 0));
            check(changed() == 0, "Cancelled smudge left changes");
            send(pen(MotionEvent.ACTION_DOWN, 140, -170, 1, 0));
            MotionEvent move = pen(MotionEvent.ACTION_MOVE, 140, -169, 1, 0);
            for (int y = -168; y <= -146; y++) {
                move.addBatch(SystemClock.uptimeMillis() + y + 169, new PointerCoords[]{point(140, y, 1)}, 0);
            }
            send(move);
            send(pen(MotionEvent.ACTION_UP, 140, -146, 0, 0));
            int[] moved = draw();
            check(changed() > 0, "Smudge did not transfer paint");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Smudge Undo left altered paint");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(moved, draw()), "Smudge Redo changed pixels");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(Arrays.equals(moved, draw()) && !control(root, R.id.save).isEnabled(),
                "Smudge Save and Reopen lost paint");
        });
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.fill_visible_selected)));
        onUi(() -> {
            check(activity.getString(R.string.fill_visible).contentEquals(mode.getText()), "Fill visible not selected");
            blank = draw();
            send(pen(MotionEvent.ACTION_DOWN, 180, 120, 1, 0));
            send(pen(MotionEvent.ACTION_CANCEL, 180, 120, 0, 0));
            check(changed() == 0, "Cancelled Fill visible changed the page");
            send(pen(MotionEvent.ACTION_DOWN, 180, 120, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 180, 120, 0, 0));
            check(changed() > 1000, "Fill visible missed blank area");
            int[] bounded = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Fill visible Undo changed artwork");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(bounded, draw()), "Fill visible Redo changed pixels");
            ctrl(KeyEvent.KEYCODE_Z);
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Fill visible rollback lost paint");
            report.putString("fillVisible", "PASS vector barrier, selected layer isolation, cancellation, Undo/Redo and reopen");
        });
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            ((EditText) dialog.findViewById(R.id.preset_name)).setText("Mezclar");
            ((EditText) dialog.findViewById(R.id.preset_color)).setText("!");
            ((Spinner) dialog.findViewById(R.id.preset_tool)).setSelection(InkEngine.Tool.SMUDGE.ordinal());
            ((SeekBar) dialog.findViewById(R.id.smudge_strength)).setProgress(63);
            ((android.widget.CheckBox) dialog.findViewById(R.id.smudge_alpha)).setChecked(true);
            control(dialog, android.R.id.button3).performClick();
        });
        ToolSettings.Preset saved = new ToolSettings(scratch).preset(0);
        check(saved.tool == InkEngine.Tool.SMUDGE && saved.opacity == 63, "Smudge preset did not persist");
        selectBrush(root, "Mezclar");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            check(activity.getString(R.string.smudge).contentEquals(mode.getText()), "Preset did not select smudge");
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(!control(root, R.id.brush).getContentDescription().toString().contains("#")
                && dialog.findViewById(R.id.preset_color).getVisibility() == View.GONE
                && ((SeekBar) dialog.findViewById(R.id.smudge_strength)).getProgress() == 63,
                "Smudge brush showed color or lost strength");
            control(dialog, android.R.id.button2).performClick();
        });
        selectBrush(root, "Mezclar");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button2).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        check(new ToolSettings(scratch).size() == 0, "Smudge preset was not deleted");
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.paint_selected)));
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(((SeekBar) dialog.findViewById(R.id.preset_opacity)).getProgress() == 100
                && !((android.widget.CheckBox) dialog.findViewById(R.id.preset_alpha)).isChecked(),
                "Smudge strength or alpha lock leaked into Paint");
            control(dialog, android.R.id.button2).performClick();
        });
        report.putString("smudge", "PASS raster mode, focus, hover, live transfer, cancel, coalesced pen, Undo, Redo, reopen and preset");
    }

    private void canvasBrush() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button mode = control(root, R.id.drawing_tool);
        File file = new File(scratch, "preview.crow");
        byte[] before = Files.readAllBytes(file.toPath());
        onUi(() -> {
            check(mode.requestFocusFromTouch(), "Canvas tool menu cannot take focus");
            mode.performClick();
        });
        // A portable file reopens with one undo entry per layer.
        onUi(() -> choose(activity.getString(R.string.new_paint_layer)));
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.texture_selected)));
        onUi(() -> {
            check(mode.hasFocus() && activity.getString(R.string.texture_brush).contentEquals(mode.getText()),
                "Canvas selection lost focus or label");
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(((Spinner) dialog.findViewById(R.id.preset_tool)).getSelectedItemPosition()
                == InkEngine.Tool.TEXTURE.ordinal(), "Brush selector did not follow Canvas");
            ((EditText) dialog.findViewById(R.id.preset_name)).setText("Lino");
            ((EditText) dialog.findViewById(R.id.preset_color)).setText("#e4471f");
            ((SeekBar) dialog.findViewById(R.id.preset_size)).setProgress(32);
            ((SeekBar) dialog.findViewById(R.id.preset_softness)).setProgress(37);
            ((SeekBar) dialog.findViewById(R.id.preset_opacity)).setProgress(63);
            control(dialog, android.R.id.button3).performClick();
        });
        check(new ToolSettings(scratch).preset(0).tool == InkEngine.Tool.TEXTURE, "Saved Canvas became Paint");
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.paint_selected)));
        selectBrush(root, "Lino");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            check(activity.getString(R.string.texture_brush).contentEquals(mode.getText()), "Lost Canvas preset");
            blank = draw();
            send(pen(MotionEvent.ACTION_HOVER_MOVE, -240, 160, 0, 0));
            check(changed() > 0, "Missing Canvas hover");
            send(pen(MotionEvent.ACTION_HOVER_EXIT, -240, 160, 0, 0));
            send(pen(MotionEvent.ACTION_DOWN, -240, 160, .5f, 0));
            check(changed() > 0, "Missing textured preview");
            send(pen(MotionEvent.ACTION_CANCEL, -240, 160, 0, 0));
            check(changed() == 0, "Cancelled Canvas left pixels");
            send(pen(MotionEvent.ACTION_DOWN, -240, 160, .5f, 0));
            MotionEvent move = pen(MotionEvent.ACTION_MOVE, -236, 160, .5f, 0);
            for (int i = 2; i <= 48; i++) {
                PointerCoords coords = point(-240 + 4 * i, 160, i % 2 == 0 ? .5f : .375f);
                if (i < 48) coords.setAxisValue(MotionEvent.AXIS_TILT, (float) Math.toRadians(60));
                move.addBatch(down + i, new PointerCoords[]{coords}, 0);
            }
            send(move);
            send(pen(MotionEvent.ACTION_UP, -48, 160, 0, 0));
            int[] textured = draw();
            check(changed() > 0, "Canvas painted nothing");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Canvas Undo lost underlying pixels");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(textured, draw()), "Canvas Redo changed texture");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(Arrays.equals(textured, draw()), "Canvas changed on reopen");
        });
        try (InkEngine expected = new InkEngine(); InkEngine saved = new InkEngine()) {
            saved.decode(Files.readAllBytes(file.toPath()));
            for (int angle : new int[]{0, 60}) {
                expected.decode(before);
                expected.setBrush(0xe4471f, 32);
                expected.beginTexture(expected.newRaster(), 272, 544, .5f, 0, 0, .37f, .63f, false,
                    InkEngine.Dynamics.DEFAULT.json());
                for (int i = 1; i <= 48; i++) {
                    expected.pushPen(272 + i * 4, 544, i == 1 || i % 2 == 0 ? .5f : .375f, 0,
                        i == 1 || i == 48 ? 0 : -angle);
                }
                check(expected.end() && Arrays.equals(expected.png(), saved.png()) == (angle == 60),
                    "Historical Canvas tilt or pressure lost");
            }
        }
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Reopened Canvas Undo failed");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed() > 0, "Reopened Canvas Redo failed");
            ctrl(KeyEvent.KEYCODE_Z);
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
        });
        selectBrush(root, "Lino");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button3).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            Spinner patterns = dialog.findViewById(R.id.brush_texture);
            Spinner pressure = dialog.findViewById(R.id.pen_curve);
            check(patterns.isShown() && patterns.getCount() == InkEngine.Texture.values().length
                && pressure.getCount() == InkEngine.Calibration.values().length, "Missing texture options");
            patterns.setSelection(InkEngine.Texture.NONE.ordinal());
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(!dialog.findViewById(R.id.texture_depth).isShown() && dialog.findViewById(R.id.spacing).isShown(),
                "Plain dynamics should hide only texture scale and depth");
            ((Spinner) dialog.findViewById(R.id.brush_texture)).setSelection(InkEngine.Texture.CROSSHATCH.ordinal());
            ((Spinner) dialog.findViewById(R.id.pen_curve)).setSelection(InkEngine.Calibration.LIGHT.ordinal());
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(dialog.findViewById(R.id.texture_scale).isShown(), "Missing texture scale");
            ((SeekBar) dialog.findViewById(R.id.spacing)).setProgress(31);
            ((SeekBar) dialog.findViewById(R.id.smoothing)).setProgress(61);
            ((SeekBar) dialog.findViewById(R.id.tilt_boost)).setProgress(72);
            ((SeekBar) dialog.findViewById(R.id.texture_scale)).setProgress(158);
            ((SeekBar) dialog.findViewById(R.id.texture_depth)).setProgress(38);
            control(dialog, android.R.id.button1).performClick();
        });
        InkEngine.Dynamics custom = new InkEngine.Dynamics(InkEngine.Texture.CROSSHATCH, InkEngine.Calibration.LIGHT,
            31, 61, 72, 158, 38);
        check(custom.equals(new ToolSettings(scratch).preset(0).dynamics), "Lost edited brush parameters");
        selectBrush(root, "Lino");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            blank = draw();
            send(pen(MotionEvent.ACTION_DOWN, -200, 160, .5f, 0));
            send(pen(MotionEvent.ACTION_MOVE, -120, 152, .75f, 0));
            send(pen(MotionEvent.ACTION_UP, -120, 152, 0, 0));
            check(changed() > 0, "Edited texture made no marks");
            control(root, R.id.save).performClick();
        });
        try (InkEngine expected = new InkEngine(); InkEngine actual = new InkEngine()) {
            expected.decode(before);
            actual.decode(Files.readAllBytes(file.toPath()));
            expected.setBrush(0xe4471f, 32);
            expected.beginTexture(expected.layerCount() - 1, 312, 544, .5f, 0, 0, .37f, .63f, false, custom.json());
            expected.pushPen(392, 536, .75f, 0, 0);
            check(expected.end() && Arrays.equals(expected.png(), actual.png()), "Edited preset pixels differ");
        }
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Undo lost original paint after editing the preset");
            control(root, R.id.save).performClick();
        });
        selectBrush(root, "Lino");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button2).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.paint_selected)));
        report.putString("texture", "PASS Canvas and custom crosshatch, pressure, historical tilt, cancellation, presets, PNG and reopened Undo/Redo");
    }

    private void mixerBrush() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button mode = control(root, R.id.drawing_tool);
        File file = new File(scratch, "preview.crow");
        onUi(() -> {
            send(pen(MotionEvent.ACTION_DOWN, -192, 150, 1, 0));
            send(pen(MotionEvent.ACTION_MOVE, -192, 222, 1, 0));
            send(pen(MotionEvent.ACTION_UP, -192, 222, 0, 0));
            control(root, R.id.save).performClick();
            check(mode.requestFocusFromTouch(), "Mixer tool menu cannot take focus");
            mode.performClick();
        });
        byte[] before = Files.readAllBytes(file.toPath());
        onUi(() -> choose(activity.getString(R.string.mixer_selected)));
        onUi(() -> {
            check(mode.hasFocus() && activity.getString(R.string.mixer_brush).contentEquals(mode.getText()),
                "Mixer selection lost focus or label");
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(dialog.findViewById(R.id.mixer_wet).isShown() && !dialog.findViewById(R.id.preset_opacity).isShown()
                && !dialog.findViewById(R.id.smudge_alpha).isShown(), "Wrong paint controls for mixer");
            ((EditText) dialog.findViewById(R.id.preset_name)).setText("Acuarela");
            ((EditText) dialog.findViewById(R.id.preset_color)).setText("#127aba");
            ((SeekBar) dialog.findViewById(R.id.preset_size)).setProgress(27);
            ((SeekBar) dialog.findViewById(R.id.mixer_wet)).setProgress(37);
            ((SeekBar) dialog.findViewById(R.id.mixer_load)).setProgress(95);
            ((SeekBar) dialog.findViewById(R.id.mixer_mix)).setProgress(43);
            ((SeekBar) dialog.findViewById(R.id.mixer_flow)).setProgress(81);
            ((SeekBar) dialog.findViewById(R.id.mixer_hardness)).setProgress(65);
            ((SeekBar) dialog.findViewById(R.id.mixer_spacing)).setProgress(19);
            control(dialog, android.R.id.button3).performClick();
        });
        InkEngine.Mixer custom = new InkEngine.Mixer(37, 95, 43, 81, 65, 19);
        check(custom.equals(new ToolSettings(scratch).preset(0).mixer), "Mixer preset changed on disk");
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.paint_selected)));
        selectBrush(root, "Acuarela");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            blank = draw();
            check(activity.getString(R.string.mixer_brush).contentEquals(mode.getText()), "Preset lost mixer tool");
            send(pen(MotionEvent.ACTION_HOVER_MOVE, -210, 180, 0, 0));
            check(changed() > 0, "Missing mixer hover");
            send(pen(MotionEvent.ACTION_HOVER_EXIT, -210, 180, 0, 0));
            send(pen(MotionEvent.ACTION_DOWN, -210, 180, .3f, 0));
            check(changed() > 0, "Missing mixer preview");
            send(pen(MotionEvent.ACTION_CANCEL, -210, 180, 0, 0));
            check(changed() == 0, "Mixer cancellation left pixels");
            send(pen(MotionEvent.ACTION_DOWN, -210, 180, .3f, 0));
            MotionEvent move = pen(MotionEvent.ACTION_MOVE, -192, 204, .6f, 0);
            move.addBatch(down + 2, new PointerCoords[]{point(-124, 152, 1)}, 0);
            send(move);
            send(pen(MotionEvent.ACTION_UP, -124, 152, 0, 0));
            check(changed() > 0, "Mixer discarded stroke");
            int[] mixed = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Mixer Undo changed underlying paint");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(draw(), mixed), "Mixer Redo changed pixels");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(Arrays.equals(draw(), mixed), "Mixer reopen changed pixels");
        });
        try (InkEngine expected = new InkEngine(); InkEngine actual = new InkEngine()) {
            expected.decode(before);
            actual.decode(Files.readAllBytes(file.toPath()));
            expected.setBrush(0x127aba, 27);
            expected.beginMixer(expected.layerCount() - 1, 302, 564, false, custom.json());
            expected.push(320, 588, 1);
            expected.push(388, 536, .1f);
            check(expected.end() && Arrays.equals(expected.png(), actual.png()), "Mixer followed pressure or lost samples");
        }
        selectBrush(root, "Acuarela");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button2).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.paint_selected)));
        report.putString("mixer", "PASS wet paint, cancellation, pressure-independent coalesced motion, named preset, Undo/Redo and exact reopened PNG");
    }

    private void webSmudge() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button mode = control(root, R.id.drawing_tool);
        File file = new File(scratch, "preview.crow");
        byte[] prior = Files.readAllBytes(file.toPath());
        onUi(() -> {
            check(mode.requestFocusFromTouch(), "Web smudge menu cannot take focus");
            mode.performClick();
        });
        onUi(() -> choose(activity.getString(R.string.web_smudge_selected)));
        onUi(() -> {
            check(mode.hasFocus() && activity.getString(R.string.web_smudge).contentEquals(mode.getText()),
                "Web smudge selection lost focus or label");
            blank = draw();
            send(pen(MotionEvent.ACTION_HOVER_MOVE, -192, 150, 0, 0));
            check(changed() > 0, "Web smudge hover missing");
            send(pen(MotionEvent.ACTION_HOVER_EXIT, -192, 150, 0, 0));
            check(changed() == 0, "Web smudge hover left paint");
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            SeekBar strength = dialog.findViewById(R.id.web_smudge_strength);
            SeekBar softness = dialog.findViewById(R.id.web_smudge_softness);
            android.widget.CheckBox lock = dialog.findViewById(R.id.web_smudge_alpha);
            check(strength.isShown() && strength.getProgress() == 60 && softness.getProgress() == 50
                && !lock.isChecked() && !dialog.findViewById(R.id.smudge_strength).isShown()
                && !dialog.findViewById(R.id.preset_color).isShown(), "Wrong Web smudge controls or defaults");
            ((EditText) dialog.findViewById(R.id.preset_name)).setText("Pickup");
            ((SeekBar) dialog.findViewById(R.id.preset_size)).setProgress(30);
            strength.setProgress(75);
            softness.setProgress(25);
            control(dialog, android.R.id.button3).performClick();
        });
        ToolSettings.Preset saved = new ToolSettings(scratch).preset(0);
        check(saved.tool == InkEngine.Tool.WEB_SMUDGE && saved.opacity == 75 && saved.softness == 25
            && saved.diameter == 30 && !saved.alphaLock, "Lost Web smudge preset");
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.smudge_selected)));
        selectBrush(root, "Pickup");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            check(activity.getString(R.string.web_smudge).contentEquals(mode.getText()), "Preset selected pressure smudge");
            send(pen(MotionEvent.ACTION_DOWN, -192, 150, .2f, 0));
            send(pen(MotionEvent.ACTION_MOVE, -154, 135, .4f, 0));
            check(changed() > 0, "No live Web smudge");
            send(pen(MotionEvent.ACTION_CANCEL, -154, 135, 0, 0));
            check(changed() == 0, "Canceled Web smudge left paint");
            send(pen(MotionEvent.ACTION_DOWN, -192, 150, .2f, 0));
            MotionEvent move = pen(MotionEvent.ACTION_MOVE, -154, 135, .4f, 0);
            move.addBatch(down + 2, new PointerCoords[]{point(-133, 115, .9f)}, 0);
            send(move);
            send(pen(MotionEvent.ACTION_UP, -133, 115, 0, 0));
            check(changed() > 0, "Web smudge failed to transfer paint");
            int[] moved = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Web smudge Undo left paint");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(moved, draw()), "Web smudge Redo changed paint");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(Arrays.equals(moved, draw()), "Web smudge reopen changed paint");
        });
        String draft = Files.createTempDirectory(scratch.toPath(), "web-smudge-").toString();
        try (InkEngine expected = new InkEngine(); InkEngine actual = new InkEngine()) {
            check(!expected.openRecovery(draft), "Unexpected Web smudge recovery");
            expected.decode(prior);
            actual.decode(Files.readAllBytes(file.toPath()));
            expected.setBrush(0x00ff00, 30);
            expected.beginWebSmudge(expected.layerCount() - 1, 320, 534, .25f, .75f, false, .25);
            expected.push(358, 519, 1);
            expected.push(379, 499, 1);
            check(expected.end() && Arrays.equals(expected.png(), actual.png()),
                "Web smudge picked up brush color, followed pressure or lost samples");
            expected.checkpoint();
        }
        // The private draft retains stroke history. A portable project reconstructs a step per layer.
        try (InkEngine restored = new InkEngine(); InkEngine source = new InkEngine()) {
            source.decode(prior);
            check(restored.openRecovery(draft) && restored.canUndo(), "Web smudge lost Undo on draft reopen");
            byte[] moved = restored.png();
            restored.undo();
            check(Arrays.equals(restored.png(), source.png()), "Recovered Web smudge Undo lost original paint");
            restored.redo();
            check(Arrays.equals(restored.png(), moved), "Recovered Web smudge Redo drifted");
            restored.clearRecovery();
        }
        onUi(() -> {
            int[] loaded = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(!Arrays.equals(draw(), loaded), "Reopened project did not undo the top layer");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(draw(), loaded), "Reopened project lost Web smudge on layer Redo");
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(Arrays.equals(draw(), loaded) && activity.getString(R.string.paint).contentEquals(mode.getText()),
                "Reopening did not activate the restored top paint layer");
        });
        selectBrush(root, "Pickup");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button2).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.smudge_selected)));
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(((SeekBar) dialog.findViewById(R.id.smudge_strength)).getProgress() == 63
                    && ((android.widget.CheckBox) dialog.findViewById(R.id.smudge_alpha)).isChecked(),
                "Web smudge altered pressure smudge settings");
            control(dialog, android.R.id.button2).performClick();
        });
        onUi(() -> mode.performClick());
        onUi(() -> choose(activity.getString(R.string.paint_selected)));
        report.putString("webSmudge", "PASS separate pressure tool, preset, coalesced samples, cancel, Undo/Redo and exact reopened PNG");
    }

    private static View frameWindow() {
        for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
            if (window.findViewById(R.id.duration) != null) return window;
        }
        throw new AssertionError("Missing Frames dialog");
    }

    private void lightAndColor() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button effects = control(root, R.id.effects);
        File project = new File(scratch, "preview.crow");
        byte[] before = Files.readAllBytes(project.toPath());
        for (int label : new int[]{R.string.vibrance_50, R.string.exposure_up, R.string.exposure_down,
            R.string.shadows_highlights, R.string.warming_filter}) {
            String name = activity.getString(label);
            onUi(() -> {
                blank = draw();
                check(effects.requestFocusFromTouch(), "Effects unreachable");
                effects.performClick();
            });
            onUi(() -> choose(name));
            onUi(() -> {
                check(effects.hasFocus() && changed() > 0, name + " lost focus or did not change pixels");
                int[] adjusted = draw();
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() == 0, name + " Undo left changed pixels");
                ctrl(KeyEvent.KEYCODE_Y);
                check(Arrays.equals(adjusted, draw()), name + " Redo changed pixels");
                control(root, R.id.save).performClick();
                control(root, R.id.reopen).performClick();
                check(Arrays.equals(adjusted, draw()) && !control(root, R.id.save).isEnabled(),
                    name + " did not survive reopen");
                effects.performClick();
            });
            try (InkEngine expected = new InkEngine(); InkEngine saved = new InkEngine()) {
                expected.decode(before);
                saved.decode(Files.readAllBytes(project.toPath()));
                int layer = expected.layerCount() - 1;
                byte[] plain = expected.png();
                if (label == R.string.vibrance_50) expected.addAdjustment(layer, 5, 50, 0);
                else if (label == R.string.shadows_highlights) expected.addAdjustment(layer, 7, 35, 20);
                else if (label == R.string.warming_filter) expected.addAdjustment(layer, 8, 0xf49532, 25);
                else expected.addAdjustment(layer, 6, label == R.string.exposure_up ? 1 : -1, 0);
                check(!Arrays.equals(plain, expected.png()), name + " left the source colors unchanged");
                check(saved.adjustmentCount(layer) == 1 && Arrays.equals(saved.png(), expected.png()),
                    name + " applied the wrong adjustment");
            }
            onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button3).performClick());
            onUi(() -> {
                check(changed() == 0, name + " changed the underlying paint");
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() > 0, name + " clear Undo lost effect");
                ctrl(KeyEvent.KEYCODE_Y);
                check(changed() == 0, name + " clear Redo left effect");
                control(root, R.id.save).performClick();
            });
        }
        report.putString("lightAndColor", "PASS Vibrance +50%, Exposure ±1 EV, Shadows +35%/Highlights +20%, Warming filter 25%, selected layer, focus, Undo/Redo, reopen and clear");
    }

    private void playback(View root) throws Throwable {
        long[] times = new long[3];
        int[] shown = {-1, -1};
        java.util.concurrent.CountDownLatch loop = new java.util.concurrent.CountDownLatch(2);
        onUi(() -> {
            View window = frameWindow();
            SeekBar scrub = window.findViewById(R.id.scrub);
            android.widget.EditText field = window.findViewById(R.id.preview_duration);
            field.addTextChangedListener(new android.text.TextWatcher() {
                @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                @Override public void afterTextChanged(android.text.Editable s) {}
                @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                    if (loop.getCount() == 0) return;
                    int index = 2 - (int) loop.getCount();
                    times[index + 1] = SystemClock.uptimeMillis();
                    shown[index] = scrub.getProgress();
                    loop.countDown();
                }
            });
            check("400".contentEquals(field.getText()), "Wrong initial playback duration");
            times[0] = SystemClock.uptimeMillis();
            control(window, R.id.play_frames).performClick();
            check(!field.isEnabled() && !control(window, R.id.set_duration).isEnabled()
                && !control(window, android.R.id.button1).isEnabled(), "Playback permits timeline edits");
        });
        check(loop.await(6, java.util.concurrent.TimeUnit.SECONDS), "Timeline did not loop");
        check(shown[0] == 0 && shown[1] == 1 && times[1] - times[0] >= 400 && times[2] - times[0] >= 520,
            "Playback ignored variable durations " + Arrays.toString(times));
        int[] paused = new int[1];
        onUi(() -> {
            View window = frameWindow();
            control(window, R.id.play_frames).performClick();
            paused[0] = ((SeekBar) window.findViewById(R.id.scrub)).getProgress();
            check(control(window, R.id.set_duration).isEnabled(), "Pause did not restore editing");
        });
        SystemClock.sleep(600);
        onUi(() -> {
            View window = frameWindow();
            check(((SeekBar) window.findViewById(R.id.scrub)).getProgress() == paused[0], "Pause advanced preview");
            control(window, R.id.play_frames).performClick();
            control(window, android.R.id.button2).performClick();
        });
        onUi(() -> check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Playback edited the project"));
        report.putString("playback", "PASS preview loop 400/120 ms, pause, dismiss and clean history "
            + (times[1] - times[0]) + "/" + (times[2] - times[0]));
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
            check(control(dialog, R.id.copy_frame).isEnabled(), "Raster cel copy unavailable");
            check(!control(dialog, R.id.play_frames).isEnabled(), "Single frame playback enabled");
            ((android.widget.EditText) dialog.findViewById(R.id.duration)).setText("400");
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
        });
        playback(root);
        onUi(() -> {
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Preview mutated drawing");
            report.putString("frameTools", "PASS adjustment, capture, duration validation, Undo/Redo, save, reopen and frame preview");
        });
    }

    private static View dialogWith(int id) {
        for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
            if (window.findViewById(id) != null) return window;
        }
        throw new AssertionError("Dialog missing " + id);
    }

    private static void choose(String label) {
        for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
            ListView menu = find(window, ListView.class);
            if (menu == null) continue;
            for (int i = 0; i < menu.getCount(); i++) {
                if (!label.equals(menu.getItemAtPosition(i))) continue;
                menu.performItemClick(menu.getAdapter().getView(i, null, menu), i, menu.getItemIdAtPosition(i));
                return;
            }
        }
        throw new AssertionError("Missing menu item " + label);
    }

    private void selectBrush(View root, String name) throws Throwable {
        onUi(() -> control(root, R.id.brush).performClick());
        onUi(() -> control(dialogWith(R.id.presets), R.id.presets).performClick());
        onUi(() -> choose(name));
    }

    private void brushPresets() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            blank = draw();
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            EditText name = dialog.findViewById(R.id.preset_name);
            name.setText("Studio");
            control(dialog, R.id.presets).performClick();
            check(name.getText().toString().equals("Studio") && dialog.isAttachedToWindow(),
                "Empty library dropped unsaved brush");
            ((EditText) dialog.findViewById(R.id.preset_color)).setText("#c44a6c");
            ((Spinner) dialog.findViewById(R.id.preset_tool)).setSelection(1);
            ((SeekBar) dialog.findViewById(R.id.preset_size)).setProgress(31);
            ((SeekBar) dialog.findViewById(R.id.preset_softness)).setProgress(67);
            ((SeekBar) dialog.findViewById(R.id.preset_opacity)).setProgress(35);
            ((android.widget.CheckBox) dialog.findViewById(R.id.preset_alpha)).setChecked(true);
            control(dialog, android.R.id.button3).performClick();
        });
        ToolSettings.Preset saved = new ToolSettings(scratch).preset(0);
        check(saved.alphaLock && saved.softness == 67 && saved.opacity == 35 && saved.diameter == 31
            && saved.rgb == 0xc44a6c && saved.tool == InkEngine.Tool.PAINT, "Saved brush changed");
        selectBrush(root, "Studio");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button3).performClick());
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            ((EditText) dialog.findViewById(R.id.preset_name)).setText("Berry");
            ((android.widget.CheckBox) dialog.findViewById(R.id.preset_alpha)).setChecked(false);
            control(dialog, android.R.id.button1).performClick();
        });
        selectBrush(root, "Berry");
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        onUi(() -> {
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Preset changed the project");
            check(activity.getString(R.string.brush_size, 31).contentEquals(control(root, R.id.brush).getText()),
                "Brush diameter did not apply");
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_name);
            check(((EditText) dialog.findViewById(R.id.preset_color)).getText().toString().equalsIgnoreCase("#c44a6c")
                && ((Spinner) dialog.findViewById(R.id.preset_tool)).getSelectedItemPosition() == 1
                && ((SeekBar) dialog.findViewById(R.id.preset_softness)).getProgress() == 67
                && ((SeekBar) dialog.findViewById(R.id.preset_opacity)).getProgress() == 35
                && !((android.widget.CheckBox) dialog.findViewById(R.id.preset_alpha)).isChecked(),
                "Preset lost settings on apply");
            control(dialog, android.R.id.button2).performClick();
        });
        selectBrush(root, "Berry");
        onUi(() -> control(dialogWith(android.R.id.button3), android.R.id.button2).performClick());
        onUi(() -> control(dialogWith(android.R.id.button1), android.R.id.button1).performClick());
        check(new ToolSettings(scratch).size() == 0, "Deleted preset returned");
        report.putString("presets", "PASS protected storage, save, rename, application, retained values, delete");
    }

    private static void selectKey(View dialog, int id, String label) {
        Spinner picker = dialog.findViewById(id);
        for (int i = 0; i < picker.getCount(); i++) {
            if (label.equals(picker.getItemAtPosition(i))) {
                picker.setSelection(i);
                return;
            }
        }
        throw new AssertionError("Missing shortcut " + label);
    }

    private void keyBindings() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> control(root, R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.shortcuts)));
        onUi(() -> {
            View dialog = dialogWith(R.id.key_undo);
            selectKey(dialog, R.id.key_undo, "Ctrl+U");
            selectKey(dialog, R.id.key_redo, "Ctrl+U");
            control(dialog, android.R.id.button1).performClick();
        });
        check(new ToolSettings(scratch).keys().equals("zZy"), "Duplicate binding persisted");
        onUi(() -> {
            View dialog = dialogWith(R.id.key_undo);
            selectKey(dialog, R.id.key_redo, "Ctrl+Shift+U");
            selectKey(dialog, R.id.key_alt_redo, "Ctrl+R");
            control(dialog, android.R.id.button1).performClick();
        });
        check(new ToolSettings(scratch).keys().equals("uUr"), "Shortcut settings lost");
        onUi(() -> {
            blank = draw();
            send(pen(MotionEvent.ACTION_DOWN, 130, 135, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 130, 135, 0, 0));
            check(changed() > 0, "Preset paint invisible");
            int[] painted = draw();
            ctrl(KeyEvent.KEYCODE_U);
            check(changed() == 0, "Remapped Undo failed");
            ctrl(KeyEvent.KEYCODE_R);
            check(Arrays.equals(painted, draw()), "Alternate Redo failed");
            ctrl(KeyEvent.KEYCODE_U);
            ctrl(KeyEvent.KEYCODE_U, KeyEvent.META_SHIFT_ON);
            check(Arrays.equals(painted, draw()), "Shift Redo failed");
            control(root, R.id.brush).performClick();
        });
        onUi(() -> {
            View dialog = dialogWith(R.id.preset_color);
            EditText field = dialog.findViewById(R.id.preset_color);
            check(field.requestFocusFromTouch(), "Could not focus text input");
            android.view.inputmethod.InputConnection ime = field.onCreateInputConnection(
                new android.view.inputmethod.EditorInfo());
            check(ime != null && ime.setSelection(0, field.length()) && ime.setComposingText("AF12", 1)
                && ime.commitText("AF12EC", 1) && field.getText().toString().equals("AF12EC"),
                "Native text composition failed");
            long now = SystemClock.uptimeMillis();
            for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                dialog.dispatchKeyEvent(new KeyEvent(now, now, action, KeyEvent.KEYCODE_U, 0, KeyEvent.META_CTRL_ON));
            }
            check(changed() > 0, "Text input invoked drawing undo");
            control(dialog, android.R.id.button2).performClick();
        });
        onUi(() -> control(root, R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.shortcuts)));
        onUi(() -> {
            View dialog = dialogWith(R.id.key_undo);
            control(dialog, android.R.id.button3).performClick();
            control(dialog, android.R.id.button1).performClick();
        });
        check(new ToolSettings(scratch).keys().equals("zZy"), "Shortcut reset not persisted");
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Default Undo failed");
            ctrl(KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON);
            check(changed() > 0, "Default shift Redo failed");
            ctrl(KeyEvent.KEYCODE_Z);
            check(control(root, R.id.redo).requestFocusFromTouch(), "Could not focus Redo");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed() > 0 && control(root, R.id.undo).hasFocus(), "Redo lost focus or editing");
            report.putString("bindings", "PASS remap, duplicate rejection, both Redo keys, text input isolation, reset, focus");
        });
    }

    private void layerActions() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> control(root, R.id.more).performClick());
        onUi(() -> choose(activity.getString(R.string.rename)));
        onUi(() -> {
            View dialog = dialogWith(R.id.layer_name);
            ((EditText) dialog.findViewById(R.id.layer_name)).setText("Tinta ✎");
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> {
            check(find(root, ListView.class).getItemAtPosition(0).toString().contains("Tinta ✎"), "Layer rename failed");
            control(root, R.id.more).performClick();
        });
        onUi(() -> choose(activity.getString(R.string.duplicate)));
        onUi(() -> {
            check(find(root, ListView.class).getItemAtPosition(0).toString().contains("Tinta ✎ copy"),
                "Duplicate layer missing");
            ctrl(KeyEvent.KEYCODE_Z);
            blank = draw();
        });
        for (boolean move : new boolean[]{true, false}) {
            onUi(() -> control(root, R.id.more).performClick());
            onUi(() -> choose(activity.getString(move ? R.string.move_region : R.string.clear_region)));
            onUi(() -> {
                View dialog = dialogWith(R.id.region_width);
                ((EditText) dialog.findViewById(R.id.region_width)).setText("900");
                ((EditText) dialog.findViewById(R.id.region_height)).setText("768");
                if (move) ((EditText) dialog.findViewById(R.id.region_dx)).setText("90");
                control(dialog, android.R.id.button1).performClick();
            });
            onUi(() -> {
                check(changed() > 0, "Region did not change");
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() == 0, "Region Undo lost artwork");
            });
        }
        report.putString("regions", "PASS rename, duplicate, move, clear, Undo, bounds, checkpoint and reopen");
    }

    private void transformTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button more = control(root, R.id.more);
        ListView layers = find(root, ListView.class);
        onUi(() -> {
            check(more.requestFocusFromTouch() && activity.getString(R.string.layer_actions)
                .contentEquals(more.getContentDescription()), "Cannot focus or identify layer actions");
            blank = draw();
            control(root, R.id.save).performClick();
        });
        File project = new File(scratch, "preview.crow");
        byte[] before = Files.readAllBytes(project.toPath());
        int[] labels = {R.string.flip_horizontal, R.string.flip_vertical, R.string.rotate_clockwise,
            R.string.rotate_counterclockwise, R.string.copy_region};
        for (int i = 0; i < labels.length; i++) {
            int label = labels[i];
            onUi(() -> more.performClick());
            onUi(() -> choose(activity.getString(label)));
            onUi(() -> {
                View dialog = dialogWith(R.id.region_width);
                EditText width = dialog.findViewById(R.id.region_width);
                ((EditText) dialog.findViewById(R.id.region_x)).setText("33");
                ((EditText) dialog.findViewById(R.id.region_y)).setText("50");
                ((EditText) dialog.findViewById(R.id.region_height)).setText("530");
                Button apply = control(dialog, android.R.id.button1);
                if (label == R.string.rotate_clockwise) {
                    width.setText("900");
                    apply.performClick();
                    check(width.getError() != null && width.hasFocus() && !control(root, R.id.save).isEnabled()
                        && changed() == 0, "Off-page rotation changed the document or hid the error");
                }
                width.setText("700");
                apply.performClick();
            });
            onUi(() -> {
                String name = activity.getString(label);
                check(more.hasFocus() && layers.getCheckedItemPosition() == 0, name + " lost focus or selection");
                check(changed() > 0 && control(root, R.id.save).isEnabled(), name + " did not change the image");
                int[] after = draw();
                int count = layers.getCount();
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() == 0 && layers.getCount() == count - (label == R.string.copy_region ? 1 : 0),
                    name + " Undo lost the original");
                ctrl(KeyEvent.KEYCODE_Y);
                check(Arrays.equals(draw(), after) && layers.getCount() == count, name + " Redo lost the edit");
                control(root, R.id.save).performClick();
                if (label == R.string.copy_region) {
                    control(root, R.id.reopen).performClick();
                    check(layers.getCount() == count && Arrays.equals(draw(), after), "Reopen lost region copy");
                }
            });
            try (InkEngine source = new InkEngine(); InkEngine saved = new InkEngine()) {
                source.decode(before);
                saved.decode(Files.readAllBytes(project.toPath()));
                int original = source.layerCount() - 1;
                if (label == R.string.copy_region) {
                    int copy = source.duplicateRegion(original, 33, 50, 700, 530);
                    check(saved.layerCount() == source.layerCount() && saved.isRaster(copy)
                        && saved.layerOpacity(copy) == source.layerOpacity(original)
                        && saved.layerBlend(copy) == source.layerBlend(original), "Saved region copy lost layer style");
                } else {
                    source.transformRegion(original, 33, 50, 700, 530, i);
                    onUi(() -> {
                        ctrl(KeyEvent.KEYCODE_Z);
                        control(root, R.id.save).performClick();
                    });
                }
                check(Arrays.equals(saved.png(), source.png()), "Wrong operation for " + activity.getString(label));
            }
        }
        report.putString("transforms", "PASS flips, 90° turns, rejected overflow, copy to layer, focus, Undo/Redo and reopen");
    }

    private void openPoints(View root) throws Throwable {
        onUi(() -> control(root, R.id.more).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_points)));
    }

    private void pointTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> control(root, R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.vector_ink)));
        onUi(() -> {
            layoutLayers(root);
            measureCanvas();
            stroke(.5f);
            ListView layers = root.findViewById(R.id.layer_list);
            layers.performItemClick(layers.getAdapter().getView(0, null, layers), 0, layers.getItemIdAtPosition(0));
            control(root, R.id.save).performClick();
            blank = draw();
        });
        File privateFile = new File(scratch, "preview.crow");
        byte[] original = Files.readAllBytes(privateFile.toPath());
        Files.write(new File(scratch, "source-points.crow").toPath(), original);
        openPoints(root);
        onUi(() -> {
            View dialog = dialogWith(R.id.point_index);
            ((EditText) dialog.findViewById(R.id.point_pressure)).setText("0.5");
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Same pressure created an edit"));
        openPoints(root);
        onUi(() -> {
            View dialog = dialogWith(R.id.point_index);
            SeekBar selector = dialog.findViewById(R.id.point_index);
            check(selector.getMax() == 2, "Expected three coalesced ink points");
            View plot = dialog.findViewById(R.id.point_plot);
            for (int action : new int[]{MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_EXIT}) {
                MotionEvent hover = pen(action, 0, 0, 0, 0);
                hover.setLocation(plot.getWidth() / 2f, plot.getHeight() / 2f);
                try { plot.dispatchGenericMotionEvent(hover); }
                finally { hover.recycle(); }
                check(plot.isHovered() == (action == MotionEvent.ACTION_HOVER_ENTER) && selector.getProgress() == 0,
                    "Ink point plot lost hover or changed selection");
            }
            long now = SystemClock.uptimeMillis();
            for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP}) {
                MotionEvent tap = MotionEvent.obtain(now, now, action, plot.getWidth() / 2f, 1, 0);
                try { check(plot.dispatchTouchEvent(tap), "Point tap ignored"); }
                finally { tap.recycle(); }
            }
            check(selector.getProgress() == 1, "Plot tap missed apex");
            EditText pressure = dialog.findViewById(R.id.point_pressure);
            for (String bad : new String[]{"-0.4", "1.000000001", "1e-3", ""}) {
                pressure.setText(bad);
                control(dialog, android.R.id.button1).performClick();
                check(pressure.getError() != null && changed() == 0, "Invalid pressure applied " + bad);
            }
            pressure.setText("0,75");
            ((EditText) dialog.findViewById(R.id.point_x)).setText("500.25");
            dialog.findViewById(R.id.point_insert).performClick();
            check(pressure.getText().toString().equals("0,75") && !dialog.findViewById(R.id.point_delete).isEnabled(),
                "Insert changed manually entered pressure or allowed delete");
            control(dialog, android.R.id.button2).performClick();
        });
        openPoints(root);
        onUi(() -> {
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Cancel committed an ink edit");
            View dialog = dialogWith(R.id.point_index);
            SeekBar selector = dialog.findViewById(R.id.point_index);
            check(selector.requestFocusFromTouch(), "Cannot focus point selector");
            for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                selector.dispatchKeyEvent(new KeyEvent(action, KeyEvent.KEYCODE_DPAD_RIGHT));
            }
            check(selector.getProgress() == 1, "Keyboard could not step one point");
            EditText x = dialog.findViewById(R.id.point_x);
            x.setText("1025");
            control(dialog, android.R.id.button1).performClick();
            check(x.getError() != null && changed() == 0, "Accepted coordinate outside canvas");
            x.setText("500.25");
            ((EditText) dialog.findViewById(R.id.point_y)).setText("110.5");
            ((EditText) dialog.findViewById(R.id.point_pressure)).setText("0,75");
            control(dialog, android.R.id.button1).performClick();
        });
        File copy = new File(scratch, "edited-points.crow");
        check(copy.createNewFile(), "Point copy already exists");
        onUi(() -> {
            check(changed() > 0 && control(root, R.id.save).isEnabled(), "Moving an ink point had no effect");
            int[] edited = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Undo failed to restore pressure and geometry together");
            ctrl(KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON);
            check(Arrays.equals(edited, draw()), "Redo changed the point edit");
            blank = edited;
            pointTarget = copy;
            control(root, R.id.save_copy).performClick();
        });
        for (int i = 0; i < 100; i++) {
            waitForIdleSync();
            if (copy.length() > 0 && android.view.inspector.WindowInspector.getGlobalWindowViews().size() == 1) break;
            SystemClock.sleep(50);
        }
        check(Arrays.equals(original, Files.readAllBytes(privateFile.toPath())), "Save Copy changed private artwork");
        try (InkEngine source = new InkEngine(); InkEngine saved = new InkEngine()) {
            source.decode(original);
            saved.decode(Files.readAllBytes(copy.toPath()));
            int layer = source.layerCount() - 1;
            float[] expected = source.layerPoints(layer);
            expected[3] = 500.25f;
            expected[4] = 110.5f;
            expected[5] = .75f;
            float[] actual = saved.layerPoints(layer);
            check(actual.length == expected.length && saved.layerId(layer).equals(source.layerId(layer)),
                "Reopen changed the edited layer");
            for (int i = 0; i < expected.length; i++) {
                check(Math.abs(expected[i] - actual[i]) < .000001f, "Reopen changed sample " + i + " to " + actual[i]);
            }
            source.movePoint(layer, 1, expected[3], expected[4], expected[5]);
            check(Arrays.equals(source.png(), saved.png()) && Arrays.equals(source.svg(), saved.svg()),
                "Save Copy changed point pixels or geometry");
            saved.toggleLayer(layer);
            long revision = saved.revision();
            try {
                saved.movePoint(layer, 0, 50, 60, .3f);
                throw new AssertionError("Edited a hidden ink layer");
            } catch (IOException rejected) {
                check(saved.revision() == revision, "Hidden point rejection mutated the drawing");
            }
            int raster = 0;
            while (raster < saved.layerCount() && !saved.isRaster(raster)) raster++;
            check(raster < saved.layerCount(), "Missing raster control layer");
            revision = saved.revision();
            try {
                saved.insertPoint(raster, 0, 50, 60, .3f);
                throw new AssertionError("Inserted an ink point in a raster");
            } catch (IOException rejected) {
                check(saved.revision() == revision, "Raster point rejection mutated the drawing");
            }
        }
        openPoints(root);
        onUi(() -> {
            View dialog = dialogWith(R.id.point_index);
            dialog.findViewById(R.id.point_insert).performClick();
            ((EditText) dialog.findViewById(R.id.point_pressure)).setText("0");
            ((EditText) dialog.findViewById(R.id.point_y)).setText("76");
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> {
            check(changed() > 0, "Insert had no effect");
            int[] inserted = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Insert Undo lost the edited stroke");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(inserted, draw()), "Insert Redo changed the stroke");
        });
        openPoints(root);
        onUi(() -> {
            View dialog = dialogWith(R.id.point_index);
            SeekBar selector = dialog.findViewById(R.id.point_index);
            check(selector.getMax() == 3, "Insert did not create a point");
            selector.setProgress(1);
            check(Float.parseFloat(((EditText) dialog.findViewById(R.id.point_pressure)).getText().toString()) == 0,
                "Zero pressure lost on inserted point");
            dialog.findViewById(R.id.point_delete).performClick();
        });
        onUi(() -> {
            check(changed() == 0, "Delete removed the wrong ink point");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0, "Delete Undo lost the inserted point");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed() == 0, "Delete Redo changed the remaining points");
        });
        report.putString("points", "PASS coalesced ink, hover, touch and keyboard, bounds and cancellation, pressure and XY, insert and delete, Undo/Redo, Save Copy provider, reopened samples, PNG and SVG");
    }

    private void pointDrags() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        Button mode = control(root, R.id.drawing_tool);
        onUi(() -> {
            control(root, R.id.save).performClick();
            blank = draw();
            control(root, R.id.more).performClick();
        });
        onUi(() -> choose(activity.getString(R.string.drag_points)));
        onUi(() -> {
            layoutLayers(root);
            measureCanvas();
            check(mode.getText().toString().equals(activity.getString(R.string.drag_points_done))
                && !control(root, R.id.eraser).isEnabled() && !control(root, R.id.brush).isEnabled(),
                "Point editing left paint tools active");
            check(changed() > 0, "No handle overlay on selected vector");
            blank = draw();
            float x = 500.25f - 512, y = 110.5f - 384;
            send(pen(MotionEvent.ACTION_HOVER_MOVE, x, y, 0, 0));
            check(changed() > 0, "No point hover");
            send(pen(MotionEvent.ACTION_HOVER_EXIT, x, y, 0, 0));
            check(changed() == 0, "Stale hover");
            for (int action : new int[]{MotionEvent.ACTION_HOVER_MOVE, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP}) {
                send(tool(action, x, y, 1, 0, MotionEvent.TOOL_TYPE_ERASER, 0));
                check(changed() == 0, "Eraser activated point editing");
            }
            send(pen(MotionEvent.ACTION_DOWN, 0, 200, .7f, 0));
            send(pen(MotionEvent.ACTION_MOVE, x, y, .9f, 0));
            send(pen(MotionEvent.ACTION_UP, x, y, 0, 0));
            check(changed() == 0, "A miss grabbed a point or painted");
            view.setViewport(2, 500.25f / 1024, (110.5f + (cy + 3) / (2 * scale)) / 768);
            send(pen(MotionEvent.ACTION_DOWN, 0, (1 - cy) / scale, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 0, 0, 0, 0));
            view.fitPage();
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Grabbed an off-screen point");
            send(pen(MotionEvent.ACTION_DOWN, x, y, 1, 0));
            send(pen(MotionEvent.ACTION_UP, x + .1f, y, 0, 0));
            check(changed() == 0 && !control(root, R.id.save).isEnabled(), "Pen jitter created a point edit");
            for (int i = 0; i < 7; i++) {
                send(pen(MotionEvent.ACTION_DOWN, x, y, .1f, 0));
                send(pen(MotionEvent.ACTION_MOVE, x + 30, y + 80, 1, 0));
                check(changed() > 0 && view.hasInput(), "Point drag had no live preview");
                switch (i) {
                    case 0 -> send(pen(MotionEvent.ACTION_CANCEL, x, y, 0, 0));
                    case 1 -> {
                        view.onWindowFocusChanged(false);
                        view.onWindowFocusChanged(true);
                    }
                    case 2 -> {
                        for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                            check(activity.dispatchKeyEvent(new KeyEvent(action, KeyEvent.KEYCODE_ESCAPE)), "Escape missed drag");
                        }
                    }
                    case 3 -> ctrl(KeyEvent.KEYCODE_Z);
                    case 4 -> send(pen(MotionEvent.ACTION_UP, x + 30, y + 80, 0, MotionEvent.FLAG_CANCELED));
                    case 5 -> {
                        int right = view.getRight();
                        view.layout(view.getLeft(), view.getTop(), right - 8, view.getBottom());
                        view.layout(view.getLeft(), view.getTop(), right, view.getBottom());
                    }
                    case 6 -> send(pen(MotionEvent.ACTION_UP, x, -cy / scale - 10, 0, 0));
                }
                send(pen(MotionEvent.ACTION_UP, x + 30, y + 80, 0, 0));
                check(!view.hasInput() && changed() == 0 && !control(root, R.id.save).isEnabled(),
                    "Canceled drag changed drawing or editor " + i);
            }
            send(tool(MotionEvent.ACTION_DOWN, x, y, 1, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
            send(tool(MotionEvent.ACTION_MOVE, x - 100, y + 60, 1, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
            send(tool(MotionEvent.ACTION_UP, x - 120, y + 80, 0, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
            check(changed() > 0, "Touch did not move an ink point");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Undo failed to restore the pre-drag overlay");
            send(tool(MotionEvent.ACTION_DOWN, x, y, 1, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
            send(pinch(MotionEvent.ACTION_POINTER_DOWN | 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT, x, 100));
            check(view.pinching(), "Two fingers could not take over a point edit");
            send(pinch(MotionEvent.ACTION_MOVE, x - 40, 145));
            send(pinch(MotionEvent.ACTION_POINTER_UP | 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT, x - 40, 145));
            send(tool(MotionEvent.ACTION_UP, x, y, 0, 0, MotionEvent.TOOL_TYPE_FINGER, 0));
            check(view.zoom > 1 && !view.hasInput(), "Point mode lost pinch navigation");
            ctrl(KeyEvent.KEYCODE_0);
            check(changed() == 0 && control(root, R.id.redo).isEnabled(), "Pan or zoom polluted point history");
            ctrl(KeyEvent.KEYCODE_PLUS);
            ctrl(KeyEvent.KEYCODE_PLUS);
            ctrl(KeyEvent.KEYCODE_DPAD_UP);
            check(view.zoom > 1 && view.centerY < .5f, "Cannot zoom or pan in point mode");
            scale *= view.zoom;
            float w = 1024 * scale, h = 768 * scale;
            cx = (w <= view.getWidth() ? 0 : Math.max(cx - w / 2, Math.min(w / 2 - cx, (.5f - view.centerX) * w))) + cx;
            cy = (h <= view.getHeight() ? 0 : Math.max(cy - h / 2, Math.min(h / 2 - cy, (.5f - view.centerY) * h))) + cy;
            blank = draw();
            send(pen(MotionEvent.ACTION_DOWN, x + 2, y + 1, .4f, 0));
            send(pen(MotionEvent.ACTION_MOVE, x + 55, y + 30, 1, 0));
            send(pen(MotionEvent.ACTION_MOVE, x + 65, y + 95, .3f, 0));
            check(changed() > 0, "Zoomed live drag missing");
            send(pen(MotionEvent.ACTION_UP, x + 82, y + 101, 0, 0));
            int[] edited = draw();
            check(changed() > 0 && !view.hasInput(), "Zoomed release did not commit");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Zoomed drag required more than one Undo");
            ctrl(KeyEvent.KEYCODE_Y);
            check(Arrays.equals(edited, draw()), "Drag Redo lost the edited point");
            ctrl(KeyEvent.KEYCODE_0);
            mode.performClick();
            check(control(root, R.id.eraser).isEnabled() && control(root, R.id.brush).isEnabled(),
                "Done left tools disabled");
            measureCanvas();
            blank = draw();
        });
        File copy = new File(scratch, "dragged-points.crow");
        check(copy.createNewFile(), "Drag output already exists");
        onUi(() -> {
            pointTarget = copy;
            ctrl(KeyEvent.KEYCODE_S, KeyEvent.META_SHIFT_ON);
        });
        for (int i = 0; i < 100; i++) {
            waitForIdleSync();
            if (copy.length() > 0 && android.view.inspector.WindowInspector.getGlobalWindowViews().size() == 1) break;
            SystemClock.sleep(50);
        }
        try (InkEngine before = new InkEngine(); InkEngine after = new InkEngine()) {
            before.decode(Files.readAllBytes(new File(scratch, "edited-points.crow").toPath()));
            after.decode(Files.readAllBytes(copy.toPath()));
            int layer = before.layerCount() - 1;
            check(before.layerCount() == after.layerCount() && before.layerId(layer).equals(after.layerId(layer)),
                "Drag lost layer or added paint");
            float[] expected = before.layerPoints(layer);
            float[] actual = after.layerPoints(layer);
            check(Math.abs(actual[3] - 580.25f) < .001f && Math.abs(actual[4] - 210.5f) < .001f,
                "Drag at zoom ignored tap offset or endpoint " + Arrays.toString(actual));
            expected[3] = actual[3];
            expected[4] = actual[4];
            check(Arrays.equals(actual, expected), "Position edit changed pressure or neighbors");
            before.movePointXY(layer, 1, actual[3], actual[4]);
            check(Arrays.equals(before.png(), after.png()) && Arrays.equals(before.svg(), after.svg()),
                "Reopened drag lost ink or pressure");
        }
        onUi(() -> {
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(changed() == 0, "Private reopen lost the dragged stroke or included handles");
            control(root, R.id.more).performClick();
        });
        onUi(() -> choose(activity.getString(R.string.drag_points)));
        onUi(() -> {
            control(root, R.id.visibility).performClick();
            check(view.points == null && control(root, R.id.eraser).isEnabled(), "Hidden layer retained handles");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Undo of visibility lost the stroke");
        });
        report.putString("pointDrag", "PASS overlay, hover, eraser, miss, jitter, touch, pen at zoom, pan and pinch, Escape, cancel, resize, off-screen, focus, pressure, atomic Undo/Redo, provider copy, exact private reopen and hidden layer");
    }

    private void shapeRecreate() throws Throwable {
        Activity prior = activity;
        onUi(() -> prior.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(prior.getString(R.string.shapes)));
        onUi(() -> choose(prior.getString(R.string.rectangle)));
        onUi(() -> {
            check(prior.findViewById(R.id.export).requestFocusFromTouch(), "Cannot focus Export");
            prior.recreate();
        });
        for (int i = 0; i < 80 && latest == prior; i++) SystemClock.sleep(50);
        check(latest != prior, "Shape recreation failed");
        activity = latest;
        waitForIdleSync();
        onUi(() -> {
            View root = activity.findViewById(android.R.id.content);
            view = find(root, InkView.class);
            check(control(root, R.id.export).isFocused(), "Recreation lost Export focus");
            check(activity.getString(R.string.rectangle).contentEquals(control(root, R.id.drawing_tool).getText()),
                "Recreation changed the selected shape");
        });
    }

    private void shapeTools() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        for (int label : new int[]{R.string.line, R.string.rectangle, R.string.ellipse}) {
            onUi(() -> control(root, R.id.drawing_tool).performClick());
            onUi(() -> choose(activity.getString(R.string.shapes)));
            onUi(() -> choose(activity.getString(label)));
            onUi(() -> {
                check(activity.getString(label).contentEquals(control(root, R.id.drawing_tool).getText()), "Wrong shape mode");
                layoutLayers(root);
                measureCanvas();
                blank = draw();
                send(pen(MotionEvent.ACTION_DOWN, 200, 170, 1, 0));
                send(pen(MotionEvent.ACTION_MOVE, -120, -70, 1, 0));
                check(changed() > 0, "Shape preview missing");
                send(pen(MotionEvent.ACTION_CANCEL, -120, -70, 0, 0));
                check(changed() == 0, "Shape cancel left marks");
                send(pen(MotionEvent.ACTION_DOWN, 200, 170, 1, 0));
                send(pen(MotionEvent.ACTION_UP, -120, -70, 0, 0));
                check(changed() > 0, "Shape commit missing");
                int[] committed = draw();
                ctrl(KeyEvent.KEYCODE_Z);
                check(changed() == 0, "Shape Undo failed");
                ctrl(KeyEvent.KEYCODE_Y);
                check(Arrays.equals(draw(), committed), "Shape Redo failed");
            });
        }
        onUi(() -> control(root, R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.shapes)));
        onUi(() -> choose(activity.getString(R.string.bezier)));
        onUi(() -> {
            View dialog = dialogWith(R.id.bezier_points);
            LinearLayout inputs = dialog.findViewById(R.id.bezier_points);
            String[] values = {"40", "100", "40", "300", "240", "300", "240", "100"};
            for (int i = 0; i < values.length; i++) {
                ViewGroup row = (ViewGroup) inputs.getChildAt(i / 2 + 1);
                ((EditText) row.getChildAt(1 + i % 2)).setText(values[i]);
            }
            blank = draw();
            control(dialog, android.R.id.button1).performClick();
        });
        onUi(() -> {
            check(changed() > 0, "Cubic missing");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Cubic Undo failed");
            ctrl(KeyEvent.KEYCODE_Y);
            int[] before = draw();
            control(root, R.id.save).performClick();
            control(root, R.id.reopen).performClick();
            check(Arrays.equals(draw(), before) && !control(root, R.id.save).isEnabled(), "Shape reopen failed");
        });
        report.putString("shapes", "PASS line, rectangle, ellipse, cubic, cancel, reversed drag, Undo, Redo and reopen");
    }

    private MotionEvent pinch(int action, float x1, float x2) {
        PointerProperties a = new PointerProperties();
        a.id = 3;
        a.toolType = MotionEvent.TOOL_TYPE_FINGER;
        PointerProperties b = new PointerProperties();
        b.id = 7;
        b.toolType = MotionEvent.TOOL_TYPE_FINGER;
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 2,
            new PointerProperties[]{a, b}, new PointerCoords[]{point(x1, 0, 1), point(x2, 0, 1)},
            0, 0, 1, 1, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, 0);
    }

    private void offPageShape() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> control(root, R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.shapes)));
        onUi(() -> choose(activity.getString(R.string.line)));
        onUi(() -> {
            layoutLayers(root);
            measureCanvas();
            blank = draw();
            send(pen(MotionEvent.ACTION_DOWN, 0, -100, 1, 0));
            send(pen(MotionEvent.ACTION_MOVE, 120, 500, 1, 0));
            send(pen(MotionEvent.ACTION_UP, 120, 500, 0, 0));
            int edge = Math.round(cy + 380 * scale) * bitmap.getWidth() + Math.round(cx + 119 * scale);
            check(draw()[edge] != blank[edge], "Line released in margin did not reach page edge");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Clipped shape Undo left ink");
        });
    }

    private MotionEvent penDuringPinch(int action) {
        PointerProperties[] pointers = new PointerProperties[3];
        for (int i = 0; i < 3; i++) {
            pointers[i] = new PointerProperties();
            pointers[i].id = i * 4 + 3;
            pointers[i].toolType = i == 2 ? MotionEvent.TOOL_TYPE_STYLUS : MotionEvent.TOOL_TYPE_FINGER;
        }
        return MotionEvent.obtain(down, SystemClock.uptimeMillis(),
            action | 2 << MotionEvent.ACTION_POINTER_INDEX_SHIFT, 3, pointers,
            new PointerCoords[]{point(-100, 0, 1), point(100, 0, 1), point(220, 145, 1)},
            0, 0, 1, 1, 0, 0, InputDevice.SOURCE_STYLUS, 0);
    }

    private void editLettering() throws Throwable {
        byte[] source;
        try (InputStream input = getContext().getAssets().open("lettering.crow")) {
            source = ProjectFiles.read(input);
        }
        LetteringProbe.run(source);
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.shortcuts)));
        onUi(() -> {
            View dialog = dialogWith(R.id.key_undo);
            selectKey(dialog, R.id.key_undo, "Ctrl+U");
            selectKey(dialog, R.id.key_redo, "Ctrl+Shift+U");
            selectKey(dialog, R.id.key_alt_redo, "Ctrl+R");
            control(dialog, android.R.id.button1).performClick();
        });
        letters.original = new File(scratch, "original.crow");
        letters.target = new File(scratch, "lettering.crow");
        Files.write(letters.original.toPath(), source);
        Files.createFile(letters.target.toPath());
        File draft = new File(scratch, "ink-drafts");
        java.util.Map<File, byte[]> prior = new java.util.HashMap<>();
        for (File file : draft.listFiles()) if (file.isFile()) prior.put(file, Files.readAllBytes(file.toPath()));
        check(!prior.isEmpty(), "Missing drawing draft before lettering");
        File project = new File(scratch, "preview.crow");
        byte[] preview = Files.readAllBytes(project.toPath());
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_lettering)));
        String label = activity.getString(R.string.lettering_layer, 1, "Artboard 1", "Lettering");
        boolean[] selected = {false};
        for (int i = 0; i < 120 && !selected[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> {
                for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                    ListView menu = find(window, ListView.class);
                    if (menu != null && menu.getCount() == 1 && label.equals(menu.getItemAtPosition(0))) {
                        choose(label);
                        selected[0] = true;
                        return;
                    }
                }
            });
        }
        check(selected[0], "Missing editable board and text layer");
        Activity original = letters.current;
        onUi(() -> {
            EditText field = original.findViewById(R.id.lettering);
            check("Hello!".contentEquals(field.getText()) && !original.findViewById(R.id.save).isEnabled(),
                "Lettering changed before input");
            field.getText().replace(0, field.length(), LetteringProbe.TEXT);
            field.setSelection(2, 4);
            check(original.findViewById(R.id.save).isEnabled(), "Unicode text not accepted");
            original.recreate();
        });
        for (int i = 0; i < 120 && letters.current == original; i++) SystemClock.sleep(50);
        check(letters.current != original, "Lettering window was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> {
            EditText field = current.findViewById(R.id.lettering);
            check(LetteringProbe.TEXT.contentEquals(field.getText()) && field.getSelectionStart() == 2
                && field.getSelectionEnd() == 4, "Rotation lost text or selection");
            ctrl(current, KeyEvent.KEYCODE_U, 0);
            check("Hello!".contentEquals(field.getText()), "Remapped lettering Undo failed");
            ctrl(current, KeyEvent.KEYCODE_U, KeyEvent.META_SHIFT_ON);
            check(LetteringProbe.TEXT.contentEquals(field.getText()), "Remapped lettering Redo failed");
            ctrl(current, KeyEvent.KEYCODE_U, 0);
            ctrl(current, KeyEvent.KEYCODE_R, 0);
            check(LetteringProbe.TEXT.contentEquals(field.getText()), "Alternate lettering Redo failed");
            current.findViewById(R.id.undo).performClick();
            check("Hello!".contentEquals(field.getText()) && !current.findViewById(R.id.save).isEnabled(),
                "Local text Undo failed");
            current.findViewById(R.id.redo).performClick();
            check(LetteringProbe.TEXT.contentEquals(field.getText()), "Local text Redo failed");
            letters.cancel = true;
            current.findViewById(R.id.save).performClick();
        });
        onUi(() -> {
            check(letters.target.length() == 0 && !current.isFinishing(), "Cancelled Save Copy wrote or closed");
            letters.cancel = false;
            current.findViewById(R.id.save).performClick();
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Lettering did not return to drawing");
        LetteringProbe.checkCopy(source, Files.readAllBytes(letters.target.toPath()));
        check(Arrays.equals(source, Files.readAllBytes(letters.original.toPath())), "Original text file changed");
        check(Arrays.equals(preview, Files.readAllBytes(project.toPath())), "Current drawing changed");
        for (java.util.Map.Entry<File,byte[]> entry : prior.entrySet()) {
            check(Arrays.equals(entry.getValue(), Files.readAllBytes(entry.getKey().toPath())), "Current draft changed");
        }
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.shortcuts)));
        onUi(() -> {
            View dialog = dialogWith(R.id.key_undo);
            control(dialog, android.R.id.button3).performClick();
            control(dialog, android.R.id.button1).performClick();
        });
        report.putString("lettering", "PASS board/layer, Unicode, rotation, selection, remapped Undo/Redo, cancelled and verified copy, original, private drawing and draft unchanged");
    }

    private void editMask() throws Throwable {
        byte[] source;
        try (InputStream input = getContext().getAssets().open("masks.crow")) {
            source = ProjectFiles.read(input);
        }
        MaskProbe.run(source);
        letters.original = new File(scratch, "masks.crow");
        letters.target = new File(scratch, "masked.crow");
        Files.write(letters.original.toPath(), source);
        Files.createFile(letters.target.toPath());
        File project = new File(scratch, "preview.crow");
        byte[] preview = Files.readAllBytes(project.toPath());
        File draft = new File(scratch, "ink-drafts");
        java.util.Map<File, byte[]> prior = new java.util.HashMap<>();
        for (File file : draft.listFiles()) if (file.isFile()) prior.put(file, Files.readAllBytes(file.toPath()));
        check(!prior.isEmpty(), "Missing draft before mask editing");
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_mask)));
        String group = activity.getString(R.string.mask_layer, 1, "Cover", "Panel", activity.getString(R.string.mask_on));
        String layer = activity.getString(R.string.mask_layer, 2, "Page", "Ink", activity.getString(R.string.mask_off));
        boolean[] selected = {false};
        for (int i = 0; i < 120 && !selected[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> {
                for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                    ListView menu = find(window, ListView.class);
                    if (menu != null && menu.getCount() == 2 && group.equals(menu.getItemAtPosition(0))
                        && layer.equals(menu.getItemAtPosition(1))) {
                        choose(layer);
                        selected[0] = true;
                        return;
                    }
                }
            });
        }
        check(selected[0], "Missing group and vector masks");
        Activity original = letters.current;
        boolean[] ready = {false};
        for (int i = 0; i < 120 && !ready[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> ready[0] = original.findViewById(R.id.mask_enabled) != null);
        }
        check(ready[0], "Mask selection did not finish");
        onUi(() -> {
            CheckBox box = original.findViewById(R.id.mask_enabled);
            check(box.isShown() && box.isFocusable() && !box.isChecked() && !original.findViewById(R.id.save).isEnabled()
                && !original.findViewById(R.id.undo).isEnabled(), "Unexpected initial mask state");
            box.performClick();
            check(box.isChecked() && original.findViewById(R.id.save).isEnabled(), "Failed to enable vector mask");
            check(original.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ESCAPE))
                && original.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ESCAPE)),
                "Escape ignored in mask editor");
        });
        onUi(() -> {
            check(dialogWith(android.R.id.button1).isShown(), "Missing mask discard prompt");
            original.recreate();
        });
        for (int i = 0; i < 120 && letters.current == original; i++) SystemClock.sleep(50);
        check(letters.current != original, "Mask window was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> control(dialogWith(android.R.id.button2), android.R.id.button2).performClick());
        onUi(() -> {
            CheckBox box = current.findViewById(R.id.mask_enabled);
            View save = current.findViewById(R.id.save);
            check(box.isChecked() && save.isEnabled(), "Rotation lost mask state");
            ctrl(current, KeyEvent.KEYCODE_Z, 0);
            check(!box.isChecked() && !save.isEnabled() && current.findViewById(R.id.redo).isEnabled(), "Mask Undo failed");
            ctrl(current, KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON);
            check(box.isChecked() && save.isEnabled(), "Mask Redo failed");
            current.findViewById(R.id.undo).performClick();
            check(!box.isChecked() && !save.isEnabled(), "Mask button Undo failed");
            current.findViewById(R.id.redo).performClick();
            check(box.isChecked() && save.isEnabled(), "Mask button Redo failed");
            letters.cancel = true;
            save.performClick();
        });
        onUi(() -> {
            check(letters.target.length() == 0 && !current.isFinishing(), "Cancelled mask copy wrote or closed");
            letters.cancel = false;
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Mask editor did not return to drawing");
        MaskProbe.checkCopy(source, Files.readAllBytes(letters.target.toPath()));
        check(Arrays.equals(source, Files.readAllBytes(letters.original.toPath())), "Original mask file changed");
        check(Arrays.equals(preview, Files.readAllBytes(project.toPath())), "Current drawing changed while editing mask");
        for (java.util.Map.Entry<File,byte[]> entry : prior.entrySet()) {
            check(Arrays.equals(entry.getValue(), Files.readAllBytes(entry.getKey().toPath())), "Draft changed while editing mask");
        }
        report.putString("masks", "PASS mask selection, rotation, Undo/Redo, cancelled and verified one-byte copy, original and draft unchanged");
    }

    private void chooseLayer(String name) throws Throwable {
        chooseLayer(name, 3);
    }

    private void chooseLayer(String name, int rows) throws Throwable {
        boolean[] selected = {false};
        for (int i = 0; i < 120 && !selected[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> {
                for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                    ListView menu = find(window, ListView.class);
                    if (menu != null && menu.getCount() == rows) {
                        choose(name);
                        selected[0] = true;
                        return;
                    }
                }
            });
        }
        check(selected[0], "Missing layer chooser");
        boolean[] ready = {false};
        for (int i = 0; i < 120 && !ready[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> {
                TextView title = letters.current.findViewById(R.id.lettering_title);
                ready[0] = title != null && name.contentEquals(title.getText());
            });
        }
        check(ready[0], "Layer did not open");
        waitForIdleSync();
    }

    private void touchOpacity(Activity window, SeekBar bar, boolean cancel) {
        int width = bar.getWidth() - bar.getPaddingLeft() - bar.getPaddingRight();
        check(width > 0, "Opacity has no usable width");
        long time = SystemClock.uptimeMillis();
        int end = cancel ? MotionEvent.ACTION_CANCEL : MotionEvent.ACTION_UP;
        for (int action : new int[]{MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE, end}) {
            float tick = cancel && action != MotionEvent.ACTION_DOWN ? .8f : .38f;
            MotionEvent event = MotionEvent.obtain(time, SystemClock.uptimeMillis(), action,
                bar.getPaddingLeft() + width * tick, bar.getHeight() / 2f, 0);
            try { check(bar.dispatchTouchEvent(event), "Opacity touch not handled"); }
            finally { event.recycle(); }
            if (action == MotionEvent.ACTION_MOVE && cancel) {
                check(bar.getProgress() == 80, "Drag did not move");
                for (int id : new int[]{R.id.save, R.id.undo, R.id.change_layer, R.id.mask_enabled, R.id.step_left}) {
                    check(!window.findViewById(id).isEnabled(), "Layer command available during drag");
                }
                ctrl(window, KeyEvent.KEYCODE_Z, 0);
                ctrl(window, KeyEvent.KEYCODE_S, 0);
                check(bar.getProgress() == 80 && letters.target.length() == 0, "Command interrupted drag");
            }
        }
        check(bar.getProgress() == 38, "Touch or cancellation lost fractional opacity");
    }

    private void editLayers() throws Throwable {
        byte[] source;
        try (InputStream input = getContext().getAssets().open("masks.crow")) {
            source = LayerEditProbe.run(ProjectFiles.read(input));
        }
        letters.original = new File(scratch, "layers.crow");
        letters.target = new File(scratch, "layer-copy.crow");
        Files.write(letters.original.toPath(), source);
        Files.createFile(letters.target.toPath());
        File draft = new File(scratch, "ink-drafts");
        java.util.Map<File, byte[]> prior = new java.util.HashMap<>();
        for (File file : draft.listFiles()) if (file.isFile()) prior.put(file, Files.readAllBytes(file.toPath()));
        check(!prior.isEmpty(), "Missing draft before layer editing");
        File project = new File(scratch, "preview.crow");
        prior.put(project, Files.readAllBytes(project.toPath()));
        String group = activity.getString(R.string.layer_choice, 1, "Cover", activity.getString(R.string.group_copy), "Panel");
        String child = activity.getString(R.string.layer_choice, 2, "Cover", activity.getString(R.string.nested_layer), "Ink 2");
        String page = activity.getString(R.string.layer_choice, 3, "Page", activity.getString(R.string.single_layer), "Ink");
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_layer_copy)));
        chooseLayer(group);
        Activity original = letters.current;
        onUi(() -> {
            CheckBox box = original.findViewById(R.id.mask_enabled);
            SeekBar opacity = original.findViewById(R.id.copy_opacity);
            check(box.isShown() && box.isChecked() && opacity.isShown() && opacity.getProgress() == 100
                && !original.findViewById(R.id.save).isEnabled(), "Unexpected group state");
            box.performClick();
            Bundle value = new Bundle();
            value.putFloat(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE, 67);
            check(opacity.performAccessibilityAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_PROGRESS.getId(), value)
                && opacity.getProgress() == 67 && original.findViewById(R.id.save).isEnabled(), "Group edit failed");
            original.findViewById(R.id.change_layer).performClick();
        });
        chooseLayer(child);
        onUi(() -> {
            CheckBox box = original.findViewById(R.id.mask_enabled);
            SeekBar opacity = original.findViewById(R.id.copy_opacity);
            check(box.isChecked() && opacity.getProgress() == 38, "Group changed child");
            touchOpacity(original, opacity, false);
            touchOpacity(original, opacity, true);
            check(original.findViewById(R.id.save).isEnabled() && original.findViewById(R.id.undo).isEnabled(),
                "Cancel left actions unavailable");
            ctrl(original, KeyEvent.KEYCODE_Z, 0);
            check(!box.isChecked() && opacity.getProgress() == 100, "No-op or cancelled drag consumed Undo");
            ctrl(original, KeyEvent.KEYCODE_Y, 0);
            check(!box.isChecked() && opacity.getProgress() == 67, "Group Redo failed");
            original.findViewById(R.id.change_layer).performClick();
        });
        chooseLayer(child);
        onUi(() -> {
            SeekBar opacity = original.findViewById(R.id.copy_opacity);
            check(opacity.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_LEFT))
                && opacity.getProgress() == 37, "Keyboard layer opacity failed");
            opacity.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_LEFT));
            Button blend = original.findViewById(R.id.copy_blend);
            check(blend.isShown() && blend.requestFocus(), "Blend inaccessible");
            check(blend.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER))
                && blend.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER)), "Blend Enter");
        });
        onUi(() -> choose(activity.getString(R.string.blend_screen)));
        onUi(() -> {
            Button blend = original.findViewById(R.id.copy_blend);
            check(blend.getText().toString().contains(original.getString(R.string.blend_screen)), "Screen missing");
            original.findViewById(R.id.change_layer).performClick();
        });
        chooseLayer(page);
        onUi(() -> {
            original.findViewById(R.id.mask_enabled).performClick();
            original.recreate();
        });
        for (int i = 0; i < 120 && letters.current == original; i++) SystemClock.sleep(50);
        check(letters.current != original, "Layer window was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> {
            TextView title = current.findViewById(R.id.lettering_title);
            CheckBox box = current.findViewById(R.id.mask_enabled);
            SeekBar opacity = current.findViewById(R.id.copy_opacity);
            View save = current.findViewById(R.id.save);
            check(page.contentEquals(title.getText()) && !box.isChecked() && save.isEnabled(), "Rotation lost edits");
            boolean undoBlend = true;
            for (String row : new String[]{page, child, child, group, group}) {
                ctrl(current, KeyEvent.KEYCODE_Z, 0);
                check(row.contentEquals(title.getText()), "Wrong Undo row");
                if (row.equals(child)) {
                    Button blend = current.findViewById(R.id.copy_blend);
                    check(blend.getText().toString().contains(current.getString(R.string.blend_normal)),
                        "Blend did not undo on child");
                    check(opacity.getProgress() == (undoBlend ? 37 : 38), "Child Undo lost opacity");
                    undoBlend = false;
                }
            }
            check(!save.isEnabled() && !current.findViewById(R.id.undo).isEnabled(), "Undo left edits");
            for (String row : new String[]{group, group, child, child, page}) {
                ctrl(current, KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON);
                check(row.contentEquals(title.getText()), "Wrong Redo row");
            }
            check(save.isEnabled() && !current.findViewById(R.id.redo).isEnabled(), "Redo lost edits");
            check(current.findViewById(R.id.copy_blend).requestFocusFromTouch(), "Blend focus lost");
        });
        File normal = letters.target;
        letters.target = new File(scratch, "panel.crow");
        Files.createFile(letters.target.toPath());
        for (int id : new int[]{R.id.step_left, R.id.step_up, R.id.step_down, R.id.step_right, R.id.save_panel}) {
            sendKeyDownUpSync(KeyEvent.KEYCODE_TAB);
            waitForIdleSync();
            onUi(() -> check(current.findViewById(id).hasFocus(), "Tab skipped " + id));
        }
        sendKeyDownUpSync(KeyEvent.KEYCODE_ENTER);
        for (int i = 0; i < 120 && letters.target.length() == 0; i++) SystemClock.sleep(50);
        waitForIdleSync();
        byte[] panel = Files.readAllBytes(letters.target.toPath());
        check(InkEngine.textLayers(panel).length == 5 && !current.isFinishing(), "Missing panel lettering");
        try (InkEngine.LayerEdit checkLayer = new InkEngine.LayerEdit(panel, 0)) {
            check(!checkLayer.enabled() && checkLayer.opacity() == .67, "Panel lost group");
            checkLayer.select(1);
            check(checkLayer.blendMode() == 2 && checkLayer.opacity() == .37, "Panel lost child");
            checkLayer.select(2);
            check(!checkLayer.enabled(), "Panel lost page");
        }
        letters.target = normal;
        onUi(() -> {
            CheckBox box = current.findViewById(R.id.mask_enabled);
            ctrl(current, KeyEvent.KEYCODE_Z, 0);
            check(box.isChecked(), "Panel changed history");
            ctrl(current, KeyEvent.KEYCODE_Y, 0);
            check(!box.isChecked(), "Panel consumed Redo");
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Layer editor did not return to drawing");
        LayerEditProbe.checkCopy(source, Files.readAllBytes(letters.target.toPath()));
        check(Arrays.equals(source, Files.readAllBytes(letters.original.toPath())), "Original layers changed");
        for (java.util.Map.Entry<File,byte[]> entry : prior.entrySet()) {
            check(Arrays.equals(entry.getValue(), Files.readAllBytes(entry.getKey().toPath())), "Private files changed");
        }
        report.putString("blendCopy", "PASS all modes, unsupported mode preserved, nested Screen, keyboard, mixed Undo/Redo, exact reopen");
        report.putString("layerCopy", "PASS group, child, second board, fractional opacity, cancellation, keyboard, rotation, mixed Undo/Redo and exact copy");
    }

    private void moveLayers() throws Throwable {
        letters.original = new File(scratch, "masks.crow");
        letters.target = new File(scratch, "moved.crow");
        Files.createFile(letters.target.toPath());
        byte[] source = Files.readAllBytes(letters.original.toPath());
        LayerEditProbe.checkSteps(source);
        String group = activity.getString(R.string.layer_choice, 1, "Cover", activity.getString(R.string.group_copy), "Panel");
        String child = activity.getString(R.string.layer_choice, 2, "Cover", activity.getString(R.string.nested_layer), "Ink 2");
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_layer_copy)));
        chooseLayer(group);
        Activity window = letters.current;
        java.text.NumberFormat number = java.text.NumberFormat.getIntegerInstance(
            window.getResources().getConfiguration().getLocales().get(0));
        onUi(() -> {
            Button right = window.findViewById(R.id.step_right);
            check(right.isShown() && right.isEnabled() && right.requestFocusFromTouch(), "Missing movement buttons");
            KeyEvent dpad = new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_DOWN);
            dpad.setSource(InputDevice.SOURCE_DPAD);
            check(!right.dispatchKeyEvent(dpad), "D-pad navigation moved the layer");
            right.performClick();
            long now = SystemClock.uptimeMillis();
            for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                check(window.dispatchKeyEvent(new KeyEvent(now, now, action, KeyEvent.KEYCODE_DPAD_UP, 0,
                    KeyEvent.META_SHIFT_ON)), "Shift+Up ignored");
            }
            TextView position = window.findViewById(R.id.layer_position);
            check(window.getString(R.string.layer_position, number.format(1), number.format(-10)).contentEquals(position.getText()),
                "Wrong Shift step " + position.getText());
            window.findViewById(R.id.change_layer).performClick();
        });
        chooseLayer(child);
        onUi(() -> {
            window.findViewById(R.id.step_left).performClick();
            Button down = window.findViewById(R.id.step_down);
            check(down.requestFocusFromTouch(), "Missing down arrow");
            for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                check(window.dispatchKeyEvent(new KeyEvent(action, KeyEvent.KEYCODE_DPAD_DOWN)), "Down ignored");
            }
            window.findViewById(R.id.mask_enabled).performClick();
            window.recreate();
        });
        for (int i = 0; i < 120 && letters.current == window; i++) SystemClock.sleep(50);
        check(letters.current != window, "Move activity was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> {
            TextView title = current.findViewById(R.id.lettering_title);
            TextView position = current.findViewById(R.id.layer_position);
            CheckBox visible = current.findViewById(R.id.mask_enabled);
            check(child.contentEquals(title.getText()) && !visible.isChecked()
                && current.getString(R.string.layer_position, number.format(-1), number.format(1)).contentEquals(position.getText()),
                "Lost nested position after rotation");
            for (String target : new String[]{child, child, child, group, group}) {
                ctrl(current, KeyEvent.KEYCODE_Z, 0);
                check(target.contentEquals(title.getText()), "Wrong Undo target for position");
            }
            check(!current.findViewById(R.id.save).isEnabled() && visible.isChecked(), "Position Undo left edits");
            for (String target : new String[]{group, group, child, child, child}) {
                ctrl(current, KeyEvent.KEYCODE_Y, 0);
                check(target.contentEquals(title.getText()), "Wrong Redo target for position");
            }
            check(!visible.isChecked(), "Missing Redo visibility");
            ctrl(current, KeyEvent.KEYCODE_Z, 0);
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Move Save Copy failed");
        try (InkEngine.LayerEdit edit = new InkEngine.LayerEdit(Files.readAllBytes(letters.target.toPath()), 0)) {
            check(Arrays.equals(edit.position(), new double[]{1, -10}), "Wrong reopened group");
            edit.translate(-1, 10);
            edit.select(1);
            check(Arrays.equals(edit.position(), new double[]{-1, 1}), "Wrong reopened child");
            edit.translate(1, -1);
            check(Arrays.equals(edit.save(), source), "Position edits changed unrelated bytes");
        }
        check(Arrays.equals(Files.readAllBytes(letters.original.toPath()), source), "Move changed original");
        report.putString("moveCopy", "PASS masked group and nested position, range checks, 1 and 10 px arrows, rotation, mixed Undo/Redo, Save Copy and exact reopened geometry");
    }

    private void editPanel() throws Throwable {
        letters.original = new File(scratch, "panel.crow");
        letters.target = new File(scratch, "captioned.crow");
        Files.createFile(letters.target.toPath());
        byte[] source = Files.readAllBytes(letters.original.toPath());
        String[] text = InkEngine.textLayers(source);
        check(text[2].equals("Page") && text[3].equals("Lettering") && text[4].isEmpty(), "Wrong panel destination");
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_lettering)));
        chooseLayer(activity.getString(R.string.lettering_layer, 1, "Page", "Lettering"), 1);
        Activity current = letters.current;
        onUi(() -> {
            EditText field = current.findViewById(R.id.lettering);
            field.setText("¡Hola, mar!");
            ctrl(current, KeyEvent.KEYCODE_Z, 0);
            check(field.length() == 0, "Caption Undo");
            ctrl(current, KeyEvent.KEYCODE_Y, 0);
            check("¡Hola, mar!".contentEquals(field.getText()), "Caption Redo");
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Panel caption did not close");
        byte[] saved = Files.readAllBytes(letters.target.toPath());
        check(InkEngine.textLayers(saved)[4].equals("¡Hola, mar!"), "Caption not saved");
        check(Arrays.equals(source, InkEngine.editLettering(saved, text[0], text[1], ""))
            && Arrays.equals(source, Files.readAllBytes(letters.original.toPath())), "Caption changed panel or original");
        report.putString("panel", "PASS Tab and Enter, Page panel copy with group, nested blend and opacity, original history, reopened Lettering, caption Undo, Redo and Save Copy");
    }

    private Bitmap sourcePreview() {
        android.widget.ImageView view = letters.current.findViewById(R.id.image_preview);
        check(view.isShown(), "No embedded PNG preview");
        return ((android.graphics.drawable.BitmapDrawable) view.getDrawable()).getBitmap();
    }

    private void replaceImage(File png, Bitmap expected) throws Throwable {
        letters.replacement = png;
        onUi(() -> letters.current.findViewById(R.id.replace_png).performClick());
        boolean[] ready = {false};
        for (int i = 0; i < 120 && !ready[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> ready[0] = sourcePreview().sameAs(expected));
        }
        check(ready[0], "Replacement was not displayed");
    }

    private static Bitmap plotImage(CurveView plot) {
        Bitmap pixels = Bitmap.createBitmap(plot.getWidth(), plot.getHeight(), Bitmap.Config.ARGB_8888);
        plot.draw(new Canvas(pixels));
        return pixels;
    }

    private void curvePen(CurveView plot, int action, int x, int y) {
        MotionEvent event = pen(action, 0, 0, .5f, 0);
        event.setLocation(plot.screenX(x), plot.screenY(y));
        try {
            if (action == MotionEvent.ACTION_HOVER_ENTER || action == MotionEvent.ACTION_HOVER_EXIT)
                plot.dispatchGenericMotionEvent(event);
            else check(plot.dispatchTouchEvent(event), "Curve drag ignored");
        } finally { event.recycle(); }
    }

    private void editCurves() throws Throwable {
        byte[] source;
        try (InputStream input = getContext().getAssets().open("curves.crow")) {
            source = ProjectFiles.read(input);
        }
        double[] expected = {240,160,540,100,660,380,80,380};
        String[] layers = InkEngine.curveLayers(source);
        check(layers.length == 10 && layers[3].equals("Swell"), "Curve chooser labels");
        try (InkEngine.LayerEdit segment = new InkEngine.LayerEdit(0, source)) {
            check(Arrays.equals(segment.curvePoints(), new double[]{200,100,540,100,660,380,80,380}),
                "Wrong curve or control order");
            check(Arrays.equals(segment.curveSnap(233,232,4,1,8,16), new double[]{236,236,1,1,-20,-20}),
                "Grid ignored layer translation");
            check(Arrays.equals(segment.curveSnap(-19,-16,2,1,8,16), new double[]{-20,-20,1,1,0,0}),
                "Board snap missed edges");
            check(Arrays.equals(segment.curveSnap(2.25,1.5,8,1,8,16), new double[]{2,2,1,1,0,0}),
                "Pixel rounding drift");
            segment.curveMove(0, 200, 100);
            try {
                segment.curveMove(2, Double.NaN, 10);
                throw new AssertionError("Nonfinite anchor accepted");
            } catch (IOException refused) {
                check(!segment.canUndo() && segment.step(false) == -1 && !segment.modified() && Arrays.equals(segment.save(), source),
                    "Preview, no-op or invalid control changed source");
            }
        }
        letters.original = new File(scratch, "curves.crow");
        letters.target = new File(scratch, "split.crow");
        Files.write(letters.original.toPath(), source);
        Files.createFile(letters.target.toPath());
        File project = new File(scratch, "preview.crow");
        byte[] prior = Files.readAllBytes(project.toPath());
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_curve_copy)));
        chooseLayer(activity.getString(R.string.curve_choice, 1, layers[2], layers[3], layers[4]), 2);
        Activity original = letters.current;
        onUi(() -> {
            CurveView plot = original.findViewById(R.id.curve_plot);
            check(plot.isShown() && plot.getWidth() > 100 && plot.getHeight() > 100, "Missing segment preview");
            Bitmap plain = plotImage(plot);
            original.findViewById(R.id.curve_guides).performClick();
            check(!plotImage(plot).sameAs(plain), "Guides not visible");
            check(plot.snapFlags() == 1, "Guide toggle");
            check(plot.requestFocusFromTouch(), "Curve focus");
            check(plot.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_CENTER))
                && original.findViewById(R.id.curve_select).hasFocus(), "Center cannot leave plot");
            check(plot.requestFocus() && original.findViewById(R.id.curve_position).getAccessibilityLiveRegion()
                == View.ACCESSIBILITY_LIVE_REGION_POLITE, "Coordinate changes are silent");
            AccessibilityNodeInfo info = plot.createAccessibilityNodeInfo();
            check(info.getActionList().stream().anyMatch(a -> a.getId() == R.string.curve_left)
                && plot.performAccessibilityAction(R.string.curve_left, null), "Curve accessibility");
            ctrl(original, KeyEvent.KEYCODE_Z, 0);
            Bitmap initial = plotImage(plot);
            curvePen(plot, MotionEvent.ACTION_HOVER_ENTER, 540, 100);
            check(!plotImage(plot).sameAs(initial), "Hover failed to highlight control");
            curvePen(plot, MotionEvent.ACTION_HOVER_EXIT, 540, 100);
            check(plotImage(plot).sameAs(initial), "Hover ring persisted");
            curvePen(plot, MotionEvent.ACTION_DOWN, 200, 100);
            curvePen(plot, MotionEvent.ACTION_MOVE, 239, 159);
            check(!plotImage(plot).sameAs(initial) && !original.findViewById(R.id.save).isEnabled()
                && !original.findViewById(R.id.curve_split).isEnabled(), "Preview published prematurely");
            ctrl(original, KeyEvent.KEYCODE_S, 0);
            curvePen(plot, MotionEvent.ACTION_CANCEL, 239, 159);
            check(letters.target.length() == 0 && !original.findViewById(R.id.undo).isEnabled()
                && plotImage(plot).sameAs(initial), "Cancelled curve committed");
            curvePen(plot, MotionEvent.ACTION_DOWN, 200, 100);
            curvePen(plot, MotionEvent.ACTION_MOVE, 226, 145);
            curvePen(plot, MotionEvent.ACTION_UP, 239, 159);
            check(original.findViewById(R.id.save).isEnabled(), "Curve commit missed");
            ctrl(original, KeyEvent.KEYCODE_Z, 0);
            check(!original.findViewById(R.id.undo).isEnabled() && plotImage(plot).sameAs(initial),
                "Drag did not undo atomically");
            original.recreate();
        });
        for (int i = 0; i < 120 && letters.current == original; i++) SystemClock.sleep(50);
        check(letters.current != original, "Curve editor was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> {
            CurveView plot = current.findViewById(R.id.curve_plot);
            check(plot.snapFlags() == 1 && current.findViewById(R.id.redo).isEnabled(), "Lost snap or Redo");
            ctrl(current, KeyEvent.KEYCODE_Y, 0);
            plot.requestFocus();
            for (int code : new int[]{KeyEvent.KEYCODE_2, KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_3,
                    KeyEvent.KEYCODE_DPAD_UP}) {
                check(plot.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_DOWN, code)), "Curve key ignored");
                plot.dispatchKeyEvent(new KeyEvent(KeyEvent.ACTION_UP, code));
            }
            String anchor = current.getString(R.string.curve_point, current.getString(R.string.curve_anchor), 660., 379.);
            check(anchor.contentEquals(plot.getContentDescription()), "Keyboard anchor lost exact pixel");
            ctrl(current, KeyEvent.KEYCODE_Z, 0);
            ctrl(current, KeyEvent.KEYCODE_Z, 0);
            check(plot.selected() == 1 && current.findViewById(R.id.save).isEnabled(), "Wrong history handle");
            current.findViewById(R.id.curve_split).performClick();
        });
        for (int i = 0; i < 120 && letters.target.length() == 0; i++) SystemClock.sleep(50);
        waitForIdleSync();
        byte[] split = Files.readAllBytes(letters.target.toPath());
        check(InkEngine.curveLayers(split).length == 15 && !current.isFinishing(), "Split copy lost history or segment");
        try (InkEngine.LayerEdit first = new InkEngine.LayerEdit(0, split)) {
            check(first.curvePoints()[0] == 160 && first.curvePoints()[1] == 270, "Split discarded pending edit");
        }
        letters.target = new File(scratch, "edited-curves.crow");
        Files.createFile(letters.target.toPath());
        onUi(() -> {
            check(current.findViewById(R.id.redo).isEnabled(), "Split consumed Redo");
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Curve editor did not return to drawing");
        byte[] copy = Files.readAllBytes(letters.target.toPath());
        check(Arrays.equals(layers, InkEngine.curveLayers(copy)), "Curve inventory changed");
        try (InkEngine.LayerEdit reopened = new InkEngine.LayerEdit(0, copy)) {
            check(Arrays.equals(reopened.curvePoints(), expected) && !reopened.modified() && !reopened.canUndo(),
                "Guide snap lost precision on reopen");
            reopened.curveMove(0, 200, 100);
            check(Arrays.equals(reopened.save(), source), "Unrelated project bytes changed");
        }
        check(Arrays.equals(source, Files.readAllBytes(letters.original.toPath()))
            && Arrays.equals(prior, Files.readAllBytes(project.toPath())), "Source or drawing changed");
        report.putString("curves", "PASS cubic stylus preview, hover, cancellation, guides, grid, board, pixel, keyboard, Undo/Redo, rotation, split, Save Copy, exact reopen");
    }

    private void rejectedLink(File input, Bitmap prior, String expected) throws Throwable {
        letters.replacement = input;
        onUi(() -> letters.current.findViewById(R.id.replace_png).performClick());
        boolean[] refused = {false};
        for (int i = 0; i < 120 && !refused[0]; i++) {
            SystemClock.sleep(50);
            onUi(() -> {
                for (View window : android.view.inspector.WindowInspector.getGlobalWindowViews()) {
                    TextView message = window.findViewById(android.R.id.message);
                    Button close = window.findViewById(android.R.id.button1);
                    if (message == null || close == null || !close.isShown()) continue;
                    check(message.getText().toString().contains(expected), "Wrong link refusal " + message.getText());
                    close.performClick();
                    refused[0] = true;
                }
            });
        }
        check(refused[0], "Link refresh should have been refused");
        onUi(() -> check(sourcePreview().sameAs(prior) && !letters.current.findViewById(R.id.save).isEnabled()
            && !letters.current.findViewById(R.id.undo).isEnabled(), "Bad link changed the drawing"));
    }

    private void editLink() throws Throwable {
        byte[] source, png;
        try (InputStream input = getContext().getAssets().open("linked.crow");
             InputStream linked = getContext().getAssets().open("harbor.png")) {
            source = ProjectFiles.read(input);
            png = ProjectFiles.read(linked);
        }
        String[] layers = InkEngine.linkedLayers(source);
        check(layers.length == 5 && layers[4].equals("harbor.png")
            && layers[0].equals("128") && layers[1].equals("64"), "Wrong link inventory");
        letters.original = new File(scratch, "linked.crow");
        letters.target = new File(scratch, "linked-copy.crow");
        Files.write(letters.original.toPath(), source);
        Files.createFile(letters.target.toPath());
        File project = new File(scratch, "preview.crow");
        byte[] before = Files.readAllBytes(project.toPath());
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_link_copy)));
        chooseLayer(activity.getString(R.string.link_choice, 1, layers[2], layers[3], layers[4], layers[0], layers[1]), 1);
        Activity original = letters.current;
        Bitmap[] cached = new Bitmap[1];
        onUi(() -> {
            cached[0] = sourcePreview();
            check(cached[0].getWidth() == 128 && cached[0].getHeight() == 64
                && !original.findViewById(R.id.save).isEnabled(), "Cached linked pixels missing");
        });
        File replacement = new File(scratch, "harbor.png");
        Files.write(replacement.toPath(), png);
        java.util.concurrent.CountDownLatch entered = new java.util.concurrent.CountDownLatch(1);
        java.util.concurrent.CountDownLatch release = new java.util.concurrent.CountDownLatch(1);
        letters.beforeQuery = () -> {
            entered.countDown();
            try {
                check(release.await(10, java.util.concurrent.TimeUnit.SECONDS), "Read cancellation timed out");
            } catch (InterruptedException failure) {
                throw new AssertionError(failure);
            }
        };
        letters.replacement = replacement;
        try {
            onUi(() -> original.findViewById(R.id.replace_png).performClick());
            check(entered.await(5, java.util.concurrent.TimeUnit.SECONDS), "Refresh did not request the name");
            onUi(() -> {
                View progress = dialogWith(android.R.id.button2);
                check(progress.findViewById(android.R.id.button2).performClick(), "Cannot cancel slow image read");
            });
        } finally {
            letters.beforeQuery = null;
            release.countDown();
        }
        waitForIdleSync();
        onUi(() -> check(sourcePreview().sameAs(cached[0]) && !original.findViewById(R.id.undo).isEnabled()
            && !original.isFinishing(), "Cancelled read changed linked pixels or closed editor"));
        File wrong = new File(scratch, "wrong-name.png");
        Files.write(wrong.toPath(), png);
        rejectedLink(wrong, cached[0], activity.getString(R.string.wrong_link_name));
        Bitmap small = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888);
        try (java.io.OutputStream stream = Files.newOutputStream(replacement.toPath())) {
            check(small.compress(Bitmap.CompressFormat.PNG, 100, stream), "Invalid probe PNG");
        }
        rejectedLink(replacement, cached[0], "128×64");
        Files.write(replacement.toPath(), png);
        Bitmap refreshed = android.graphics.BitmapFactory.decodeByteArray(png, 0, png.length);
        check(!cached[0].sameAs(refreshed), "Fixture was already current");
        replaceImage(replacement, refreshed);
        onUi(() -> {
            check(original.findViewById(R.id.save).isEnabled() && !original.findViewById(R.id.replace_png).isEnabled(),
                "Refresh did not stage exactly one copy");
            ctrl(original, KeyEvent.KEYCODE_Z, 0);
            check(sourcePreview().sameAs(cached[0]) && !original.findViewById(R.id.save).isEnabled()
                && original.findViewById(R.id.replace_png).isEnabled(), "Undo lost cached image");
            original.recreate();
        });
        for (int i = 0; i < 120 && letters.current == original; i++) SystemClock.sleep(50);
        check(letters.current != original, "Linked image window was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> {
            ctrl(current, KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON);
            check(sourcePreview().sameAs(refreshed), "Redo lost selected PNG");
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Linked refresh did not return to drawing");
        byte[] saved = Files.readAllBytes(letters.target.toPath());
        check(Arrays.equals(layers, InkEngine.linkedLayers(saved)), "Link inventory changed");
        check(Arrays.equals(InkEngine.imageLayers(source), InkEngine.imageLayers(saved)), "Embedded inventory changed");
        try (InkEngine.LayerEdit reopened = new InkEngine.LayerEdit(saved, 0, "harbor.png")) {
            check(!reopened.replacePng(png) && !reopened.modified() && !reopened.canUndo()
                && Arrays.equals(saved, reopened.save()), "Reopened cache or digest differs");
        }
        check(Arrays.equals(source, Files.readAllBytes(letters.original.toPath()))
            && Arrays.equals(png, Files.readAllBytes(replacement.toPath()))
            && Arrays.equals(before, Files.readAllBytes(project.toPath())), "Source, PNG or private drawing changed");
        report.putString("linked", "PASS cached preview, cancelled slow read, explicit provider name, wrong filename and size refused, refresh, rotation, Undo/Redo, Save Copy, reopen");
    }

    private void editImages() throws Throwable {
        byte[] source;
        try (InputStream input = getContext().getAssets().open("embedded.crow")) {
            source = ProjectFiles.read(input);
        }
        letters.original = new File(scratch, "embedded.crow");
        letters.target = new File(scratch, "image-copy.crow");
        Files.write(letters.original.toPath(), source);
        Files.createFile(letters.target.toPath());
        File[] pngs = { new File(scratch, "dawn.png"), new File(scratch, "beacons.png") };
        Bitmap[] images = new Bitmap[2];
        int[] colors = {0xff426b8e, 0xffea9532};
        for (int i = 0; i < 2; i++) {
            images[i] = Bitmap.createBitmap(2, 2, Bitmap.Config.ARGB_8888);
            images[i].eraseColor(colors[i]);
            try (java.io.OutputStream stream = Files.newOutputStream(pngs[i].toPath())) {
                check(images[i].compress(Bitmap.CompressFormat.PNG, 100, stream), "Cannot encode test PNG");
            }
        }
        String[] rows = InkEngine.imageLayers(source);
        check(rows.length == 10 && !rows[4].equals(rows[9]), "Missing distinct images");
        try (InkEngine.LayerEdit test = new InkEngine.LayerEdit(source, rows[4])) {
            byte[] first = Files.readAllBytes(pngs[0].toPath());
            check(test.replacePng(first) && !test.replacePng(first), "Same PNG entered history");
            test.step(false);
            try {
                test.replacePng(source);
                throw new AssertionError("Project accepted as PNG");
            } catch (IOException refused) {
                check(test.canRedo() && !test.canUndo() && Arrays.equals(test.save(), source),
                    "Failed replacement damaged source or history");
            }
        }
        File project = new File(scratch, "preview.crow");
        byte[] before = Files.readAllBytes(project.toPath());
        String dawn = activity.getString(R.string.image_choice, 1, "Dawn", "Bay", "2", "2");
        String beacons = activity.getString(R.string.image_choice, 2, "Beacons", "Bay", "2", "2");
        onUi(() -> activity.findViewById(R.id.drawing_tool).performClick());
        onUi(() -> choose(activity.getString(R.string.edit_image_copy)));
        chooseLayer(dawn, 2);
        Activity original = letters.current;
        onUi(() -> {
            check(sourcePreview().getPixel(0, 0) == 0xffc8051e && !original.findViewById(R.id.save).isEnabled(),
                "Wrong original pixels or dirty state");
            Button replace = original.findViewById(R.id.replace_png);
            for (int action : new int[]{MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_EXIT}) {
                MotionEvent hover = pen(action, 0, 0, 0, 0);
                hover.setLocation(replace.getWidth()/2f, replace.getHeight()/2f);
                try { replace.dispatchGenericMotionEvent(hover); }
                finally { hover.recycle(); }
                check(replace.isHovered() == (action == MotionEvent.ACTION_HOVER_ENTER), "PNG button hover");
            }
        });
        replaceImage(pngs[0], images[0]);
        onUi(() -> original.findViewById(R.id.change_layer).performClick());
        chooseLayer(beacons, 2);
        onUi(() -> check(!original.findViewById(R.id.undo).isEnabled()
            && original.findViewById(R.id.save).isEnabled(), "Second image inherited the first history"));
        replaceImage(pngs[1], images[1]);
        onUi(() -> {
            ctrl(original, KeyEvent.KEYCODE_Z, 0);
            check(sourcePreview().getPixel(0, 0) == 0xffc8051e && original.findViewById(R.id.save).isEnabled(),
                "Undo on second image affected first");
            original.findViewById(R.id.change_layer).performClick();
        });
        chooseLayer(dawn, 2);
        onUi(() -> {
            check(sourcePreview().sameAs(images[0]) && !original.findViewById(R.id.redo).isEnabled(), "Wrong history");
            ctrl(original, KeyEvent.KEYCODE_Z, 0);
            check(!original.findViewById(R.id.save).isEnabled(), "Both images undone but copy dirty");
            original.recreate();
        });
        for (int i = 0; i < 120 && letters.current == original; i++) SystemClock.sleep(50);
        check(letters.current != original, "Image editor was not recreated");
        waitForIdleSync();
        Activity current = letters.current;
        onUi(() -> {
            ctrl(current, KeyEvent.KEYCODE_Y, 0);
            check(sourcePreview().sameAs(images[0]), "Dawn Redo lost after rotation");
            current.findViewById(R.id.change_layer).performClick();
        });
        chooseLayer(beacons, 2);
        onUi(() -> {
            ctrl(current, KeyEvent.KEYCODE_Z, KeyEvent.META_SHIFT_ON);
            check(sourcePreview().sameAs(images[1]), "Beacons Redo lost after rotation");
            ctrl(current, KeyEvent.KEYCODE_S, 0);
        });
        for (int i = 0; i < 120 && !current.isDestroyed(); i++) SystemClock.sleep(50);
        check(current.isDestroyed(), "Image editor did not return to drawing");
        byte[] copy = Files.readAllBytes(letters.target.toPath());
        check(Arrays.equals(rows, InkEngine.imageLayers(copy)), "Image inventory changed");
        try (InkEngine.LayerEdit reopened = new InkEngine.LayerEdit(copy, rows[4])) {
            for (int i = 0; i < 2; i++) {
                reopened.select(i);
                check(!reopened.replacePng(Files.readAllBytes(pngs[i].toPath()))
                    && !reopened.modified() && !reopened.canUndo(), "Wrong pixels in saved copy");
            }
        }
        check(Arrays.equals(source, Files.readAllBytes(letters.original.toPath())), "Original image project changed");
        check(Arrays.equals(before, Files.readAllBytes(project.toPath())), "Private drawing changed");
        report.putString("images", "PASS two same-name images, hover, no-op, invalid PNG, independent keyboard Undo/Redo, rotation, Save Copy, reopen, original preserved");
    }

    private void shortWindowLayers() throws Throwable {
        Activity previous = activity;
        compact = true;
        shortWindow = true;
        onUi(previous::recreate);
        for (int i = 0; i < 80 && latest == previous; i++) SystemClock.sleep(50);
        check(latest != previous, "Landscape recreation did not run");
        activity = latest;
        waitForIdleSync();
        onUi(() -> {
            View root = activity.findViewById(android.R.id.content);
            view = find(root, InkView.class);
            float density = root.getResources().getDisplayMetrics().density;
            int w = Math.round(640 * density);
            int h = Math.round(400 * density);
            root.measure(View.MeasureSpec.makeMeasureSpec(w, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(h, View.MeasureSpec.EXACTLY));
            root.layout(0, 0, w, h);
            ListView layers = find(root, ListView.class);
            check(layers.isShown() && layers.getHeight() >= Math.round(96 * density)
                && layers.getChildCount() > 0, "Layer commands crowded out the list");
            android.widget.HorizontalScrollView commands = find((View) layers.getParent(),
                android.widget.HorizontalScrollView.class);
            check(commands != null && activity.getString(R.string.layer_commands)
                .contentEquals(commands.getContentDescription()), "Layer commands unnamed");
            check(control(commands, R.id.delete).getHeight() >= Math.round(48 * density)
                && control(commands, R.id.more).requestFocusFromTouch(), "Compact actions unreachable");
            check(view.getWidth() > 0 && view.getHeight() > 0, "Layer panel covered drawing");
        });
        // ViewRootImpl performs Tab navigation only after the Activity dispatch returns.
        int[] order = {R.id.visibility, R.id.delete, R.id.visibility, R.id.more};
        for (int i = 0; i < order.length; i++) {
            int id = order[i];
            boolean reverse = i >= 2;
            long now = SystemClock.uptimeMillis();
            for (int action : new int[]{KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP}) {
                sendKeySync(new KeyEvent(now, now, action, KeyEvent.KEYCODE_TAB, 0,
                    reverse ? KeyEvent.META_SHIFT_ON | KeyEvent.META_SHIFT_LEFT_ON : 0));
            }
            waitForIdleSync();
            onUi(() -> {
                Button expected = activity.findViewById(id);
                check(expected.hasFocus(), "Tab skipped " + expected.getText());
            });
        }
        shortWindow = false;
        compact = false;
        report.putString("shortWindow", "PASS layer list, actions and canvas at 640 × 400dp and 150% text");
    }

    private void viewportRestart() throws Throwable {
        Activity previous = activity;
        long now = SystemClock.uptimeMillis();
        onUi(() -> {
            for (int repeat = 0; repeat <= 2; repeat++) {
                check(activity.dispatchKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_DOWN,
                    KeyEvent.KEYCODE_EQUALS, repeat, KeyEvent.META_CTRL_ON)), "Zoom repeat ignored");
            }
            check(view.zoom > 1.9f, "Keyboard zoom did not repeat");
        });
        check(new ToolSettings(scratch).viewport().zoom == 1, "Repeated key synced before key-up");
        onUi(() -> check(activity.dispatchKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_UP,
            KeyEvent.KEYCODE_EQUALS, 0, KeyEvent.META_CTRL_ON)), "Zoom key-up ignored"));
        check(new ToolSettings(scratch).viewport().zoom == view.zoom, "Zoom not saved on release");
        onUi(() -> {
            check(activity.dispatchKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_DOWN,
                KeyEvent.KEYCODE_DPAD_DOWN, 0, KeyEvent.META_CTRL_ON)), "Ctrl+Down ignored");
            check(activity.dispatchKeyEvent(new KeyEvent(now, now, KeyEvent.ACTION_UP,
                KeyEvent.KEYCODE_DPAD_DOWN, 0, 0)), "Ctrl released first lost pan");
        });
        check(view.centerY > .5f && new ToolSettings(scratch).viewport().y == view.centerY, "Pan not saved");
        onUi(() -> {
            ctrl(KeyEvent.KEYCODE_0);
            ctrl(KeyEvent.KEYCODE_EQUALS);
            check(view.zoom == 1.25f, "Zoom before restart failed");
            previous.finish();
        });
        for (int i = 0; i < 80 && !previous.isDestroyed(); i++) SystemClock.sleep(50);
        check(previous.isDestroyed(), "Activity survived restart");
        compact = false;
        Intent intent = new Intent(getTargetContext(), MainActivity.class);
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        activity = startActivitySync(intent);
        waitForIdleSync();
        check(activity != previous && activity.getLastNonConfigurationInstance() == null
            && scratch.equals(activity.getFilesDir()) && scratch.equals(activity.getNoBackupFilesDir()),
            "Restart reused a session or lost isolation");
        onUi(() -> {
            View root = activity.findViewById(android.R.id.content);
            layoutLayers(root);
            view = find(root, InkView.class);
            check(view.zoom == 1.25f && ((View) find(root, ListView.class).getParent()).getVisibility() == View.VISIBLE,
                "Viewport or panel unavailable in new session");
            check(control(root, R.id.save).isEnabled(), "Draft did not reopen as unsaved");
            measureCanvas();
            blank = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0, "New session lost draft Undo");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed() == 0, "New session changed draft Redo pixels");
        });
        report.putString("restart", "PASS new session, isolated draft, Layers, zoom, Undo and Redo");
    }

    private void navigation() throws Throwable {
        View root = activity.findViewById(android.R.id.content);
        onUi(() -> {
            layoutLayers(root);
            measureCanvas();
            blank = draw();
            int finger = MotionEvent.TOOL_TYPE_FINGER;
            int second = 1 << MotionEvent.ACTION_POINTER_INDEX_SHIFT;
            send(tool(MotionEvent.ACTION_DOWN, -100, 0, 1, 0, finger, 0));
            send(pinch(MotionEvent.ACTION_POINTER_DOWN | second, -100, 100));
            send(penDuringPinch(MotionEvent.ACTION_POINTER_DOWN));
            send(penDuringPinch(MotionEvent.ACTION_POINTER_UP));
            send(pinch(MotionEvent.ACTION_POINTER_UP | second, -100, 100));
            send(tool(MotionEvent.ACTION_UP, -100, 0, 0, 0, finger, 0));
            int hit = Math.round(cy + 145 * scale) * bitmap.getWidth() + Math.round(cx + 220 * scale);
            check(draw()[hit] != blank[hit] && view.zoom == 1 && !view.hasInput(), "Pen failed to take over pinch");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Pen takeover left stray marks");
            control(root, R.id.save).performClick();
            send(tool(MotionEvent.ACTION_DOWN, -100, 0, 1, 0, finger, 0));
            send(pinch(MotionEvent.ACTION_POINTER_DOWN | second, -100, 100));
            send(pinch(MotionEvent.ACTION_MOVE, -200, 200));
            ctrl(KeyEvent.KEYCODE_Z);
            check(view.pinching() && view.zoom == 2, "Undo interrupted pinch");
            send(pinch(MotionEvent.ACTION_MOVE, -150, 250));
            send(pinch(MotionEvent.ACTION_POINTER_UP | second, -150, 250));
            send(tool(MotionEvent.ACTION_UP, -150, 0, 0, 0, finger, 0));
            check(!view.hasInput() && view.zoom == 2 && changed() > 0, "Pinch failed to zoom");
            check(!control(root, R.id.save).isEnabled(), "Pinch committed a finger mark");
            int[] magnified = draw();
            send(pen(MotionEvent.ACTION_DOWN, -350, 240, 1, 0));
            send(pen(MotionEvent.ACTION_UP, -350, 240, 0, 0));
            check(!Arrays.equals(magnified, draw()), "Zoomed pen did not draw");
            ctrl(KeyEvent.KEYCODE_0);
            int sample = Math.round(cy + 120 * scale) * bitmap.getWidth() + Math.round(cx - 200 * scale);
            check(view.zoom == 1 && draw()[sample] != blank[sample], "Pen ignored the pan or zoom transform");
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() == 0, "Pinch polluted history");
            ctrl(KeyEvent.KEYCODE_Y);
            send(tool(MotionEvent.ACTION_DOWN, -100, 0, 1, 0, finger, 0));
            send(pinch(MotionEvent.ACTION_POINTER_DOWN | second, -100, 100));
            send(pinch(MotionEvent.ACTION_MOVE, -150, 250));
            send(pinch(MotionEvent.ACTION_POINTER_UP | second, -150, 250));
            send(tool(MotionEvent.ACTION_UP, -150, 0, 0, 0, finger, 0));
            check(view.zoom == 2 && Math.abs(view.centerX - (.5f - 50f/2048f)) < .001,
                "Zoom did not follow the gesture midpoint");
            check(view.getContentDescription().equals(activity.getString(R.string.surface_zoom, 200)),
                "Missing zoom semantics");
            ctrl(KeyEvent.KEYCODE_MINUS);
            ctrl(KeyEvent.KEYCODE_EQUALS);
            check(Math.abs(view.zoom - 2) < .001, "Keyboard zoom drift");
        });
        ToolSettings.Viewport stored = new ToolSettings(scratch).viewport();
        check(stored.layers && stored.document.length() > 0 && stored.zoom == 2
            && Math.abs(stored.x - view.centerX) < .001f, "Viewport was not saved for restart");
        Activity previous = activity;
        compact = true;
        onUi(previous::recreate);
        for (int i = 0; i < 80 && latest == previous; i++) SystemClock.sleep(50);
        check(latest != previous, "Activity recreation did not run");
        activity = latest;
        waitForIdleSync();
        onUi(() -> {
            View rebuilt = activity.findViewById(android.R.id.content);
            view = find(rebuilt, InkView.class);
            int w = Math.round(360 * rebuilt.getResources().getDisplayMetrics().density);
            int h = Math.round(640 * rebuilt.getResources().getDisplayMetrics().density);
            rebuilt.measure(View.MeasureSpec.makeMeasureSpec(w, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(h, View.MeasureSpec.EXACTLY));
            rebuilt.layout(0, 0, w, h);
            ListView list = find(rebuilt, ListView.class);
            check(((View) list.getParent()).getVisibility() == View.VISIBLE && list.getHeight() > 0
                && view.getHeight() > 0 && view.getWidth() > 0, "Lost panel or canvas in compact layout");
            check(find(rebuilt, android.widget.HorizontalScrollView.class) != null, "Compact commands unavailable");
            check(list.getHeight() >= Math.round(96 * rebuilt.getResources().getDisplayMetrics().density)
                && find((View) list.getParent(), android.widget.HorizontalScrollView.class) != null,
                "Layer commands crowded out the stacked list");
            check(view.zoom == stored.zoom && view.centerX == stored.x && view.centerY == stored.y,
                "Recreation lost pan or zoom");
            check(control(rebuilt, R.id.undo).getHeight() >= Math.round(48 * rebuilt.getResources().getDisplayMetrics().density),
                "Small Undo touch target");
            check(control(rebuilt, R.id.brush).getContentDescription().toString().contains("#"),
                "Brush color missing from accessible name");
            measureCanvas();
            blank = draw();
            ctrl(KeyEvent.KEYCODE_Z);
            check(changed() > 0, "Recreation lost undo history");
            ctrl(KeyEvent.KEYCODE_Y);
            check(changed() == 0, "Recreation changed redo pixels");
            ctrl(KeyEvent.KEYCODE_0);
            check(view.zoom == 1, "Fit failed after recreation");
        });
        report.putString("viewport", "PASS two-finger pan and zoom, pen alignment, keyboard zoom, persistent view, recreation, compact layout and Undo/Redo");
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
        thirdFinger();
        burst();
        smoothedBurst();
        interruptedCommands();
        accessoryNavigation();
        send(pen(MotionEvent.ACTION_HOVER_MOVE, 0, 0, 0, 0));
        check(changed() > 0, "no hover ring");
        int[] upright = draw();
        for (float angle : new float[]{1.5f, -1.5f}) {
            PointerCoords tip = point(0, 0, 0);
            tip.setAxisValue(MotionEvent.AXIS_TILT, .8f);
            tip.orientation = angle;
            PointerProperties stylus = new PointerProperties();
            stylus.id = 3;
            stylus.toolType = MotionEvent.TOOL_TYPE_STYLUS;
            long now = SystemClock.uptimeMillis();
            send(MotionEvent.obtain(now, now, MotionEvent.ACTION_HOVER_MOVE, 1,
                new PointerProperties[]{stylus}, new PointerCoords[]{tip}, 0, 0, 1, 1, 0, 0, InputDevice.SOURCE_STYLUS, 0));
            int[] tilted = draw();
            check(!Arrays.equals(tilted, upright), "Tilt direction missing");
            for (int i = 0; i < tilted.length; i++) {
                if (tilted[i] != upright[i]) check((i % bitmap.getWidth() - cx) * angle > 0, "Tilt mirrored");
            }
        }
        send(pen(MotionEvent.ACTION_HOVER_EXIT, 0, 0, 0, 0));
        check(changed() == 0, "hover persisted");
        send(tool(MotionEvent.ACTION_HOVER_MOVE, 0, 0, 0, 0, MotionEvent.TOOL_TYPE_MOUSE, 0));
        check(changed() > 0, "No mouse hover ring");
        send(tool(MotionEvent.ACTION_HOVER_EXIT, 0, 0, 0, 0, MotionEvent.TOOL_TYPE_MOUSE, 0));
        check(changed() == 0, "Mouse hover persisted");
        report.putString("hover","PASS stylus tilt direction, mouse rings and clean exit");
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
