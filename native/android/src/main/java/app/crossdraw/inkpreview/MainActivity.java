package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.res.Configuration;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.text.InputFilter;
import android.text.InputType;
import android.window.OnBackInvokedDispatcher;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AdapterView;
import android.widget.ArrayAdapter;
import android.widget.Spinner;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.ScrollView;
import android.widget.HorizontalScrollView;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;
import android.widget.ToggleButton;
import java.io.File;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.lang.ref.WeakReference;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Locale;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;

public class MainActivity extends Activity {
    private static final int OPEN = 1;
    private static final int COPY = 2;
    static final int PNG = 3;
    static final int SVG = 4;
    static final int INSERT_PNG = 19;
    private static final int SAVE_AS = 20;
    private static final int SAVE_AND_CLOSE = 21;
    private static final int PREPARE_APNG = 22;

    enum Output {
        PAPER(R.string.format_png, "image/png", "png"),
        VECTOR(R.string.format_svg, "image/svg+xml", "svg"),
        ALPHA(R.string.format_alpha, "image/png", "alpha"),
        PSD(R.string.format_psd, "image/vnd.adobe.photoshop", "psd"),
        PDF(R.string.format_pdf, "application/pdf", "pdf"),
        JPEG(R.string.format_jpeg, "image/jpeg", "jpg"),
        WEBP(R.string.format_webp, "image/webp", "webp"),
        TIFF(R.string.format_tiff, "image/tiff", "tiff"),
        GIF(R.string.format_gif, "image/gif", "gif"),
        ANIMATION(R.string.format_animation, "image/gif", "animation"),
        PAGES(R.string.format_pages, "application/pdf", "pages"),
        APNG(R.string.format_apng, "image/apng", "apng");

        final int label;
        final String mime, format;
        Output(int label, String mime, String format) {
            this.label = label;
            this.mime = mime;
            this.format = format;
        }

        byte[] encode(InkEngine engine) throws IOException {
            return switch (this) {
                case PAPER -> engine.png();
                case VECTOR -> engine.svg();
                default -> engine.exportImage(format);
            };
        }
    }

    // The picker and provider can outlive this Activity during a rotation.
    private static final class Session {
        final InkEngine engine = new InkEngine();
        ToolSettings tools;
        Uri source;
        boolean imported;
        boolean recoveryReady;
        ToolSettings.Viewport view;
        String selectedLayer;
        PointDrag points;
        ArrayList<android.graphics.PointF> lasso;
        boolean lassoLayers;
        int request;
        long revision;
        Uri target;
        CompletableFuture<byte[]> transfer;
        byte[] apng;
    }

    private ToolSettings settings;
    private Session session;
    private InkEngine engine;
    private AlertDialog progress;
    private AlertDialog framesDialog;
    private InkView surface;
    private int navigationKey = -1;
    private LayerPanel layers;
    private Button undo, redo, save, reopen, brush, mode, frames;
    private ToggleButton eraser;
    private File preview;
    private Layout layout;
    private LinearLayout page;

    private record Layout(boolean compact, boolean split, boolean stacked, boolean scrollLayers) {
        static Layout forWindow(Configuration config) {
            int width = config.screenWidthDp;
            int height = config.screenHeightDp;
            float commandWidth = 102 * Math.max(1, config.fontScale);
            boolean compact = width < 6 * commandWidth || height < 420;
            boolean stacked = width < 480 && height >= 580;
            return new Layout(compact, !compact && width < 12 * commandWidth, stacked, stacked || height < 520 || config.fontScale > 1.3f);
        }
    }

    @Override public void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        // A resize within Android's resource buckets can cross a toolbar or panel breakpoint.
        if (!layout.equals(Layout.forWindow(config))) recreate();
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        preview = new File(getFilesDir(), "preview.crow");
        session = (Session) getLastNonConfigurationInstance();
        boolean fresh = session == null;
        if (fresh) {
            session = new Session();
            try {
                session.tools = new ToolSettings(getNoBackupFilesDir());
            } catch (IOException error) {
                resetSettingsPrompt(detail(error));
            }
        }
        settings = session.tools;
        engine = session.engine;

