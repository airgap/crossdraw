package app.crossdraw.inkpreview;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Intent;
import android.graphics.Bitmap;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputFilter;
import android.text.TextWatcher;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.CompletionException;

public class LetteringActivity extends Activity {
    static final String EXTRA_KEYS = "app.crossdraw.inkpreview.extra.KEYS";
    static final String EXTRA_KIND = "app.crossdraw.inkpreview.extra.KIND";

    enum Kind {
        LETTERING(R.string.edit_lettering, R.string.lettering_copy, R.string.lettering_choose, R.string.lettering_none),
        MASK(R.string.edit_mask, R.string.mask_copy, R.string.mask_choose, R.string.mask_none),
        IMAGE(R.string.edit_image_copy, R.string.image_copy, R.string.image_choose, R.string.image_none),
        LAYER(R.string.edit_layer_copy, R.string.layer_copy, R.string.layer_choose, R.string.layer_none);

        final int title, copy, choose, none;
        Kind(int title, int copy, int choose, int none) {
            this.title = title;
            this.copy = copy;
            this.choose = choose;
            this.none = none;
        }
    }

    private static final int OPEN = 1, SAVE = 2, REPLACE = 3;
    private static final int MAX_BYTES = 64 * 1024;
    private record Project(byte[] bytes, String[] layers) {}

    // Neither the source nor the history belongs in a saved-instance-state Binder transaction.
    private static final class Session {
        Uri source;
        Project project;
        int request;
        CompletableFuture<Project> transfer;
        boolean selecting, confirmLeave, switching, replacing;
        int offset = -1;
        String text, error;
        int start, end;
        final ArrayDeque<String> undo = new ArrayDeque<>();
        final ArrayDeque<String> redo = new ArrayDeque<>();
        volatile InkEngine.LayerEdit attributes;

        // A background selection or save can outlive the window that started it.
        void release() {
            CompletableFuture<Project> pending = transfer;
            if (pending == null) close();
            else pending.whenComplete((project, failure) -> close());
        }

        private void close() {
            if (attributes != null) attributes.close();
        }
    }

