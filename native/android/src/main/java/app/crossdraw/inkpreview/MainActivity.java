package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Intent;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.InputFilter;
import android.window.OnBackInvokedDispatcher;
import android.view.KeyEvent;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;
import android.widget.ToggleButton;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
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
    private Button undo, redo, save, reopen, brush;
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
        undo = button(toolbar, "Undo", () -> history(false));
        redo = button(toolbar, "Redo", () -> history(true));
        eraser = new ToggleButton(this);
        eraser.setTextOff("Eraser");
        eraser.setTextOn("Eraser on");
        eraser.setContentDescription("Whole-stroke eraser");
        eraser.setChecked(engine.eraser);
        eraser.setAllCaps(false);
        eraser.setOnCheckedChangeListener((button, checked) -> engine.eraser = checked);
        toolbar.addView(eraser, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        brush = button(toolbar, "Brush", this::brushDialog);
        brush.setContentDescription("Brush color and size");
        Button toggleLayers = button(toolbar, "Layers", () -> {
            if (!layers.close()) layers.open(layers.selectedId());
        });
        toggleLayers.setContentDescription("Open layers");
        int width = getResources().getConfiguration().screenWidthDp;
        if (width < 1010) {
            toolbar = new LinearLayout(this);
            page.addView(toolbar, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        save = button(toolbar, "Save", () -> save(false));
        reopen = button(toolbar, "Reopen", this::reopen);
        button(toolbar, "Open", () -> pick(OPEN));
        button(toolbar, "Save Copy", () -> pick(COPY));
        button(toolbar, "Export", () -> {
            if (surface.finishInput()) {
                new AlertDialog.Builder(this).setTitle("Export drawing")
                    .setItems(new String[]{"PNG", "SVG"}, (dialog, which) -> pick(which == 0 ? PNG : SVG))
                    .show();
            }
        });
        surface = new InkView(this, engine, this::changed);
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
                    update(true);
                    Toast.makeText(this, "Recovered unsaved drawing", Toast.LENGTH_LONG).show();
                }
            } catch (IOException error) {
                showError("Automatic recovery is unavailable for this session. " + error.getMessage());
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
        if (!surface.finishInput()) return;
        LinearLayout panel = new LinearLayout(this);
        panel.setOrientation(LinearLayout.VERTICAL);
        int margin = Math.round(20 * getResources().getDisplayMetrics().density);
        panel.setPadding(margin, margin / 2, margin, 0);

        EditText color = new EditText(this);
        color.setContentDescription("Brush color hex");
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
        size.setContentDescription("Brush diameter");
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
        AlertDialog dialog = new AlertDialog.Builder(this)
            .setTitle("Ink brush")
            .setView(panel)
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Apply", null)
            .show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(view -> {
            String hex = color.getText().toString().trim();
            if (!hex.matches("#?[a-fA-F0-9]{6}")) {
                color.setError("Enter a six-digit RGB color.");
                return;
            }
            try {
                engine.setBrush(Integer.parseInt(hex.replace("#", ""), 16), size.getProgress());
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
                Toast.makeText(this, "Draft save failed: " + error.getMessage(), Toast.LENGTH_LONG).show();
            }
        }
    }

    private boolean clearDraft() {
        if (session.recoveryReady) {
            try {
                engine.clearRecovery();
            } catch (IOException error) {
                showError("The old draft may return on restart. " + error.getMessage());
                return false;
            }
        }
        return true;
    }

    private void update(boolean modified) {
        engine.modified = modified;
        undo.setEnabled(engine.canUndo());
        redo.setEnabled(engine.canRedo());
        save.setEnabled(modified && !engine.loadFailed);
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
        if (session.imported && preview.exists()) {
            new AlertDialog.Builder(this)
                .setMessage("Replace your private drawing with this project? The original file stays unchanged.")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Replace", (dialog, which) -> writePrivate(closeAfter))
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
            session.imported = false;
            if (!clearDraft()) return;
            update(false);
            Toast.makeText(this, "Saved in Ink Preview", Toast.LENGTH_SHORT).show();
            if (closeAfter) finish();
        } catch (IOException error) {
            Toast.makeText(this, "Save failed: " + error.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void reopen() {
        if (!surface.finishInput()) return;
        if (!engine.modified) {
            load();
            return;
        }
        new AlertDialog.Builder(this)
            .setMessage("Discard edits and reopen your saved drawing?")
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Reopen", (dialog, which) -> load())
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
                .setTitle("Cannot open saved drawing")
                .setMessage(error.getMessage() + "\nSaving is disabled to protect the file.")
                .setPositiveButton("OK", null)
                .show();
        }
    }

    private void pick(int request) {
        if (!surface.finishInput() || session.request != 0) return;
        if (request == OPEN && engine.modified) {
            new AlertDialog.Builder(this)
                .setMessage("Discard unsaved edits if the selected drawing opens successfully?")
                .setNegativeButton("Cancel", null)
                .setPositiveButton("Open", (dialog, which) -> launchPicker(OPEN))
                .show();
        } else {
            launchPicker(request);
        }
    }

    static Intent documentIntent(int request) {
        Intent intent = new Intent(request == OPEN ? Intent.ACTION_OPEN_DOCUMENT : Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        return switch (request) {
            case OPEN -> intent.setType("*/*");
            case COPY -> intent.setType("application/octet-stream").putExtra(Intent.EXTRA_TITLE, "Drawing copy.crow");
            case PNG -> intent.setType("image/png").putExtra(Intent.EXTRA_TITLE, "Drawing.png");
            case SVG -> intent.setType("image/svg+xml").putExtra(Intent.EXTRA_TITLE, "Drawing.svg");
            default -> throw new IllegalArgumentException("Unknown file action");
        };
    }

    private void launchPicker(int request) {
        Intent intent = documentIntent(request);
        session.request = request;
        session.revision = engine.revision();
        try {
            startActivityForResult(intent, request);
        } catch (ActivityNotFoundException error) {
            session.request = 0;
            showError("No system document picker is available.");
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request < OPEN || request > SVG) return;
        // A recreated Activity without its retained session can hold a different drawing.
        if (session.request != request) {
            if (result == RESULT_OK) showError("The drawing session ended. Please choose the file again.");
            return;
        }
        if (result != RESULT_OK) {
            session.request = 0;
            return;
        }
        Uri target = data == null ? null : data.getData();
        if (target == null || surface.hasInput() || session.revision != engine.revision()) {
            session.request = 0;
            showError("The selection is no longer valid. Please try again.");
            return;
        }
        byte[] snapshot;
        try {
            snapshot = switch (request) {
                case OPEN -> null;
                case COPY -> engine.encode();
                case PNG -> engine.png();
                case SVG -> engine.svg();
                default -> throw new IllegalArgumentException("Unknown file action");
            };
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
                if (request == OPEN) return ProjectFiles.open(resolver, target);
                ProjectFiles.saveCopy(resolver, source, target, snapshot);
                return null;
            } catch (IOException error) {
                throw new CompletionException(error);
            }
        });
        observeTransfer();
    }

    private void observeTransfer() {
        boolean opening = session.request == OPEN;
        boolean exporting = session.request == PNG || session.request == SVG;
        progress = new AlertDialog.Builder(this)
            .setMessage(opening ? "Opening drawing…" : "Saving and checking copy…")
            .setCancelable(false)
            .show();
        session.transfer.whenComplete((bytes, error) -> runOnUiThread(() -> {
            if (isDestroyed() || isFinishing()) return;
            progress.dismiss();
            progress = null;
            session.transfer = null;
            session.request = 0;
            if (error != null) {
                Throwable cause = error instanceof CompletionException ? error.getCause() : error;
                showError(opening ? cause.toString() : "The copy was not verified. The destination may be incomplete.\n" + cause);
                return;
            }
            if (opening) {
                if (surface.hasInput() || session.revision != engine.revision()) {
                    showError("The current drawing changed. Please open the file again.");
                    return;
                }
                try {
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
                Toast.makeText(this, exporting ? "Export verified" : "Copy saved and verified", Toast.LENGTH_SHORT).show();
            }
        }));
    }

    private void showError(String message) {
        new AlertDialog.Builder(this).setTitle("File operation failed")
            .setMessage(message).setPositiveButton("OK", null).show();
    }

    private void leave() {
        if (layers.close() || !surface.finishInput()) return;
        if (!engine.modified) {
            finish();
            return;
        }
        AlertDialog.Builder prompt = new AlertDialog.Builder(this)
            .setMessage("Leave with unsaved edits?")
            .setNegativeButton("Cancel", null)
            .setNeutralButton("Discard", (dialog, which) -> {
                if (clearDraft()) finish();
            });
        if (!engine.loadFailed) {
            prompt.setPositiveButton("Save", (dialog, which) -> save(true));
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