        page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setMotionEventSplittingEnabled(false);
        page.setBackgroundColor(0xff202632);
        page.setFitsSystemWindows(true);
        layout = Layout.forWindow(getResources().getConfiguration());
        LinearLayout toolbar = new LinearLayout(this);
        if (layout.compact()) {
            HorizontalScrollView commands = new HorizontalScrollView(this);
            commands.setContentDescription(getString(R.string.commands));
            commands.setScrollbarFadingEnabled(false);
            commands.addView(toolbar);
            page.addView(commands, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        } else {
            page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        undo = button(toolbar, getString(R.string.undo), () -> history(false));
        redo = button(toolbar, getString(R.string.redo), () -> history(true));
        undo.setId(R.id.undo);
        redo.setId(R.id.redo);
        eraser = new ToggleButton(this);
        eraser.setId(R.id.eraser);
        eraser.setTextOff(getString(R.string.eraser));
        eraser.setTextOn(getString(R.string.eraser_on));
        eraser.setContentDescription(getString(R.string.erase_stroke));
        eraser.setChecked(engine.eraser);
        eraser.setAllCaps(false);
        eraser.setOnCheckedChangeListener((button, checked) -> engine.eraser = checked);
        addCommand(toolbar, eraser);
        mode = button(toolbar, getString(R.string.ink), this::toolDialog);
        mode.setId(R.id.drawing_tool);
        brush = button(toolbar, getString(R.string.brush), () -> brushDialog(-1));
        brush.setId(R.id.brush);
        brush.setContentDescription(getString(R.string.brush_properties));
        Button toggleLayers = button(toolbar, getString(R.string.layers), () -> {
            if (surface.hasInput()) return;
            if (!layers.close()) layers.open(layers.selectedId());
            saveViewport();
        });
        toggleLayers.setId(R.id.layers);
        toggleLayers.setContentDescription(getString(R.string.open_layers));
        if (layout.split()) {
            toolbar = new LinearLayout(this);
            page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        save = button(toolbar, getString(R.string.save), () -> save(false));
        reopen = button(toolbar, getString(R.string.reopen), this::reopen);
        save.setId(R.id.save);
        reopen.setId(R.id.reopen);
        button(toolbar, getString(R.string.open), () -> pick(OPEN)).setId(R.id.open);
        button(toolbar, getString(R.string.save_copy), () -> pick(COPY)).setId(R.id.save_copy);
        button(toolbar, getString(R.string.export), this::exportDialog).setId(R.id.export);
        frames = button(toolbar, getString(R.string.frames), () -> {
            if (surface.hasInput()) return;
            framesDialog = FrameDialog.show(this, engine, this::changed);
            framesDialog.setOnDismissListener(dialog -> {
                if (dialog == framesDialog) framesDialog = null;
            });
        });
        frames.setId(R.id.frames);
        frames.setSingleLine();
        surface = new InkView(this, engine, addedInk -> {
            if (addedInk) layers.resetSelection();
            changed();
        }, this::saveViewport);
        surface.points = session.points;
        session.points = null;
        showTool();
        LinearLayout workspace = new LinearLayout(this);
        boolean stacked = layout.stacked();
        workspace.setOrientation(stacked ? LinearLayout.VERTICAL : LinearLayout.HORIZONTAL);
        workspace.setMotionEventSplittingEnabled(false);
        page.addView(workspace, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        workspace.addView(surface, stacked
            ? new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1)
            : new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1));
        layers = new LayerPanel(this, engine, surface, this::changed, toggleLayers, workspace, stacked, layout.scrollLayers());
        setContentView(page);
        CaptionBar.apply(this);
        if (!fresh) layers.restoreSelection(session.selectedLayer);
        update(engine.modified);
        if (fresh) {
            if (preview.exists()) load();
            try {
                File drafts = new File(getNoBackupFilesDir(), "ink-drafts");
                boolean restored = engine.openRecovery(drafts.getAbsolutePath());
                session.recoveryReady = true;
                if (restored) {
                    // The recovered project may have come from another provider.
                    session.imported = true;
                    layers.resetSelection();
                    update(true);
                    Toast.makeText(this, getString(R.string.recovered), Toast.LENGTH_LONG).show();
                }
            } catch (IOException error) {
                showError(getString(R.string.recovery_unavailable, detail(error)));
            }
        }
        showBrush();
        if (fresh && settings != null) session.view = settings.viewport();
        if (session.view != null) {
            if (engine.documentId().equals(session.view.document)) {
                surface.setViewport(session.view.zoom, session.view.x, session.view.y);
            }
            if (session.view.layers) layers.open(session.selectedLayer);
        }
        if (session.lasso != null) showLasso();
        if (session.transfer != null) observeTransfer();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::leave);
        }
    }

    private void saveViewport() {
        if (surface.panning()) return;
        session.view = new ToolSettings.Viewport(engine.documentId(),
            session.lasso != null ? session.lassoLayers : layers.isOpen(),
            surface.zoom, surface.centerX, surface.centerY);
        if (settings == null) return;
        try {
            if (settings.setViewport(session.view)) syncDirectory(getNoBackupFilesDir());
        } catch (IOException error) {
            Toast.makeText(this, getString(R.string.viewport_failed, detail(error)), Toast.LENGTH_LONG).show();
        }
    }

    private void addCommand(LinearLayout toolbar, Button button) {
        button.setMinHeight(Math.round(48 * getResources().getDisplayMetrics().density));
        if (toolbar.getParent() instanceof HorizontalScrollView) {
            button.setSingleLine();
            toolbar.addView(button, ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        } else {
            toolbar.addView(button, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        }
    }

    private Button button(LinearLayout toolbar, String label, Runnable action) {
        Button button = new Button(this);
        button.setText(label);
        button.setAllCaps(false);
        button.setOnClickListener(view -> action.run());
        addCommand(toolbar, button);
        return button;
    }

    private static int toolLabel(InkEngine.Tool tool) {
        return switch (tool) {
            case INK -> R.string.ink;
            case PAINT -> R.string.paint;
            case TEXTURE -> R.string.texture_brush;
            case MIXER -> R.string.mixer_brush;
            case FILL -> R.string.fill;
            case FILL_VISIBLE -> R.string.fill_visible;
            case SMUDGE -> R.string.smudge;
            case WEB_SMUDGE -> R.string.web_smudge;
        };
    }

    void dragPoints(int index) {
        try {
            boolean starting = surface.points == null;
            surface.points = new PointDrag(engine, index);
            eraser.setChecked(false);
            engine.shape = null;
            showTool();
            surface.invalidate();
            if (starting) Toast.makeText(this, R.string.drag_points_help, Toast.LENGTH_LONG).show();
        } catch (IOException error) {
            setTool(InkEngine.Tool.INK);
            showError(error.getMessage());
        }
    }

    void setTool(InkEngine.Tool tool) {
        if (surface.points != null) {
            surface.cancelInput();
            surface.points = null;
            surface.invalidate();
        }
        boolean wasSmudge = engine.tool.isSmudge();
        engine.tool = tool;
        if (wasSmudge || tool.isSmudge()) showBrush();
        engine.shape = null;
        showTool();
    }

    private void showTool() {
        eraser.setEnabled(surface.points == null);
        brush.setEnabled(surface.points == null);
        if (surface.points != null) {
            mode.setText(R.string.drag_points_done);
            mode.setContentDescription(getString(R.string.drag_points_help));
            return;
        }
        int label = engine.shape == null ? toolLabel(engine.tool) : switch (engine.shape) {
            case LINE -> R.string.line;
            case RECTANGLE -> R.string.rectangle;
            case ELLIPSE -> R.string.ellipse;
        };
        mode.setText(label);
        mode.setContentDescription(getString(R.string.tool_status, mode.getText()));
        eraser.setContentDescription(engine.tool == InkEngine.Tool.INK ? getString(R.string.erase_stroke) : getString(R.string.erase_pixel));
    }

    private void toolDialog() {
        if (surface.points != null) {
            setTool(InkEngine.Tool.INK);
            return;
        }
        if (surface.hasInput() || session.request != 0) return;
        String[] tools = engine.paintLayer < 0 ? new String[]{getString(R.string.vector_ink), getString(R.string.new_paint_layer), getString(R.string.edit_lettering), getString(R.string.edit_mask), getString(R.string.edit_layer_copy), getString(R.string.edit_image_copy), getString(R.string.edit_link_copy), getString(R.string.edit_curve_copy), getString(R.string.insert_png), getString(R.string.shapes), getString(R.string.fit_page), getString(R.string.shortcuts)}
            : new String[]{getString(R.string.vector_ink), getString(R.string.new_paint_layer), getString(R.string.paint_selected), getString(R.string.texture_selected), getString(R.string.fill_selected), getString(R.string.fill_visible_selected), getString(R.string.smudge_selected), getString(R.string.web_smudge_selected), getString(R.string.mixer_selected), getString(R.string.edit_lettering), getString(R.string.edit_mask), getString(R.string.edit_layer_copy), getString(R.string.edit_image_copy), getString(R.string.edit_link_copy), getString(R.string.edit_curve_copy), getString(R.string.insert_png), getString(R.string.shapes), getString(R.string.fit_page), getString(R.string.shortcuts)};
        ArrayList<String> options = new ArrayList<>(java.util.Arrays.asList(tools));
        int lassoChoice = engine.paintLayer >= 0 && engine.layerVisible(engine.paintLayer) ? options.size() : -1;
        if (lassoChoice >= 0) options.add(getString(R.string.lasso));
        if (engine.hasLasso()) options.add(getString(R.string.paste_lasso));
        new AlertDialog.Builder(this).setTitle(R.string.drawing_tool).setItems(options.toArray(new String[0]), (dialog, choice) -> {
            if (choice == lassoChoice) {
                session.lassoLayers = layers.isOpen();
                session.lasso = new ArrayList<>();
                showLasso();
                return;
            }
            if (choice >= tools.length) {
                try {
                    int layer = engine.pasteLasso(getString(R.string.lasso_layer));
                    layers.restoreSelection(engine.layerId(layer));
                    setTool(InkEngine.Tool.PAINT);
                    eraser.setChecked(false);
                    changed();
                } catch (IOException error) {
                    showError(error.getMessage());
                }
                return;
            }
            if (choice == tools.length - 1) {
                shortcutDialog();
                return;
            }
            if (choice == tools.length - 2) {
                surface.fitPage();
                saveViewport();
                return;
            }
            if (choice == tools.length - 3) {
                shapeDialog();
                return;
            }
            if (choice >= tools.length - 10 && choice <= tools.length - 5) {
                LetteringActivity.Kind kind = switch (tools.length - choice) {
                    case 10 -> LetteringActivity.Kind.LETTERING;
                    case 9 -> LetteringActivity.Kind.MASK;
                    case 8 -> LetteringActivity.Kind.LAYER;
                    case 7 -> LetteringActivity.Kind.IMAGE;
                    case 6 -> LetteringActivity.Kind.LINK;
                    case 5 -> LetteringActivity.Kind.CURVE;
                    default -> throw new IllegalArgumentException("Unknown copy editor");
                };
                startActivity(new Intent(this, LetteringActivity.class)
                    .putExtra(LetteringActivity.EXTRA_KEYS, historyKeys())
                    .putExtra(LetteringActivity.EXTRA_KIND, kind.name()));
                return;
            }
            if (choice == tools.length - 4) {
                pick(INSERT_PNG);
                return;
            }
            eraser.setChecked(false);
            if (choice == 1) layers.addRaster();
            else setTool(switch (choice) {
                case 0 -> InkEngine.Tool.INK;
                case 2 -> InkEngine.Tool.PAINT;
                case 3 -> InkEngine.Tool.TEXTURE;
                case 4 -> InkEngine.Tool.FILL;
                case 5 -> InkEngine.Tool.FILL_VISIBLE;
                case 6 -> InkEngine.Tool.SMUDGE;
                case 7 -> InkEngine.Tool.WEB_SMUDGE;
                case 8 -> InkEngine.Tool.MIXER;
                default -> throw new IllegalArgumentException("Unknown drawing tool");
            });
            if (choice != 1) mode.requestFocus();
        }).show();
    }

    private void showLasso() {
        layers.close();
        ArrayList<View> commands = new ArrayList<>();
        for (int i = 0; i < page.getChildCount(); i++) {
            View child = page.getChildAt(i);
            if (child != surface.getParent() && child.getVisibility() == View.VISIBLE) {
                commands.add(child);
                child.setVisibility(View.GONE);
            }
        }
        surface.lasso = new LassoBar(this, engine, surface, session.lasso, () -> {
            page.removeView(surface.lasso.bar);
            surface.lasso = null;
            session.lasso = null;
            for (View row : commands) row.setVisibility(View.VISIBLE);
            if (session.lassoLayers) layers.open(layers.selectedId());
            surface.invalidate();
            mode.requestFocus();
        }, this::changed);
        page.addView(surface.lasso.bar, 0, new LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
    }

    private void shapeDialog() {
        String[] labels = {getString(R.string.line), getString(R.string.rectangle),
            getString(R.string.ellipse), getString(R.string.bezier)};
        new AlertDialog.Builder(this).setTitle(R.string.shapes)
            .setNegativeButton(R.string.cancel, null)
            .setItems(labels, (dialog, index) -> {
                if (index == labels.length - 1) {
                    bezierDialog();
                    return;
                }
                setTool(InkEngine.Tool.INK);
                eraser.setChecked(false);
                engine.shape = InkEngine.Shape.values()[index];
                showTool();
                Toast.makeText(this, R.string.drag_once, Toast.LENGTH_LONG).show();
            }).show();
    }

    private void bezierDialog() {
        int[] labels = {R.string.start_point, R.string.control_one, R.string.control_two, R.string.end_point};
        EditText[] coords = new EditText[8];
        LinearLayout panel = new LinearLayout(this);
        panel.setId(R.id.bezier_points);
        panel.setOrientation(LinearLayout.VERTICAL);
        TextView bounds = new TextView(this);
        bounds.setText(getString(R.string.region_bounds, engine.width(), engine.height()));
        panel.addView(bounds);
        for (int i = 0; i < labels.length; i++) {
            LinearLayout row = new LinearLayout(this);
            TextView label = new TextView(this);
            label.setText(labels[i]);
            row.addView(label, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 2));
            for (int axis = 0; axis < 2; axis++) {
                EditText input = new EditText(this);
                String axisLabel = axis == 0 ? "X" : "Y";
                input.setHint(axisLabel);
                input.setContentDescription(getString(labels[i]) + " " + axisLabel);
                input.setInputType(InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_SIGNED
                    | InputType.TYPE_NUMBER_FLAG_DECIMAL);
                coords[i * 2 + axis] = input;
                row.addView(input, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
            }
            panel.addView(row);
        }
        ScrollView scroll = new ScrollView(this);
        scroll.addView(panel);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(R.string.bezier)
            .setView(scroll).setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.apply, null).show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            if (surface.hasInput()) return;
            float[] v = new float[8];
            for (int i = 0; i < coords.length; i++) {
                try {
                    v[i] = Float.parseFloat(coords[i].getText().toString().replace(',', '.'));
                } catch (NumberFormatException invalid) {
                    coords[i].setError(getString(R.string.coordinate_required));
                    coords[i].requestFocus();
                    return;
                }
            }
            try {
                engine.addBezier(v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]);
                eraser.setChecked(false);
                layers.resetSelection();
                changed();
                dialog.dismiss();
            } catch (IOException error) {
                Toast.makeText(this, error.getMessage(), Toast.LENGTH_LONG).show();
            }
        });
    }

    SeekBar percentSlider(LinearLayout form, String title, float value) {
        return slider(form, title, 0, 100, Math.round(value * 100), R.string.percentage);
    }

    SeekBar slider(LinearLayout form, String title, int low, int high, int initial, int format) {
        TextView label = new TextView(form.getContext());
        form.addView(label);
        SeekBar slider = new SeekBar(form.getContext());
        slider.setContentDescription(title);
        slider.setMax(high);
        slider.setMin(low);
        slider.setProgress(initial);
        label.setText(getString(format, title, slider.getProgress()));
        slider.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar slider, int amount, boolean user) {
                label.setText(getString(format, title, amount));
            }
            @Override public void onStartTrackingTouch(SeekBar bar) {}
            @Override public void onStopTrackingTouch(SeekBar bar) {}
        });
        form.addView(slider);
        return slider;
    }

    private void exportDialog() {
        if (surface.hasInput()) return;
        Output[] outputs = Output.values();
        String[] labels = new String[outputs.length];
        for (int i = 0; i < labels.length; i++) labels[i] = getString(outputs[i].label);
        new AlertDialog.Builder(this).setTitle(R.string.export_drawing).setItems(labels, (dialog, choice) -> {
            if ((outputs[choice] == Output.ANIMATION || outputs[choice] == Output.PAGES || outputs[choice] == Output.APNG)
                    && engine.frameCount() == 0) {
                Toast.makeText(this, R.string.capture_first, Toast.LENGTH_LONG).show();
            } else if (outputs[choice] == Output.ANIMATION || outputs[choice] == Output.APNG) {
                try {
                    if (outputs[choice] == Output.APNG) prepareApng();
                    else {
                        engine.checkAnimatedGif();
                        pick(PNG + choice);
                    }
                } catch (IOException error) {
                    Toast.makeText(this, error.getMessage(), Toast.LENGTH_LONG).show();
                }
            } else if (outputs[choice] == Output.PSD) {
                new AlertDialog.Builder(this).setTitle(R.string.export_psd_title)
                    .setMessage(R.string.export_psd_warning)
                    .setNegativeButton(R.string.cancel, null)
                    .setPositiveButton(R.string.export_psd, (prompt, which) -> pick(PNG + choice)).show();
            } else pick(PNG + choice);
        }).show();
    }

    private void prepareApng() throws IOException {
        if (!surface.finishInput() || session.request != 0) return;
        engine.checkAnimatedPng();
        // The compressed byte limit is only known after encoding. Avoid creating an empty document on failure.
        byte[] snapshot = engine.encode();
        session.request = PREPARE_APNG;
        session.revision = engine.revision();
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                return exportCopy(snapshot, Output.APNG);
            } catch (IOException error) {
                throw new CompletionException(error);
            }
        });
        observeTransfer();
    }

    private void showBrush() {
        int unit = Math.round(getResources().getDisplayMetrics().density);
        GradientDrawable dot = new GradientDrawable();
        dot.setShape(GradientDrawable.OVAL);
        dot.setSize(16 * unit, 16 * unit);
        dot.setStroke(unit, 0xffc2ccd9);
        dot.setColor(0xff000000 | engine.brushColor());
        boolean smudge = engine.tool.isSmudge();
        brush.setCompoundDrawablesRelativeWithIntrinsicBounds(smudge ? null : dot, null, null, null);
        brush.setCompoundDrawablePadding(5 * unit);
        brush.setText(getString(R.string.brush_size, Math.round(engine.brushSize())));
        brush.setContentDescription(getString(R.string.brush_status, brush.getText(),
            smudge ? getString(R.string.smudge_strength, Math.round(engine.smudge().strength() * 100))
                : String.format(Locale.ROOT, "#%06X", engine.brushColor())));
    }

    private Spinner optionSpinner(LinearLayout parent, int label, int id, String[] choices, int current) {
        TextView title = new TextView(this);
        title.setText(label);
        title.setLabelFor(id);
        parent.addView(title);
        Spinner spinner = new Spinner(this);
        spinner.setId(id);
        spinner.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, choices));
        spinner.setSelection(current);
        parent.addView(spinner);
        return spinner;
    }

    private Spinner levelSpinner(LinearLayout parent, int label, int id, int[] levels, int off, int current) {
        String[] choices = new String[levels.length];
        choices[0] = getString(off);
        for (int i = 1; i < levels.length; i++) choices[i] = Integer.toString(levels[i]);
        return optionSpinner(parent, label, id, choices, java.util.Arrays.binarySearch(levels, current));
    }

    private void brushDialog(int index) {
        if (surface.hasInput()) return;
        ToolSettings.Preset saved = index < 0 ? null : settings.preset(index);
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        int margin = Math.round(20 * getResources().getDisplayMetrics().density);
        panel.setPadding(margin, margin / 2, margin, 0);
        Button library = new Button(this);
        library.setId(R.id.presets);
        library.setText(R.string.presets);
        library.setAllCaps(false);
        if (saved == null && settings != null) panel.addView(library);
        EditText name = new EditText(this);
        name.setId(R.id.preset_name);
        name.setSingleLine(true);
        name.setHint(R.string.preset_name);
        if (saved != null) name.setText(saved.name);
        if (settings != null) panel.addView(name);

        Spinner tool = new Spinner(this);
        tool.setId(R.id.preset_tool);
        tool.setContentDescription(getString(R.string.drawing_tool));
        String[] labels = new String[InkEngine.Tool.values().length];
        for (InkEngine.Tool kind : InkEngine.Tool.values()) labels[kind.ordinal()] = getString(toolLabel(kind));
        tool.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, labels));
        tool.setSelection((saved == null ? engine.tool : saved.tool).ordinal());
        panel.addView(tool);

        EditText color = new EditText(this);
        color.setId(R.id.preset_color);
        color.setContentDescription(getString(R.string.color_hex));
        color.setSingleLine(true);
        color.setFilters(new InputFilter[]{new InputFilter.LengthFilter(7)});
        color.setSelectAllOnFocus(true);
        color.setText(String.format(Locale.ROOT, "#%06X", saved == null ? engine.brushColor() : saved.rgb));
        panel.addView(color);
        LinearLayout palette = new LinearLayout(this);
        for (String hex : new String[]{"#1B273D", "#D83850", "#F09B22", "#008A68", "#316CE4", "#973DBC"}) {
            Button swatch = button(palette, "", () -> color.setText(hex));
            swatch.setContentDescription(hex);
            swatch.setBackgroundTintList(android.content.res.ColorStateList.valueOf(android.graphics.Color.parseColor(hex)));
        }
        panel.addView(palette);
        SeekBar size = slider(panel, getString(R.string.diameter), 1, 64,
            saved == null ? Math.round(engine.brushSize()) : saved.diameter, R.string.brush_diameter);
        size.setId(R.id.preset_size);
        // Session-only, so it is offered when applying a brush but never stored with a preset.
        LinearLayout vector = new LinearLayout(this);
        vector.setOrientation(LinearLayout.VERTICAL);
        SeekBar inkSmoothing = slider(vector, getString(R.string.ink_smoothing), 0, 90, engine.inkSmoothing,
            R.string.percentage);
        inkSmoothing.setId(R.id.ink_smoothing);
        inkSmoothing.setContentDescription(getString(R.string.ink_smoothing_description));
        if (saved == null) panel.addView(vector);
        LinearLayout raster = new LinearLayout(this);
        raster.setOrientation(LinearLayout.VERTICAL);
        SeekBar strength = percentSlider(raster, getString(R.string.paint_opacity),
            saved == null || saved.tool.isSmudge() ? engine.paintOpacity : saved.opacity / 100f);
        strength.setId(R.id.preset_opacity);
        SeekBar softness = percentSlider(raster, getString(R.string.edge_softness),
            saved == null || saved.tool.isSmudge() ? engine.softness : saved.softness / 100f);
        softness.setId(R.id.preset_softness);
        CheckBox lock = new CheckBox(this);
        lock.setId(R.id.preset_alpha);
        lock.setText(R.string.lock_alpha);
        lock.setChecked(saved == null || saved.tool.isSmudge() ? engine.alphaLock : saved.alphaLock);
        raster.addView(lock);
        panel.addView(raster);
        LinearLayout flood = new LinearLayout(this);
        flood.setOrientation(LinearLayout.VERTICAL);
        InkEngine.Fill fill = saved != null && saved.tool.isFill() ? saved.fill : engine.fill;
        int[] levels = InkEngine.Fill.LEVELS;
        int[] pixels = InkEngine.Fill.PIXELS;
        Spinner tolerance = levelSpinner(flood, R.string.fill_tolerance, R.id.fill_tolerance, levels,
            R.string.fill_exact, fill.tolerance());
        Spinner gap = levelSpinner(flood, R.string.fill_gap, R.id.fill_gap, pixels, R.string.fill_off, fill.gap());
        Spinner expand = levelSpinner(flood, R.string.fill_expand, R.id.fill_expand, pixels, R.string.fill_off,
            fill.expand());
        raster.addView(flood);
        LinearLayout dynamics = new LinearLayout(this);
        dynamics.setOrientation(LinearLayout.VERTICAL);
        InkEngine.Dynamics initial = saved != null && saved.tool == InkEngine.Tool.TEXTURE
            ? saved.dynamics : engine.dynamics;
        Spinner texture = optionSpinner(dynamics, R.string.texture_brush, R.id.brush_texture,
            getResources().getStringArray(R.array.textures), initial.texture().ordinal());
        Spinner curve = optionSpinner(dynamics, R.string.pen_curve, R.id.pen_curve,
            getResources().getStringArray(R.array.pen_curves), initial.calibration().ordinal());
        SeekBar spacing = slider(dynamics, getString(R.string.spacing), 1, 200, initial.spacing(), R.string.percentage);
        spacing.setId(R.id.spacing);
        SeekBar smoothing = slider(dynamics, getString(R.string.smoothing), 0, 90, initial.smoothing(), R.string.percentage);
        smoothing.setId(R.id.smoothing);
        SeekBar boost = slider(dynamics, getString(R.string.tilt_boost), 0, 100, initial.tilt(), R.string.percentage);
        boost.setId(R.id.tilt_boost);
        LinearLayout pattern = new LinearLayout(this);
        pattern.setOrientation(LinearLayout.VERTICAL);
        SeekBar scale = slider(pattern, getString(R.string.texture_scale), 10, 1000, initial.scale(), R.string.percentage);
        scale.setId(R.id.texture_scale);
        SeekBar depth = slider(pattern, getString(R.string.texture_depth), 0, 100, initial.depth(), R.string.percentage);
        depth.setId(R.id.texture_depth);
        texture.setOnItemSelectedListener(new AdapterView.OnItemSelectedListener() {
            @Override public void onItemSelected(AdapterView<?> parent, View view, int position, long id) {
                pattern.setVisibility(position == InkEngine.Texture.NONE.ordinal() ? View.GONE : View.VISIBLE);
            }
            @Override public void onNothingSelected(AdapterView<?> parent) {}
        });
        dynamics.addView(pattern);
        raster.addView(dynamics);
        LinearLayout wetPaint = new LinearLayout(this);
        wetPaint.setOrientation(LinearLayout.VERTICAL);
        InkEngine.Mixer reservoir = saved != null && saved.tool == InkEngine.Tool.MIXER ? saved.mixer : engine.mixer;
        SeekBar wet = slider(wetPaint, getString(R.string.mixer_wet), 0, 100, reservoir.wet(), R.string.percentage);
        wet.setId(R.id.mixer_wet);
        SeekBar load = slider(wetPaint, getString(R.string.mixer_load), 0, 100, reservoir.load(), R.string.percentage);
        load.setId(R.id.mixer_load);
        SeekBar mixing = slider(wetPaint, getString(R.string.mixer_mix), 0, 100, reservoir.mix(), R.string.percentage);
        mixing.setId(R.id.mixer_mix);
        SeekBar flow = slider(wetPaint, getString(R.string.mixer_flow), 0, 100, reservoir.flow(), R.string.percentage);
        flow.setId(R.id.mixer_flow);
        SeekBar hardness = slider(wetPaint, getString(R.string.mixer_hardness), 0, 100,
            reservoir.hardness(), R.string.percentage);
        hardness.setId(R.id.mixer_hardness);
        SeekBar step = slider(wetPaint, getString(R.string.spacing), 1, 200, reservoir.spacing(), R.string.percentage);
        step.setId(R.id.mixer_spacing);
        CheckBox mixerLock = new CheckBox(this);
        mixerLock.setId(R.id.mixer_alpha);
        mixerLock.setText(R.string.lock_alpha);
        mixerLock.setChecked(saved != null && saved.tool == InkEngine.Tool.MIXER ? saved.alphaLock : engine.mixerAlphaLock);
        wetPaint.addView(mixerLock);
        panel.addView(wetPaint);
        class SmudgeControls {
            final LinearLayout group = new LinearLayout(MainActivity.this);
            final SeekBar strength, softness;
            final CheckBox lock = new CheckBox(MainActivity.this);

            SmudgeControls(InkEngine.Tool mode, InkEngine.Smudge initial, int powerId, int edgeId, int lockId) {
                group.setOrientation(LinearLayout.VERTICAL);
                boolean editing = saved != null && saved.tool == mode;
                strength = percentSlider(group, getString(R.string.smudge_power),
                    editing ? saved.opacity / 100f : initial.strength());
                strength.setId(powerId);
                softness = percentSlider(group, getString(R.string.edge_softness),
                    editing ? saved.softness / 100f : initial.softness());
                softness.setId(edgeId);
                lock.setId(lockId);
                lock.setText(R.string.lock_alpha);
                lock.setChecked(editing ? saved.alphaLock : initial.alphaLock());
                group.addView(lock);
                panel.addView(group);
            }
        }
        SmudgeControls pressure = new SmudgeControls(InkEngine.Tool.SMUDGE, engine.pressureSmudge,
            R.id.smudge_strength, R.id.smudge_softness, R.id.smudge_alpha);
        SmudgeControls web = new SmudgeControls(InkEngine.Tool.WEB_SMUDGE, engine.webSmudge,
            R.id.web_smudge_strength, R.id.web_smudge_softness, R.id.web_smudge_alpha);
        AdapterView.OnItemSelectedListener options = new AdapterView.OnItemSelectedListener() {
            @Override public void onItemSelected(AdapterView<?> parent, View view, int position, long id) {
                InkEngine.Tool kind = InkEngine.Tool.values()[position];
                boolean smudge = kind.isSmudge();
                color.setVisibility(smudge ? View.GONE : View.VISIBLE);
                palette.setVisibility(smudge ? View.GONE : View.VISIBLE);
                boolean mixer = kind == InkEngine.Tool.MIXER;
                raster.setVisibility(smudge || mixer || kind == InkEngine.Tool.INK ? View.GONE : View.VISIBLE);
                vector.setVisibility(kind == InkEngine.Tool.INK ? View.VISIBLE : View.GONE);
                wetPaint.setVisibility(mixer ? View.VISIBLE : View.GONE);
                pressure.group.setVisibility(kind == InkEngine.Tool.SMUDGE ? View.VISIBLE : View.GONE);
                web.group.setVisibility(kind == InkEngine.Tool.WEB_SMUDGE ? View.VISIBLE : View.GONE);
                dynamics.setVisibility(kind == InkEngine.Tool.TEXTURE ? View.VISIBLE : View.GONE);
                flood.setVisibility(kind.isFill() ? View.VISIBLE : View.GONE);
            }
            @Override public void onNothingSelected(AdapterView<?> parent) {}
        };
        tool.setOnItemSelectedListener(options);
        options.onItemSelected(tool, null, tool.getSelectedItemPosition(), 0);
        ScrollView scroll = new ScrollView(this);
        scroll.addView(panel);
        AlertDialog.Builder builder = new AlertDialog.Builder(this)
            .setTitle(saved == null ? R.string.brush : R.string.edit_preset)
            .setView(scroll)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(saved == null ? R.string.apply : R.string.save, null);
        if (saved == null && settings != null) builder.setNeutralButton(R.string.save_preset, null);
        AlertDialog dialog = builder.show();
        library.setOnClickListener(view -> {
            if (settings.size() == 0) {
                Toast.makeText(this, R.string.no_presets, Toast.LENGTH_LONG).show();
                return;
            }
            dialog.dismiss();
            presetLibrary();
        });
        View.OnClickListener submit = view -> {
            InkEngine.Tool mode = InkEngine.Tool.values()[tool.getSelectedItemPosition()];
            InkEngine.Dynamics parameters = mode == InkEngine.Tool.TEXTURE
                ? new InkEngine.Dynamics(InkEngine.Texture.values()[texture.getSelectedItemPosition()],
                    InkEngine.Calibration.values()[curve.getSelectedItemPosition()], spacing.getProgress(),
                    smoothing.getProgress(), boost.getProgress(), scale.getProgress(), depth.getProgress())
                : null;
            InkEngine.Mixer mixer = mode == InkEngine.Tool.MIXER
                ? new InkEngine.Mixer(wet.getProgress(), load.getProgress(), mixing.getProgress(), flow.getProgress(),
                    hardness.getProgress(), step.getProgress())
                : null;
            InkEngine.Fill bucket = mode.isFill()
                ? new InkEngine.Fill(levels[tolerance.getSelectedItemPosition()], pixels[gap.getSelectedItemPosition()],
                    pixels[expand.getSelectedItemPosition()])
                : null;
            boolean smudge = mode.isSmudge();
            SmudgeControls mix = mode == InkEngine.Tool.WEB_SMUDGE ? web : pressure;
            int opacity = (smudge ? mix.strength : strength).getProgress();
            int edge = (smudge ? mix.softness : softness).getProgress();
            boolean alphaLock = (smudge ? mix.lock : mixer != null ? mixerLock : lock).isChecked();
            int rgb = saved == null ? engine.brushColor() : saved.rgb;
            if (!smudge) {
                String hex = color.getText().toString().trim();
                if (!hex.matches("#?[a-fA-F0-9]{6}")) {
                    color.setError(getString(R.string.invalid_rgb));
                    color.requestFocus();
                    return;
                }
                rgb = Integer.parseInt(hex.replace("#", ""), 16);
            }
            try {
                if (saved == null && view == dialog.getButton(AlertDialog.BUTTON_POSITIVE)) {
                    if (!applyBrush(mode, rgb, size.getProgress(), edge, opacity, alphaLock, parameters, mixer, bucket)) return;
                    if (mode == InkEngine.Tool.INK) engine.inkSmoothing = inkSmoothing.getProgress();
                } else {
                    String title = name.getText().toString().trim();
                    if (!ToolSettings.validName(title)) {
                        name.setError(getString(R.string.invalid_name, ToolSettings.MAX_NAME));
                        name.requestFocus();
                        return;
                    }
                    if (settings.duplicate(title, index)) {
                        name.setError(getString(R.string.duplicate_preset));
                        name.requestFocus();
                        return;
                    }
                    if (saved == null && settings.size() >= ToolSettings.MAX_PRESETS) {
                        name.setError(getString(R.string.preset_limit, ToolSettings.MAX_PRESETS));
                        return;
                    }
                    settings.put(index, new ToolSettings.Preset(title, mode, rgb, size.getProgress(),
                        edge, opacity, alphaLock, parameters, mixer, bucket));
                    syncDirectory(getNoBackupFilesDir());
                    Toast.makeText(this, R.string.preset_saved, Toast.LENGTH_SHORT).show();
                }
                dialog.dismiss();
            } catch (IOException error) {
                showError(detail(error));
            }
        };
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(submit);
        if (saved == null && settings != null) dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(submit);
    }

    private boolean applyBrush(InkEngine.Tool mode, int rgb, int diameter, int softness,
                               int opacity, boolean lock, InkEngine.Dynamics dynamics, InkEngine.Mixer mixer,
                               InkEngine.Fill fill) throws IOException {
        if (mode != InkEngine.Tool.INK && engine.paintLayer < 0) {
            Toast.makeText(this, R.string.need_paint, Toast.LENGTH_LONG).show();
            return false;
        }
        engine.setBrush(mode.isSmudge() ? engine.brushColor() : rgb, diameter);
        if (mode.isSmudge()) {
            InkEngine.Smudge settings = new InkEngine.Smudge(opacity / 100f, softness / 100f, lock);
            if (mode == InkEngine.Tool.WEB_SMUDGE) engine.webSmudge = settings;
            else engine.pressureSmudge = settings;
        } else if (mode == InkEngine.Tool.MIXER) {
            engine.mixer = mixer;
            engine.mixerAlphaLock = lock;
        } else if (mode != InkEngine.Tool.INK) {
            engine.paintOpacity = opacity / 100f;
            engine.softness = softness / 100f;
            engine.alphaLock = lock;
        }
        if (mode.isFill()) engine.fill = fill;
        if (mode == InkEngine.Tool.TEXTURE) engine.dynamics = dynamics;
        setTool(mode);
        eraser.setChecked(false);
        showBrush();
        return true;
    }

    private void presetLibrary() {
        String[] labels = new String[settings.size()];
        for (int i = 0; i < labels.length; i++) labels[i] = settings.preset(i).name;
        new AlertDialog.Builder(this).setTitle(R.string.presets)
            .setItems(labels, (dialog, index) -> {
                ToolSettings.Preset preset = settings.preset(index);
                String label = getString(toolLabel(preset.tool));
                String color = String.format(Locale.ROOT, "#%06X", preset.rgb);
                String summary = preset.tool.isFill()
                    ? getString(R.string.fill_preset_summary, label, color, preset.fill.tolerance(),
                        preset.fill.gap(), preset.fill.expand())
                    : getString(R.string.preset_summary, label, preset.diameter, preset.tool.isSmudge()
                        ? getString(R.string.smudge_strength, preset.opacity) : color);
                new AlertDialog.Builder(this).setTitle(preset.name)
                    .setMessage(summary)
                    .setPositiveButton(R.string.apply, (prompt, which) -> {
                        try {
                            applyBrush(preset.tool, preset.rgb, preset.diameter, preset.softness, preset.opacity,
                                preset.alphaLock, preset.dynamics, preset.mixer, preset.fill);
                        } catch (IOException error) {
                            showError(detail(error));
                        }
                    })
                    .setNeutralButton(R.string.edit, (prompt, which) -> brushDialog(index))
                    .setNegativeButton(R.string.delete, (prompt, which) ->
                        new AlertDialog.Builder(this).setMessage(getString(R.string.delete_preset, preset.name))
                            .setNegativeButton(R.string.cancel, null)
                            .setPositiveButton(R.string.delete, (confirm, button) -> {
                                try {
                                    settings.delete(index);
                                    syncDirectory(getNoBackupFilesDir());
                                } catch (IOException error) {
                                    showError(detail(error));
                                }
                            }).show())
                    .show();
            })
            .setNegativeButton(R.string.cancel, null)
            .show();
    }

    private void resetSettingsPrompt(String detail) {
        new AlertDialog.Builder(this).setTitle(R.string.reset_tools)
            .setMessage(getString(R.string.settings_unavailable) + "\n" + detail)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.reset, (dialog, which) -> {
                try {
                    session.tools = ToolSettings.reset(getNoBackupFilesDir());
                    settings = session.tools;
                    syncDirectory(getNoBackupFilesDir());
                } catch (IOException error) {
                    showError(detail(error));
                }
            }).show();
    }

    private void shortcutDialog() {
        if (settings == null) {
            resetSettingsPrompt("");
            return;
        }
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);
        StringBuilder keys = new StringBuilder();
        ArrayList<String> names = new ArrayList<>();
        for (char key = 'a'; key <= 'z'; key++) {
            if (!ToolSettings.allowed(key)) continue;
            char upper = Character.toUpperCase(key);
            keys.append(key).append(upper);
            names.add("Ctrl+" + upper);
            names.add("Ctrl+Shift+" + upper);
        }
        int[] labels = {R.string.undo, R.string.redo, R.string.alt_redo};
        int[] ids = {R.id.key_undo, R.id.key_redo, R.id.key_alt_redo};
        Spinner[] pickers = new Spinner[labels.length];
        for (int i = 0; i < labels.length; i++) {
            TextView label = new TextView(this);
            label.setText(labels[i]);
            label.setLabelFor(ids[i]);
            form.addView(label);
            Spinner picker = new Spinner(this);
            picker.setId(ids[i]);
            picker.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, names));
            picker.setSelection(keys.indexOf(String.valueOf(settings.keys().charAt(i))));
            pickers[i] = picker;
            form.addView(picker);
        }
        TextView navigation = new TextView(this);
        navigation.setText(R.string.navigation_shortcuts);
        form.addView(navigation);
        ScrollView scroll = new ScrollView(this);
        scroll.addView(form);
        AlertDialog dialog = new AlertDialog.Builder(this).setTitle(R.string.shortcuts)
            .setNegativeButton(R.string.cancel, null)
            .setNeutralButton(R.string.defaults, null)
            .setPositiveButton(R.string.apply, null)
            .setView(scroll).show();
        dialog.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(view -> {
            for (int i = 0; i < pickers.length; i++) {
                pickers[i].setSelection(keys.indexOf(String.valueOf(ToolSettings.DEFAULT_KEYS.charAt(i))));
            }
        });
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            StringBuilder selected = new StringBuilder();
            for (Spinner picker : pickers) selected.append(keys.charAt(picker.getSelectedItemPosition()));
            if (!ToolSettings.validKeys(selected.toString())) {
                Toast.makeText(this, R.string.conflict, Toast.LENGTH_LONG).show();
                return;
            }
            try {
                settings.setKeys(selected.toString());
                syncDirectory(getNoBackupFilesDir());
                dialog.dismiss();
            } catch (IOException error) {
                showError(detail(error));
            }
        });
    }

    private void changed() {
        update(true);
        if (session.recoveryReady) {
            try {
                engine.checkpoint();
            } catch (IOException error) {
                Toast.makeText(this, getString(R.string.draft_failed, detail(error)), Toast.LENGTH_LONG).show();
            }
        }
    }

    private boolean clearDraft() {
        if (session.recoveryReady) {
            try {
                engine.clearRecovery();
            } catch (IOException error) {
                showError(getString(R.string.draft_return, detail(error)));
                return false;
            }
        }
        return true;
    }

    private void update(boolean modified) {
        engine.modified = modified;
        undo.setEnabled(engine.canUndo());
        redo.setEnabled(engine.canRedo());
        save.setEnabled(modified && (!engine.loadFailed || session.source != null));
        reopen.setEnabled(preview.exists());
        int frame = engine.currentFrame();
        frames.setText(frame < 0 ? getString(R.string.frames) : getString(R.string.frame_label, frame + 1));
        frames.setContentDescription(frame < 0 ? getString(R.string.frames)
            : getString(R.string.active_frame, frame + 1, engine.frameCount()));
        surface.refresh();
        layers.refresh();
    }

    private void history(boolean forward) {
        if (surface.hasInput()) {
            if (!forward && !surface.pinching() && !surface.panning()) surface.cancelInput();
            return;
        }
        if (forward ? !engine.canRedo() : !engine.canUndo()) return;
        Button active = forward ? redo : undo;
        boolean focused = active.hasFocus();
        if (forward) engine.redo();
        else engine.undo();
        changed();
        if (focused && !active.isEnabled()) (forward ? undo : redo).requestFocus();
    }

    private void save(boolean closeAfter) {
        if (!surface.finishInput() || !save.isEnabled()) return;
        if (session.source != null) {
            pick(closeAfter ? SAVE_AND_CLOSE : SAVE_AS);
            return;
        }
        if (session.imported && preview.exists()) {
            new AlertDialog.Builder(this)
                .setMessage(R.string.replace_private)
                .setNegativeButton(R.string.cancel, null)
                .setPositiveButton(R.string.replace, (dialog, which) -> writePrivate(closeAfter))
                .show();
        } else {
            writePrivate(closeAfter);
        }
    }

    private static void syncDirectory(File parent) throws IOException {
        // The renamed entry must survive a power loss before success is reported.
        try {
            FileDescriptor directory = Os.open(parent.getPath(), OsConstants.O_RDONLY, 0);
            try {
                Os.fsync(directory);
            } finally {
                Os.close(directory);
            }
        } catch (ErrnoException error) {
            throw new IOException(error);
        }
    }

    private void writePrivate(boolean closeAfter) {
        File pending = new File(getFilesDir(), "preview.crow.tmp");
        try {
            byte[] data = engine.encode();
            try (FileOutputStream out = new FileOutputStream(pending)) {
                out.write(data);
                out.getFD().sync();
            }
            try (InputStream input = Files.newInputStream(pending.toPath())) {
                ProjectFiles.verify(input, data);
            }
            Files.move(pending.toPath(), preview.toPath(), StandardCopyOption.ATOMIC_MOVE);
            try {
                syncDirectory(getFilesDir());
            } catch (IOException error) {
                throw new IOException(getString(R.string.uncertain_private), error);
            }
            session.imported = false;
            if (!clearDraft()) return;
            update(false);
            Toast.makeText(this, getString(R.string.saved_private), Toast.LENGTH_SHORT).show();
            if (closeAfter) finish();
        } catch (IOException error) {
            Toast.makeText(this, getString(R.string.save_failed, detail(error)), Toast.LENGTH_LONG).show();
        }
    }

    private void reopen() {
        if (!surface.finishInput()) return;
        if (!engine.modified) {
            load();
            return;
        }
        new AlertDialog.Builder(this)
            .setMessage(R.string.discard_reopen)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.reopen, (dialog, which) -> load())
            .show();
    }

    private void load() {
        try (InputStream input = Files.newInputStream(preview.toPath())) {
            engine.decode(ProjectFiles.read(input));
            surface.setViewport(1, .5f, .5f);
            layers.resetSelection();
            session.source = null;
            session.imported = false;
            engine.loadFailed = false;
            update(!clearDraft());
            showBrush();
        } catch (IOException error) {
            engine.loadFailed = true;
            save.setEnabled(false);
            new AlertDialog.Builder(this)
                .setTitle(R.string.open_failed)
                .setMessage(getString(R.string.protected_file, detail(error)))
                .setPositiveButton(R.string.ok, null)
                .show();
        }
    }

    private void pick(int request) {
        if (!surface.finishInput() || session.request != 0) return;
        if (request == OPEN && engine.modified) {
            new AlertDialog.Builder(this)
                .setMessage(R.string.discard_open)
                .setNegativeButton(R.string.cancel, null)
                .setPositiveButton(R.string.open, (dialog, which) -> launchPicker(OPEN))
                .show();
        } else {
            launchPicker(request);
        }
    }

    static Intent documentIntent(Context context, int request) {
        Intent intent = new Intent(request == OPEN || request == INSERT_PNG
            ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        if (request == OPEN) return intent.setType("*/*");
        if (request == INSERT_PNG) return intent.setType("image/png");
        if (request == COPY || request == SAVE_AS || request == SAVE_AND_CLOSE) {
            return intent.setType("application/octet-stream")
                .putExtra(Intent.EXTRA_TITLE, context.getString(R.string.project_copy));
        }
        Output output = Output.values()[request - PNG];
        String file = switch (output) {
            case ALPHA -> context.getString(R.string.export_transparent);
            case ANIMATION -> context.getString(R.string.export_animation);
            case PAGES -> context.getString(R.string.export_pages);
            case APNG -> context.getString(R.string.export_apng);
            default -> context.getString(R.string.export_file, output.format);
        };
        return intent.setType(output.mime).putExtra(Intent.EXTRA_TITLE, file);
    }

    private void launchPicker(int request) {
        Intent intent = documentIntent(this, request);
        session.request = request;
        session.revision = engine.revision();
        try {
            startActivityForResult(intent, request);
        } catch (ActivityNotFoundException error) {
            session.request = 0;
            session.apng = null;
            showError(getString(R.string.no_picker));
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != INSERT_PNG && request != SAVE_AS && request != SAVE_AND_CLOSE
                && (request < OPEN || request >= PNG + Output.values().length)) return;
        // A recreated Activity without its retained session can hold a different drawing.
        if (session.request != request) {
            if (result == RESULT_OK) showError(getString(R.string.ended));
            return;
        }
        byte[] prepared = session.apng;
        session.apng = null;
        if (result != RESULT_OK) {
            session.request = 0;
            return;
        }
        Uri target = data == null ? null : data.getData();
        if (target == null || surface.hasInput() || session.revision != engine.revision()) {
            session.request = 0;
            showError(getString(R.string.invalid_choice));
            return;
        }
        Output format = request >= PNG && request < PNG + Output.values().length
            ? Output.values()[request - PNG] : null;
        byte[] snapshot;
        try {
            // Encoding a large export can take seconds. An immutable snapshot survives rotation and closing.
            if (format == Output.APNG) snapshot = prepared;
            else snapshot = request == OPEN || request == INSERT_PNG ? null : engine.encode();
        } catch (IOException error) {
            session.request = 0;
            showError(error.getMessage());
            return;
        }
        ContentResolver resolver = getApplicationContext().getContentResolver();
        Uri source = session.source;
        session.target = target;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                if (request == OPEN || request == INSERT_PNG) return ProjectFiles.open(resolver, target);
                byte[] output = format == null || format == Output.APNG ? snapshot : exportCopy(snapshot, format);
                ProjectFiles.saveCopy(resolver, source, target, output);
                return null;
            } catch (IOException error) {
                throw new CompletionException(error);
            }
        });
        observeTransfer();
    }

    static byte[] exportCopy(byte[] project, Output format) throws IOException {
        try (InkEngine copy = new InkEngine()) {
            copy.decode(project);
            return format.encode(copy);
        }
    }

    private void observeTransfer() {
        int message = switch (session.request) {
            case OPEN, INSERT_PNG -> R.string.opening;
            case PREPARE_APNG -> R.string.preparing_apng;
            default -> R.string.saving_copy;
        };
        progress = new AlertDialog.Builder(this)
            .setMessage(message)
            .setCancelable(false)
            .show();
        // A slow provider can outlive several Activity instances.
        WeakReference<MainActivity> owner = new WeakReference<>(this);
        session.transfer.whenComplete((bytes, error) -> {
            MainActivity current = owner.get();
            if (current != null) current.runOnUiThread(() -> current.completeTransfer(bytes, error));
        });
    }

    private void completeTransfer(byte[] bytes, Throwable error) {
        boolean preparing = session.request == PREPARE_APNG;
        boolean inserting = session.request == INSERT_PNG;
        boolean opening = inserting || session.request == OPEN;
        boolean closing = session.request == SAVE_AND_CLOSE;
        boolean saveAs = session.request == SAVE_AS || closing;
        boolean exporting = !saveAs && session.request >= PNG;
        if (isDestroyed() || isFinishing()) return;
        progress.dismiss();
        progress = null;
        session.transfer = null;
        session.request = 0;
        if (error != null) {
            Throwable cause = error instanceof CompletionException ? error.getCause() : error;
            showError(opening || preparing ? detail(cause) : getString(R.string.copy_failure, detail(cause)));
            return;
        }
        if (opening || preparing) {
            if (surface.hasInput() || session.revision != engine.revision()) {
                showError(getString(R.string.changed));
                return;
            }
            if (preparing) {
                session.apng = bytes;
                launchPicker(PNG + Output.APNG.ordinal());
                return;
            }
            try {
                if (inserting) {
                    layers.restoreSelection(engine.layerId(engine.pastePng(bytes)));
                    setTool(InkEngine.Tool.PAINT);
                    eraser.setChecked(false);
                    changed();
                    return;
                }
                engine.decode(bytes);
                surface.setViewport(1, .5f, .5f);
                layers.resetSelection();
                session.source = session.target;
                session.imported = true;
                update(!clearDraft());
                showBrush();
            } catch (IOException invalid) {
                showError(invalid.getMessage());
            }
        } else {
            Toast.makeText(this, exporting ? getString(R.string.export_ready) : getString(R.string.copy_ready), Toast.LENGTH_SHORT).show();
            if (saveAs && !surface.hasInput() && session.revision == engine.revision() && clearDraft()) {
                update(false);
                if (closing) finish();
            }
        }
    }

    private String detail(Throwable error) {
        if (error instanceof ProjectFiles.Problem problem) return getString(problem.reason);
        return error.getLocalizedMessage();
    }

    private void showError(String message) {
        new AlertDialog.Builder(this).setTitle(R.string.file_error)
            .setMessage(message).setPositiveButton(R.string.ok, null).show();
    }

    private void leave() {
        if (surface.points != null) {
            setTool(InkEngine.Tool.INK);
            return;
        }
        if (surface.hasInput()) return;
        if (surface.lasso != null) {
            surface.lasso.cancel();
            return;
        }
        if (layers.close()) {
            saveViewport();
            return;
        }
        if (!surface.finishInput()) return;
        if (!engine.modified) {
            finish();
            return;
        }
        AlertDialog.Builder prompt = new AlertDialog.Builder(this)
            .setMessage(R.string.leave)
            .setNegativeButton(R.string.cancel, null)
            .setNeutralButton(R.string.discard, (dialog, which) -> {
                if (clearDraft()) finish();
            });
        if (save.isEnabled()) {
            prompt.setPositiveButton(R.string.save, (dialog, which) -> save(true));
        }
        prompt.show();
    }

    private String historyKeys() {
        return settings == null ? ToolSettings.DEFAULT_KEYS : settings.keys();
    }

    static int historyAction(String keys, KeyEvent event) {
        int key = event.getKeyCode();
        if (key < KeyEvent.KEYCODE_A || key > KeyEvent.KEYCODE_Z) return -1;
        int letter = (event.isShiftPressed() ? 'A' : 'a') + key - KeyEvent.KEYCODE_A;
        return keys.indexOf(letter);
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        // A USB keyboard can release Ctrl and the navigation key in one report.
        if (event.getAction() == KeyEvent.ACTION_UP && event.getKeyCode() == navigationKey) {
            navigationKey = -1;
            saveViewport();
            return true;
        }
        if (event.getKeyCode() == KeyEvent.KEYCODE_ESCAPE && surface.panning()) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) surface.cancelInput();
            return true;
        }
        if (event.getKeyCode() == KeyEvent.KEYCODE_ESCAPE && surface.points != null) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) {
                if (surface.hasInput()) surface.cancelInput();
                else setTool(InkEngine.Tool.INK);
            }
            return true;
        }
        if (event.getKeyCode() == KeyEvent.KEYCODE_ESCAPE && surface.lasso != null) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) surface.lasso.cancel();
            return true;
        }
        if (event.getKeyCode() == KeyEvent.KEYCODE_ESCAPE && layers.isOpen()) {
            if (surface.hasInput()) return true;
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) {
                layers.close();
                saveViewport();
            }
            return true;
        }
        if (Build.VERSION.SDK_INT < 33 && event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) leave();
            return true;
        }
        View focus = getCurrentFocus();
        if (event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()
                && !event.isFunctionPressed() && !event.isSymPressed()
                && (focus == null || !focus.onCheckIsTextEditor())) {
            int key = event.getKeyCode();
            int dx = key == KeyEvent.KEYCODE_DPAD_LEFT ? -1 : key == KeyEvent.KEYCODE_DPAD_RIGHT ? 1 : 0;
            int dy = key == KeyEvent.KEYCODE_DPAD_UP ? -1 : key == KeyEvent.KEYCODE_DPAD_DOWN ? 1 : 0;
            boolean pan = !event.isShiftPressed() && (dx != 0 || dy != 0);
            if (pan || key == KeyEvent.KEYCODE_0 || key == KeyEvent.KEYCODE_PLUS
                || key == KeyEvent.KEYCODE_EQUALS || key == KeyEvent.KEYCODE_MINUS) {
                if (surface.hasInput()) return true;
                if (event.getAction() == KeyEvent.ACTION_DOWN) {
                    navigationKey = key;
                    if (pan) surface.panBy(dx, dy);
                    else if (key == KeyEvent.KEYCODE_0) surface.fitPage();
                    else surface.zoomBy(key == KeyEvent.KEYCODE_MINUS ? .8f : 1.25f);
                }
                return true;
            }
            int action = historyAction(historyKeys(), event);
            if (surface.lasso != null) {
                if (action == 0 && event.getAction() == KeyEvent.ACTION_DOWN && !surface.hasInput()) {
                    surface.lasso.removePoint();
                }
                return true;
            }
            if (action >= 0 || key == KeyEvent.KEYCODE_S || key == KeyEvent.KEYCODE_O) {
                if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) {
                    if (surface.hasInput() && (key == KeyEvent.KEYCODE_S || key == KeyEvent.KEYCODE_O)) {
                        return true;
                    }
                    if (key == KeyEvent.KEYCODE_O) pick(OPEN);
                    else if (key == KeyEvent.KEYCODE_S && event.isShiftPressed()) pick(COPY);
                    else if (key == KeyEvent.KEYCODE_S) save(false);
                    else history(action != 0);
                }
                return true;
            }
        }
        return super.dispatchKeyEvent(event);
    }

    @Override protected void onPause() {
        if (framesDialog != null) framesDialog.dismiss();
        navigationKey = -1;
        surface.pause();
        // A new launch may start before the old Activity receives onDestroy.
        if (isFinishing() && session.recoveryReady) {
            engine.closeRecovery();
            session.recoveryReady = false;
        }
        super.onPause();
    }

    @Override public Object onRetainNonConfigurationInstance() {
        session.selectedLayer = layers.selectedId();
        session.points = surface.points;
        return session;
    }

    @Override protected void onDestroy() {
        if (progress != null) progress.dismiss();
        if (surface.lasso != null) surface.lasso.dismissDialog();
        if (!isChangingConfigurations()) engine.close();
        super.onDestroy();
    }
}