    private Session session;
    private AlertDialog dialog;
    private EditText editor;
    private CheckBox enabled;
    private Button undo, redo, save;
    private boolean restoring, dragging;
    private Kind kind;
    private SeekBar opacity;
    private TextView percent;
    private String keys = ToolSettings.DEFAULT_KEYS;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        kind = Kind.valueOf(getIntent().getStringExtra(EXTRA_KIND));
        if (getIntent().hasExtra(EXTRA_KEYS)) keys = getIntent().getStringExtra(EXTRA_KEYS);
        setTitle(kind.title);
        session = (Session) getLastNonConfigurationInstance();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::leave);
        }
        if (session == null) {
            session = new Session();
            if (state == null) pick(OPEN);
            else error(getString(R.string.ended));
            return;
        }
        if (session.transfer != null) observe();
        else if (session.error != null) {
            if (editing()) edit();
            error(session.error);
        } else if (editing()) {
            edit();
            if (session.confirmLeave) leave();
            else if (session.switching) choose();
        }
        else if (session.project != null) choose();
        else if (session.request == 0) error(getString(R.string.ended));
    }

    @Override public Object onRetainNonConfigurationInstance() {
        if (editor != null) {
            session.start = editor.getSelectionStart();
            session.end = editor.getSelectionEnd();
        }
        return session;
    }

    @Override protected void onDestroy() {
        if (dialog != null) dialog.dismiss();
        if (!isChangingConfigurations()) session.release();
        super.onDestroy();
    }

    private boolean editing() {
        return session.offset >= 0 && (kind == Kind.LETTERING || session.attributes != null);
    }

    private void pick(int request) {
        if (session.request != 0 || session.transfer != null) return;
        Intent intent = new Intent(request == SAVE ? Intent.ACTION_CREATE_DOCUMENT : Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(request == SAVE ? "application/octet-stream" : request == REPLACE ? "image/png" : "*/*");
        if (request == SAVE) {
            intent.putExtra(Intent.EXTRA_TITLE, getString(kind.copy));
        }
        session.request = request;
        try {
            startActivityForResult(intent, request);
        } catch (ActivityNotFoundException unavailable) {
            session.request = 0;
            error(getString(R.string.no_picker));
        }
    }

    @Override protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request != session.request || (request != OPEN && request != SAVE && request != REPLACE)) return;
        session.request = 0;
        if (result != RESULT_OK) {
            if (request == OPEN) finish();
            return;
        }
        Uri target = data == null ? null : data.getData();
        if (target == null) {
            error(getString(R.string.invalid_choice));
            return;
        }
        ContentResolver resolver = getApplicationContext().getContentResolver();
        if (request == OPEN) session.source = target;
        Uri source = session.source;
        Project project = session.project;
        int chosen = session.offset;
        String text = session.text;
        Kind mode = kind;
        InkEngine.LayerEdit edit = session.attributes;
        session.replacing = request == REPLACE;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                if (request == OPEN) {
                    byte[] bytes = ProjectFiles.open(resolver, source);
                    return new Project(bytes, switch (mode) {
                        case IMAGE -> InkEngine.imageLayers(bytes);
                        case MASK -> InkEngine.maskLayers(bytes);
                        case LAYER -> InkEngine.visibilityLayers(bytes);
                        case LETTERING -> InkEngine.textLayers(bytes);
                    });
                }
                if (request == REPLACE) {
                    return edit.replacePng(ProjectFiles.open(resolver, target)) ? project : null;
                }
                byte[] bytes = mode != Kind.LETTERING
                    ? edit.save()
                    : InkEngine.editLettering(project.bytes(), project.layers()[chosen], project.layers()[chosen + 1], text);
                ProjectFiles.saveCopy(resolver, source, target, bytes);
                return null;
            } catch (IOException failure) {
                throw new CompletionException(failure);
            }
        });
        observe();
    }

    private void select(int offset) {
        Session state = session;
        Project project = session.project;
        Kind mode = kind;
        session.offset = offset;
        session.selecting = true;
        session.transfer = CompletableFuture.supplyAsync(() -> {
            try {
                state.attributes = switch (mode) {
                    case IMAGE -> new InkEngine.LayerEdit(project.bytes(), project.layers()[offset + 4]);
                    case LAYER -> new InkEngine.LayerEdit(project.bytes(), offset / 5);
                    case MASK -> new InkEngine.LayerEdit(project.bytes(), project.layers()[offset], project.layers()[offset + 1]);
                    case LETTERING -> throw new IllegalStateException("Text uses a separate editor");
                };
                return project;
            } catch (IOException failure) {
                throw new CompletionException(failure);
            }
        });
        observe();
    }

    private void observe() {
        dialog = new AlertDialog.Builder(this)
            .setMessage(session.replacing ? R.string.opening_png
                : session.project == null || session.selecting ? R.string.opening : R.string.saving_copy)
            .setCancelable(false).show();
        WeakReference<LetteringActivity> owner = new WeakReference<>(this);
        session.transfer.whenComplete((project, error) -> {
            LetteringActivity active = owner.get();
            if (active != null) active.runOnUiThread(() -> active.complete(project, error));
        });
    }

    private void complete(Project project, Throwable failure) {
        if (isDestroyed() || isFinishing()) return;
        dialog.dismiss();
        session.transfer = null;
        boolean selected = session.selecting;
        session.selecting = false;
        boolean replaced = session.replacing;
        session.replacing = false;
        if (failure != null) {
            Throwable cause = failure instanceof CompletionException ? failure.getCause() : failure;
            String detail = cause instanceof ProjectFiles.Problem problem ? getString(problem.reason) : cause.getLocalizedMessage();
            if (selected) {
                session.offset = -1;
                error(detail);
                return;
            }
            if (session.project != null && save == null) edit();
            if (replaced) error(getString(R.string.image_failure, detail));
            else error(session.project == null ? detail : getString(R.string.copy_failure, detail));
        } else if (replaced) {
            if (save == null) edit();
            else restoreImage();
            if (project == null) Toast.makeText(this, R.string.same_image, Toast.LENGTH_LONG).show();
        } else if (selected) edit();
        else if (project != null) {
            session.project = project;
            if (project.layers().length == 0) error(getString(kind.none));
            else choose();
        } else {
            Toast.makeText(this, R.string.copy_ready, Toast.LENGTH_LONG).show();
            finish();
        }
    }

    private void error(String message) {
        session.error = message;
        dialog = new AlertDialog.Builder(this).setTitle(R.string.file_error).setMessage(message)
            .setPositiveButton(R.string.ok, (d, which) -> closeError())
            .setOnCancelListener(d -> closeError()).show();
    }

    private void closeError() {
        session.error = null;
        if (save == null) finish();
    }

    private String label(int offset) {
        String[] fields = session.project.layers();
        if (kind == Kind.IMAGE) {
            return getString(R.string.image_choice, offset / 5 + 1, fields[offset + 2], fields[offset + 3],
                fields[offset], fields[offset + 1]);
        }
        if (kind == Kind.LAYER) {
            boolean group = fields[offset].equals("group");
            boolean nested = fields[offset + 1].equals("nested");
            int type = group ? (nested ? R.string.nested_group : R.string.group_copy)
                : (nested ? R.string.nested_layer : R.string.single_layer);
            return getString(R.string.layer_choice, offset / 5 + 1, fields[offset + 2],
                getString(type), fields[offset + 3]);
        }
        return getString(R.string.lettering_layer, offset / 5 + 1, fields[offset + 2], fields[offset + 3]);
    }

    private void choose() {
        String[] fields = session.project.layers();
        String[] names = new String[fields.length / 5];
        for (int i = 0; i < names.length; i++) {
            int offset = i * 5;
            names[i] = kind == Kind.MASK
                ? getString(R.string.mask_layer, i + 1, fields[offset + 2], fields[offset + 3],
                    getString("true".equals(fields[offset + 4]) ? R.string.mask_on : R.string.mask_off))
                : label(offset);
        }
        session.switching = session.attributes != null;
        dialog = new AlertDialog.Builder(this).setTitle(kind.choose)
            .setNegativeButton(R.string.cancel, (d, which) -> cancelChoice())
            .setOnCancelListener(d -> cancelChoice())
            .setItems(names, (d, which) -> {
                if (session.switching) {
                    session.switching = false;
                    try {
                        session.attributes.select(which);
                        session.offset = which * 5;
                        if (kind == Kind.IMAGE) {
                            restoreImage();
                            findViewById(R.id.replace_png).requestFocus();
                        } else {
                            restoreControls();
                            enabled.requestFocus();
                        }
                    } catch (IOException problem) {
                        error(problem.getMessage());
                    }
                    return;
                }
                if (kind != Kind.LETTERING) {
                    select(which * 5);
                    return;
                }
                session.offset = which * 5;
                session.text = fields[session.offset + 4];
                session.start = session.end = session.text.length();
                edit();
            }).show();
    }

    private void cancelChoice() {
        if (!session.switching) finish();
        session.switching = false;
    }

    private void edit() {
        setContentView(R.layout.lettering);
        TextView title = findViewById(R.id.lettering_title);
        title.setText(label(session.offset));
        undo = findViewById(R.id.undo);
        redo = findViewById(R.id.redo);
        save = findViewById(R.id.save);
        findViewById(R.id.close_lettering).setOnClickListener(v -> leave());
        undo.setOnClickListener(v -> history(false));
        redo.setOnClickListener(v -> history(true));
        save.setOnClickListener(v -> pick(SAVE));
        if (kind != Kind.LETTERING) {
            findViewById(R.id.lettering).setVisibility(View.GONE);
            enabled = findViewById(R.id.mask_enabled);
            findViewById(R.id.attributes).setVisibility(View.VISIBLE);
            if (kind == Kind.LAYER || kind == Kind.IMAGE) {
                Button change = findViewById(R.id.change_layer);
                change.setVisibility(View.VISIBLE);
                change.setOnClickListener(v -> choose());
                if (kind == Kind.IMAGE) {
                    enabled.setVisibility(View.GONE);
                    title.setLabelFor(R.id.replace_png);
                    change.setText(R.string.change_image);
                    findViewById(R.id.image_note).setVisibility(View.VISIBLE);
                    findViewById(R.id.image_preview).setVisibility(View.VISIBLE);
                    Button replace = findViewById(R.id.replace_png);
                    replace.setVisibility(View.VISIBLE);
                    replace.setOnClickListener(v -> pick(REPLACE));
                    restoreImage();
                    replace.requestFocus();
                    return;
                }
                findViewById(R.id.layer_note).setVisibility(View.VISIBLE);
                setupOpacity();
            }
            title.setLabelFor(R.id.mask_enabled);
            enabled.setOnCheckedChangeListener((v, checked) -> {
                if (restoring) return;
                try {
                    session.attributes.setEnabled(checked);
                    update();
                } catch (IOException problem) {
                    restoreControls();
                    error(problem.getMessage());
                }
            });
            restoreControls();
            enabled.requestFocus();
            return;
        }
        editor = findViewById(R.id.lettering);
        title.setLabelFor(R.id.lettering);
        editor.setFilters(new InputFilter[]{(source, start, end, dest, from, to) -> {
            // Bound the undo snapshots without silently truncating a paste or splitting a surrogate.
            if (end - start <= MAX_BYTES - (dest.length() - (to - from))) return null;
            Toast.makeText(this, R.string.lettering_invalid, Toast.LENGTH_LONG).show();
            return dest.subSequence(from, to);
        }});
        editor.setText(session.text);
        editor.setSelection(session.start, session.end);
        editor.addTextChangedListener(new TextWatcher() {
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            public void onTextChanged(CharSequence s, int start, int before, int count) {}
            public void afterTextChanged(Editable value) {
                if (restoring || session.text.contentEquals(value)) return;
                if (session.undo.size() == 64) session.undo.removeFirst();
                session.undo.addLast(session.text);
                session.redo.clear();
                session.text = value.toString();
                update();
            }
        });
        update();
        editor.requestFocus();
    }

    // The listener only observes cancellation. SeekBar retains touch, click and accessibility handling.
    @android.annotation.SuppressLint("ClickableViewAccessibility")
    private void setupOpacity() {
        opacity = findViewById(R.id.copy_opacity);
        percent = findViewById(R.id.copy_percent);
        opacity.setKeyProgressIncrement(1);
        // SeekBar reports a cancelled drag through onStopTrackingTouch too.
        opacity.setOnTouchListener((v, event) -> {
            if (event.getActionMasked() == MotionEvent.ACTION_CANCEL) restoreControls();
            return false;
        });
        opacity.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override public void onStartTrackingTouch(SeekBar bar) {
                dragging = true;
                update();
            }

            @Override public void onProgressChanged(SeekBar bar, int value, boolean user) {
                showPercent(value);
                if (user && !dragging) changeOpacity(value);
            }

            @Override public void onStopTrackingTouch(SeekBar bar) {
                dragging = false;
                changeOpacity(bar.getProgress());
            }
        });
    }

    private void showPercent(int value) {
        percent.setText(getString(R.string.percentage, getString(R.string.layer_opacity), value));
    }

    private void changeOpacity(int value) {
        // Returning to the original tick must preserve any fractional opacity in the source.
        if (Math.round(session.attributes.opacity() * 100) == value) {
            restoreControls();
            return;
        }
        try {
            session.attributes.setOpacity(value / 100.0);
            update();
        } catch (IOException problem) {
            restoreControls();
            error(problem.getMessage());
        }
    }

    private void restoreImage() {
        String[] fields = session.project.layers();
        TextView title = findViewById(R.id.lettering_title);
        title.setText(label(session.offset));
        ImageView preview = findViewById(R.id.image_preview);
        preview.setContentDescription(title.getText());
        int width = Integer.parseInt(fields[session.offset]);
        int height = Integer.parseInt(fields[session.offset + 1]);
        // Bound the preview texture even for very wide sources. Keep full straight RGBA in the editor.
        int step = (Math.max(width, height) + 1023) / 1024;
        int w = (width + step - 1) / step, h = (height + step - 1) / step;
        try {
            byte[] pixels = session.attributes.imageRgba();
            int[] colors = new int[w * h];
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) {
                    int i = (y * width + x) * step * 4;
                    colors[y * w + x] = (pixels[i + 3] << 24) | ((pixels[i] & 255) << 16)
                        | ((pixels[i + 1] & 255) << 8) | (pixels[i + 2] & 255);
                }
            }
            preview.setImageBitmap(Bitmap.createBitmap(colors, w, h, Bitmap.Config.ARGB_8888));
        } catch (IOException failure) {
            preview.setImageDrawable(null);
            error(failure.getMessage());
        }
        update();
    }

    private void restoreControls() {
        restoring = true;
        enabled.setChecked(session.attributes.enabled());
        if (kind == Kind.LAYER) {
            TextView title = findViewById(R.id.lettering_title);
            title.setText(label(session.offset));
            enabled.setText(session.project.layers()[session.offset].equals("group")
                ? R.string.show_group : R.string.show_layer);
            double value = session.attributes.opacity();
            if (value < 0 && opacity.hasFocus()) enabled.requestFocus();
            opacity.setVisibility(value < 0 ? View.GONE : View.VISIBLE);
            percent.setVisibility(View.VISIBLE);
            if (value < 0) percent.setText(R.string.no_opacity);
            else {
                opacity.setProgress((int) Math.round(value * 100));
                java.text.NumberFormat format = java.text.NumberFormat.getPercentInstance();
                format.setMaximumFractionDigits(3);
                percent.setText(getString(R.string.copy_opacity_value, getString(R.string.layer_opacity), format.format(value)));
            }
        }
        restoring = false;
        update();
    }

    private boolean modified() {
        if (kind != Kind.LETTERING) return session.attributes.modified();
        return !session.text.equals(session.project.layers()[session.offset + 4]);
    }

    private void update() {
        String text = session.text;
        boolean valid = kind != Kind.LETTERING || (StandardCharsets.UTF_8.newEncoder().canEncode(text)
            && text.getBytes(StandardCharsets.UTF_8).length <= MAX_BYTES
            && text.chars().noneMatch(c -> Character.isISOControl(c) && c != '\t' && c != '\n'));
        if (editor != null) editor.setError(valid ? null : getString(R.string.lettering_invalid));
        if (kind == Kind.LAYER) {
            enabled.setEnabled(!dragging);
            findViewById(R.id.change_layer).setEnabled(!dragging);
            findViewById(R.id.close_lettering).setEnabled(!dragging);
        }
        undo.setEnabled(!dragging && (kind != Kind.LETTERING ? session.attributes.canUndo() : !session.undo.isEmpty()));
        redo.setEnabled(!dragging && (kind != Kind.LETTERING ? session.attributes.canRedo() : !session.redo.isEmpty()));
        save.setEnabled(!dragging && valid && modified());
    }

    private void history(boolean forward) {
        Button action = forward ? redo : undo;
        if (!action.isEnabled()) return;
        boolean focused = action.hasFocus();
        if (kind != Kind.LETTERING) {
            int row = session.attributes.step(forward);
            if (kind == Kind.LAYER) session.offset = row * 5;
            if (kind == Kind.IMAGE) restoreImage();
            else restoreControls();
        } else {
            restoring = true;
            (forward ? session.undo : session.redo).addLast(session.text);
            session.text = (forward ? session.redo : session.undo).removeLast();
            editor.setText(session.text);
            editor.setSelection(session.text.length());
            restoring = false;
            update();
        }
        if (focused && !action.isEnabled()) (forward ? undo : redo).requestFocus();
    }

    @Override public boolean dispatchKeyEvent(KeyEvent event) {
        int key = event.getKeyCode();
        int action = MainActivity.historyAction(keys, event);
        if (save != null && event.isCtrlPressed() && !event.isAltPressed() && !event.isMetaPressed()
            && !event.isFunctionPressed() && !event.isSymPressed() && (action >= 0 || key == KeyEvent.KEYCODE_S)) {
            if (event.getAction() == KeyEvent.ACTION_DOWN && event.getRepeatCount() == 0
                && session.transfer == null && session.request == 0) {
                if (key == KeyEvent.KEYCODE_S) {
                    if (save.isEnabled()) pick(SAVE);
                } else history(action != 0);
            }
            return true;
        }
        if (key == KeyEvent.KEYCODE_ESCAPE || (Build.VERSION.SDK_INT < 33 && key == KeyEvent.KEYCODE_BACK)) {
            if (event.getAction() == KeyEvent.ACTION_UP && !event.isCanceled()) leave();
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    private void leave() {
        if (session.transfer != null || dragging) return;
        if (save == null || !modified()) {
            finish();
            return;
        }
        session.confirmLeave = true;
        dialog = new AlertDialog.Builder(this).setMessage(R.string.leave)
            .setNegativeButton(R.string.cancel, (d, which) -> session.confirmLeave = false)
            .setOnCancelListener(d -> session.confirmLeave = false)
            .setPositiveButton(R.string.discard, (d, which) -> finish()).show();
    }
}
