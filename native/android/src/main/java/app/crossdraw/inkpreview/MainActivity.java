package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.text.InputFilter;
import android.window.OnBackInvokedDispatcher;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.ScrollView;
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
        ANIMATION(R.string.format_animation, "image/gif", "animation");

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
        Uri source;
        boolean imported;
        boolean recoveryReady;
        boolean layersOpen;
        String selectedLayer;
        int request;
        long revision;
        Uri target;
        CompletableFuture<byte[]> transfer;
    }

    private Session session;
    private InkEngine engine;
    private AlertDialog progress;
    private InkView surface;
    private LayerPanel layers;
    private Button undo, redo, save, reopen, brush, mode;
    private ToggleButton eraser;
    private File preview;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        preview = new File(getFilesDir(), "preview.crow");
        session = (Session) getLastNonConfigurationInstance();
        boolean fresh = session == null;
        if (fresh) session = new Session();
        engine = session.engine;

        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setMotionEventSplittingEnabled(false);
        page.setBackgroundColor(0xff202632);
        page.setFitsSystemWindows(true);
        LinearLayout toolbar = new LinearLayout(this);
        page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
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
        toolbar.addView(eraser, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        mode = button(toolbar, getString(R.string.ink), this::toolDialog);
        mode.setId(R.id.drawing_tool);
        mode.setContentDescription(getString(R.string.drawing_tool));
        setTool(engine.tool);
        brush = button(toolbar, getString(R.string.brush), this::brushDialog);
        brush.setContentDescription(getString(R.string.brush_properties));
        Button toggleLayers = button(toolbar, getString(R.string.layers), () -> {
            if (!layers.close()) layers.open(layers.selectedId());
        });
        toggleLayers.setId(R.id.layers);
        toggleLayers.setContentDescription(getString(R.string.open_layers));
        int width = getResources().getConfiguration().screenWidthDp;
        if (width < 1220) {
            toolbar = new LinearLayout(this);
            page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        save = button(toolbar, getString(R.string.save), () -> save(false));
        reopen = button(toolbar, getString(R.string.reopen), this::reopen);
        save.setId(R.id.save);
        reopen.setId(R.id.reopen);
        button(toolbar, getString(R.string.open), () -> pick(OPEN));
        button(toolbar, getString(R.string.save_copy), () -> pick(COPY));
        button(toolbar, getString(R.string.export), this::exportDialog);
        button(toolbar, getString(R.string.frames), () -> {
            if (!surface.hasInput()) FrameDialog.show(this, engine, this::changed);
        }).setId(R.id.frames);
        surface = new InkView(this, engine, addedInk -> {
            if (addedInk) layers.resetSelection();
            changed();
        });
        LinearLayout workspace = new LinearLayout(this);
        boolean stacked = width < 480;
        workspace.setOrientation(stacked ? LinearLayout.VERTICAL : LinearLayout.HORIZONTAL);
        workspace.setMotionEventSplittingEnabled(false);
        page.addView(workspace, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        workspace.addView(surface, stacked
            ? new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1)
            : new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1));
        layers = new LayerPanel(this, engine, surface, this::changed, toggleLayers, workspace, stacked);
        setContentView(page);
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
        if (session.layersOpen) layers.open(session.selectedLayer);
        if (session.transfer != null) observeTransfer();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::leave);
        }
    }

    private Button button(LinearLayout toolbar, String label, Runnable action) {
        Button button = new Button(this);
        button.setText(label);
        button.setAllCaps(false);
        button.setOnClickListener(view -> action.run());
        toolbar.addView(button, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        return button;
    }

    void setTool(InkEngine.Tool tool) {
        engine.tool = tool;
        mode.setText(switch (tool) {
            case INK -> getString(R.string.ink);
            case PAINT -> getString(R.string.paint);
            case FILL -> getString(R.string.fill);
        });
        eraser.setContentDescription(tool == InkEngine.Tool.INK ? getString(R.string.erase_stroke) : getString(R.string.erase_pixel));
    }

    private void toolDialog() {
        if (surface.hasInput()) return;
        String[] tools = engine.paintLayer < 0 ? new String[]{getString(R.string.vector_ink), getString(R.string.new_paint_layer), getString(R.string.insert_png)}
            : new String[]{getString(R.string.vector_ink), getString(R.string.new_paint_layer), getString(R.string.paint_selected), getString(R.string.fill_selected), getString(R.string.insert_png)};
        new AlertDialog.Builder(this).setTitle(R.string.drawing_tool).setItems(tools, (dialog, choice) -> {
            if (choice == tools.length - 1) {
                pick(INSERT_PNG);
                return;
            }
            eraser.setChecked(false);
            if (choice == 1) layers.addRaster();
            else setTool(switch (choice) {
                case 0 -> InkEngine.Tool.INK;
                case 2 -> InkEngine.Tool.PAINT;
                case 3 -> InkEngine.Tool.FILL;
                default -> throw new IllegalArgumentException("Unknown drawing tool");
            });
        }).show();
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
            if (outputs[choice] == Output.ANIMATION && engine.frameCount() == 0) {
                Toast.makeText(this, R.string.capture_first, Toast.LENGTH_LONG).show();
            } else if (outputs[choice] == Output.PSD) {
                new AlertDialog.Builder(this).setTitle(R.string.export_psd_title)
                    .setMessage(R.string.export_psd_warning)
                    .setNegativeButton(R.string.cancel, null)
                    .setPositiveButton(R.string.export_psd, (prompt, which) -> pick(PNG + choice)).show();
            } else pick(PNG + choice);
        }).show();
    }

    private void showBrush() {
        int unit = Math.round(getResources().getDisplayMetrics().density);
        GradientDrawable dot = new GradientDrawable();
        dot.setShape(GradientDrawable.OVAL);
        dot.setSize(16 * unit, 16 * unit);
        dot.setStroke(unit, 0xffc2ccd9);
        dot.setColor(0xff000000 | engine.brushColor());
        brush.setCompoundDrawablesRelativeWithIntrinsicBounds(dot, null, null, null);
        brush.setCompoundDrawablePadding(5 * unit);
        brush.setText(getString(R.string.brush_size, Math.round(engine.brushSize())));
    }

    private void brushDialog() {
        if (surface.hasInput()) return;
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        int margin = Math.round(20 * getResources().getDisplayMetrics().density);
        panel.setPadding(margin, margin / 2, margin, 0);

        EditText color = new EditText(this);
        color.setContentDescription(getString(R.string.color_hex));
        color.setSingleLine(true);
        color.setFilters(new InputFilter[]{new InputFilter.LengthFilter(7)});
        color.setSelectAllOnFocus(true);
        color.setText(String.format(Locale.ROOT, "#%06X", engine.brushColor()));
        panel.addView(color);
        LinearLayout palette = new LinearLayout(this);
        for (String hex : new String[]{"#1B273D", "#D83850", "#F09B22", "#008A68", "#316CE4", "#973DBC"}) {
            Button swatch = button(palette, "", () -> color.setText(hex));
            swatch.setContentDescription(hex);
            swatch.setBackgroundTintList(android.content.res.ColorStateList.valueOf(android.graphics.Color.parseColor(hex)));
        }
        panel.addView(palette);

        TextView label = new TextView(this);
        panel.addView(label);
        SeekBar size = new SeekBar(this);
        size.setContentDescription(getString(R.string.diameter));
        size.setMin(1);
        size.setMax(64);
        size.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onProgressChanged(SeekBar bar, int value, boolean user) {
                label.setText(getString(R.string.brush_diameter, value));
            }
            @Override public void onStartTrackingTouch(SeekBar bar) {}
            @Override public void onStopTrackingTouch(SeekBar bar) {}
        });
        size.setProgress(Math.round(engine.brushSize()));
        label.setText(getString(R.string.brush_diameter, size.getProgress()));
        panel.addView(size);
        LinearLayout rasterOptions = new LinearLayout(this);
        rasterOptions.setOrientation(LinearLayout.VERTICAL);
        SeekBar strength = percentSlider(rasterOptions, getString(R.string.paint_opacity), engine.paintOpacity);
        SeekBar softness = percentSlider(rasterOptions, getString(R.string.edge_softness), engine.softness);
        CheckBox lock = new CheckBox(this);
        lock.setText(R.string.lock_alpha);
        lock.setChecked(engine.alphaLock);
        rasterOptions.addView(lock);
        if (engine.tool != InkEngine.Tool.INK) panel.addView(rasterOptions);
        ScrollView scroll = new ScrollView(this);
        scroll.addView(panel);
        AlertDialog dialog = new AlertDialog.Builder(this)
            .setTitle(engine.tool == InkEngine.Tool.INK ? getString(R.string.ink_brush) : getString(R.string.paint_brush))
            .setView(scroll)
            .setNegativeButton(R.string.cancel, null)
            .setPositiveButton(R.string.apply, null)
            .show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String hex = color.getText().toString().trim();
            if (!hex.matches("#?[a-fA-F0-9]{6}")) {
                color.setError(getString(R.string.invalid_rgb));
                return;
            }
            try {
                engine.setBrush(Integer.parseInt(hex.replace("#", ""), 16), size.getProgress());
                engine.paintOpacity = strength.getProgress() / 100f;
                engine.softness = softness.getProgress() / 100f;
                engine.alphaLock = lock.isChecked();
                eraser.setChecked(false);
                showBrush();
                dialog.dismiss();
            } catch (IOException error) {
                color.setError(error.getMessage());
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
        surface.refresh();
        layers.refresh();
    }

    private void history(boolean forward) {
        if (surface.hasInput()) {
            if (!forward) surface.cancelInput();
            return;
        }
        if (forward ? !engine.canRedo() : !engine.canUndo()) return;
        if (forward) engine.redo();
        else engine.undo();
        changed();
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
            // The renamed entry must survive a power loss before the draft can be removed.
            try {
                FileDescriptor directory = Os.open(getFilesDir().getPath(), OsConstants.O_RDONLY, 0);
                try {
                    Os.fsync(directory);
                } finally {
                    Os.close(directory);
                }
            } catch (ErrnoException error) {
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
            snapshot = request == OPEN || request == INSERT_PNG ? null : engine.encode();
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
                byte[] output = format == null ? snapshot : exportCopy(snapshot, format);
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
        boolean opening = session.request == OPEN || session.request == INSERT_PNG;
        progress = new AlertDialog.Builder(this)
            .setMessage(opening ? getString(R.string.opening) : getString(R.string.saving_copy))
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
            showError(opening ? detail(cause) : getString(R.string.copy_failure, detail(cause)));
            return;
        }
        if (opening) {
            if (surface.hasInput() || session.revision != engine.revision()) {
                showError(getString(R.string.changed));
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
        if (layers.close() || !surface.finishInput()) return;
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

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getKeyCode() == KeyEvent.KEYCODE_ESCAPE && layers.isOpen()) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) layers.close();
            return true;
        }
        if (Build.VERSION.SDK_INT < 33 && event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) leave();
            return true;
        }
        if (event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()) {
            int key = event.getKeyCode();
            if (key == KeyEvent.KEYCODE_Z || key == KeyEvent.KEYCODE_Y
                    || key == KeyEvent.KEYCODE_S || key == KeyEvent.KEYCODE_O) {
                if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0) {
                    if (surface.hasInput() && (key == KeyEvent.KEYCODE_S || key == KeyEvent.KEYCODE_O)) {
                        return true;
                    }
                    if (key == KeyEvent.KEYCODE_O) pick(OPEN);
                    else if (key == KeyEvent.KEYCODE_S && event.isShiftPressed()) pick(COPY);
                    else if (key == KeyEvent.KEYCODE_S) save(false);
                    else history(key == KeyEvent.KEYCODE_Y || event.isShiftPressed());
                }
                return true;
            }
        }
        return super.dispatchKeyEvent(event);
    }

    @Override protected void onPause() {
        surface.cancelInput();
        // A new launch may start before the old Activity receives onDestroy.
        if (isFinishing() && session.recoveryReady) {
            engine.closeRecovery();
            session.recoveryReady = false;
        }
        super.onPause();
    }

    @Override public Object onRetainNonConfigurationInstance() {
        session.layersOpen = layers.isOpen();
        session.selectedLayer = layers.selectedId();
        return session;
    }

    @Override protected void onDestroy() {
        if (progress != null) progress.dismiss();
        if (!isChangingConfigurations()) engine.close();
        super.onDestroy();
    }
}
